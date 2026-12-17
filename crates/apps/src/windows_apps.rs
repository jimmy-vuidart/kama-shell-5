//! Windows application catalog (`FOLDERID_AppsFolder`), icon extraction via
//! `IShellItemImageFactory` cached as PNGs, and launching via `ShellExecuteW`.

#![cfg(windows)]

use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};

use tracing::{debug, info, warn};
use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC,
    DeleteObject, GetDIBits, GetObjectW, HBITMAP,
};
use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::Win32::UI::Shell::{
    BHID_EnumItems, FOLDERID_AppsFolder, IEnumShellItems, IShellItem, IShellItemImageFactory,
    KF_FLAG_DEFAULT, SHCreateItemFromParsingName, SHGetKnownFolderItem, SIGDN_NORMALDISPLAY,
    SIGDN_PARENTRELATIVEPARSING, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, Interface, PWSTR, w};

use crate::catalog::App;

/// Prefix placed in `App.icon` for Windows `shell:AppsFolder` items so `find_icon`
/// extracts and caches their PNG icon on demand.
pub const WIN_ICON_PREFIX: &str = "winapp:";

struct ComGuard {
    initialized: bool,
}

impl ComGuard {
    fn new() -> Self {
        // SAFETY: Initializes COM STA on the current worker thread; paired with `CoUninitialize` in `Drop`.
        #[allow(unsafe_code)]
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        Self {
            initialized: hr.is_ok(),
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.initialized {
            // SAFETY: Matches the successful `CoInitializeEx` call on this thread.
            #[allow(unsafe_code)]
            unsafe {
                CoUninitialize();
            }
        }
    }
}

/// Enumerates all applications visible in `shell:AppsFolder` (Win32, Electron, UWP, Store).
pub fn load_apps() -> Vec<App> {
    let _com = ComGuard::new();

    // SAFETY: Standard Win32 Shell COM enumeration of `FOLDERID_AppsFolder`.
    #[allow(unsafe_code)]
    let folder: IShellItem =
        match unsafe { SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None) } {
            Ok(item) => item,
            Err(err) => {
                warn!(error = %err, "SHGetKnownFolderItem(FOLDERID_AppsFolder) failed");
                return Vec::new();
            }
        };

    // SAFETY: `BHID_EnumItems` binds an `IEnumShellItems` enumerator for `folder`.
    #[allow(unsafe_code)]
    let enumerator: IEnumShellItems = match unsafe { folder.BindToHandler(None, &BHID_EnumItems) } {
        Ok(e) => e,
        Err(err) => {
            warn!(error = %err, "BindToHandler(BHID_EnumItems) failed");
            return Vec::new();
        }
    };

    let mut apps: BTreeMap<String, App> = BTreeMap::new();
    let mut batch: [Option<IShellItem>; 1] = [None];
    loop {
        let mut fetched = 0u32;
        // SAFETY: `batch` has length 1 and `fetched` is a valid out-pointer.
        #[allow(unsafe_code)]
        let hr = unsafe { enumerator.Next(&mut batch, Some(&mut fetched)) };
        if hr.is_err() || fetched == 0 {
            break;
        }
        let Some(item) = batch[0].take() else {
            break;
        };

        let Some(name) = display_name(&item, SIGDN_NORMALDISPLAY) else {
            continue;
        };
        let Some(parsing) = display_name(&item, SIGDN_PARENTRELATIVEPARSING) else {
            continue;
        };
        if name.trim().is_empty() || parsing.trim().is_empty() {
            continue;
        }

        let wm_class = exe_name_from_parsing(&parsing);
        let key = parsing.to_lowercase();
        apps.entry(key).or_insert_with(|| App {
            id: parsing.clone(),
            name,
            command: format!("shell:AppsFolder\\{parsing}"),
            icon: Some(format!("{WIN_ICON_PREFIX}{parsing}")),
            wm_class,
            generic_name: None,
            keywords: Vec::new(),
            actions: Vec::new(),
        });
    }

