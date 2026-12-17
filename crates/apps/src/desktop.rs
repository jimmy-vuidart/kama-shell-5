//! The key files of the desktop entry specification (`.desktop`): groups
//! of `key=value` lines, values translated per language, lists separated by
//! `;`. Shared by the catalog of applications and the default applications
//! of the settings.

use std::collections::BTreeMap;

/// A desktop file read into its groups (`[Desktop Entry]`,
/// `[Desktop Action new-window]`…). Comments are skipped; the first value of
/// a key repeated in a group wins.
#[derive(Debug, Default)]
pub struct DesktopFile<'a> {
    groups: BTreeMap<&'a str, Group<'a>>,
}

/// The keys of one group, with their values trimmed.
#[derive(Debug, Default)]
pub struct Group<'a> {
    fields: BTreeMap<&'a str, &'a str>,
}

impl<'a> DesktopFile<'a> {
    pub fn parse(text: &'a str) -> Self {
        let mut groups: BTreeMap<&str, Group> = BTreeMap::new();
        let mut group = None;
        for line in text.lines().map(str::trim) {
            if let Some(name) = line
                .strip_prefix('[')
                .and_then(|line| line.strip_suffix(']'))
            {
                group = Some(name);
            } else if let Some(group) = group.filter(|_| !line.starts_with('#'))
                && let Some((key, value)) = line.split_once('=')
            {
                let fields = &mut groups.entry(group).or_default().fields;
                fields.entry(key.trim()).or_insert_with(|| value.trim());
            }
        }
        Self { groups }
    }

    /// The group named `name` (without its brackets).
    pub fn group(&self, name: &str) -> Option<&Group<'a>> {
        self.groups.get(name)
    }

    /// The `[Desktop Entry]` group.
    pub fn entry(&self) -> Option<&Group<'a>> {
        self.group("Desktop Entry")
    }
}

impl<'a> Group<'a> {
    /// The value of `key`, when it is there and not empty.
    pub fn get(&self, key: &str) -> Option<&'a str> {
        self.fields
            .get(key)
            .copied()
            .filter(|value| !value.is_empty())
    }

    /// Whether the boolean `key` is `true`.
    pub fn is_true(&self, key: &str) -> bool {
        self.get(key) == Some("true")
    }

    /// The value of `key` in the first of `languages` it is translated into
    /// (`Name[fr_FR]`, then `Name[fr]`), else as it is written.
    pub fn translated(&self, key: &str, languages: &[String]) -> Option<String> {
        languages
            .iter()
            .find_map(|language| self.get(&format!("{key}[{language}]")))
            .or_else(|| self.get(key))
            .map(str::to_owned)
    }
}

/// The items of a list value (`Actions`, `Keywords`, `MimeType`), separated
/// by `;` (written `\;` inside an item), trimmed, empty ones left out.
pub fn list(value: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut item = String::new();
    let mut characters = value.chars();
    while let Some(character) = characters.next() {
        match character {
            '\\' => item.extend(characters.next()),
            ';' => items.push(std::mem::take(&mut item)),
            other => item.push(other),
        }
    }
    items.push(item);
    items
        .into_iter()
        .map(|item| item.trim().to_owned())
        .filter(|item| !item.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENTRY: &str = "# A comment\n[Desktop Entry]\nType=Application\nName=Files\n\
        Name[fr]=Fichiers\nName=Ignored\n#Name[de]=Dateien\nIcon=\nNoDisplay=true\n\
        [Desktop Action new]\nName=New\n";

    #[test]
    fn groups_keep_the_first_value_and_skip_comments() {
        let file = DesktopFile::parse(ENTRY);
        let entry = file.entry().unwrap();
        assert_eq!(entry.get("Name"), Some("Files"));
        assert_eq!(entry.get("Name[de]"), None);
        assert_eq!(entry.get("Icon"), None);
        assert!(entry.is_true("NoDisplay"));
        assert!(!entry.is_true("Hidden"));
        assert_eq!(
            file.group("Desktop Action new").unwrap().get("Name"),
            Some("New")
        );
        assert!(file.group("Desktop Action other").is_none());
    }

    #[test]
    fn translations_follow_the_order_of_languages() {
        let file = DesktopFile::parse(ENTRY);
        let entry = file.entry().unwrap();
        let french = ["fr_FR".to_owned(), "fr".to_owned()];
        assert_eq!(
            entry.translated("Name", &french).as_deref(),
            Some("Fichiers")
        );
        assert_eq!(entry.translated("Name", &[]).as_deref(), Some("Files"));
        assert_eq!(entry.translated("Comment", &french), None);
    }

    #[test]
    fn lists_split_on_unescaped_semicolons() {
        assert_eq!(list("a;b\\;c; ;d;"), ["a", "b;c", "d"]);
        assert!(list("").is_empty());
    }
}
