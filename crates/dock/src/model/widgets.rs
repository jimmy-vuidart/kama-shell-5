//! Pure data structures, mock widgets, and persistent game notes for the
//! cards of the launcher.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, Weekday};
use serde::{Deserialize, Serialize};

use crate::steam::{Game, format_last_played};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DailyTask {
    pub id: String,
    pub title: String,
    pub meta: String,
    pub done: bool,
    /// Remote tasks are read-only while only `GET` is available.
    pub read_only: bool,
}

/// Loading state of the « Vie quotidienne » tasks card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DailyTasksStatus {
    /// No API token configured (keyring on Linux, `[spatial] tasks_token` on Windows).
    MissingToken,
    /// Initial fetch in flight.
    Loading,
    /// Loaded from the API (or mock defaults).
    Ready,
    /// Last fetch failed with a short French explanation.
    Error(String),
}

/// Loading state of the « Tâches des projets » card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectTasksStatus {
    /// No API key configured (keyring on Linux, `[spatial] foundry_token` on Windows).
    MissingToken,
    /// Initial fetch in flight.
    Loading,
    /// Loaded from Kama-Foundry (or mock defaults).
    Ready,
    /// Last fetch failed with a short French explanation.
    Error(String),
}

/// Ticket status in Kama-Foundry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectStatus {
    WaitingHuman,
    Failed,
    InProgress,
    Review,
    Queued,
    Todo,
    Backlog,
    Done,
    Other(String),
}

impl ProjectStatus {
    pub fn from_api(value: &str) -> Self {
        match value {
            "waiting_human" => Self::WaitingHuman,
            "failed" => Self::Failed,
            "in_progress" => Self::InProgress,
            "review" => Self::Review,
            "queued" => Self::Queued,
            "todo" => Self::Todo,
            "backlog" => Self::Backlog,
            "done" => Self::Done,
            other => Self::Other(other.to_owned()),
        }
    }

    pub fn label(&self) -> &str {
        match self {
            Self::WaitingHuman => "Attente",
            Self::Failed => "Échec",
            Self::InProgress => "En cours",
            Self::Review => "Revue",
            Self::Queued => "En file",
            Self::Todo => "À faire",
            Self::Backlog => "Backlog",
            Self::Done => "Terminé",
            Self::Other(label) => label.as_str(),
        }
    }

    /// Priority order for the dashboard card (attention-needing items first).
    pub fn sort_rank(&self) -> u8 {
        match self {
            Self::WaitingHuman => 0,
            Self::Failed => 1,
            Self::InProgress => 2,
            Self::Review => 3,
            Self::Queued => 4,
            Self::Todo => 5,
            Self::Backlog => 6,
            Self::Other(_) => 7,
            Self::Done => 8,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectTask {
    pub id: String,
    pub project: String,
    pub title: String,
    pub status: ProjectStatus,
    pub assigned_agent: Option<String>,
    pub url: Option<String>,
}

/// Loading state of the « Agenda · 7 jours » card and the month calendar.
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

    /// Time label shown on `display_date` inside the agenda card or calendar popover.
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartedGame {
    pub key: String,
    pub steam_id: Option<u64>,
    pub title: String,
    pub note: String,
    pub meta_pill: String,
    pub cover: Option<PathBuf>,
    pub command: Option<String>,
}

/// Persistent user notes for games, stored in `game_notes.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct GameNotes {
    notes: HashMap<String, String>,
}

impl GameNotes {
    /// Fills in persisted notes that have not already been edited locally
    /// (used when `game_notes.json` finishes loading after startup).
    pub fn merge_missing(&mut self, saved: Self) {
        for (key, note) in saved.notes {
            self.notes.entry(key).or_insert(note);
        }
    }

    pub fn load(state_dir: &Path) -> Self {
        let path = state_dir.join("game_notes.json");
        let Ok(content) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str(&content).unwrap_or_default()
    }

    pub fn save(&self, state_dir: &Path) -> std::io::Result<()> {
        let path = state_dir.join("game_notes.json");
        let json = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        coquille_config::write_atomic(&path, json.as_bytes(), 0o644, true)
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.notes.get(key).map(String::as_str)
    }

    pub fn set(&mut self, key: String, note: String) {
        self.notes.insert(key, note.trim().to_owned());
    }
}

/// Widget state for the launcher: daily tasks, project tickets,
/// 7-day agenda, and editable game notes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WidgetsState {
    pub daily_tasks: Vec<DailyTask>,
    pub daily_tasks_status: DailyTasksStatus,
    pub project_tasks: Vec<ProjectTask>,
    pub project_tasks_status: ProjectTasksStatus,
    pub calendar_events: Vec<CalendarEvent>,
    pub calendar_status: CalendarStatus,
    pub game_notes: GameNotes,
}

impl WidgetsState {
    pub fn mock_default(notes: GameNotes, today: NaiveDate) -> Self {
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
        Self {
            daily_tasks: vec![
                DailyTask {
                    id: "daily_1".into(),
                    title: "Faire les courses (légumes, café)".into(),
                    meta: "Avant 18 h".into(),
                    done: false,
                    read_only: false,
                },
                DailyTask {
                    id: "daily_2".into(),
                    title: "Sortir les poubelles jaunes".into(),
                    meta: "Ce soir".into(),
                    done: false,
                    read_only: false,
                },
                DailyTask {
                    id: "daily_3".into(),
                    title: "Appeler le dentiste pour décembre".into(),
                    meta: "Matin".into(),
                    done: true,
                    read_only: false,
                },
                DailyTask {
                    id: "daily_4".into(),
                    title: "Arroser les plantes du bureau".into(),
                    meta: "Fait".into(),
                    done: true,
                    read_only: false,
                },
            ],
            daily_tasks_status: DailyTasksStatus::Ready,
            project_tasks: vec![
                ProjectTask {
                    id: "proj_1".into(),
                    project: "coquille".into(),
                    title: "Finaliser le lanceur du dock".into(),
                    status: ProjectStatus::InProgress,
                    assigned_agent: Some("antigravity".into()),
                    url: None,
                },
                ProjectTask {
                    id: "proj_2".into(),
                    project: "coquille".into(),
                    title: "Tester le flou Dual Kawase sur portable Intel".into(),
                    status: ProjectStatus::Todo,
                    assigned_agent: None,
                    url: None,
                },
                ProjectTask {
                    id: "proj_3".into(),
                    project: "atelier".into(),
                    title: "Mettre à jour les dépendances Rust".into(),
                    status: ProjectStatus::Review,
                    assigned_agent: Some("claude".into()),
                    url: None,
                },
                ProjectTask {
                    id: "proj_4".into(),
                    project: "notes".into(),
                    title: "Rédiger le bilan de la semaine".into(),
                    status: ProjectStatus::Backlog,
                    assigned_agent: None,
                    url: None,
                },
            ],
            project_tasks_status: ProjectTasksStatus::Ready,
            calendar_events: vec![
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
            ],
            calendar_status: CalendarStatus::Ready,
            game_notes: notes,
        }
    }

