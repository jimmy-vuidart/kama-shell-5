//! Pure domain logic of `coquille-files`: entries, MIME classification,
//! Windows/Dolphin-style grouping, navigation tabs, fstab/mount/bookmarks
//! parsing, FreeDesktop trash metadata, persistent per-folder preferences, and
//! XDG FileChooser specifications.
//!
//! No graphical toolkit or blocking I/O lives here, so every rule is fast and
//! thoroughly unit-tested.

pub mod entry;
pub mod grouping;
pub mod picker;
pub mod places;
pub mod state;
pub mod tab;
pub mod trash;
