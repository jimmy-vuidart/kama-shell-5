//! Windows Explorer / Dolphin style grouping engine.
//!
//! Pure transformation: takes a list of entries, sorts them, and partitions
//! them into ordered, collapsible groups (`Date`, `Type`, `Name`, `Size`,
//! `Extension`, or `None` for Nautilus' flat view).

use std::collections::BTreeMap;

use chrono::{Datelike, NaiveDate, Weekday};
use serde::{Deserialize, Serialize};

use crate::model::entry::{FileCategory, FileEntry, SortBy, sort_entries};

/// Criterion used to group files in both List and Grid views.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum GroupBy {
    #[default]
    None,
    Date,
    Type,
    Name,
    Size,
    Extension,
}

impl GroupBy {
    pub const ALL: [Self; 6] = [
        Self::None,
        Self::Date,
        Self::Type,
        Self::Name,
        Self::Size,
        Self::Extension,
    ];

    /// Full French label for menus.
    pub const fn label(self) -> &'static str {
        match self {
            Self::None => "Aucun",
            Self::Date => "Date de modification",
            Self::Type => "Type (Catégorie)",
            Self::Name => "Nom (Tranches A–Z)",
            Self::Size => "Taille",
            Self::Extension => "Extension",
        }
    }

    /// Short French label for the toolbar chip.
    pub const fn short_label(self) -> &'static str {
        match self {
            Self::None => "Aucun",
            Self::Date => "Date",
            Self::Type => "Type",
            Self::Name => "Nom",
            Self::Size => "Taille",
            Self::Extension => "Extension",
        }
    }
}

/// Stable identifier for a rendered group (used to track collapsed groups per tab).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GroupKey {
    pub order: u32,
    pub id: String,
}

/// A single group of entries ready to render in either List or Grid mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileGroup {
    pub key: GroupKey,
    /// `None` when `GroupBy::None` (flat Nautilus view without headers).
    pub label: Option<String>,
    pub entries: Vec<FileEntry>,
}

/// Sorts and groups `entries` according to the active criteria.
pub fn build_groups(
    entries: &[FileEntry],
    group_by: GroupBy,
    sort_by: SortBy,
    ascending: bool,
    dirs_first: bool,
    today: NaiveDate,
) -> Vec<FileGroup> {
    let mut sorted = entries.to_vec();
    sort_entries(&mut sorted, sort_by, ascending, dirs_first);

    if group_by == GroupBy::None {
        return vec![FileGroup {
            key: GroupKey {
                order: 0,
                id: "_all".to_owned(),
            },
            label: None,
            entries: sorted,
        }];
    }

    let mut buckets: BTreeMap<GroupKey, (String, Vec<FileEntry>)> = BTreeMap::new();
    for entry in sorted {
        let (key, label) = bucket_for(&entry, group_by, dirs_first, today);
        buckets
            .entry(key)
            .or_insert_with(|| (label, Vec::new()))
            .1
            .push(entry);
    }

    buckets
        .into_iter()
        .map(|(key, (label, entries))| FileGroup {
            key,
            label: Some(label),
            entries,
        })
        .collect()
}

fn bucket_for(
    entry: &FileEntry,
    group_by: GroupBy,
    dirs_first: bool,
    today: NaiveDate,
) -> (GroupKey, String) {
    match group_by {
        GroupBy::None => (
            GroupKey {
                order: 0,
                id: "_all".to_owned(),
            },
            String::new(),
        ),
        GroupBy::Type => type_bucket(entry),
        GroupBy::Date => date_bucket(entry.modified.map(|d| d.date_naive()), today),
        GroupBy::Name => name_bucket(entry, dirs_first),
        GroupBy::Size => size_bucket(entry),
        GroupBy::Extension => extension_bucket(entry),
    }
}

/// One group per category, except the catch-all categories (code and text,
/// others), which are split by extension so that `.rs` files are not mixed
/// with `.json` ones. Their groups stay in the category's place, sorted by
/// extension, files without one last.
fn type_bucket(entry: &FileEntry) -> (GroupKey, String) {
    let order = entry.category as u32;
    let label = entry.category.label();
    if !matches!(
        entry.category,
        FileCategory::CodeAndText | FileCategory::Other
    ) {
        return (
            GroupKey {
                order,
                id: format!("cat-{order}"),
            },
            label.to_owned(),
        );
    }
    if entry.extension.is_empty() {
        return (
            GroupKey {
                order,
                // `~` sorts after every extension.
                id: format!("cat-{order}-~none"),
            },
            format!("{label} · sans extension"),
        );
    }
    (
        GroupKey {
            order,
            id: format!("cat-{order}-{}", entry.extension),
        },
        format!("{label} · {}", entry.extension.to_uppercase()),
    )
}

