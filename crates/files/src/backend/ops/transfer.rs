//! Collision-safe publication and cancellable copying for file transfers.

use std::ffi::OsString;
use std::fs::{self, DirBuilder, Metadata, OpenOptions, Permissions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rustix::fs::{CWD, OFlags, RenameFlags, renameat_with};
use rustix::io::Errno;

use super::remove_path_sync;

/// Live state of a copy or move, written by the worker and read by the status bar.
#[derive(Debug, Clone, Default)]
pub struct TransferProgress {
    pub total_bytes: u64,
    pub done_bytes: u64,
    pub total_files: usize,
    pub done_files: usize,
    pub current: String,
    pub cancelled: bool,
}

impl TransferProgress {
    pub fn fraction(&self) -> f32 {
        if self.total_bytes == 0 {
            return 0.0;
        }
        (self.done_bytes as f64 / self.total_bytes as f64).clamp(0.0, 1.0) as f32
    }
}

pub type ProgressHandle = Arc<Mutex<TransferProgress>>;
pub const CANCELLED: &str = "Opération annulée";

fn check_cancelled(progress: &ProgressHandle) -> Result<(), String> {
    if progress.lock().is_ok_and(|p| p.cancelled) {
        return Err(CANCELLED.to_owned());
    }
    Ok(())
}

fn with_progress(progress: &ProgressHandle, update: impl FnOnce(&mut TransferProgress)) {
    if let Ok(mut state) = progress.lock() {
        update(&mut state);
    }
}

/// Previously published entries remain available if a later entry fails or is cancelled.
pub async fn transfer_entries(
    sources: Vec<PathBuf>,
    dest_dir: PathBuf,
    is_move: bool,
    progress: ProgressHandle,
) -> Result<usize, String> {
    tokio::task::spawn_blocking(move || {
        let mut done = 0;
        for src in sources {
            check_cancelled(&progress)?;
            let Some(name) = src.file_name() else {
                continue;
            };
            let dest = dest_dir.join(name);
            match place_entry(&src, &dest, is_move, NamePolicy::KeepBoth, &progress)? {
                Placement::Unchanged => continue,
                Placement::Copied if is_move => remove_path_sync(&src)?,
                _ => {}
            }
            done += 1;
        }
        Ok(done)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum NamePolicy {
    Exact,
    KeepBoth,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Placement {
    Unchanged,
    Renamed,
    Copied,
}

pub(super) fn rename_noreplace(src: &Path, dst: &Path) -> rustix::io::Result<()> {
    renameat_with(CWD, src, CWD, dst, RenameFlags::NOREPLACE)
}

pub(super) fn destination_names(desired: &Path) -> impl Iterator<Item = PathBuf> {
    let stem = desired.file_stem().unwrap_or_default();
    let ext = desired.extension();
    std::iter::once(desired.to_path_buf()).chain((1..10_000).map(move |n| {
        let mut name = OsString::from(stem);
        if n == 1 {
            name.push(" (copie)");
        } else {
            name.push(format!(" (copie {n})"));
        }
        if let Some(ext) = ext {
            name.push(".");
            name.push(ext);
        }
        desired.with_file_name(name)
    }))
}

fn publish(
    src: &Path,
    desired: &Path,
    names: NamePolicy,
    progress: &ProgressHandle,
) -> rustix::io::Result<()> {
    for dst in destination_names(desired) {
        // This is the last cancellation point. Release the progress lock before
        // entering the filesystem so a slow rename cannot block the UI.
        if progress.lock().unwrap_or_else(|e| e.into_inner()).cancelled {
            return Err(Errno::CANCELED);
        }
        match rename_noreplace(src, &dst) {
            Err(Errno::EXIST) if names == NamePolicy::KeepBoth => continue,
            result => return result,
        }
    }
    Err(Errno::EXIST)
}

type DirectoryId = (u64, u64);

fn identity(meta: &Metadata) -> DirectoryId {
    (meta.dev(), meta.ino())
}

fn recursive_destination(src: &Path) -> String {
    format!("Impossible de placer « {} » dans lui-même.", src.display())
}

/// Places a complete entry at its destination. After a successful copy for a move,
/// the caller can delete the source, while keeping the published copy if deletion fails.
pub(super) fn place_entry(
    src: &Path,
    desired: &Path,
    is_move: bool,
    names: NamePolicy,
    progress: &ProgressHandle,
) -> Result<Placement, String> {
    check_cancelled(progress)?;
    let (Some(src_parent), Some(src_name)) = (src.parent(), src.file_name()) else {
        return Err("Impossible de transférer la racine.".to_owned());
    };
    let src = src_parent.join(src_name);
    let (Some(parent), Some(name)) = (desired.parent(), desired.file_name()) else {
        return Err("Destination invalide.".to_owned());
    };
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    let parent = fs::canonicalize(parent)
        .map_err(|e| format!("Destination inaccessible {} : {e}", parent.display()))?;
    let desired = parent.join(name);
    let dest_id = identity(&fs::metadata(&parent).map_err(|e| e.to_string())?);
    let meta = fs::symlink_metadata(&src)
        .map_err(|e| format!("Lecture impossible de {} : {e}", src.display()))?;
    if is_move && names == NamePolicy::KeepBoth && src_name == name {
        let src_parent = if src_parent.as_os_str().is_empty() {
            Path::new(".")
        } else {
            src_parent
        };
        if fs::metadata(src_parent).is_ok_and(|m| identity(&m) == dest_id) {
            return Ok(Placement::Unchanged);
        }
    }
    if meta.is_dir() {
        for ancestor in parent.ancestors() {
            let ancestor_meta = fs::metadata(ancestor)
                .map_err(|e| format!("Destination inaccessible {} : {e}", ancestor.display()))?;
            if identity(&meta) == identity(&ancestor_meta) {
                return Err(recursive_destination(&src));
            }
        }
    }

    if is_move {
        match publish(&src, &desired, names, progress) {
            Ok(()) => return Ok(Placement::Renamed),
            Err(Errno::XDEV) => {}
            Err(Errno::CANCELED) => return Err(CANCELLED.to_owned()),
            Err(e) => {
                return Err(format!("Déplacement impossible de {} : {e}", src.display()));
            }
        }
    }
    copy_staged(&src, &desired, dest_id, is_move, names, progress)?;
    Ok(Placement::Copied)
}

/// Walks real directories only. Comparing identities also catches a bind mount
/// that exposes a source subdirectory outside its original ancestry.
fn visit_source(
    path: &Path,
    destination_ids: &[DirectoryId],
    progress: &ProgressHandle,
    ancestors: &mut Vec<DirectoryId>,
    visit: &mut impl FnMut(&Path, Metadata) -> Result<(), String>,
) -> Result<(), String> {
    check_cancelled(progress)?;
    let meta = fs::symlink_metadata(path)
        .map_err(|e| format!("Lecture impossible de {} : {e}", path.display()))?;
    if !meta.is_dir() {
        return visit(path, meta);
    }
    let id = identity(&meta);
    if destination_ids.contains(&id) || ancestors.contains(&id) {
        return Err(recursive_destination(path));
    }
    visit(path, meta)?;
    let entries = fs::read_dir(path)
        .map_err(|e| format!("Lecture impossible de {} : {e}", path.display()))?;
    ancestors.push(id);
    for entry in entries {
        let entry = entry.map_err(|e| format!("Lecture impossible de {} : {e}", path.display()))?;
        visit_source(&entry.path(), destination_ids, progress, ancestors, visit)?;
    }
    ancestors.pop();
    Ok(())
}

#[derive(PartialEq, Eq)]
struct SourceStamp {
    id: DirectoryId,
    len: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

impl SourceStamp {
    fn read(meta: &Metadata) -> Self {
        Self {
            id: identity(meta),
            len: meta.len(),
            modified: (meta.mtime(), meta.mtime_nsec()),
            changed: (meta.ctime(), meta.ctime_nsec()),
        }
    }

    fn check(&self, path: &Path, meta: &Metadata) -> Result<(), String> {
        if *self == Self::read(meta) {
            Ok(())
        } else {
            Err(format!(
                "La source {} a changé pendant la copie.",
                path.display()
            ))
        }
    }
}

fn private_mode() -> Permissions {
    Permissions::from_mode(0o700)
}

fn copy_staged(
    src: &Path,
    desired: &Path,
    dest_id: DirectoryId,
    is_move: bool,
    names: NamePolicy,
    progress: &ProgressHandle,
) -> Result<(), String> {
    let parent = desired.parent().expect("destination has a parent");
    let mut files = 0;
    let mut bytes = 0;
    visit_source(
        src,
        &[dest_id],
        progress,
        &mut Vec::new(),
        &mut |_, meta| {
            if meta.is_file() {
                files += 1;
                bytes += meta.len();
            }
            Ok(())
        },
    )?;
    check_cancelled(progress)?;
    with_progress(progress, |p| {
        p.total_files += files;
        p.total_bytes += bytes;
    });

    let stage = tempfile::Builder::new()
        .prefix(".coquille-transfer-")
        .permissions(private_mode())
        .tempdir_in(parent)
        .map_err(|e| {
            format!(
                "Création d'un dossier temporaire dans {} impossible : {e}",
                parent.display()
            )
        })?;
    let stage_meta = fs::set_permissions(stage.path(), private_mode())
        .and_then(|()| fs::metadata(stage.path()))
        .map_err(|e| format!("Copie temporaire inaccessible : {e}"))?;
    // Volumes with synthetic modes (CIFS `nounix`, FAT, exFAT…) accept chmod
    // but ignore it. Their access control lives elsewhere (mount options,
    // server ACLs), so a private stage cannot be expressed locally anyway:
    // copy without enforcing or verifying modes instead of refusing.
    let modes_honored = stage_meta.mode() & 0o777 == 0o700;
    if !modes_honored {
        tracing::info!(
            parent = %parent.display(),
            mode = format_args!("{:o}", stage_meta.mode() & 0o777),
            "destination volume ignores permission bits; copying without mode checks"
        );
    }
    let payload = stage.path().join("entry");
    let mut directory_modes = Vec::new();
    let mut snapshot = Vec::new();
    let mut buffer = vec![0; 1 << 20];
    let result = visit_source(
        src,
        &[dest_id, identity(&stage_meta)],
        progress,
        &mut Vec::new(),
        &mut |path, meta| {
            let target = if path == src {
                payload.clone()
            } else {
                payload.join(path.strip_prefix(src).expect("entry is under source"))
            };
            if is_move {
                snapshot.push((path.to_path_buf(), SourceStamp::read(&meta)));
            }
            copy_entry(path, &target, &meta, progress, &mut buffer)?;
            if meta.is_dir() {
                directory_modes.push((target, meta.permissions()));
            }
            Ok(())
        },
    )
    .and_then(|()| {
        // Apply directory modes from leaves to root, including read-only modes.
        for (dir, mode) in directory_modes.iter().rev() {
            check_cancelled(progress)?;
            fs::set_permissions(dir, mode.clone())
                .and_then(|()| fs::metadata(dir))
                .and_then(|m| {
                    if !modes_honored || (m.mode() ^ mode.mode()) & 0o7777 == 0 {
                        Ok(())
                    } else {
                        Err(io::Error::other(
                            "le volume n'a pas conservé les droits du dossier",
                        ))
                    }
                })
                .map_err(|e| {
                    format!(
                        "Impossible de conserver les droits de {} : {e}",
                        dir.display()
                    )
                })?;
        }
        for (path, stamp) in snapshot {
            check_cancelled(progress)?;
            let meta = fs::symlink_metadata(&path)
                .map_err(|e| format!("Lecture impossible de {} : {e}", path.display()))?;
            stamp.check(&path, &meta)?;
        }
        match publish(&payload, desired, names, progress) {
            Ok(()) => Ok(()),
            Err(Errno::CANCELED) => Err(CANCELLED.to_owned()),
            Err(e) => Err(format!(
                "Publication impossible vers {} : {e}",
                desired.display()
            )),
        }
    });

    if let Err(error) = result {
        // Even a partially finalized tree can be removed once its modes are
        // reset, starting with its root. Only our private staging tree is touched.
        for (dir, _) in directory_modes {
            let _ = fs::set_permissions(dir, private_mode());
        }
        let stage_path = stage.path().to_path_buf();
        return match stage.close() {
            Ok(()) => Err(error),
            Err(cleanup) => Err(format!(
                "{error}\nNettoyage de la copie temporaire {} impossible : {cleanup}",
                stage_path.display()
            )),
        };
    }
    if let Err(error) = stage.close() {
        tracing::warn!(%error, "could not remove empty transfer staging directory");
    }
    Ok(())
}

fn copy_entry(
    src: &Path,
    dst: &Path,
    meta: &Metadata,
    progress: &ProgressHandle,
    buffer: &mut [u8],
) -> Result<(), String> {
    if meta.is_dir() {
        return DirBuilder::new()
            .mode(0o700)
            .create(dst)
            .and_then(|()| fs::set_permissions(dst, private_mode()))
            .map_err(|e| format!("Création de {} impossible : {e}", dst.display()));
    }
    if meta.is_symlink() {
        return fs::read_link(src)
            .and_then(|target| symlink(target, dst))
            .map_err(|e| format!("Copie du lien {} impossible : {e}", src.display()));
    }
    if !meta.is_file() {
        return Err(format!(
            "Impossible de copier le fichier spécial {} (FIFO, socket ou périphérique).",
            src.display()
        ));
    }

    let copy_error = |e| format!("Copie de {} impossible : {e}", src.display());
    with_progress(progress, |p| {
        p.current = src
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
    });
    let mut reader = OpenOptions::new()
        .read(true)
        .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32)
        .open(src)
        .map_err(copy_error)?;
    let stamp = SourceStamp::read(meta);
    stamp.check(src, &reader.metadata().map_err(copy_error)?)?;
    let mut writer = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(dst)
        .map_err(copy_error)?;
    copy_blocks(&mut reader, &mut writer, progress, buffer, copy_error)?;
    stamp.check(src, &reader.metadata().map_err(copy_error)?)?;
    writer
        .set_permissions(meta.permissions())
        .map_err(copy_error)?;
    writer.sync_all().map_err(copy_error)?;
    with_progress(progress, |p| p.done_files += 1);
    Ok(())
}

fn copy_blocks(
    reader: &mut impl Read,
    writer: &mut impl Write,
    progress: &ProgressHandle,
    buffer: &mut [u8],
    copy_error: impl Fn(io::Error) -> String,
) -> Result<(), String> {
    loop {
        check_cancelled(progress)?;
        let n = reader.read(buffer).map_err(&copy_error)?;
        if n == 0 {
            return Ok(());
        }
        writer.write_all(&buffer[..n]).map_err(&copy_error)?;
        with_progress(progress, |p| p.done_bytes += n as u64);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_checks_cancellation_between_blocks() {
        struct CancelOnWrite<'a>(&'a ProgressHandle, Vec<u8>);

        impl Write for CancelOnWrite<'_> {
            fn write(&mut self, data: &[u8]) -> io::Result<usize> {
                self.1.extend_from_slice(data);
                self.0.lock().unwrap().cancelled = true;
                Ok(data.len())
            }

            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }

        let progress = ProgressHandle::default();
        let mut reader = &b"firstsecond"[..];
        let mut writer = CancelOnWrite(&progress, Vec::new());
        let err = copy_blocks(&mut reader, &mut writer, &progress, &mut [0; 5], |e| {
            e.to_string()
        })
        .unwrap_err();
        assert_eq!(err, CANCELLED);
        assert_eq!(writer.1, b"first");
        assert_eq!(progress.lock().unwrap().done_bytes, 5);
    }

    #[test]
    fn cancelled_publication_cannot_move_a_completed_entry() {
        let root = tempfile::tempdir().unwrap();
        let staged = root.path().join("stage");
        let original = root.path().join("target");
        fs::write(&staged, b"finished copy").unwrap();
        fs::write(&original, b"existing").unwrap();
        let progress = ProgressHandle::default();
        progress.lock().unwrap().cancelled = true;
        assert_eq!(
            publish(&staged, &original, NamePolicy::KeepBoth, &progress),
            Err(Errno::CANCELED)
        );
        assert_eq!(fs::read(&staged).unwrap(), b"finished copy");
        assert_eq!(fs::read(&original).unwrap(), b"existing");
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 2);
    }

    #[test]
    fn failed_publication_cleans_staging_even_with_read_only_directories() {
        let root = tempfile::tempdir().unwrap();
        let src = root.path().join("source");
        let nested = src.join("nested");
        let dest = root.path().join("dest");
        fs::create_dir_all(&nested).unwrap();
        fs::create_dir(&dest).unwrap();
        fs::write(nested.join("child"), b"keep me").unwrap();
        fs::set_permissions(&nested, Permissions::from_mode(0o500)).unwrap();
        fs::set_permissions(&src, Permissions::from_mode(0o500)).unwrap();
        let existing = dest.join("target");
        fs::write(&existing, b"existing").unwrap();

        let result = place_entry(
            &src,
            &existing,
            false,
            NamePolicy::Exact,
            &ProgressHandle::default(),
        );
        fs::set_permissions(&src, private_mode()).unwrap();
        fs::set_permissions(&nested, private_mode()).unwrap();
        let err = result.err().expect("publication must fail");
        assert!(err.contains("Publication impossible"));
        assert_eq!(fs::read_dir(dest).unwrap().count(), 1);
        assert_eq!(fs::read(existing).unwrap(), b"existing");
        assert_eq!(fs::read(nested.join("child")).unwrap(), b"keep me");
    }
}
