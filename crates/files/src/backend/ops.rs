//! Asynchronous file operations: copy, move, rename, new folder/file, Trash
//! (move/restore/empty), permanent delete, and archive extract/compress via `bsdtar`.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use chrono::Local;
use tokio::process::Command;

use crate::backend::fs::trash_dir;
use crate::model::trash::{format_trashinfo, parse_trashinfo, unique_trash_stem};

/// Output archive format offered by the Compress action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveFormat {
    Zip,
    TarZst,
    TarGz,
}

impl ArchiveFormat {
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Zip => ".zip",
            Self::TarZst => ".tar.zst",
            Self::TarGz => ".tar.gz",
        }
    }
}

/// Creates a new directory inside `parent`.
pub async fn create_folder(parent: PathBuf, name: String) -> Result<PathBuf, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.contains('/') {
        return Err("Nom de dossier invalide.".to_owned());
    }
    let target = parent.join(trimmed);
    tokio::fs::create_dir(&target)
        .await
        .map_err(|e| format!("Impossible de créer le dossier : {e}"))?;
    Ok(target)
}

/// Renames `src` to `new_name` in the same parent directory.
pub async fn rename_entry(src: PathBuf, new_name: String) -> Result<PathBuf, String> {
    let trimmed = new_name.trim();
    if trimmed.is_empty() || trimmed.contains('/') {
        return Err("Nom invalide.".to_owned());
    }
    let Some(parent) = src.parent() else {
        return Err("Impossible de renommer la racine.".to_owned());
    };
    let dst = parent.join(trimmed);
    if dst == src {
        return Ok(dst);
    }
    if dst.exists() {
        return Err(format!("« {trimmed} » existe déjà."));
    }
    tokio::fs::rename(&src, &dst)
        .await
        .map_err(|e| format!("Échec du renommage : {e}"))?;
    Ok(dst)
}

/// Live state of a copy or move, written by the worker thread and read by the
/// status bar.
#[derive(Debug, Clone, Default)]
pub struct TransferProgress {
    /// Bytes of regular files to transfer (0 while still counting).
    pub total_bytes: u64,
    pub done_bytes: u64,
    pub total_files: usize,
    pub done_files: usize,
    /// Name of the file being copied.
    pub current: String,
    /// Set by the user to stop the transfer at the next block.
    pub cancelled: bool,
}

impl TransferProgress {
    /// Share of the work done, from 0 to 1.
    pub fn fraction(&self) -> f32 {
        if self.total_bytes == 0 {
            return 0.0;
        }
        (self.done_bytes as f64 / self.total_bytes as f64).clamp(0.0, 1.0) as f32
    }
}

pub type ProgressHandle = Arc<Mutex<TransferProgress>>;

/// Message of a transfer stopped by the user.
pub const CANCELLED: &str = "Opération annulée";

fn is_cancelled(progress: &ProgressHandle) -> bool {
    progress.lock().map(|p| p.cancelled).unwrap_or(false)
}

fn with_progress(progress: &ProgressHandle, f: impl FnOnce(&mut TransferProgress)) {
    if let Ok(mut p) = progress.lock() {
        f(&mut p);
    }
}

/// Counts the regular files under `path` and their total size (symlinks not followed).
fn measure(path: &Path) -> (usize, u64) {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return (0, 0);
    };
    if meta.is_dir() {
        let Ok(rd) = std::fs::read_dir(path) else {
            return (0, 0);
        };
        rd.flatten().fold((0, 0), |(n, b), item| {
            let (n2, b2) = measure(&item.path());
            (n + n2, b + b2)
        })
    } else {
        (1, meta.len())
    }
}