    info!(count = apps.len(), "Loaded Windows AppsFolder catalog");
    apps.into_values().collect()
}

/// Extracts (or retrieves from disk cache) a 64×64 PNG icon for a `winapp:<parsing>` key.
pub fn extract_icon_png(key: &str) -> Option<PathBuf> {
    let parsing = key.strip_prefix(WIN_ICON_PREFIX)?;
    let cache_dir = icon_cache_dir()?;
    let mut hasher = DefaultHasher::new();
    parsing.hash(&mut hasher);
    let filename = format!("{:016x}.png", hasher.finish());
    let path = cache_dir.join(filename);
    if path.is_file() {
        return Some(path);
    }

    let _com = ComGuard::new();
    let full_parsing = HSTRING::from(format!("shell:AppsFolder\\{parsing}"));
    // SAFETY: `SHCreateItemFromParsingName` creates an `IShellItem` for the AppsFolder entry.
    #[allow(unsafe_code)]
    let item: IShellItem = unsafe { SHCreateItemFromParsingName(&full_parsing, None) }.ok()?;
    let factory: IShellItemImageFactory = item.cast().ok()?;

    // SAFETY: Requests a 64×64 icon HBITMAP owned by us (`DeleteObject` called below).
    #[allow(unsafe_code)]
    let hbitmap: HBITMAP = unsafe {
        factory.GetImage(
            SIZE { cx: 64, cy: 64 },
            SIIGBF_BIGGERSIZEOK | SIIGBF_ICONONLY,
        )
    }
    .ok()?;

    let rgba = hbitmap_to_rgba(hbitmap);
    // SAFETY: `hbitmap` was returned by `GetImage` and must be freed with `DeleteObject`.
    #[allow(unsafe_code)]
    unsafe {
        let _ = DeleteObject(hbitmap.into());
    }

    let (width, height, pixels) = rgba?;
    std::fs::create_dir_all(&cache_dir).ok()?;
    let img = image::RgbaImage::from_raw(width, height, pixels)?;
    if let Err(err) = img.save(&path) {
        debug!(path = %path.display(), error = %err, "Failed to save Windows app icon PNG");
        return None;
    }
    Some(path)
}

/// Opens a `shell:AppsFolder\...` entry, URL (`https://`, `steam://`, `ms-settings:`), or
/// executable command on Windows without flashing a `sh` console.
pub fn launch_command(command: &str) -> std::io::Result<()> {
    let trimmed = command.trim();
    if trimmed.is_empty() {
        return Ok(());
    }

    // Steam desktop commands from `dock/src/steam.rs` look like `steam steam://rungameid/N`.
    if let Some(uri) = trimmed.strip_prefix("steam ") {
        return shell_open(uri.trim());
    }
    if trimmed.starts_with("shell:")
        || trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("steam://")
        || trimmed.starts_with("ms-settings:")
    {
        return shell_open(trimmed);
    }

    // Executable with optional arguments (e.g. `coquille-settings.exe --config "..."`).
    let parts = split_args(trimmed);
    let Some((program, args)) = parts.split_first() else {
        return Ok(());
    };
    std::process::Command::new(program).args(args).spawn()?;
    Ok(())
}

/// Opens a URL or shell URI with Windows' default handler via `ShellExecuteW`.
pub fn shell_open(target: &str) -> std::io::Result<()> {
    let wide = HSTRING::from(target);
    // SAFETY: `ShellExecuteW` opens a shell URI/item asynchronously with valid wide strings.
    #[allow(unsafe_code)]
    let res = unsafe { ShellExecuteW(None, w!("open"), &wide, None, None, SW_SHOWNORMAL) };
    if (res.0 as isize) <= 32 {
        return Err(std::io::Error::other(format!(
            "ShellExecuteW failed ({}) for {target}",
            res.0 as isize
        )));
    }
    Ok(())
}

