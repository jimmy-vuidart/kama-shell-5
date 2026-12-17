//! The games installed with Steam (read by `coquille_apps::steam`), and how
//! the dock words when one was last played.

pub use coquille_apps::steam::*;

/// Formats a French pill for a game's last-played date and total playtime.
pub fn format_last_played(last_played: u64, playtime_mins: u32, now_secs: i64) -> String {
    let day_part = if last_played > 0 {
        let diff_secs = now_secs.saturating_sub(last_played as i64).max(0);
        let days = diff_secs / 86_400;
        let label = if days == 0 {
            "Aujourd'hui".to_owned()
        } else if days == 1 {
            "Hier".to_owned()
        } else if days < 30 {
            format!("Il y a {days} j")
        } else {
            let months = days / 30;
            format!("Il y a {months} mois")
        };
        Some(label)
    } else {
        None
    };

    let time_part = if playtime_mins >= 60 {
        Some(format!("{} h", playtime_mins / 60))
    } else if playtime_mins > 0 {
        Some(format!("{playtime_mins} min"))
    } else {
        None
    };

    match (day_part, time_part) {
        (Some(d), Some(t)) => format!("{d} · {t}"),
        (Some(d), None) => d,
        (None, Some(t)) => t,
        (None, None) => "Installé".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_last_played_formats_french_pills() {
        let now = 1_732_700_000i64;
        assert_eq!(format_last_played(0, 0, now), "Installé");
        assert_eq!(format_last_played(0, 45, now), "45 min");
        assert_eq!(format_last_played(0, 120, now), "2 h");
        assert_eq!(
            format_last_played((now - 3_600) as u64, 90, now),
            "Aujourd'hui · 1 h"
        );
        assert_eq!(
            format_last_played((now - 90_000) as u64, 8_520, now),
            "Hier · 142 h"
        );
        assert_eq!(
            format_last_played((now - 5 * 86_400) as u64, 0, now),
            "Il y a 5 j"
        );
        assert_eq!(
            format_last_played((now - 65 * 86_400) as u64, 30, now),
            "Il y a 2 mois · 30 min"
        );
    }
}
