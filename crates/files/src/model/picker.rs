//! Specification of an XDG Desktop Portal `FileChooser` dialog request and
//! response, shared between the D-Bus portal service and the `iced` picker UI.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::model::entry::{FileEntry, glob_matches};

/// Operation requested through `org.freedesktop.impl.portal.FileChooser`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PickerMode {
    OpenFile,
    OpenMultiple,
    OpenDirectory,
    SaveFile,
    SaveFiles,
}

impl PickerMode {
    pub const fn default_accept_label(self) -> &'static str {
        match self {
            Self::OpenFile | Self::OpenMultiple => "Ouvrir",
            Self::OpenDirectory => "Sélectionner",
            Self::SaveFile | Self::SaveFiles => "Enregistrer",
        }
    }

    pub const fn default_title(self) -> &'static str {
        match self {
            Self::OpenFile => "Ouvrir un fichier",
            Self::OpenMultiple => "Ouvrir des fichiers",
            Self::OpenDirectory => "Sélectionner un dossier",
            Self::SaveFile => "Enregistrer un fichier",
            Self::SaveFiles => "Enregistrer les fichiers",
        }
    }

    pub const fn is_save(self) -> bool {
        matches!(self, Self::SaveFile | Self::SaveFiles)
    }
}

/// One pattern inside a portal file filter (glob `0` or MIME type `1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum FilterRule {
    Glob(String),
    Mime(String),
}

/// A selectable filter in the bottom combo box of the file picker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PickerFilter {
    pub label: String,
    pub rules: Vec<FilterRule>,
}

impl PickerFilter {
    pub fn matches(&self, entry: &FileEntry) -> bool {
        if entry.is_dir || self.rules.is_empty() {
            return true;
        }
        self.rules.iter().any(|rule| match rule {
            FilterRule::Glob(pat) => glob_matches(pat, &entry.name),
            FilterRule::Mime(mime) => {
                if mime == "*/*" {
                    true
                } else if let Some(prefix) = mime.strip_suffix("/*") {
                    entry
                        .mime
                        .get(..prefix.len())
                        .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
                        && entry.mime.as_bytes().get(prefix.len()) == Some(&b'/')
                } else {
                    entry.mime.eq_ignore_ascii_case(mime)
                }
            }
        })
    }
}

impl std::fmt::Display for PickerFilter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label)
    }
}

/// Request parameters passed from the portal daemon to the picker UI process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PickerRequest {
    pub mode: PickerMode,
    pub title: String,
    pub app_id: String,
    pub accept_label: String,
    pub initial_dir: Option<PathBuf>,
    pub initial_name: Option<String>,
    pub filters: Vec<PickerFilter>,
    pub active_filter: Option<usize>,
    /// File names to save in `SaveFiles` mode.
    pub save_files: Vec<String>,
}

/// Result returned from the picker UI process back to the portal daemon.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PickerResponse {
    /// `0` = accepted, `1` = cancelled by user.
    pub code: u32,
    pub paths: Vec<PathBuf>,
    pub selected_filter: Option<usize>,
}

impl PickerResponse {
    pub fn cancelled() -> Self {
        Self {
            code: 1,
            paths: Vec::new(),
            selected_filter: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::entry::FileCategory;

    fn sample_file(name: &str, mime: &str) -> FileEntry {
        FileEntry {
            path: PathBuf::from(format!("/tmp/{name}")),
            name: name.to_owned(),
            is_dir: false,
            is_symlink: false,
            is_hidden: false,
            size: 100,
            child_count: None,
            modified: None,
            mime: mime.to_owned(),
            category: FileCategory::Other,
            extension: String::new(),
            trash_origin: None,
            trash_id: None,
        }
    }

    #[test]
    fn filter_matches_glob_and_mime_wildcards() {
        let f = PickerFilter {
            label: "Images".to_owned(),
            rules: vec![
                FilterRule::Mime("image/*".to_owned()),
                FilterRule::Glob("*.svg".to_owned()),
            ],
        };
        assert!(f.matches(&sample_file("a.png", "image/png")));
        assert!(f.matches(&sample_file("b.png", "IMAGE/PNG")));
        assert!(f.matches(&sample_file("icon.SVG", "application/xml")));
        assert!(!f.matches(&sample_file("doc.pdf", "application/pdf")));

        let any = PickerFilter {
            label: "Tous".to_owned(),
            rules: vec![FilterRule::Mime("*/*".to_owned())],
        };
        assert!(any.matches(&sample_file("doc.pdf", "application/pdf")));
        assert!(any.matches(&sample_file("raw.bin", "application/octet-stream")));
    }

    #[test]
    fn folders_and_empty_filters_always_match() {
        let pdf = PickerFilter {
            label: "PDF".to_owned(),
            rules: vec![FilterRule::Mime("application/pdf".to_owned())],
        };
        let mut folder = sample_file("Documents", "inode/directory");
        folder.is_dir = true;
        assert!(pdf.matches(&folder));
        assert!(pdf.matches(&sample_file("a.pdf", "Application/PDF")));
        assert!(!pdf.matches(&sample_file("a.pdfx", "application/pdfx")));
        let none = PickerFilter {
            label: "Tout".to_owned(),
            rules: Vec::new(),
        };
        assert!(none.matches(&sample_file("x.bin", "application/octet-stream")));
    }

    #[test]
    fn a_mime_family_needs_its_slash() {
        let images = PickerFilter {
            label: "Images".to_owned(),
            rules: vec![FilterRule::Mime("image/*".to_owned())],
        };
        assert!(!images.matches(&sample_file("a.x", "imagex/png")));
        assert!(!images.matches(&sample_file("a.x", "image")));
        assert_eq!(images.to_string(), "Images");
    }

    #[test]
    fn modes_name_their_dialog_in_french() {
        assert_eq!(
            PickerMode::OpenDirectory.default_accept_label(),
            "Sélectionner"
        );
        assert_eq!(
            PickerMode::SaveFiles.default_title(),
            "Enregistrer les fichiers"
        );
        assert!(PickerMode::SaveFile.is_save());
        assert!(!PickerMode::OpenMultiple.is_save());
    }
}
