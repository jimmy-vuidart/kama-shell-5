//! HTTP client for the Kama-Home calendar events API.
//!
//! Uses `GET /api/kama/public/events` authenticated with `X-API-Key: <token>`
//! (the same base URL and key as `tasks.rs`).

use std::collections::HashMap;
use std::time::Duration;

use chrono::{
    DateTime, Datelike, Duration as ChronoDuration, FixedOffset, Local, NaiveDate, TimeZone,
    Timelike, Utc,
};
use serde::Deserialize;
use tracing::warn;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarEvent {
    pub id: String,
    /// First local calendar date covered by the event (UTC date for `all_day`).
    pub start_date: NaiveDate,
    /// Last local calendar date covered by the event (inclusive; `>= start_date`).
    pub end_date: NaiveDate,
    /// Exact start instant (UTC epoch seconds) for timed events; `None` for `all_day` or mock events.
    pub start_timestamp: Option<i64>,
    /// Exact end instant (UTC epoch seconds) for timed events with an `endDate`.
    pub end_timestamp: Option<i64>,
    /// All-day event (stored as UTC midnight with exclusive `endDate` on the API).
    pub all_day: bool,
    /// Formatted start time (`"HH:MM"`) or `"Journée"` for all-day events.
    pub time: String,
    pub title: String,
    /// Resolved `#rrggbb` stripe color, or empty string to fall back to `palette.accent`.
    pub accent_hex: String,
}

impl CalendarEvent {
    /// Whether the event is still upcoming (or currently ongoing) at
    /// explicit local date `today` and UTC epoch seconds `now_ts`.
    pub fn is_upcoming_at(&self, today: NaiveDate, now_ts: i64) -> bool {
        if self.all_day {
            self.end_date >= today
        } else if let Some(end_ts) = self.end_timestamp {
            end_ts > now_ts
        } else if let Some(start_ts) = self.start_timestamp {
            start_ts >= now_ts
        } else {
            self.end_date >= today
        }
    }

    /// Time label shown on `display_date` in the calendar.
    pub fn time_label(&self, display_date: NaiveDate) -> String {
        if self.all_day {
            if self.end_date > display_date {
                format!(
                    "→ {} {}",
                    self.end_date.day(),
                    french_month(self.end_date.month())
                )
            } else {
                "Journée".to_owned()
            }
        } else if self.start_date < display_date {
            "En cours".to_owned()
        } else {
            self.time.clone()
        }
    }
}

fn french_month(month: u32) -> &'static str {
    match month {
        1 => "jan",
        2 => "fév",
        3 => "mars",
        4 => "avr",
        5 => "mai",
        6 => "juin",
        7 => "juil",
        8 => "août",
        9 => "sep",
        10 => "oct",
        11 => "nov",
        12 => "déc",
        _ => "",
    }
}

/// Endpoint returning the user's calendar events and enabled calendars.
pub const EVENTS_ENDPOINT: &str = "https://home.vuidart.com/api/kama/public/events";

const EVENTS_LIMIT: usize = 500;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// Palette mapped to `cal-1`..`cal-8` tokens returned by the API.
const CALENDAR_COLORS: [&str; 8] = [
    "#5b63e6", "#3d9970", "#e07a5f", "#d99b26", "#9b6bde", "#2ea3b7", "#d65db1", "#4b8be8",
];

/// Why loading events from the remote API failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventsError {
    /// HTTP 401: missing, invalid, or revoked API key.
    Unauthorized,
    /// HTTP 403: key lacks the « Événements » permission.
    Forbidden,
    /// Transport, HTTP status, or JSON decoding failure.
    Failed(String),
}

impl EventsError {
    /// Short user-facing French label shown in the calendar.
    pub fn user_message(&self) -> &'static str {
        match self {
            Self::Unauthorized => "Token API invalide ou expiré. Vérifiez-le dans Paramètres.",
            Self::Forbidden => "Permission Événements absente sur cette clé API.",
            Self::Failed(_) => "Impossible de charger l'agenda depuis le serveur.",
        }
    }
}

