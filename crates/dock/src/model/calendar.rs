//! The month calendar opened from the clock of the side bar: the grid of
//! a month, its days with events, and the events still to come in it.

use std::collections::HashSet;

use chrono::{Datelike, Duration, Months, NaiveDate};

use super::widgets::CalendarEvent;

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

/// The 42 days shown for the month of `month`, from the Monday of its first
/// week.
pub fn month_grid(month: NaiveDate) -> Vec<NaiveDate> {
    let first = month_start(month);
    let lead = i64::from(first.weekday().num_days_from_monday());
    let start = first - Duration::days(lead);
    (0..GRID_DAYS as i64)
        .map(|day| start + Duration::days(day))
        .collect()
}

/// The date of an event of the agenda, whose day is counted from `today`.
pub fn event_date(event: &CalendarEvent, today: NaiveDate) -> NaiveDate {
    today + Duration::days(event.day_offset)
}

/// The days that have at least one event.
pub fn event_days(events: &[CalendarEvent], today: NaiveDate) -> HashSet<NaiveDate> {
    events
        .iter()
        .map(|event| event_date(event, today))
        .collect()
}

/// The events of the month of `month` still to come (from `today` on), in
/// order of day, then of time.
pub fn upcoming_in_month(
    events: &[CalendarEvent],
    today: NaiveDate,
    month: NaiveDate,
) -> Vec<(NaiveDate, &CalendarEvent)> {
    let month = month_start(month);
    let mut found: Vec<(NaiveDate, &CalendarEvent)> = events
        .iter()
        .map(|event| (event_date(event, today), event))
        .filter(|(date, _)| *date >= today && month_start(*date) == month)
        .collect();
    found.sort_by(|a, b| (a.0, &a.1.time).cmp(&(b.0, &b.1.time)));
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

    fn event(day_offset: i64, time: &str) -> CalendarEvent {
        CalendarEvent {
            id: format!("{day_offset}-{time}"),
            day_offset,
            time: time.into(),
            title: "x".into(),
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
    fn upcoming_keeps_the_month_from_today_in_order() {
        let today = date(2026, 12, 28);
        let events = [
            event(5, "09:00"),  // 2 January: next month
            event(-1, "10:00"), // yesterday: past
            event(2, "08:00"),
            event(0, "20:30"),
            event(0, "14:00"),
        ];
        let found: Vec<_> = upcoming_in_month(&events, today, today)
            .into_iter()
            .map(|(day, ev)| (day.day(), ev.time.as_str()))
            .collect();
        assert_eq!(found, [(28, "14:00"), (28, "20:30"), (30, "08:00")]);
        let next = upcoming_in_month(&events, today, shift_month(today, 1));
        assert_eq!(next.len(), 1);
        assert_eq!(next[0].0, date(2027, 1, 2));
        assert!(upcoming_in_month(&events, today, shift_month(today, -1)).is_empty());
    }

    #[test]
    fn french_names() {
        assert_eq!(month_name(12), "décembre");
        assert_eq!(month_name(0), "");
        assert_eq!(weekday_name(date(2026, 12, 16)), "mercredi");
    }
}