    pub fn toggle_daily_task(&mut self, id: &str) {
        if let Some(task) = self.daily_tasks.iter_mut().find(|task| task.id == id)
            && !task.read_only
        {
            task.done = !task.done;
        }
    }

    pub fn remaining_daily_tasks(&self) -> usize {
        self.daily_tasks.iter().filter(|task| !task.done).count()
    }

    /// Returns up to 6 started games from Steam (preferring recently played),
    /// or the 6 prototype mock games when `steam_games` is empty and
    /// `use_mock_fallback` is `true`.
    pub fn started_games(
        &self,
        steam_games: &[Game],
        playtimes: &HashMap<u64, u32>,
        now_secs: i64,
        use_mock_fallback: bool,
    ) -> Vec<StartedGame> {
        const MAX_GAMES: usize = 24;
        if steam_games.is_empty() {
            if !use_mock_fallback {
                return Vec::new();
            }
            return mock_games(&self.game_notes);
        }

        let mut selected: Vec<&Game> = steam_games
            .iter()
            .filter(|game| game.last_played > 0)
            .take(MAX_GAMES)
            .collect();
        if selected.len() < MAX_GAMES {
            for game in steam_games.iter().filter(|game| game.last_played == 0) {
                if selected.len() >= MAX_GAMES {
                    break;
                }
                selected.push(game);
            }
        }

        selected
            .into_iter()
            .map(|game| {
                let key = format!("steam_{}", game.id);
                let note = self.game_notes.get(&key).unwrap_or("").to_owned();
                let mins = playtimes.get(&game.id).copied().unwrap_or(0);
                StartedGame {
                    key,
                    steam_id: Some(game.id),
                    title: game.name.clone(),
                    note,
                    meta_pill: format_last_played(game.last_played, mins, now_secs),
                    cover: game.cover.clone(),
                    command: Some(game.command()),
                }
            })
            .collect()
    }
}

fn mock_games(notes: &GameNotes) -> Vec<StartedGame> {
    let defaults = [
        (
            "ffxiv",
            Some(39_210),
            "Final Fantasy XIV",
            "Finir les quêtes de Dawntrail et préparer le raid",
            "Hier · 412 h",
        ),
        (
            "factorio",
            Some(427_520),
            "Factorio",
            "Automatiser les circuits bleus sur Gleba",
            "Il y a 2 j · 142 h",
        ),
        (
            "gw2",
            Some(1_284_210),
            "Guild Wars 2",
            "Terminer les succès d'exploration de Janthir",
            "Il y a 5 j · 89 h",
        ),
        (
            "satisfactory",
            Some(526_870),
            "Satisfactory",
            "Raccorder la centrale nucléaire du nord",
            "Il y a 6 j · 215 h",
        ),
        (
            "hades2",
            Some(1_145_350),
            "Hades II",
            "Essayer le build bâton sur l'Olympe",
            "Il y a 9 j · 48 h",
        ),
        (
            "balatro",
            Some(2_379_780),
            "Balatro",
            "Débloquer le deck plasma en mise or",
            "Il y a 12 j · 64 h",
        ),
    ];

    defaults
        .into_iter()
        .map(|(key, steam_id, title, default_note, pill)| StartedGame {
            key: key.to_owned(),
            steam_id,
            title: title.to_owned(),
            note: notes.get(key).unwrap_or(default_note).to_owned(),
            meta_pill: pill.to_owned(),
            cover: None,
            command: steam_id.map(|id| format!("steam steam://rungameid/{id}")),
        })
        .collect()
}

/// Returns the upcoming (or ongoing) events overlapping the 7-day window
/// starting at `now`'s local date, paired with their display date and sorted
/// chronologically with all-day events before timed events on the same day.
pub fn upcoming_seven_days(
    events: &[CalendarEvent],
    now: DateTime<Local>,
) -> Vec<(NaiveDate, &CalendarEvent)> {
    upcoming_seven_days_at(events, now.date_naive(), now.timestamp())
}

/// Pure version of [`upcoming_seven_days`] with explicit `today` and `now_ts`.
pub fn upcoming_seven_days_at(
    events: &[CalendarEvent],
    today: NaiveDate,
    now_ts: i64,
) -> Vec<(NaiveDate, &CalendarEvent)> {
    let window_end = today + Duration::days(6);
    let mut found: Vec<(NaiveDate, &CalendarEvent)> = events
        .iter()
        .filter(|ev| ev.is_upcoming_at(today, now_ts) && ev.start_date <= window_end)
        .map(|ev| (ev.start_date.max(today), ev))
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

/// Formats a date relative to `today` in French (`"Aujourd'hui"`, `"Demain"`,
/// or e.g. `"dim 29 nov"`).
pub fn day_label(date: NaiveDate, today: NaiveDate) -> String {
    match (date - today).num_days() {
        0 => "Aujourd'hui".to_owned(),
        1 => "Demain".to_owned(),
        _ => format!(
            "{} {} {}",
            french_weekday(date.weekday()),
            date.day(),
            french_month(date.month())
        ),
    }
}

/// Formats the 7-day range starting at `today` (e.g. `"27 nov — 3 déc"`).
pub fn range_label(today: NaiveDate) -> String {
    let end = today + Duration::days(6);
    format!(
        "{} {} — {} {}",
        today.day(),
        french_month(today.month()),
        end.day(),
        french_month(end.month())
    )
}

fn french_weekday(weekday: Weekday) -> &'static str {
    match weekday {
        Weekday::Mon => "lun",
        Weekday::Tue => "mar",
        Weekday::Wed => "mer",
        Weekday::Thu => "jeu",
        Weekday::Fri => "ven",
        Weekday::Sat => "sam",
        Weekday::Sun => "dim",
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

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_temp_dir(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "coquille_dock_test_{name}_{}_{nanos}",
            std::process::id()
        ))
    }