#[derive(Debug, Deserialize)]
struct EventsResponse {
    #[serde(default)]
    calendars: Vec<ApiCalendar>,
    #[serde(default)]
    items: Vec<ApiEvent>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiCalendar {
    id: String,
    #[serde(default)]
    color_token: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiEvent {
    id: String,
    title: String,
    date: String,
    #[serde(default)]
    end_date: Option<String>,
    #[serde(default)]
    all_day: bool,
    #[serde(default)]
    calendar_source: Option<String>,
    #[serde(default)]
    calendar_color: Option<String>,
}

fn agent() -> &'static ureq::Agent {
    static AGENT: std::sync::LazyLock<ureq::Agent> = std::sync::LazyLock::new(|| {
        ureq::Agent::config_builder()
            .timeout_global(Some(REQUEST_TIMEOUT))
            .http_status_as_error(false)
            .https_only(true)
            .max_redirects(0)
            .build()
            .into()
    });
    &AGENT
}

/// Builds the query URL covering `from..=to`, padded to stay safe across all
/// UTC offsets and inclusive/exclusive server range handling.
///
/// Omits `upcoming` intentionally: the server interprets `upcoming=false` as
/// past events only, while omitting it returns both past and future events.
pub fn build_query_url(from: NaiveDate, to: NaiveDate) -> String {
    let api_from = from - ChronoDuration::days(1);
    let api_to = to + ChronoDuration::days(2);
    format!(
        "{EVENTS_ENDPOINT}?from={:04}-{:02}-{:02}&to={:04}-{:02}-{:02}&limit={EVENTS_LIMIT}",
        api_from.year(),
        api_from.month(),
        api_from.day(),
        api_to.year(),
        api_to.month(),
        api_to.day(),
    )
}

/// Fetches calendar events overlapping `from..=to` from [`EVENTS_ENDPOINT`]
/// using `token` in `X-API-Key`.
pub fn fetch(
    token: &str,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<Vec<CalendarEvent>, EventsError> {
    let url = build_query_url(from, to);
    let mut response = agent()
        .get(&url)
        .header("X-API-Key", token)
        .call()
        .map_err(|error| EventsError::Failed(error.to_string()))?;

    let status = response.status().as_u16();
    if status == 401 {
        return Err(EventsError::Unauthorized);
    }
    if status == 403 {
        return Err(EventsError::Forbidden);
    }
    if !(200..300).contains(&status) {
        return Err(EventsError::Failed(format!("HTTP {status}")));
    }

    let body = response
        .body_mut()
        .read_to_string()
        .map_err(|error| EventsError::Failed(error.to_string()))?;
    parse_response(&body)
}

/// Parses the JSON payload returned by [`EVENTS_ENDPOINT`] in the local timezone.
pub fn parse_response(json: &str) -> Result<Vec<CalendarEvent>, EventsError> {
    parse_response_in_tz(json, &Local)
}

fn parse_response_in_tz<Tz: TimeZone>(
    json: &str,
    tz: &Tz,
) -> Result<Vec<CalendarEvent>, EventsError> {
    let parsed: EventsResponse =
        serde_json::from_str(json).map_err(|error| EventsError::Failed(error.to_string()))?;
    let calendar_colors: HashMap<String, String> = parsed
        .calendars
        .into_iter()
        .filter_map(|cal| {
            let color = cal
                .color_token
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())?
                .to_owned();
            Some((cal.id, color))
        })
        .collect();

    let mut events = Vec::with_capacity(parsed.items.len());
    for item in parsed.items {
        let color_token = item
            .calendar_color
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                item.calendar_source
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .and_then(|source| calendar_colors.get(source).map(String::as_str))
            });
        let accent_hex = resolve_color(color_token);