/// Copies or moves a list of paths into `dest_dir`, avoiding accidental overwrites
/// by picking a unique name (`nom (copie).ext`) when needed. `progress` follows the
/// bytes copied and the file in progress.
pub async fn transfer_entries(
    sources: Vec<PathBuf>,
    dest_dir: PathBuf,
    is_move: bool,
    progress: ProgressHandle,
) -> Result<usize, String> {
    tokio::task::spawn_blocking(move || {
        let sizes: Vec<(usize, u64)> = sources.iter().map(|s| measure(s)).collect();
        with_progress(&progress, |p| {
            p.total_files = sizes.iter().map(|s| s.0).sum();
            p.total_bytes = sizes.iter().map(|s| s.1).sum();
        });
        let mut done = 0usize;
        for (src, (files, bytes)) in sources.into_iter().zip(sizes) {
            if is_cancelled(&progress) {
                return Err(CANCELLED.to_owned());
            }
            let Some(name) = src.file_name() else {
                continue;
            };
            let raw_target = dest_dir.join(name);
            if is_move && raw_target == src {
                with_progress(&progress, |p| {
                    p.done_files += files;
                    p.done_bytes += bytes;
                });
                continue;
            }
            if src.is_dir() && dest_dir.starts_with(&src) {
                return Err(format!(
                    "Impossible de placer « {} » dans lui-même.",
                    name.to_string_lossy()
                ));
            }
            let target = unique_destination(&raw_target)?;
            if is_move {
                match std::fs::rename(&src, &target) {
                    Ok(()) => with_progress(&progress, |p| {
                        p.done_files += files;
                        p.done_bytes += bytes;
                    }),
                    Err(e) if is_cross_device(&e) => {
                        copy_recursive(&src, &target, &progress)?;
                        remove_path_sync(&src)?;
                    }
                    Err(e) => {
                        return Err(format!("Déplacement impossible de {} : {e}", src.display()));
                    }
                }
            } else {
                copy_recursive(&src, &target, &progress)?;
            }
            done += 1;
        }
        Ok(done)
    })
    .await
    .map_err(|e| e.to_string())?
}

fn is_cross_device(err: &std::io::Error) -> bool {
    err.kind() == std::io::ErrorKind::CrossesDevices || err.raw_os_error() == Some(libc::EXDEV)
}

fn path_slot_taken(path: &Path) -> bool {
    match std::fs::symlink_metadata(path) {
        Ok(_) => true,
        Err(err) => err.kind() != std::io::ErrorKind::NotFound,
    }
}

fn unique_destination(desired: &Path) -> Result<PathBuf, String> {
    if !path_slot_taken(desired) {
        return Ok(desired.to_path_buf());
    }
    let parent = desired.parent().unwrap_or_else(|| Path::new("/"));
    let name = desired
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "element".to_owned());
    let (stem, ext) = match name.rfind('.') {
        Some(idx) if idx > 0 => (&name[..idx], &name[idx..]),
        _ => (name.as_str(), ""),
    };
    let first = parent.join(format!("{stem} (copie){ext}"));
    if !path_slot_taken(&first) {
        return Ok(first);
    }
    for n in 2..10_000 {
        let cand = parent.join(format!("{stem} (copie {n}){ext}"));
        if !path_slot_taken(&cand) {
            return Ok(cand);
        }
    }
    Err(format!(
        "Trop de copies existantes pour « {name} » dans {}.",
        parent.display()
    ))
}

fn copy_recursive(src: &Path, dst: &Path, progress: &ProgressHandle) -> Result<(), String> {
    let meta = std::fs::symlink_metadata(src)
        .map_err(|e| format!("Lecture impossible de {} : {e}", src.display()))?;
    let file_type = meta.file_type();
    if file_type.is_symlink() {
        let target =
            std::fs::read_link(src).map_err(|e| format!("Lien symbolique illisible : {e}"))?;
        std::os::unix::fs::symlink(target, dst)
            .map_err(|e| format!("Copie du lien impossible : {e}"))?;
        return Ok(());
    }
    if file_type.is_dir() {
        std::fs::create_dir_all(dst)
            .map_err(|e| format!("Création de {} impossible : {e}", dst.display()))?;
        let rd = std::fs::read_dir(src)
            .map_err(|e| format!("Lecture de {} impossible : {e}", src.display()))?;
        for item in rd {
            let item =
                item.map_err(|e| format!("Lecture de {} impossible : {e}", src.display()))?;
            copy_recursive(&item.path(), &dst.join(item.file_name()), progress)?;
        }
    } else if file_type.is_file() {
        copy_file(src, dst, meta.permissions(), progress)
            .map_err(|e| format!("Copie vers {} impossible : {e}", dst.display()))?;
        with_progress(progress, |p| p.done_files += 1);
    } else {
        return Err(format!(
            "Impossible de copier le fichier spécial {} (FIFO, socket ou périphérique).",
            src.display()
        ));
    }
    Ok(())
}

