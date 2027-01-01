//! The month calendar opened from the clock of the side bar: the grid of
//! a month, its days with events, and the events still to come in it.

use std::collections::HashSet;

use chrono::{DateTime, Datelike, Duration, Local, Months, NaiveDate};

use coquille_services::events::CalendarEvent;

/// Loading state of the sidebar calendar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CalendarStatus {
    /// No Kama-Home API token configured (shared with « Vie quotidienne »).
    MissingToken,
    /// Initial fetch in flight.
    Loading,
    /// Loaded from the API (or mock defaults).
    Ready,
    /// Last fetch failed with a short French explanation.
    Error(String),
}

pub fn mock_events(today: NaiveDate) -> Vec<CalendarEvent> {
    let mock_event = |id: &str, offset: i64, time: &str, title: &str, accent_hex: &str| {
        let date = today + Duration::days(offset);
        CalendarEvent {
            id: id.into(),
            start_date: date,
            end_date: date,
            start_timestamp: None,
            end_timestamp: None,
            all_day: false,
            time: time.into(),
            title: title.into(),
            accent_hex: accent_hex.into(),
        }
    };
    vec![
        mock_event("cal_1", 0, "14:00", "Point synchro coquille", "#5b63e6"),
        mock_event("cal_2", 0, "20:30", "Raid MMO avec la guilde", "#e07a5f"),
        mock_event(
            "cal_3",
            1,
            "10:00",
            "Revue d'architecture Wayland",
            "#3d9970",
        ),
        mock_event("cal_4", 2, "16:30", "Livraison colis", "#d99b26"),
        mock_event("cal_5", 4, "11:00", "Déjeuner d'équipe", "#5b63e6"),
        mock_event("cal_6", 5, "18:00", "Session Factorio coop", "#3d9970"),
    ]
}

/// Six weeks always: the grid keeps its height from one month to the next.
pub const GRID_DAYS: usize = 42;

/// The first day of the month of `date`.
pub fn month_start(date: NaiveDate) -> NaiveDate {
    date.with_day(1).unwrap_or(date)
}

/// The first day of the month `delta` months after the one of `month`.
pub fn shift_month(month: NaiveDate, delta: i32) -> NaiveDate {
    let month = month_start(month);
    let shifted = if delta >= 0 {
        month.checked_add_months(Months::new(delta.unsigned_abs()))
    } else {
        month.checked_sub_months(Months::new(delta.unsigned_abs()))
    };
    shifted.unwrap_or(month)
}

/// First and last day (inclusive) of the 42-day grid displayed for `month`.
pub fn month_grid_bounds(month: NaiveDate) -> (NaiveDate, NaiveDate) {
    let first = month_start(month);
    let lead = i64::from(first.weekday().num_days_from_monday());
    let start = first - Duration::days(lead);
    (start, start + Duration::days(GRID_DAYS as i64 - 1))
}

/// Default range for the calendar: the complete grids of the current and
/// next months.
pub fn baseline_fetch_range(today: NaiveDate) -> (NaiveDate, NaiveDate) {
    (
        month_grid_bounds(today).0,
        month_grid_bounds(shift_month(today, 1)).1,
    )
}

/// Whether `fetched` completely covers `wanted` (both inclusive bounds).
pub fn range_covers(fetched: (NaiveDate, NaiveDate), wanted: (NaiveDate, NaiveDate)) -> bool {
    fetched.0 <= wanted.0 && fetched.1 >= wanted.1
}

/// The 42 days shown for the month of `month`, from the Monday of its first
/// week.
pub fn month_grid(month: NaiveDate) -> Vec<NaiveDate> {
    let (start, _) = month_grid_bounds(month);
    (0..GRID_DAYS as i64)
        .map(|day| start + Duration::days(day))
        .collect()
}

