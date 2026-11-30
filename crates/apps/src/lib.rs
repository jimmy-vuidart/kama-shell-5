//! The applications installed on the system, read from their `.desktop`
//! files: what the launcher of the dock lists, and how a window is given its
//! real name and icon, in the dock as in the title bars of the compositor;
//! and how they are told the theme of the shell.

mod appearance;
mod catalog;
mod icons;
mod reversal;

pub use appearance::{
    GOLD_GTK_THEME, deactivate_gtk4_theme, forget_gold_gtk_theme, install_gold_gtk3_theme,
    running_in_coquille, sync_gtk4_theme, tell_applications,
};
pub use catalog::{
    App, AppAction, Catalog, command_of, data_directories, fingerprint, languages, parse_entry,
};
pub use icons::{find_icon, forget_icons, icon_theme, reread_icon_theme};
pub use reversal::{PACKAGE as ICON_PACKAGE, icon_theme_for};
