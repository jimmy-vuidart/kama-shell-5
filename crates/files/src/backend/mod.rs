//! Asynchronous system backends: filesystem I/O, file operations, Trash,
//! archives, volumes (`fstab` + `UDisks2`), Wayland clipboard, files dropped
//! from other applications, file/terminal launching, and the XDG `FileChooser` D-Bus portal.

pub mod clipboard;
pub mod dnd;
pub mod fs;
pub mod open;
pub mod ops;
pub mod portal;
pub mod volumes;