/// Copies one regular file by blocks, reporting each block to `progress`.
fn copy_file(
    src: &Path,
    dst: &Path,
    perms: std::fs::Permissions,
    progress: &ProgressHandle,
) -> std::io::Result<()> {
    let name = src
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    with_progress(progress, |p| p.current = name);
    let mut reader = std::fs::File::open(src)?;
    let mut writer = std::fs::File::create(dst)?;
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        writer.write_all(&buf[..n])?;
        with_progress(progress, |p| p.done_bytes += n as u64);
        if is_cancelled(progress) {
            drop(writer);
            let _ = std::fs::remove_file(dst);
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                CANCELLED,
            ));
        }
    }
    writer.set_permissions(perms)?;
    Ok(())
}

fn remove_path_sync(path: &Path) -> Result<(), String> {
    let meta = std::fs::symlink_metadata(path)
        .map_err(|e| format!("Impossible d'accéder à {} : {e}", path.display()))?;
    if meta.is_dir() && !meta.file_type().is_symlink() {
        std::fs::remove_dir_all(path)
            .map_err(|e| format!("Suppression impossible de {} : {e}", path.display()))
    } else {
        std::fs::remove_file(path)
            .map_err(|e| format!("Suppression impossible de {} : {e}", path.display()))
    }
}

/// Moves entries into the FreeDesktop user Trash (`~/.local/share/Trash`).
pub async fn trash_entries(paths: Vec<PathBuf>) -> Result<usize, String> {
    let base = trash_dir();
    trash_entries_in(paths, base).await
}

