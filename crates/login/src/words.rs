//! What the login screen says in French that no library says for it: the
//! date, and the name of the keyboard layout.

use chrono::{Datelike, NaiveDate};

const DAYS: [&str; 7] = [
    "lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi", "dimanche",
];
const MONTHS: [&str; 12] = [
    "janvier",
    "février",
    "mars",
    "avril",
    "mai",
    "juin",
    "juillet",
    "août",
    "septembre",
    "octobre",
    "novembre",
    "décembre",
];

/// « mardi 15 décembre ».
pub fn date(day: NaiveDate) -> String {
    let weekday = DAYS[day.weekday().num_days_from_monday() as usize];
    let month = MONTHS[day.month0() as usize];
    let number = match day.day() {
        1 => "1er".to_owned(),
        n => n.to_string(),
    };
    format!("{weekday} {number} {month}")
}

/// The keyboard layout as people name it: « Français (AZERTY) ».
pub fn layout(layout: Option<&str>, variant: Option<&str>) -> String {
    let layout = layout.unwrap_or("fr");
    let variant = variant.filter(|variant| !variant.is_empty());
    let name = match layout {
        "fr" => match variant {
            Some("bepo") => return "Français (BÉPO)".to_owned(),
            Some("oss") | None => "Français (AZERTY)",
            Some(_) => "Français",
        },
        "us" => "Anglais (US, QWERTY)",
        "gb" => "Anglais (R.-U.)",
        "de" => "Allemand (QWERTZ)",
        "be" => "Belge (AZERTY)",
        "ch" => "Suisse",
        "ca" => "Canadien",
        "es" => "Espagnol",
        "it" => "Italien",
        other => return other.to_uppercase(),
    };
    match variant {
        Some(variant) if layout != "fr" => format!("{name} — {variant}"),
        _ => name.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_date_is_said_in_french() {
        let day = NaiveDate::from_ymd_opt(2026, 12, 15).unwrap();
        assert_eq!(date(day), "mardi 15 décembre");
        let first = NaiveDate::from_ymd_opt(2027, 1, 1).unwrap();
        assert_eq!(date(first), "vendredi 1er janvier");
    }

    #[test]
    fn layouts_have_their_usual_names() {
        assert_eq!(layout(Some("fr"), None), "Français (AZERTY)");
        assert_eq!(layout(None, Some("")), "Français (AZERTY)");
        assert_eq!(layout(Some("fr"), Some("bepo")), "Français (BÉPO)");
        assert_eq!(
            layout(Some("us"), Some("intl")),
            "Anglais (US, QWERTY) — intl"
        );
        assert_eq!(layout(Some("ru"), None), "RU");
    }
}