    #[test]
    fn game_notes_roundtrip_and_clear() {
        let dir = unique_temp_dir("notes");
        assert_eq!(GameNotes::load(&dir), GameNotes::default());

        let mut notes = GameNotes::default();
        notes.set("steam_427520".into(), "  Faire les sciences  ".into());
        notes.set("ffxiv".into(), "".into());
        notes.save(&dir).expect("save notes");

        let loaded = GameNotes::load(&dir);
        assert_eq!(loaded.get("steam_427520"), Some("Faire les sciences"));
        assert_eq!(loaded.get("ffxiv"), Some(""));
        assert_eq!(loaded.get("unknown"), None);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn toggle_daily_task_updates_remaining_count() {
        let today = NaiveDate::from_ymd_opt(2026, 11, 27).unwrap();
        let mut state = WidgetsState::mock_default(GameNotes::default(), today);
        assert_eq!(state.remaining_daily_tasks(), 2);

        state.toggle_daily_task("daily_1");
        assert_eq!(state.remaining_daily_tasks(), 1);

        state.toggle_daily_task("daily_1");
        assert_eq!(state.remaining_daily_tasks(), 2);
    }

    #[test]
    fn started_games_prefers_steam_and_applies_custom_notes() {
        let today = NaiveDate::from_ymd_opt(2026, 11, 27).unwrap();
        let mut notes = GameNotes::default();
        notes.set("steam_42".into(), "Finir le chapitre 3".into());
        notes.set("ffxiv".into(), "Note personnalisée".into());
        let state = WidgetsState::mock_default(notes, today);

        let now = 1_732_700_000i64;
        let steam_games = vec![
            Game {
                id: 42,
                name: "Hades".into(),
                last_played: (now - 90_000) as u64,
                cover: None,
            },
            Game {
                id: 99,
                name: "Celeste".into(),
                last_played: 0,
                cover: None,
            },
        ];
        let mut playtimes = HashMap::new();
        playtimes.insert(42, 180);

        let games = state.started_games(&steam_games, &playtimes, now, true);
        assert_eq!(games.len(), 2);
        assert_eq!(games[0].key, "steam_42");
        assert_eq!(games[0].note, "Finir le chapitre 3");
        assert_eq!(games[0].meta_pill, "Hier · 3 h");
        assert_eq!(games[1].key, "steam_99");
        assert_eq!(games[1].meta_pill, "Installé");

        let mock = state.started_games(&[], &playtimes, now, true);
        assert_eq!(mock.len(), 6);
        assert_eq!(mock[0].key, "ffxiv");
        assert_eq!(mock[0].note, "Note personnalisée");

        let empty = state.started_games(&[], &playtimes, now, false);
        assert!(empty.is_empty());
    }

    #[test]
    fn day_and_range_labels_format_in_french() {
        let today = NaiveDate::from_ymd_opt(2026, 11, 27).unwrap();
        assert_eq!(day_label(today, today), "Aujourd'hui");
        assert_eq!(day_label(today + Duration::days(1), today), "Demain");
        assert_eq!(day_label(today + Duration::days(2), today), "dim 29 nov");
        assert_eq!(day_label(today + Duration::days(5), today), "mer 2 déc");
        assert_eq!(range_label(today), "27 nov — 3 déc");
    }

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

    #[test]
    fn upcoming_seven_days_filters_and_sorts_all_day_first() {
        let d = |y, m, day| NaiveDate::from_ymd_opt(y, m, day).unwrap();
        let today = d(2026, 12, 24);
        let now_ts = 1_000;

        let events = [
            CalendarEvent {
                id: "later".into(),
                start_date: d(2026, 12, 31), // day +7: excluded
                end_date: d(2026, 12, 31),
                start_timestamp: Some(9_000),
                end_timestamp: None,
                all_day: false,
                time: "10:00".into(),
                title: "Trop loin".into(),
                accent_hex: String::new(),
            },
            CalendarEvent {
                id: "done".into(),
                start_date: today,
                end_date: today,
                start_timestamp: Some(200),
                end_timestamp: Some(800),
                all_day: false,
                time: "08:00".into(),
                title: "Terminé".into(),
                accent_hex: String::new(),
            },
            CalendarEvent {
                id: "timed_today".into(),
                start_date: today,
                end_date: today,
                start_timestamp: Some(2_000),
                end_timestamp: Some(3_000),
                all_day: false,
                time: "16:00".into(),
                title: "Après-midi".into(),
                accent_hex: String::new(),
            },
            CalendarEvent {
                id: "ongoing".into(),
                start_date: d(2026, 12, 23),
                end_date: today,
                start_timestamp: Some(500),
                end_timestamp: Some(1_500),
                all_day: false,
                time: "22:00".into(),
                title: "En cours".into(),
                accent_hex: String::new(),
            },
            CalendarEvent {
                id: "allday_today".into(),
                start_date: d(2026, 12, 22),
                end_date: d(2026, 12, 25),
                start_timestamp: None,
                end_timestamp: None,
                all_day: true,
                time: "Journée".into(),
                title: "Vacances".into(),
                accent_hex: String::new(),
            },
            CalendarEvent {
                id: "edge".into(),
                start_date: d(2026, 12, 30), // day +6: included
                end_date: d(2026, 12, 30),
                start_timestamp: Some(8_000),
                end_timestamp: None,
                all_day: false,
                time: "09:00".into(),
                title: "Jour 6".into(),
                accent_hex: String::new(),
            },
        ];

        let ids: Vec<(&str, NaiveDate)> = upcoming_seven_days_at(&events, today, now_ts)
            .into_iter()
            .map(|(day, ev)| (ev.id.as_str(), day))
            .collect();
        assert_eq!(
            ids,
            [
                ("allday_today", today),
                ("ongoing", today),
                ("timed_today", today),
                ("edge", d(2026, 12, 30)),
            ]
        );
    }
}