pub async fn trash_entries_in(paths: Vec<PathBuf>, trash_base: PathBuf) -> Result<usize, String> {
    tokio::task::spawn_blocking(move || {
        let files_dir = trash_base.join("files");
        let info_dir = trash_base.join("info");
        std::fs::create_dir_all(&files_dir).map_err(|e| format!("Corbeille inaccessible : {e}"))?;
        std::fs::create_dir_all(&info_dir).map_err(|e| format!("Corbeille inaccessible : {e}"))?;

        let now = Local::now();
        let mut count = 0usize;
        for src in paths {
            let Some(name) = src.file_name().map(|n| n.to_string_lossy().into_owned()) else {
                continue;
            };
            let stem = unique_trash_stem(&name, |cand| {
                path_slot_taken(&files_dir.join(cand))
                    || path_slot_taken(&info_dir.join(format!("{cand}.trashinfo")))
            });
            let info_path = info_dir.join(format!("{stem}.trashinfo"));
            let dst_path = files_dir.join(&stem);

            let info_text = format_trashinfo(&src, now);
            std::fs::write(&info_path, info_text)
                .map_err(|e| format!("Écriture .trashinfo impossible : {e}"))?;

            let moved = match std::fs::rename(&src, &dst_path) {
                Ok(()) => Ok(()),
                Err(e) if is_cross_device(&e) => {
                    copy_recursive(&src, &dst_path, &ProgressHandle::default())
                        .and_then(|()| remove_path_sync(&src))
                }
                Err(e) => Err(format!(
                    "Déplacement vers la corbeille impossible pour {} : {e}",
                    src.display()
                )),
            };
            if let Err(err) = moved {
                let _ = std::fs::remove_file(&info_path);
                return Err(err);
            }
            count += 1;
        }
        Ok(count)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Restores trashed items by their `.trashinfo` stems back to their original location.
pub async fn restore_from_trash(stems: Vec<String>) -> Result<usize, String> {
    let base = trash_dir();
    restore_from_trash_in(stems, base).await
}

pub async fn restore_from_trash_in(
    stems: Vec<String>,
    trash_base: PathBuf,
) -> Result<usize, String> {
    tokio::task::spawn_blocking(move || {
        let files_dir = trash_base.join("files");
        let info_dir = trash_base.join("info");
        let mut restored = 0usize;
        for stem in stems {
            let info_path = info_dir.join(format!("{stem}.trashinfo"));
            let trashed_path = files_dir.join(&stem);
            let content = std::fs::read_to_string(&info_path)
                .map_err(|e| format!("Métadonnées introuvables pour {stem} : {e}"))?;
            let info = parse_trashinfo(&content)
                .ok_or_else(|| format!("Fichier .trashinfo invalide pour {stem}"))?;
            if let Some(parent) = info.original_path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("Dossier d'origine inaccessible : {e}"))?;
            }
            let target = unique_destination(&info.original_path)?;
            match std::fs::rename(&trashed_path, &target) {
                Ok(()) => {}
                Err(e) if is_cross_device(&e) => {
                    copy_recursive(&trashed_path, &target, &ProgressHandle::default())?;
                    remove_path_sync(&trashed_path)?;
                }
                Err(e) => {
                    return Err(format!("Restauration impossible pour {stem} : {e}"));
                }
            }
            let _ = std::fs::remove_file(&info_path);
            restored += 1;
        }
        Ok(restored)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Empties the user Trash completely.
pub async fn empty_trash() -> Result<(), String> {
    let base = trash_dir();
    tokio::task::spawn_blocking(move || {
        for sub in ["files", "info"] {
            let dir = base.join(sub);
            if let Ok(rd) = std::fs::read_dir(&dir) {
                for item in rd.flatten() {
                    let _ = remove_path_sync(&item.path());
                }
            }
        }
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Permanently deletes paths without going through Trash.
pub async fn delete_permanently(paths: Vec<PathBuf>) -> Result<usize, String> {
    tokio::task::spawn_blocking(move || {
        let mut count = 0usize;
        for p in paths {
            remove_path_sync(&p)?;
            count += 1;
        }
        Ok(count)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Toggles the Unix executable bit (`+x` / `-x`) on a file.
pub async fn set_executable(path: PathBuf, executable: bool) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        use std::os::unix::fs::PermissionsExt;

        let meta = std::fs::metadata(&path).map_err(|e| e.to_string())?;
        let mut perms = meta.permissions();
        let mode = perms.mode();
        let next = if executable {
            mode | 0o111
        } else {
            mode & !0o111
        };
        perms.set_mode(next);
        std::fs::set_permissions(&path, perms).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Extracts an archive using `bsdtar` (standard `libarchive` tool on Arch/CachyOS).
pub async fn extract_archive(archive: PathBuf, into_subfolder: bool) -> Result<PathBuf, String> {
    let parent = archive
        .parent()
        .ok_or_else(|| "Dossier parent introuvable.".to_owned())?
        .to_path_buf();

    let target_dir = if into_subfolder {
        let name = archive
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "archive".to_owned());
        let stem = strip_archive_suffix(&name);
        let dir = unique_destination(&parent.join(stem))?;
        tokio::fs::create_dir_all(&dir)
            .await
            .map_err(|e| format!("Création du dossier impossible : {e}"))?;
        dir
    } else {
        parent
    };

    let output = Command::new("bsdtar")
        .arg("-xf")
        .arg(&archive)
        .arg("-C")
        .arg(&target_dir)
        .output()
        .await
        .map_err(|e| format!("Impossible de lancer bsdtar : {e}"))?;

    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        return Err(format!("Échec de l'extraction : {}", err.trim()));
    }
    Ok(target_dir)
}

/// Compresses `sources` (which must share a parent directory) into an archive via `bsdtar`.
pub async fn compress_entries(
    sources: Vec<PathBuf>,
    format: ArchiveFormat,
) -> Result<PathBuf, String> {
    let first = sources
        .first()
        .ok_or_else(|| "Aucun élément à compresser.".to_owned())?;
    let parent = first
        .parent()
        .ok_or_else(|| "Dossier parent introuvable.".to_owned())?
        .to_path_buf();

    let base_name = if sources.len() == 1 {
        first
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "archive".to_owned())
    } else {
        "Archive".to_owned()
    };
    let archive_path =
        unique_destination(&parent.join(format!("{base_name}{}", format.extension())))?;

    let mut cmd = Command::new("bsdtar");
    cmd.current_dir(&parent);
    match format {
        ArchiveFormat::Zip => {
            cmd.args(["-a", "-cf"]);
        }
        ArchiveFormat::TarZst => {
            cmd.args(["--zstd", "-cf"]);
        }
        ArchiveFormat::TarGz => {
            cmd.args(["-czf"]);
        }
    }
    cmd.arg(&archive_path);
    cmd.arg("--");
    for s in &sources {
        if s.parent() != Some(parent.as_path()) {
            return Err("Tous les éléments à compresser doivent être dans le même dossier.".into());
        }
        if let Some(name) = s.file_name() {
            // Prefix with `./` so bsdtar never interprets names starting with `-` or `@`.
            cmd.arg(Path::new(".").join(name));
        }
    }

    let output = cmd
        .output()
        .await
        .map_err(|e| format!("Impossible de lancer bsdtar : {e}"))?;
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        return Err(format!("Échec de la compression : {}", err.trim()));
    }
    Ok(archive_path)
}

fn strip_archive_suffix(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    for suffix in [
        ".tar.zst", ".tar.gz", ".tar.xz", ".tar.bz2", ".tgz", ".tzst", ".txz", ".zip", ".7z",
        ".rar", ".tar",
    ] {
        if lower.ends_with(suffix) && name.len() > suffix.len() {
            return name[..name.len() - suffix.len()].to_owned();
        }
    }
    format!("{name}-extrait")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn copy_reports_bytes_and_files() {
        let base = std::env::temp_dir().join(format!("coquille-progress-{}", std::process::id()));
        let src = base.join("src");
        let dest = base.join("dest");
        std::fs::create_dir_all(src.join("sub")).unwrap();
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(src.join("a.bin"), vec![1u8; 3_000_000]).unwrap();
        std::fs::write(src.join("sub/b.txt"), b"hello").unwrap();

        let progress = ProgressHandle::default();
        let n = transfer_entries(vec![src.clone()], dest.clone(), false, progress.clone())
            .await
            .unwrap();
        assert_eq!(n, 1);
        let p = progress.lock().unwrap().clone();
        assert_eq!(p.total_files, 2);
        assert_eq!(p.done_files, 2);
        assert_eq!(p.total_bytes, 3_000_005);
        assert_eq!(p.done_bytes, 3_000_005);
        assert!((p.fraction() - 1.0).abs() < f32::EPSILON);
        assert_eq!(std::fs::read(dest.join("src/sub/b.txt")).unwrap(), b"hello");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn trash_and_restore_roundtrip_in_temp_dir() {
        let root = std::env::temp_dir().join(format!("coquille-files-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let work = root.join("work");
        let trash = root.join("Trash");
        std::fs::create_dir_all(&work).unwrap();

        let file = work.join("hello.txt");
        std::fs::write(&file, b"bonjour coquille").unwrap();

        let trashed = trash_entries_in(vec![file.clone()], trash.clone())
            .await
            .unwrap();
        assert_eq!(trashed, 1);
        assert!(!file.exists());
        assert!(trash.join("files/hello.txt").exists());
        assert!(trash.join("info/hello.txt.trashinfo").exists());

        let restored = restore_from_trash_in(vec!["hello.txt".to_owned()], trash.clone())
            .await
            .unwrap();
        assert_eq!(restored, 1);
        assert!(file.exists());
        assert_eq!(std::fs::read(&file).unwrap(), b"bonjour coquille");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn compress_and_extract_zip_archive() {
        let root = std::env::temp_dir().join(format!("coquille-files-arch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let src = root.join("note.txt");
        std::fs::write(&src, b"test archive").unwrap();

        let archive = compress_entries(vec![src.clone()], ArchiveFormat::Zip)
            .await
            .unwrap();
        assert!(archive.exists());

        let extracted_dir = extract_archive(archive.clone(), true).await.unwrap();
        assert!(extracted_dir.join("note.txt").exists());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn unique_destination_skips_broken_symlinks() {
        let root = std::env::temp_dir().join(format!("coquille-files-sym-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let target = root.join("file.txt");
        std::os::unix::fs::symlink("/nonexistent/target", &target).unwrap();
        assert_eq!(
            unique_destination(&target).unwrap(),
            root.join("file (copie).txt")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn copy_recursive_rejects_fifo() {
        let root = std::env::temp_dir().join(format!("coquille-files-fifo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let fifo = root.join("pipe");
        let c_path = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
        // SAFETY: `c_path` is a valid NUL-terminated path string.
        #[allow(unsafe_code)]
        let rc = unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) };
        assert_eq!(rc, 0);
        let err = copy_recursive(&fifo, &root.join("copy"), &ProgressHandle::default())
            .expect_err("FIFO copy must be rejected");
        assert!(err.contains("FIFO"));
        let _ = std::fs::remove_dir_all(&root);
    }
}