/// Fingerprint of the Windows Start Menu folders so `installed.rs` notices new apps.
pub fn fingerprint() -> u64 {
    let mut hasher = DefaultHasher::new();
    let dirs = [
        std::env::var_os("APPDATA")
            .map(|p| PathBuf::from(p).join(r"Microsoft\Windows\Start Menu\Programs")),
        std::env::var_os("PROGRAMDATA")
            .map(|p| PathBuf::from(p).join(r"Microsoft\Windows\Start Menu\Programs")),
    ];
    for dir in dirs.into_iter().flatten() {
        hash_dir(&dir, 2, &mut hasher);
    }
    hasher.finish()
}

fn hash_dir(dir: &Path, depth: usize, hasher: &mut DefaultHasher) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut names: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    names.sort();
    for path in names {
        path.hash(hasher);
        if let Ok(meta) = std::fs::metadata(&path) {
            meta.len().hash(hasher);
            if let Ok(modified) = meta.modified() {
                modified.hash(hasher);
            }
            if meta.is_dir() && depth > 0 {
                hash_dir(&path, depth - 1, hasher);
            }
        }
    }
}

fn icon_cache_dir() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)?;
    Some(base.join("coquille").join("icons"))
}

fn display_name(item: &IShellItem, sigdn: windows::Win32::UI::Shell::SIGDN) -> Option<String> {
    // SAFETY: `GetDisplayName` allocates a CoTaskMem wide string; freed with `CoTaskMemFree`.
    #[allow(unsafe_code)]
    unsafe {
        let ptr: PWSTR = item.GetDisplayName(sigdn).ok()?;
        let text = ptr.to_string().ok();
        CoTaskMemFree(Some(ptr.0.cast()));
        text
    }
}

fn exe_name_from_parsing(parsing: &str) -> Option<String> {
    let last = parsing.rsplit(['\\', '/']).next()?;
    last.to_ascii_lowercase()
        .ends_with(".exe")
        .then(|| last.to_ascii_lowercase())
}

fn hbitmap_to_rgba(hbitmap: HBITMAP) -> Option<(u32, u32, Vec<u8>)> {
    let mut bm = BITMAP::default();
    // SAFETY: `GetObjectW` writes a `BITMAP` struct into `bm`.
    #[allow(unsafe_code)]
    let size = unsafe {
        GetObjectW(
            hbitmap.into(),
            std::mem::size_of::<BITMAP>() as i32,
            Some((&raw mut bm).cast()),
        )
    };
    if size == 0 || bm.bmWidth <= 0 || bm.bmHeight <= 0 {
        return None;
    }
    let width = bm.bmWidth as u32;
    let height = bm.bmHeight as u32;

    let mut bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: bm.bmWidth,
            // Negative height requests a top-down DIB.
            biHeight: -bm.bmHeight,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    const MAX_ICON_DIM: u32 = 4096;
    if width == 0 || height == 0 || width > MAX_ICON_DIM || height > MAX_ICON_DIM {
        return None;
    }
    let byte_len = (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(4)?;
    let mut pixels = vec![0u8; byte_len];
    // SAFETY: `CreateCompatibleDC(None)` + `GetDIBits` reads 32-bit BGRA into `pixels`, then `DeleteDC`.
    #[allow(unsafe_code)]
    let copied = unsafe {
        let hdc = CreateCompatibleDC(None);
        if hdc.is_invalid() {
            return None;
        }
        let lines = GetDIBits(
            hdc,
            hbitmap,
            0,
            height,
            Some(pixels.as_mut_ptr().cast()),
            &mut bmi,
            DIB_RGB_COLORS,
        );
        let _ = DeleteDC(hdc);
        lines
    };
    if copied <= 0 || copied as u32 != height {
        return None;
    }

    // Convert BGRA -> RGBA.
    for px in pixels.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    Some((width, height, pixels))
}

fn split_args(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    for ch in input.chars() {
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => cur.push(ch),
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch.is_whitespace() => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            None => cur.push(ch),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}