/// The days inside the 42-day grid of `month` that have at least one event.
pub fn event_days(events: &[CalendarEvent], month: NaiveDate) -> HashSet<NaiveDate> {
    let (grid_start, grid_end) = month_grid_bounds(month);
    let mut days = HashSet::new();
    for event in events {
        if event.start_date > grid_end || event.end_date < grid_start {
            continue;
        }
        let mut day = event.start_date.max(grid_start);
        let last = event.end_date.min(grid_end);
        while day <= last {
            days.insert(day);
            match day.succ_opt() {
                Some(next) => day = next,
                None => break,
            }
        }
    }
    days
}

/// The events of the month of `month` still to come (from `now` on), in
/// chronological order with all-day events before timed events on the same day.
pub fn upcoming_in_month(
    events: &[CalendarEvent],
    now: DateTime<Local>,
    month: NaiveDate,
) -> Vec<(NaiveDate, &CalendarEvent)> {
    upcoming_in_month_at(events, now.date_naive(), now.timestamp(), month)
}

/// Pure version of [`upcoming_in_month`] with explicit `today` and `now_ts`.
pub fn upcoming_in_month_at(
    events: &[CalendarEvent],
    today: NaiveDate,
    now_ts: i64,
    month: NaiveDate,
) -> Vec<(NaiveDate, &CalendarEvent)> {
    let month_first = month_start(month);
    let month_last = shift_month(month_first, 1) - Duration::days(1);
    let mut found: Vec<(NaiveDate, &CalendarEvent)> = events
        .iter()
        .filter(|ev| {
            ev.is_upcoming_at(today, now_ts)
                && ev.start_date.max(today) <= month_last
                && ev.end_date >= month_first
        })
        .map(|ev| (ev.start_date.max(today).max(month_first), ev))
        .collect();
    found.sort_by(|a, b| {
        (
            a.0,
            !a.1.all_day,
            a.1.start_timestamp,
            &a.1.time,
            &a.1.title,
            &a.1.id,
        )
            .cmp(&(
                b.0,
                !b.1.all_day,
                b.1.start_timestamp,
                &b.1.time,
                &b.1.title,
                &b.1.id,
            ))
    });
    found
}

/// The full French name of a month, in lower case (`"décembre"`).
pub fn month_name(month: u32) -> &'static str {
    const NAMES: [&str; 12] = [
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
    NAMES
        .get(month.wrapping_sub(1) as usize)
        .copied()
        .unwrap_or("")
}

/// The full French name of a weekday, in lower case (`"mercredi"`).
pub fn weekday_name(date: NaiveDate) -> &'static str {
    const NAMES: [&str; 7] = [
        "lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi", "dimanche",
    ];
    NAMES[date.weekday().num_days_from_monday() as usize]
}

/// The initials of the weekdays, from Monday.
pub const WEEKDAY_INITIALS: [&str; 7] = ["L", "M", "M", "J", "V", "S", "D"];

#[cfg(test)]
mod tests {
    use super::*;