        let end_raw = item
            .end_date
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        if item.all_day {
            let Some(start_date) = parse_utc_date(&item.date) else {
                warn!(id = %item.id, date = %item.date, "skipping all-day event with invalid date");
                continue;
            };
            let end_date = end_raw
                .and_then(parse_utc_date)
                .filter(|exclusive| *exclusive > start_date)
                .map_or(start_date, |exclusive| exclusive - ChronoDuration::days(1));
            events.push(CalendarEvent {
                id: item.id,
                start_date,
                end_date,
                start_timestamp: None,
                end_timestamp: None,
                all_day: true,
                time: "Journée".to_owned(),
                title: item.title,
                accent_hex,
            });
        } else {
            let Some(start_dt) = parse_rfc3339(&item.date).map(|dt| dt.with_timezone(tz)) else {
                warn!(id = %item.id, date = %item.date, "skipping timed event with invalid date");
                continue;
            };
            let start_date = start_dt.date_naive();
            let start_ts = start_dt.timestamp();
            let time = format!("{:02}:{:02}", start_dt.hour(), start_dt.minute());
            let end_dt = end_raw
                .and_then(parse_rfc3339)
                .map(|dt| dt.with_timezone(tz));
            let end_timestamp = end_dt
                .as_ref()
                .map(DateTime::timestamp)
                .filter(|ts| *ts > start_ts);
            let end_date = match end_dt {
                Some(end) if end.timestamp() > start_ts => (end - ChronoDuration::seconds(1))
                    .date_naive()
                    .max(start_date),
                _ => start_date,
            };
            events.push(CalendarEvent {
                id: item.id,
                start_date,
                end_date,
                start_timestamp: Some(start_ts),
                end_timestamp,
                all_day: false,
                time,
                title: item.title,
                accent_hex,
            });
        }
    }
    Ok(events)
}

fn parse_rfc3339(raw: &str) -> Option<DateTime<FixedOffset>> {
    let trimmed = raw.trim();
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        return Some(dt);
    }
    // PocketBase may separate date and time with a space instead of `T`.
    if trimmed.as_bytes().get(10) == Some(&b' ') {
        let mut normalized = trimmed.to_owned();
        normalized.replace_range(10..11, "T");
        return DateTime::parse_from_rfc3339(&normalized).ok();
    }
    None
}

fn parse_utc_date(raw: &str) -> Option<NaiveDate> {
    let trimmed = raw.trim();
    parse_rfc3339(trimmed)
        .map(|dt| dt.with_timezone(&Utc).date_naive())
        .or_else(|| NaiveDate::parse_from_str(trimmed, "%Y-%m-%d").ok())
}