fn date_bucket(date: Option<NaiveDate>, today: NaiveDate) -> (GroupKey, String) {
    let Some(date) = date else {
        return (
            GroupKey {
                order: 99,
                id: "date-unknown".to_owned(),
            },
            "Date inconnue".to_owned(),
        );
    };

    let diff = today.signed_duration_since(date).num_days();
    if diff <= 0 {
        return (
            GroupKey {
                order: 0,
                id: "today".to_owned(),
            },
            "Aujourd'hui".to_owned(),
        );
    }
    if diff == 1 {
        return (
            GroupKey {
                order: 1,
                id: "yesterday".to_owned(),
            },
            "Hier".to_owned(),
        );
    }

    // Start of current ISO week (Monday).
    let days_since_mon = i64::from(today.weekday().num_days_from_monday());
    let start_of_week = today - chrono::Duration::days(days_since_mon);
    let start_of_last_week = start_of_week - chrono::Duration::days(7);

    if date >= start_of_week {
        return (
            GroupKey {
                order: 2,
                id: "this-week".to_owned(),
            },
            "Plus tôt cette semaine".to_owned(),
        );
    }
    if date >= start_of_last_week {
        return (
            GroupKey {
                order: 3,
                id: "last-week".to_owned(),
            },
            "La semaine dernière".to_owned(),
        );
    }
    if date.year() == today.year() && date.month() == today.month() {
        return (
            GroupKey {
                order: 4,
                id: "this-month".to_owned(),
            },
            "Plus tôt ce mois-ci".to_owned(),
        );
    }
    let (prev_year, prev_month) = if today.month() == 1 {
        (today.year() - 1, 12)
    } else {
        (today.year(), today.month() - 1)
    };
    if date.year() == prev_year && date.month() == prev_month {
        return (
            GroupKey {
                order: 5,
                id: "last-month".to_owned(),
            },
            "Le mois dernier".to_owned(),
        );
    }
    if date.year() == today.year() {
        return (
            GroupKey {
                order: 6,
                id: "this-year".to_owned(),
            },
            "Plus tôt cette année".to_owned(),
        );
    }
    if date.year() == today.year() - 1 {
        return (
            GroupKey {
                order: 7,
                id: "last-year".to_owned(),
            },
            "L'année dernière".to_owned(),
        );
    }
    // Avoid unused import warning for Weekday while keeping Monday semantics explicit.
    let _ = Weekday::Mon;
    (
        GroupKey {
            order: 8,
            id: "older".to_owned(),
        },
        "Plus ancien".to_owned(),
    )
}

fn name_bucket(entry: &FileEntry, dirs_first: bool) -> (GroupKey, String) {
    if entry.is_dir && dirs_first {
        return (
            GroupKey {
                order: 0,
                id: "dirs".to_owned(),
            },
            "Dossiers".to_owned(),
        );
    }
    let ch = entry
        .name
        .trim_start_matches('.')
        .chars()
        .next()
        .map(normalize_latin)
        .unwrap_or('#');
    match ch {
        '0'..='9' => (
            GroupKey {
                order: 1,
                id: "0-9".to_owned(),
            },
            "0 – 9".to_owned(),
        ),
        'A'..='H' => (
            GroupKey {
                order: 2,
                id: "A-H".to_owned(),
            },
            "A – H".to_owned(),
        ),
        'I'..='P' => (
            GroupKey {
                order: 3,
                id: "I-P".to_owned(),
            },
            "I – P".to_owned(),
        ),
        'Q'..='Z' => (
            GroupKey {
                order: 4,
                id: "Q-Z".to_owned(),
            },
            "Q – Z".to_owned(),
        ),
        _ => (
            GroupKey {
                order: 5,
                id: "sym".to_owned(),
            },
            "Symboles".to_owned(),
        ),
    }
}

fn normalize_latin(ch: char) -> char {
    match ch.to_uppercase().next().unwrap_or(ch) {
        'À' | 'Â' | 'Ä' | 'Á' | 'Ã' | 'Å' => 'A',
        'Ç' => 'C',
        'É' | 'È' | 'Ê' | 'Ë' => 'E',
        'Ì' | 'Í' | 'Î' | 'Ï' => 'I',
        'Ñ' => 'N',
        'Ò' | 'Ó' | 'Ô' | 'Ö' | 'Õ' => 'O',
        'Ù' | 'Ú' | 'Û' | 'Ü' => 'U',
        'Ý' | 'Ÿ' => 'Y',
        other => other,
    }
}

