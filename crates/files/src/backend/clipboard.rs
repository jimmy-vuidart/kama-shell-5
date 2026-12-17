//! Wayland file clipboard (`x-special/gnome-copied-files` and `text/uri-list`)
//! via `wl-copy` / `wl-paste`, talking directly to the `ext_data_control` /
//! `wlr_data_control` protocols served by `coquille`.

use std::path::PathBuf;
use std::process::Stdio;

use tokio::io::AsyncWriteExt;
use tokio::process::Command;

use crate::model::places::{decode_file_uri, encode_file_uri};

/// Files currently held in the clipboard (either copied or cut).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileClipboard {
    pub is_cut: bool,
    pub paths: Vec<PathBuf>,
}

/// Formats paths as `x-special/gnome-copied-files` (`copy\nfile://...\n`).
pub fn format_gnome_copied_files(paths: &[PathBuf], is_cut: bool) -> String {
    let mut out = String::from(if is_cut { "cut" } else { "copy" });
    for p in paths {
        out.push('\n');
        out.push_str(&encode_file_uri(p));
    }
    out
}

/// Formats paths as RFC 2483 `text/uri-list`.
pub fn format_uri_list(paths: &[PathBuf]) -> String {
    let mut out = String::new();
    for p in paths {
        out.push_str(&encode_file_uri(p));
        out.push_str("\r\n");
    }
    out
}

/// Parses `x-special/gnome-copied-files`.
pub fn parse_gnome_copied_files(raw: &str) -> Option<FileClipboard> {
    let mut lines = raw.lines();
    let header = lines.next()?.trim();
    let is_cut = match header {
        "cut" => true,
        "copy" => false,
        _ => return None,
    };
    let paths: Vec<PathBuf> = lines.filter_map(decode_file_uri).collect();
    (!paths.is_empty()).then_some(FileClipboard { is_cut, paths })
}

/// Parses `text/uri-list`.
pub fn parse_uri_list(raw: &str) -> Option<FileClipboard> {
    let paths: Vec<PathBuf> = raw
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(decode_file_uri)
        .collect();
    (!paths.is_empty()).then_some(FileClipboard {
        is_cut: false,
        paths,
    })
}

/// Writes copied or cut files to the Wayland clipboard (`text/uri-list` +
/// `x-special/gnome-copied-files`).
pub async fn write_files(paths: Vec<PathBuf>, is_cut: bool) -> Result<(), String> {
    if paths.is_empty() {
        return Ok(());
    }
    // `wl-copy` only offers one explicit MIME per invocation; `x-special/gnome-copied-files`
    // is read by GTK/Electron/Nautilus/Dolphin, while `text/uri-list` is universal.
    // Publish `x-special/gnome-copied-files` when cutting (to preserve move semantics)
    // and `text/uri-list` when copying (maximum cross-app compatibility).
    let (mime, payload) = if is_cut {
        (
            "x-special/gnome-copied-files",
            format_gnome_copied_files(&paths, true),
        )
    } else {
        ("text/uri-list", format_uri_list(&paths))
    };

    let mut child = Command::new("wl-copy")
        .args(["--type", mime])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("wl-copy introuvable : {e}"))?;

    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(payload.as_bytes()).await;
    }
    // `wl-copy` forks to serve clipboard requests in the background.
    let _ = child.wait().await;
    Ok(())
}

/// Reads copied or cut files from the Wayland clipboard, if any.
pub async fn read_files() -> Option<FileClipboard> {
    let types_out = Command::new("wl-paste")
        .arg("--list-types")
        .output()
        .await
        .ok()?;
    if !types_out.status.success() {
        return None;
    }
    let types = String::from_utf8_lossy(&types_out.stdout);
    if types
        .lines()
        .any(|l| l.trim() == "x-special/gnome-copied-files")
        && let Ok(out) = Command::new("wl-paste")
            .args(["--no-newline", "--type", "x-special/gnome-copied-files"])
            .output()
            .await
        && out.status.success()
        && let Some(parsed) = parse_gnome_copied_files(&String::from_utf8_lossy(&out.stdout))
    {
        return Some(parsed);
    }

    if types.lines().any(|l| l.trim() == "text/uri-list")
        && let Ok(out) = Command::new("wl-paste")
            .args(["--no-newline", "--type", "text/uri-list"])
            .output()
            .await
        && out.status.success()
        && let Some(parsed) = parse_uri_list(&String::from_utf8_lossy(&out.stdout))
    {
        return Some(parsed);
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gnome_copied_files_roundtrips_cut_and_copy() {
        let paths = vec![
            PathBuf::from("/home/jimmy/a b.txt"),
            PathBuf::from("/home/jimmy/Vidéos/clip.mkv"),
        ];
        let cut = format_gnome_copied_files(&paths, true);
        let parsed = parse_gnome_copied_files(&cut).unwrap();
        assert!(parsed.is_cut);
        assert_eq!(parsed.paths, paths);

        let uris = format_uri_list(&paths);
        let parsed_uris = parse_uri_list(&uris).unwrap();
        assert!(!parsed_uris.is_cut);
        assert_eq!(parsed_uris.paths, paths);
    }

    #[test]
    fn only_files_are_taken_from_the_clipboard() {
        // An unknown verb, or a verb without any file, is not a file copy.
        assert_eq!(parse_gnome_copied_files("move\nfile:///tmp/a"), None);
        assert_eq!(parse_gnome_copied_files("copy\n"), None);
        assert_eq!(parse_gnome_copied_files(""), None);
        // Comments, blank lines and other schemes of a uri-list are skipped.
        let list = "# from a browser\r\nhttps://example.com/a\r\n\r\nfile:///tmp/b%20c\r\n";
        assert_eq!(
            parse_uri_list(list),
            Some(FileClipboard {
                is_cut: false,
                paths: vec![PathBuf::from("/tmp/b c")],
            })
        );
        assert_eq!(parse_uri_list("https://example.com\r\n"), None);
    }

    #[test]
    fn a_localhost_uri_is_a_local_file() {
        let parsed =
            parse_gnome_copied_files("copy\nfile://localhost/tmp/x\nfile:relative").unwrap();
        assert_eq!(parsed.paths, [PathBuf::from("/tmp/x")]);
        assert_eq!(format_uri_list(&[]), "");
        assert_eq!(format_gnome_copied_files(&[], false), "copy");
    }
}
