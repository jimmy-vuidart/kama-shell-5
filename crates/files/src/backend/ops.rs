//! Asynchronous file operations: copy, move, rename, new folder/file, Trash
//! (move/restore/empty), permanent delete, and archive extract/compress via `bsdtar`.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use chrono::Local;
use rustix::fs::{FlockOperation, flock};
use rustix::io::Errno;
use tokio::process::Command;

use crate::backend::fs::trash_dir;
use crate::model::trash::{format_trashinfo, parse_trashinfo, unique_trash_stem};

mod transfer;

pub use transfer::{CANCELLED, ProgressHandle, TransferProgress, transfer_entries};
use transfer::{NamePolicy, Placement, destination_names, place_entry, rename_noreplace};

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
    if matches!(trimmed, "" | "." | "..") || trimmed.contains('/') {
        return Err("Nom invalide.".to_owned());
    }
    let Some(parent) = src.parent() else {
        return Err("Impossible de renommer la racine.".to_owned());
    };
    let dst = parent.join(trimmed);
    if dst == src {
        return Ok(dst);
    }
    let trimmed = trimmed.to_owned();
    tokio::task::spawn_blocking(move || match rename_noreplace(&src, &dst) {
        Ok(()) => Ok(dst),
        Err(Errno::EXIST) => Err(format!("« {trimmed} » existe déjà.")),
        Err(e) => Err(format!("Échec du renommage : {e}")),
    })
    .await
    .map_err(|e| e.to_string())?
}

fn path_slot_taken(path: &Path) -> bool {
    match std::fs::symlink_metadata(path) {
        Ok(_) => true,
        Err(err) => err.kind() != std::io::ErrorKind::NotFound,
    }
}

fn unique_destination(desired: &Path) -> Result<PathBuf, String> {
    destination_names(desired)
        .find(|path| !path_slot_taken(path))
        .ok_or_else(|| format!("Trop de copies existantes pour {}.", desired.display()))
}

fn remove_path_sync(path: &Path) -> Result<(), String> {
    let normalized = path
        .parent()
        .zip(path.file_name())
        .map(|(parent, name)| parent.join(name));
    let path = normalized.as_deref().unwrap_or(path);
    let meta = fs::symlink_metadata(path)
        .map_err(|e| format!("Impossible d'accéder à {} : {e}", path.display()))?;
    if meta.is_dir() {
        fs::remove_dir_all(path)
            .map_err(|e| format!("Suppression impossible de {} : {e}", path.display()))
    } else {
        fs::remove_file(path)
            .map_err(|e| format!("Suppression impossible de {} : {e}", path.display()))
    }
}

// Serialize Trash changes across Fichiers windows, even when they are in
// separate processes. The directory itself is the lock, so it leaves no file.
fn lock_trash(base: &Path) -> std::io::Result<File> {
    let directory = File::open(base)?;
    flock(&directory, FlockOperation::LockExclusive)?;
    Ok(directory)
}

fn trashinfo_path(info_dir: &Path, stem: &std::ffi::OsStr) -> PathBuf {
    let mut name = OsString::from(stem);
    name.push(".trashinfo");
    info_dir.join(name)
}