fn size_bucket(entry: &FileEntry) -> (GroupKey, String) {
    if entry.is_dir {
        return (
            GroupKey {
                order: 0,
                id: "size-dirs".to_owned(),
            },
            "Dossiers".to_owned(),
        );
    }
    let s = entry.size;
    if s == 0 {
        (
            GroupKey {
                order: 1,
                id: "size-empty".to_owned(),
            },
            "Vide (0 o)".to_owned(),
        )
    } else if s < 100_000 {
        (
            GroupKey {
                order: 2,
                id: "size-tiny".to_owned(),
            },
            "Minuscule (< 100 Ko)".to_owned(),
        )
    } else if s < 1_000_000 {
        (
            GroupKey {
                order: 3,
                id: "size-small".to_owned(),
            },
            "Petit (100 Ko – 1 Mo)".to_owned(),
        )
    } else if s < 100_000_000 {
        (
            GroupKey {
                order: 4,
                id: "size-medium".to_owned(),
            },
            "Moyen (1 – 100 Mo)".to_owned(),
        )
    } else if s < 1_000_000_000 {
        (
            GroupKey {
                order: 5,
                id: "size-large".to_owned(),
            },
            "Grand (100 Mo – 1 Go)".to_owned(),
        )
    } else {
        (
            GroupKey {
                order: 6,
                id: "size-huge".to_owned(),
            },
            "Très grand (> 1 Go)".to_owned(),
        )
    }
}