    fn date(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn timed(
        id: &str,
        start_date: NaiveDate,
        end_date: NaiveDate,
        time: &str,
        start_ts: i64,
        end_ts: Option<i64>,
    ) -> CalendarEvent {
        CalendarEvent {
            id: id.into(),
            start_date,
            end_date,
            start_timestamp: Some(start_ts),
            end_timestamp: end_ts,
            all_day: false,
            time: time.into(),
            title: id.into(),
            accent_hex: "#000000".into(),
        }
    }

    fn all_day(id: &str, start_date: NaiveDate, end_date: NaiveDate) -> CalendarEvent {
        CalendarEvent {
            id: id.into(),
            start_date,
            end_date,
            start_timestamp: None,
            end_timestamp: None,
            all_day: true,
            time: "Journée".into(),
            title: id.into(),
            accent_hex: "#000000".into(),
        }
    }

    #[test]
    fn grid_starts_on_the_monday_before_the_first() {
        // 1 May 2016 is a Sunday: the grid starts on Monday 25 April.
        let grid = month_grid(date(2016, 5, 17));
        assert_eq!(grid.len(), GRID_DAYS);
        assert_eq!(grid[0], date(2016, 4, 25));
        assert_eq!(grid[6], date(2016, 5, 1));
        assert_eq!(grid[41], date(2016, 6, 5));
        assert_eq!(
            month_grid_bounds(date(2016, 5, 17)),
            (date(2016, 4, 25), date(2016, 6, 5))
        );
    }

    #[test]
    fn baseline_fetch_range_covers_current_and_next_month_grids() {
        let today = date(2026, 12, 28);
        let range = baseline_fetch_range(today);
        let cur = month_grid_bounds(today);
        let next = month_grid_bounds(date(2027, 1, 1));
        assert!(range_covers(range, cur));
        assert!(range_covers(range, next));
        assert!(!range_covers(range, month_grid_bounds(date(2027, 3, 1))));
    }

    #[test]
    fn grid_of_a_month_starting_on_monday_has_no_lead() {
        assert_eq!(month_grid(date(2026, 6, 10))[0], date(2026, 6, 1));
    }

    #[test]
    fn shift_crosses_years_both_ways() {
        assert_eq!(shift_month(date(2026, 12, 16), 1), date(2027, 1, 1));
        assert_eq!(shift_month(date(2026, 1, 31), -1), date(2025, 12, 1));
        assert_eq!(shift_month(date(2026, 3, 31), 0), date(2026, 3, 1));
    }

    #[test]
    fn event_days_marks_past_days_and_clamps_huge_spans_to_grid() {
        let month = date(2026, 12, 1);
        let (grid_start, grid_end) = month_grid_bounds(month);
        let events = [
            all_day("past", date(2026, 12, 2), date(2026, 12, 3)),
            all_day("huge", date(2020, 1, 1), date(2030, 12, 31)),
        ];
        let marked = event_days(&events, month);
        assert_eq!(marked.len(), GRID_DAYS);
        assert!(marked.contains(&grid_start));
        assert!(marked.contains(&grid_end));
        assert!(marked.contains(&date(2026, 12, 2)));
        assert!(marked.contains(&date(2026, 12, 3)));
    }

    #[test]
    fn upcoming_keeps_the_month_from_now_in_order() {
        let today = date(2026, 12, 28);
        let now_ts = 1_000;
        let events = [
            timed(
                "next_month",
                date(2027, 1, 2),
                date(2027, 1, 2),
                "09:00",
                5_000,
                None,
            ),
            timed(
                "yesterday",
                date(2026, 12, 27),
                date(2026, 12, 27),
                "10:00",
                100,
                Some(200),
            ),
            timed("finished_today", today, today, "08:00", 500, Some(900)),
            timed("ongoing_today", today, today, "12:00", 900, Some(1_200)),
            timed("later_today", today, today, "20:30", 2_000, None),
            all_day("allday_today", today, today),
            all_day("spanning", date(2026, 12, 30), date(2027, 1, 3)),
        ];
        let found: Vec<_> = upcoming_in_month_at(&events, today, now_ts, today)
            .into_iter()
            .map(|(day, ev)| (day.day(), ev.id.as_str()))
            .collect();
        assert_eq!(
            found,
            [
                (28, "allday_today"),
                (28, "ongoing_today"),
                (28, "later_today"),
                (30, "spanning"),
            ]
        );

        let next: Vec<_> = upcoming_in_month_at(&events, today, now_ts, shift_month(today, 1))
            .into_iter()
            .map(|(day, ev)| (day.day(), ev.id.as_str()))
            .collect();
        assert_eq!(next, [(1, "spanning"), (2, "next_month")]);

        assert!(upcoming_in_month_at(&events, today, now_ts, shift_month(today, -1)).is_empty());
    }

    #[test]
    fn french_names() {
        assert_eq!(month_name(12), "décembre");
        assert_eq!(month_name(0), "");
        assert_eq!(weekday_name(date(2026, 12, 16)), "mercredi");
    }
}