fn remove_trashinfo(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!(
            "Suppression des métadonnées de {} impossible : {e}",
            path.display()
        )),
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
        fs::create_dir_all(&trash_base).map_err(|e| format!("Corbeille inaccessible : {e}"))?;
        let _lock = lock_trash(&trash_base).map_err(|e| format!("Corbeille inaccessible : {e}"))?;
        fs::create_dir_all(&files_dir).map_err(|e| format!("Corbeille inaccessible : {e}"))?;
        fs::create_dir_all(&info_dir).map_err(|e| format!("Corbeille inaccessible : {e}"))?;

        let now = Local::now();
        let progress = ProgressHandle::default();
        let mut count = 0usize;
        for src in paths {
            let Some(name) = src.file_name().map(|n| n.to_string_lossy().into_owned()) else {
                continue;
            };
            let stem = unique_trash_stem(&name, |cand| {
                fs::symlink_metadata(files_dir.join(cand)).is_ok()
                    || fs::symlink_metadata(trashinfo_path(&info_dir, cand.as_ref())).is_ok()
            });
            let info_path = trashinfo_path(&info_dir, stem.as_ref());
            let dst_path = files_dir.join(&stem);

            let mut info = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&info_path)
                .map_err(|e| format!("Écriture .trashinfo impossible : {e}"))?;
            let placed = info
                .write_all(format_trashinfo(&src, now).as_bytes())
                .and_then(|()| info.sync_all())
                .map_err(|e| format!("Écriture .trashinfo impossible : {e}"))
                .and_then(|()| place_entry(&src, &dst_path, true, NamePolicy::Exact, &progress));
            match placed {
                Ok(Placement::Copied) => remove_path_sync(&src)?,
                Ok(_) => {}
                Err(error) => {
                    if let Err(cleanup) = remove_trashinfo(&info_path) {
                        return Err(format!("{error}\n{cleanup}"));
                    }
                    return Err(error);
                }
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
        let _lock = lock_trash(&trash_base).map_err(|e| format!("Corbeille inaccessible : {e}"))?;
        let progress = ProgressHandle::default();
        let mut restored = 0usize;
        for stem in stems {
            let info_path = trashinfo_path(&info_dir, stem.as_ref());
            let trashed_path = files_dir.join(&stem);
            let content = std::fs::read_to_string(&info_path)
                .map_err(|e| format!("Métadonnées introuvables pour {stem} : {e}"))?;
            let info = parse_trashinfo(&content)
                .ok_or_else(|| format!("Fichier .trashinfo invalide pour {stem}"))?;
            if let Some(parent) = info.original_path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("Dossier d'origine inaccessible : {e}"))?;
            }
            match place_entry(
                &trashed_path,
                &info.original_path,
                true,
                NamePolicy::KeepBoth,
                &progress,
            )? {
                Placement::Copied => remove_path_sync(&trashed_path)?,
                Placement::Renamed => {}
                Placement::Unchanged => {
                    return Err(format!("Destination de restauration invalide pour {stem}."));
                }
            }
            remove_trashinfo(&info_path)?;
            restored += 1;
        }
        Ok(restored)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Empties the user Trash completely.
pub async fn empty_trash() -> Result<(), String> {
    empty_trash_in(trash_dir()).await
}