fn resolve_color(token: Option<&str>) -> String {
    let Some(token) = token.map(str::trim).filter(|s| !s.is_empty()) else {
        return String::new();
    };
    if coquille_theme::Color::parse(token).is_some() {
        return token.to_owned();
    }
    if let Some(num) = token
        .strip_prefix("cal-")
        .and_then(|rest| rest.parse::<usize>().ok())
    {
        return CALENDAR_COLORS[num.saturating_sub(1) % CALENDAR_COLORS.len()].to_owned();
    }
    coquille_theme::badge_color(token).hex()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calendar_event_upcoming_and_time_labels() {
        let d = |y, m, day| NaiveDate::from_ymd_opt(y, m, day).unwrap();
        let today = d(2026, 12, 24);
        let now_ts = 1_000;

        let single_all_day = CalendarEvent {
            id: "a".into(),
            start_date: today,
            end_date: today,
            start_timestamp: None,
            end_timestamp: None,
            all_day: true,
            time: "Journée".into(),
            title: "Veille".into(),
            accent_hex: String::new(),
        };
        assert!(single_all_day.is_upcoming_at(today, now_ts));
        assert!(!single_all_day.is_upcoming_at(d(2026, 12, 25), now_ts));
        assert_eq!(single_all_day.time_label(today), "Journée");

        let multi_all_day = CalendarEvent {
            id: "b".into(),
            start_date: d(2026, 12, 23),
            end_date: d(2026, 12, 26),
            start_timestamp: None,
            end_timestamp: None,
            all_day: true,
            time: "Journée".into(),
            title: "Voyage".into(),
            accent_hex: String::new(),
        };
        assert!(multi_all_day.is_upcoming_at(today, now_ts));
        assert_eq!(multi_all_day.time_label(today), "→ 26 déc");
        assert_eq!(multi_all_day.time_label(d(2026, 12, 26)), "Journée");

        let finished_timed = CalendarEvent {
            id: "c".into(),
            start_date: today,
            end_date: today,
            start_timestamp: Some(500),
            end_timestamp: Some(900),
            all_day: false,
            time: "09:00".into(),
            title: "Fini".into(),
            accent_hex: String::new(),
        };
        assert!(!finished_timed.is_upcoming_at(today, now_ts));

        let ongoing_overnight = CalendarEvent {
            id: "d".into(),
            start_date: d(2026, 12, 23),
            end_date: today,
            start_timestamp: Some(500),
            end_timestamp: Some(1_500),
            all_day: false,
            time: "22:00".into(),
            title: "Nuit".into(),
            accent_hex: String::new(),
        };
        assert!(ongoing_overnight.is_upcoming_at(today, now_ts));
        assert_eq!(ongoing_overnight.time_label(d(2026, 12, 23)), "22:00");
        assert_eq!(ongoing_overnight.time_label(today), "En cours");

        let no_end_timed = CalendarEvent {
            id: "e".into(),
            start_date: today,
            end_date: today,
            start_timestamp: Some(1_000),
            end_timestamp: None,
            all_day: false,
            time: "14:00".into(),
            title: "Exact".into(),
            accent_hex: String::new(),
        };
        assert!(no_end_timed.is_upcoming_at(today, 1_000));
        assert!(!no_end_timed.is_upcoming_at(today, 1_001));

        let mock_event = CalendarEvent {
            id: "m".into(),
            start_date: today,
            end_date: today,
            start_timestamp: None,
            end_timestamp: None,
            all_day: false,
            time: "15:00".into(),
            title: "Mock".into(),
            accent_hex: String::new(),
        };
        assert!(mock_event.is_upcoming_at(today, now_ts));
        assert!(!mock_event.is_upcoming_at(d(2026, 12, 25), now_ts));
    }

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    #[test]
    fn parses_api_doc_example_in_utc_plus_one() {
        let json = r#"{
            "calendars": [
                { "id": "c1a2l3s4o5u6r7c", "name": "Famille", "colorToken": "cal-2", "writable": true, "isDefault": true }
            ],
            "items": [
                {
                    "id": "e1v2e3n4t5a6b7c",
                    "title": "Dentiste",
                    "description": "Contrôle annuel",
                    "location": "Cabinet du centre",
                    "date": "2026-12-28T14:00:00.000Z",
                    "endDate": "2026-12-28T15:00:00.000Z",
                    "allDay": false,
                    "calendarSource": "c1a2l3s4o5u6r7c",
                    "calendarName": "Famille",
                    "calendarColor": "cal-2",
                    "readOnly": false,
                    "recurring": false,
                    "created": "2026-12-20T10:00:00.000Z",
                    "updated": "2026-12-20T10:00:00.000Z"
                }
            ]
        }"#;
        let tz = FixedOffset::east_opt(3600).unwrap();
        let events = parse_response_in_tz(json, &tz).unwrap();
        assert_eq!(events.len(), 1);
        let ev = &events[0];
        assert_eq!(ev.id, "e1v2e3n4t5a6b7c");
        assert_eq!(ev.title, "Dentiste");
        assert_eq!(ev.start_date, d(2026, 12, 28));
        assert_eq!(ev.end_date, d(2026, 12, 28));
        assert_eq!(ev.time, "15:00");
        assert!(!ev.all_day);
        assert_eq!(ev.accent_hex, CALENDAR_COLORS[1]);
        assert_eq!(
            ev.end_timestamp.unwrap() - ev.start_timestamp.unwrap(),
            3600
        );
    }

    #[test]
    fn parses_all_day_events_in_utc_regardless_of_timezone() {
        let json = r#"{
            "calendars": [],
            "items": [
                {
                    "id": "single",
                    "title": "Noël veille",
                    "date": "2026-12-24T00:00:00.000Z",
                    "endDate": "2026-12-25T00:00:00.000Z",
                    "allDay": true
                },
                {
                    "id": "multi",
                    "title": "Vacances",
                    "date": "2026-12-24",
                    "endDate": "2026-12-27",
                    "allDay": true
                }
            ]
        }"#;
        for offset in [3600, -5 * 3600] {
            let tz = FixedOffset::east_opt(offset).unwrap();
            let events = parse_response_in_tz(json, &tz).unwrap();
            assert_eq!(events.len(), 2);

            assert_eq!(events[0].start_date, d(2026, 12, 24));
            assert_eq!(events[0].end_date, d(2026, 12, 24));
            assert!(events[0].all_day);
            assert_eq!(events[0].time, "Journée");
            assert_eq!(events[0].start_timestamp, None);
            assert_eq!(events[0].end_timestamp, None);

            assert_eq!(events[1].start_date, d(2026, 12, 24));
            assert_eq!(events[1].end_date, d(2026, 12, 26));
            assert!(events[1].all_day);
        }
    }

    #[test]
    fn handles_optional_end_dates_space_timestamps_and_midnight_bounds() {
        let json = r#"{
            "items": [
                { "id": "missing", "title": "A", "date": "2026-12-28T10:00:00Z" },
                { "id": "null", "title": "B", "date": "2026-12-28T10:00:00Z", "endDate": null },
                { "id": "empty", "title": "C", "date": "2026-12-28 10:00:00Z", "endDate": "" },
                { "id": "overnight", "title": "D", "date": "2026-12-28T22:00:00Z", "endDate": "2026-12-29T02:00:00Z" },
                { "id": "to_midnight", "title": "E", "date": "2026-12-28T22:00:00Z", "endDate": "2026-12-29T00:00:00Z" }
            ]
        }"#;
        let tz = FixedOffset::east_opt(0).unwrap();
        let events = parse_response_in_tz(json, &tz).unwrap();
        assert_eq!(events.len(), 5);
        assert_eq!(events[0].end_timestamp, None);
        assert_eq!(events[1].end_timestamp, None);
        assert_eq!(events[2].time, "10:00");
        assert_eq!(events[2].end_timestamp, None);
        assert_eq!(events[3].start_date, d(2026, 12, 28));
        assert_eq!(events[3].end_date, d(2026, 12, 29));
        assert_eq!(events[4].start_date, d(2026, 12, 28));
        assert_eq!(events[4].end_date, d(2026, 12, 28));
    }

    #[test]
    fn resolves_colors_from_item_calendar_hex_and_fallback() {
        let json = r##"{
            "calendars": [
                { "id": "cal_a", "colorToken": "cal-3" }
            ],
            "items": [
                { "id": "direct_tok", "title": "A", "date": "2026-12-28T10:00:00Z", "calendarColor": "cal-2" },
                { "id": "from_cal", "title": "B", "date": "2026-12-28T10:00:00Z", "calendarSource": "cal_a" },
                { "id": "local_empty", "title": "C", "date": "2026-12-28T10:00:00Z", "calendarSource": "", "calendarColor": "" },
                { "id": "local_null", "title": "D", "date": "2026-12-28T10:00:00Z", "calendarSource": null, "calendarColor": null },
                { "id": "hex", "title": "E", "date": "2026-12-28T10:00:00Z", "calendarColor": "#11aa55" },
                { "id": "unknown", "title": "F", "date": "2026-12-28T10:00:00Z", "calendarColor": "custom-tok" }
            ]
        }"##;
        let tz = FixedOffset::east_opt(0).unwrap();
        let events = parse_response_in_tz(json, &tz).unwrap();
        assert_eq!(events[0].accent_hex, CALENDAR_COLORS[1]);
        assert_eq!(events[1].accent_hex, CALENDAR_COLORS[2]);
        assert_eq!(events[2].accent_hex, "");
        assert_eq!(events[3].accent_hex, "");
        assert_eq!(events[4].accent_hex, "#11aa55");
        assert_eq!(
            events[5].accent_hex,
            coquille_theme::badge_color("custom-tok").hex()
        );
    }

    #[test]
    fn skips_invalid_item_dates_and_rejects_invalid_json() {
        let json = r#"{
            "items": [
                { "id": "bad", "title": "Oops", "date": "not-a-date" },
                { "id": "good", "title": "Ok", "date": "2026-12-28T10:00:00Z" }
            ]
        }"#;
        let tz = FixedOffset::east_opt(0).unwrap();
        let events = parse_response_in_tz(json, &tz).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].id, "good");

        let err = parse_response("not json").unwrap_err();
        assert!(matches!(err, EventsError::Failed(_)));
    }

    #[test]
    fn builds_padded_query_url() {
        let url = build_query_url(d(2026, 12, 1), d(2026, 12, 31));
        assert_eq!(
            url,
            "https://home.vuidart.com/api/kama/public/events?from=2026-11-30&to=2027-01-02&limit=500"
        );
    }
}