fn extension_bucket(entry: &FileEntry) -> (GroupKey, String) {
    if entry.is_dir {
        return (
            GroupKey {
                order: 0,
                id: "ext-dirs".to_owned(),
            },
            "Dossiers".to_owned(),
        );
    }
    if entry.extension.is_empty() {
        return (
            GroupKey {
                order: 2,
                id: "ext-none".to_owned(),
            },
            "Sans extension".to_owned(),
        );
    }
    let label = entry.extension.to_uppercase();
    (
        GroupKey {
            order: 1,
            id: format!("ext-{}", entry.extension),
        },
        label,
    )
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use chrono::{Local, TimeZone};

    use super::*;

    fn entry(
        name: &str,
        is_dir: bool,
        size: u64,
        category: FileCategory,
        ext: &str,
        date: NaiveDate,
    ) -> FileEntry {
        let dt = Local
            .from_local_datetime(&date.and_hms_opt(12, 0, 0).unwrap())
            .single();
        FileEntry {
            path: PathBuf::from(format!("/tmp/{name}")),
            name: name.to_owned(),
            is_dir,
            is_symlink: false,
            is_hidden: name.starts_with('.'),
            size,
            child_count: None,
            modified: dt,
            mime: String::new(),
            category,
            extension: ext.to_owned(),
            trash_origin: None,
            trash_id: None,
        }
    }

    #[test]
    fn none_produces_a_single_unlabelled_group() {
        let today = NaiveDate::from_ymd_opt(2026, 11, 28).unwrap();
        let items = vec![
            entry("b.txt", false, 10, FileCategory::CodeAndText, ".txt", today),
            entry("a", true, 0, FileCategory::Folder, "", today),
        ];
        let groups = build_groups(&items, GroupBy::None, SortBy::Name, true, true, today);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].label, None);
        assert_eq!(groups[0].entries[0].name, "a");
        assert_eq!(groups[0].entries[1].name, "b.txt");
    }

    #[test]
    fn date_grouping_splits_french_buckets_in_chronological_order() {
        // Saturday 28 Nov 2026 -> week started Mon 23 Nov 2026.
        let today = NaiveDate::from_ymd_opt(2026, 11, 28).unwrap();
        let items = vec![
            entry(
                "today.md",
                false,
                10,
                FileCategory::CodeAndText,
                ".md",
                today,
            ),
            entry(
                "yesterday.md",
                false,
                10,
                FileCategory::CodeAndText,
                ".md",
                NaiveDate::from_ymd_opt(2026, 11, 27).unwrap(),
            ),
            entry(
                "week.md",
                false,
                10,
                FileCategory::CodeAndText,
                ".md",
                NaiveDate::from_ymd_opt(2026, 11, 24).unwrap(),
            ),
            entry(
                "lastweek.md",
                false,
                10,
                FileCategory::CodeAndText,
                ".md",
                NaiveDate::from_ymd_opt(2026, 11, 18).unwrap(),
            ),
            entry(
                "older.md",
                false,
                10,
                FileCategory::CodeAndText,
                ".md",
                NaiveDate::from_ymd_opt(2023, 5, 1).unwrap(),
            ),
        ];
        let groups = build_groups(&items, GroupBy::Date, SortBy::Name, true, true, today);
        let labels: Vec<&str> = groups.iter().filter_map(|g| g.label.as_deref()).collect();
        assert_eq!(
            labels,
            vec![
                "Aujourd'hui",
                "Hier",
                "Plus tôt cette semaine",
                "La semaine dernière",
                "Plus ancien",
            ]
        );
    }

    #[test]
    fn type_grouping_puts_folders_first_then_categories() {
        let today = NaiveDate::from_ymd_opt(2026, 11, 28).unwrap();
        let items = vec![
            entry("pic.png", false, 500, FileCategory::Image, ".png", today),
            entry("src", true, 0, FileCategory::Folder, "", today),
            entry("a.zip", false, 900, FileCategory::Archive, ".zip", today),
        ];
        let groups = build_groups(&items, GroupBy::Type, SortBy::Name, true, true, today);
        let labels: Vec<&str> = groups.iter().filter_map(|g| g.label.as_deref()).collect();
        assert_eq!(labels, vec!["Dossiers", "Images", "Archives"]);
    }

    #[test]
    fn name_grouping_normalizes_french_accents() {
        let today = NaiveDate::from_ymd_opt(2026, 11, 28).unwrap();
        let items = vec![
            entry(
                "Étude.pdf",
                false,
                10,
                FileCategory::Document,
                ".pdf",
                today,
            ),
            entry(
                "notes.md",
                false,
                10,
                FileCategory::CodeAndText,
                ".md",
                today,
            ),
            entry("zebra.png", false, 10, FileCategory::Image, ".png", today),
        ];
        let groups = build_groups(&items, GroupBy::Name, SortBy::Name, true, false, today);
        let labels: Vec<&str> = groups.iter().filter_map(|g| g.label.as_deref()).collect();
        assert_eq!(labels, vec!["A – H", "I – P", "Q – Z"]);
    }

    #[test]
    fn size_and_extension_grouping() {
        let today = NaiveDate::from_ymd_opt(2026, 11, 28).unwrap();
        let items = vec![
            entry("zero", false, 0, FileCategory::Other, "", today),
            entry(
                "small.rs",
                false,
                200_000,
                FileCategory::CodeAndText,
                ".rs",
                today,
            ),
            entry(
                "big.mkv",
                false,
                2_000_000_000,
                FileCategory::Video,
                ".mkv",
                today,
            ),
        ];
        let by_size = build_groups(&items, GroupBy::Size, SortBy::Name, true, true, today);
        assert_eq!(by_size.len(), 3);
        assert_eq!(by_size[0].label.as_deref(), Some("Vide (0 o)"));
        assert_eq!(by_size[2].label.as_deref(), Some("Très grand (> 1 Go)"));

        let by_ext = build_groups(&items, GroupBy::Extension, SortBy::Name, true, true, today);
        let ext_labels: Vec<&str> = by_ext.iter().filter_map(|g| g.label.as_deref()).collect();
        assert_eq!(ext_labels, vec![".MKV", ".RS", "Sans extension"]);
    }

    #[test]
    fn type_grouping_splits_code_and_others_by_extension() {
        let today = NaiveDate::from_ymd_opt(2026, 11, 28).unwrap();
        let items = vec![
            entry("b.rs", false, 10, FileCategory::CodeAndText, ".rs", today),
            entry("Makefile", false, 10, FileCategory::CodeAndText, "", today),
            entry(
                "a.json",
                false,
                10,
                FileCategory::CodeAndText,
                ".json",
                today,
            ),
            entry("c.rs", false, 10, FileCategory::CodeAndText, ".rs", today),
            entry("x.bin", false, 10, FileCategory::Other, ".bin", today),
            entry("blob", false, 10, FileCategory::Other, "", today),
            entry("pic.png", false, 10, FileCategory::Image, ".png", today),
            entry("pic.jpg", false, 10, FileCategory::Image, ".jpg", today),
        ];
        let groups = build_groups(&items, GroupBy::Type, SortBy::Name, true, true, today);
        let labels: Vec<&str> = groups.iter().filter_map(|g| g.label.as_deref()).collect();
        assert_eq!(
            labels,
            vec![
                "Images",
                "Code et texte · .JSON",
                "Code et texte · .RS",
                "Code et texte · sans extension",
                "Autres · .BIN",
                "Autres · sans extension",
            ]
        );
        assert_eq!(groups[2].entries.len(), 2);
    }
}
