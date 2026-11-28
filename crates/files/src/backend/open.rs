//! Opening files with default applications (`xdg-open`) and launching the
//! user's configured terminal (`~/.config/coquille/config.toml`) in a directory.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use coquille_config::Settings;
use tracing::warn;

/// Opens a file with the user's preferred application via `xdg-open`.
pub fn open_file(path: &Path) -> Result<(), String> {
    Command::new("xdg-open")
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Impossible d'ouvrir {} : {e}", path.display()))
}

/// Opens the configured terminal (from `coquille/config.toml`, falling back to
/// common terminals in `$PATH`) in `dir`.
pub fn open_terminal(dir: &Path) -> Result<(), String> {
    let configured = coquille_config::default_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|s| Settings::parse(&s))
        .and_then(|cfg| cfg.terminal);

    let candidates: Vec<String> = configured
        .into_iter()
        .chain(
            [
                "kitty",
                "ghostty",
                "alacritty",
                "foot",
                "wezterm",
                "konsole",
                "gnome-terminal",
            ]
            .into_iter()
            .map(ToOwned::to_owned),
        )
        .collect();

    for term in candidates {
        if !in_path(&term) {
            continue;
        }
        let mut cmd = Command::new(&term);
        cmd.current_dir(dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        match cmd.spawn() {
            Ok(_) => return Ok(()),
            Err(error) => warn!(%term, %error, "failed to launch terminal"),
        }
    }
    Err("Aucun terminal trouvé dans le PATH.".to_owned())
}

fn in_path(program: &str) -> bool {
    if Path::new(program).is_absolute() {
        return Path::new(program).is_file();
    }
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path_var).any(|dir| dir.join(program).is_file())
}

/// Copies plain path text into Wayland clipboard via `wl-copy`.
pub fn copy_path_text(path: PathBuf) {
    let text = path.to_string_lossy().into_owned();
    tokio::spawn(async move {
        let mut child = match tokio::process::Command::new("wl-copy")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(c) => c,
            Err(_) => return,
        };
        if let Some(mut stdin) = child.stdin.take() {
            use tokio::io::AsyncWriteExt;
            let _ = stdin.write_all(text.as_bytes()).await;
        }
        let _ = child.wait().await;
    });
}