async fn empty_trash_in(base: PathBuf) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        let _lock = match lock_trash(&base) {
            Ok(lock) => lock,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(format!("Corbeille inaccessible : {e}")),
        };
        let entries = match fs::read_dir(base.join("files")) {
            Ok(entries) => entries,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(format!("Lecture de la corbeille impossible : {e}")),
        };
        let info_dir = base.join("info");
        let mut errors = Vec::new();
        for entry in entries {
            let result = match entry {
                Ok(entry) => remove_path_sync(&entry.path()).and_then(|()| {
                    remove_trashinfo(&trashinfo_path(&info_dir, &entry.file_name()))
                }),
                Err(e) => Err(format!(
                    "Lecture d'une entrée de la corbeille impossible : {e}"
                )),
            };
            if let Err(error) = result {
                errors.push(error);
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(format!(
                "Vidage incomplet de la corbeille :\n{}",
                errors.join("\n")
            ))
        }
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
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};

    use rustix::fs::{CWD, Mode, mkfifoat};

    use super::*;

    fn other_volume(source: &Path) -> Option<tempfile::TempDir> {
        let dest = tempfile::tempdir_in("/dev/shm").ok()?;
        (fs::metadata(source).unwrap().dev() != fs::metadata(dest.path()).unwrap().dev())
            .then_some(dest)
    }

    #[tokio::test]
    async fn rename_refuses_existing_entries_including_dangling_links() {
        let root = tempfile::tempdir().unwrap();
        let src = root.path().join("source");
        let regular = root.path().join("regular");
        let link = root.path().join("dangling");
        fs::write(&src, b"source").unwrap();
        fs::write(&regular, b"existing").unwrap();
        symlink("missing", &link).unwrap();

        for name in ["regular", "dangling"] {
            let err = rename_entry(src.clone(), name.to_owned())
                .await
                .unwrap_err();
            assert!(err.contains("existe déjà"));
        }
        assert_eq!(fs::read(&src).unwrap(), b"source");
        assert_eq!(fs::read(&regular).unwrap(), b"existing");
        assert_eq!(fs::read_link(link).unwrap(), Path::new("missing"));
        let renamed = rename_entry(src.clone(), "renamed".to_owned())
            .await
            .unwrap();
        assert_eq!(fs::read(renamed).unwrap(), b"source");
        assert!(!src.exists());
    }

    #[tokio::test]
    async fn concurrent_renames_to_the_same_name_preserve_both_files() {
        let root = tempfile::tempdir().unwrap();
        let first = root.path().join("first");
        let second = root.path().join("second");
        let target = root.path().join("target");
        fs::write(&first, b"first").unwrap();
        fs::write(&second, b"second").unwrap();

        let (first_result, second_result) = tokio::join!(
            rename_entry(first.clone(), "target".to_owned()),
            rename_entry(second.clone(), "target".to_owned()),
        );
        assert_ne!(first_result.is_ok(), second_result.is_ok());
        let (winner, loser, err) = if first_result.is_ok() {
            (first, second, second_result.unwrap_err())
        } else {
            (second, first, first_result.unwrap_err())
        };
        assert!(err.contains("existe déjà"));
        assert!(!winner.exists());
        assert_eq!(
            fs::read(target).unwrap(),
            winner.file_name().unwrap().as_encoded_bytes()
        );
        assert_eq!(
            fs::read(&loser).unwrap(),
            loser.file_name().unwrap().as_encoded_bytes()
        );
    }

    #[tokio::test]
    async fn empty_trash_keeps_metadata_for_failed_entries_and_restores_them() {
        let root = tempfile::tempdir().unwrap();
        let trash = root.path().join("Trash");
        let easy = root.path().join("easy");
        let blocked = root.path().join("blocked");
        let also_blocked = root.path().join("also-blocked");
        fs::write(&easy, b"empty me").unwrap();
        for dir in [&blocked, &also_blocked] {
            fs::create_dir(dir).unwrap();
            fs::write(dir.join("keep"), b"keep me").unwrap();
        }
        trash_entries_in(
            vec![easy, blocked.clone(), also_blocked.clone()],
            trash.clone(),
        )
        .await
        .unwrap();
        let names = ["blocked", "also-blocked"];
        for name in names {
            fs::set_permissions(
                trash.join("files").join(name),
                fs::Permissions::from_mode(0o000),
            )
            .unwrap();
        }
        // A privileged test runner can remove even mode 000 directories.
        if fs::read_dir(trash.join("files/blocked")).is_ok() {
            for name in names {
                fs::set_permissions(
                    trash.join("files").join(name),
                    fs::Permissions::from_mode(0o700),
                )
                .unwrap();
            }
            return;
        }

        let result = empty_trash_in(trash.clone()).await;
        for name in names {
            fs::set_permissions(
                trash.join("files").join(name),
                fs::Permissions::from_mode(0o700),
            )
            .unwrap();
        }
        let err = result.unwrap_err();
        assert!(!trash.join("files/easy").exists());
        assert!(!trash.join("info/easy.trashinfo").exists());
        for name in names {
            assert!(err.contains(&format!("files/{name}")));
            assert!(trash.join(format!("info/{name}.trashinfo")).is_file());
        }
        let restored = restore_from_trash_in(names.map(str::to_owned).to_vec(), trash.clone())
            .await
            .unwrap();
        assert_eq!(restored, 2);
        assert_eq!(fs::read(blocked.join("keep")).unwrap(), b"keep me");
        assert_eq!(fs::read(also_blocked.join("keep")).unwrap(), b"keep me");
        assert_eq!(fs::read_dir(trash.join("info")).unwrap().count(), 0);
    }

    #[tokio::test]
    async fn copy_and_cross_device_move_keep_directory_modes() {
        let root = tempfile::tempdir().unwrap();
        let src = root.path().join("source");
        let dest = root.path().join("destination");
        fs::create_dir_all(src.join("inner")).unwrap();
        fs::create_dir(&dest).unwrap();
        fs::write(src.join("inner/content"), b"content").unwrap();
        symlink("missing", src.join("dangling")).unwrap();
        fs::set_permissions(&src, fs::Permissions::from_mode(0o700)).unwrap();
        fs::set_permissions(src.join("inner"), fs::Permissions::from_mode(0o750)).unwrap();

        let check_copy = |target: &Path| {
            assert_eq!(fs::metadata(target).unwrap().mode() & 0o7777, 0o700);
            assert_eq!(
                fs::metadata(target.join("inner")).unwrap().mode() & 0o7777,
                0o750
            );
            assert_eq!(fs::read(target.join("inner/content")).unwrap(), b"content");
            assert_eq!(
                fs::read_link(target.join("dangling")).unwrap(),
                Path::new("missing")
            );
        };
        transfer_entries(
            vec![src.clone()],
            dest.clone(),
            false,
            ProgressHandle::default(),
        )
        .await
        .unwrap();
        check_copy(&dest.join("source"));

        let Some(other_device) = other_volume(&src) else {
            return;
        };
        assert_eq!(
            rename_noreplace(&src, &other_device.path().join("source")),
            Err(Errno::XDEV)
        );
        transfer_entries(
            vec![src.clone()],
            other_device.path().to_path_buf(),
            true,
            ProgressHandle::default(),
        )
        .await
        .unwrap();
        check_copy(&other_device.path().join("source"));
        assert!(!src.exists());
    }

    #[tokio::test]
    async fn cross_device_move_keeps_the_source_when_copy_fails() {
        let root = tempfile::tempdir().unwrap();
        let src = root.path().join("source");
        fs::create_dir(&src).unwrap();
        fs::write(src.join("regular"), b"keep me").unwrap();
        mkfifoat(CWD, src.join("pipe"), Mode::RUSR | Mode::WUSR).unwrap();
        let Some(dest) = other_volume(&src) else {
            return;
        };
        let err = transfer_entries(
            vec![src.clone()],
            dest.path().to_path_buf(),
            true,
            ProgressHandle::default(),
        )
        .await
        .unwrap_err();
        assert!(err.contains("FIFO"));
        assert_eq!(fs::read_dir(dest.path()).unwrap().count(), 0);
        assert_eq!(fs::read(src.join("regular")).unwrap(), b"keep me");
        assert!(src.join("pipe").symlink_metadata().is_ok());
    }

    #[tokio::test]
    async fn transfers_refuse_recursive_destination_aliases() {
        let root = tempfile::tempdir().unwrap();
        let src = root.path().join("source");
        let child = src.join("child");
        fs::create_dir_all(child.join("deeper")).unwrap();
        let alias = root.path().join("alias");
        symlink(child.join("deeper"), &alias).unwrap();
        for is_move in [false, true] {
            let err = transfer_entries(
                vec![src.clone()],
                alias.join(".."),
                is_move,
                ProgressHandle::default(),
            )
            .await
            .unwrap_err();
            assert!(err.contains("dans lui-même"));
        }
        assert_eq!(fs::read_dir(&child).unwrap().count(), 1);
        let same_parent = root.path().join("same-parent");
        symlink(root.path(), &same_parent).unwrap();
        assert_eq!(
            transfer_entries(vec![src], same_parent, true, ProgressHandle::default())
                .await
                .unwrap(),
            0
        );
    }

    #[tokio::test]
    async fn copying_a_link_to_a_directory_does_not_follow_it() {
        let root = tempfile::tempdir().unwrap();
        let real_dir = root.path().join("dir");
        fs::create_dir(&real_dir).unwrap();
        let link = root.path().join("link");
        symlink(&real_dir, &link).unwrap();
        transfer_entries(
            vec![link],
            real_dir.clone(),
            false,
            ProgressHandle::default(),
        )
        .await
        .unwrap();
        assert_eq!(fs::read_link(real_dir.join("link")).unwrap(), real_dir);
    }

    #[tokio::test]
    async fn cancelled_transfers_leave_sources_and_destination_untouched() {
        let root = tempfile::tempdir().unwrap();
        let dest = root.path().join("dest");
        let src = root.path().join("src");
        fs::create_dir(&dest).unwrap();
        fs::write(&src, b"keep me").unwrap();
        for is_move in [false, true] {
            let progress = ProgressHandle::default();
            progress.lock().unwrap().cancelled = true;
            let err = transfer_entries(vec![src.clone()], dest.clone(), is_move, progress)
                .await
                .unwrap_err();
            assert_eq!(err, CANCELLED);
        }
        assert_eq!(fs::read_dir(dest).unwrap().count(), 0);
        assert_eq!(fs::read(src).unwrap(), b"keep me");
    }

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
    fn copying_a_tree_with_a_fifo_does_not_publish_a_partial_entry() {
        let root = tempfile::tempdir().unwrap();
        let src = root.path().join("source");
        let dest = root.path().join("dest");
        fs::create_dir(&src).unwrap();
        fs::create_dir(&dest).unwrap();
        fs::write(src.join("regular"), b"keep me").unwrap();
        mkfifoat(CWD, src.join("pipe"), Mode::RUSR | Mode::WUSR).unwrap();
        let err = place_entry(
            &src,
            &dest.join("copy"),
            false,
            NamePolicy::Exact,
            &ProgressHandle::default(),
        )
        .err()
        .expect("FIFO copy must be rejected");
        assert!(err.contains("FIFO"));
        assert_eq!(fs::read_dir(dest).unwrap().count(), 0);
        assert_eq!(fs::read(src.join("regular")).unwrap(), b"keep me");
    }
}
