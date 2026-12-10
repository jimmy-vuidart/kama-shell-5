//! The applications installed on the system, read from their `.desktop`
//! files: what the launcher of the dock lists, and how a window is given its
//! real name and icon, in the dock as in the title bars of the compositor;
//! and how they are told the theme of the shell.

mod appearance;
mod catalog;
mod icons;
mod reversal;
#[cfg(windows)]
mod windows_apps;

pub use appearance::{
    GOLD_GTK_THEME, deactivate_gtk4_theme, forget_gold_gtk_theme, install_gold_gtk3_theme,
    running_in_coquille, sync_gtk4_theme, tell_applications,
};
pub use catalog::{
    App, AppAction, Catalog, command_of, data_directories, fingerprint, languages, parse_entry,
};
pub use icons::{find_icon, forget_icons, icon_theme, reread_icon_theme};
pub use reversal::{PACKAGE as ICON_PACKAGE, icon_theme_for};

/// Starts an application command (detached via `sh -c` on Unix, `ShellExecuteW` / `Command` on Windows).
pub fn launch_command(command: &str) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        windows_apps::launch_command(command)
    }
    #[cfg(not(windows))]
    {
        let detached = format!("{command} >/dev/null 2>&1 &");
        std::process::Command::new("sh")
            .arg("-c")
            .arg(detached)
            .status()?;
        Ok(())
    }
}

/// Opens a URL with the system default browser (`xdg-open` on Unix, `ShellExecuteW` on Windows).
pub fn open_url(url: &str) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        windows_apps::shell_open(url)
    }
    #[cfg(not(windows))]
    {
        std::process::Command::new("xdg-open").arg(url).spawn()?;
        Ok(())
    }
}
