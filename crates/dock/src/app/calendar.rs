//! Loads and caches events for the sidebar calendar and refreshes service tokens.

use super::*;

impl Dock {
    pub(super) fn handle_calendar(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::CalendarEventsLoaded(seq, from, to, result) => {
                if seq != self.events_fetch_seq {
                    return Task::none();
                }
                self.events_fetching = false;
                match result {
                    Ok(items) => {
                        self.calendar_events = items;
                        self.calendar_status = CalendarStatus::Ready;
                        self.calendar_fetched_range = Some((from, to));
                    }
                    Err(error) => {
                        warn!(?error, "failed to load calendar events");
                        if matches!(error, EventsError::Unauthorized | EventsError::Forbidden) {
                            self.calendar_events.clear();
                            self.calendar_fetched_range = None;
                            self.calendar_extra_month = None;
                        }
                        self.calendar_status =
                            CalendarStatus::Error(error.user_message().to_owned());
                    }
                }
                Task::none()
            }
            Message::CalendarMonthLoaded(seq, month, result) => {
                if seq != self.calendar_extra_fetch_seq {
                    return Task::none();
                }
                self.calendar_extra_fetching = None;
                match result {
                    Ok(items) => {
                        self.calendar_extra_month = Some((month, items));
                    }
                    Err(error) => {
                        warn!(?error, %month, "failed to load calendar month events");
                        if matches!(error, EventsError::Unauthorized | EventsError::Forbidden) {
                            self.calendar_events.clear();
                            self.calendar_fetched_range = None;
                            self.calendar_extra_month = None;
                            self.calendar_status =
                                CalendarStatus::Error(error.user_message().to_owned());
                        }
                    }
                }
                Task::none()
            }
            Message::TokensLoaded(tokens) => {
                if !self.options.is_real(Backend::Compositor) {
                    return Task::none();
                }
                let calendar_token_changed = tokens.tasks != self.config.tasks_token;
                self.config.tasks_token = tokens.tasks.clone();
                self.config.foundry_token = tokens.foundry.clone();
                if calendar_token_changed {
                    self.reset_calendar_events_for_config()
                } else {
                    if self.config.tasks_token.is_none()
                        && self.calendar_status == CalendarStatus::Loading
                    {
                        self.calendar_status = CalendarStatus::MissingToken;
                    }
                    Task::none()
                }
            }
            _ => Task::none(),
        }
    }

    pub(super) fn load_tokens(&self, legacy: coquille_ui::secrets::Tokens) -> Task<Message> {
        let config_path = self.options.config.clone();
        Task::perform(
            coquille_ui::secrets::load_and_migrate(config_path, legacy),
            Message::TokensLoaded,
        )
    }

    fn reset_calendar_events_for_config(&mut self) -> Task<Message> {
        self.events_fetch_seq += 1;
        self.calendar_extra_fetch_seq += 1;
        self.events_fetching = false;
        self.last_events_fetch = None;
        self.calendar_fetched_range = None;
        self.calendar_extra_month = None;
        self.calendar_extra_fetching = None;
        if !self.options.is_real(Backend::Compositor) && self.config.tasks_token.is_none() {
            return Task::none();
        }
        self.calendar_events.clear();
        if self.config.tasks_token.is_some() {
            self.calendar_status = CalendarStatus::Loading;
            if self.should_poll_calendar() {
                let mut tasks = vec![self.fetch_calendar_events()];
                if let Some(popover) = self
                    .popover
                    .as_ref()
                    .filter(|p| p.kind == PopoverKind::Calendar)
                {
                    let baseline =
                        crate::model::calendar::baseline_fetch_range(self.now.date_naive());
                    let wanted = crate::model::calendar::month_grid_bounds(popover.month);
                    if !crate::model::calendar::range_covers(baseline, wanted) {
                        tasks.push(self.ensure_calendar_month_loaded(popover.month));
                    }
                }
                return Task::batch(tasks);
            }
        } else {
            self.calendar_status = CalendarStatus::MissingToken;
        }
        Task::none()
    }

    pub(super) fn should_poll_calendar(&self) -> bool {
        !self.any_anchored()
            && self
                .popover
                .as_ref()
                .is_some_and(|p| p.kind == PopoverKind::Calendar)
    }

    pub(super) fn poll_calendar(&mut self, interval: Duration) -> Task<Message> {
        if !self.should_poll_calendar() {
            return Task::none();
        }
        let month = self.popover.as_ref().map(|p| p.month);
        let baseline = self.fetch_calendar_events_if_due(interval);
        let extra = month.map_or_else(Task::none, |month| self.ensure_calendar_month_loaded(month));
        Task::batch([baseline, extra])
    }

    fn fetch_calendar_events_if_due(&mut self, interval: Duration) -> Task<Message> {
        if self.config.tasks_token.is_none() || self.events_fetching {
            return Task::none();
        }
        let needed = crate::model::calendar::baseline_fetch_range(self.now.date_naive());
        let range_stale = !self
            .calendar_fetched_range
            .is_some_and(|r| crate::model::calendar::range_covers(r, needed));
        let due = range_stale
            || self
                .last_events_fetch
                .is_none_or(|last| last.elapsed() >= interval);
        if due {
            self.fetch_calendar_events()
        } else {
            Task::none()
        }
    }

    fn fetch_calendar_events(&mut self) -> Task<Message> {
        if !self.options.is_real(Backend::Compositor) {
            return Task::none();
        }
        let Some(token) = self.config.tasks_token.clone() else {
            self.calendar_status = CalendarStatus::MissingToken;
            return Task::none();
        };
        let (from, to) = crate::model::calendar::baseline_fetch_range(self.now.date_naive());
        self.events_fetch_seq += 1;
        let seq = self.events_fetch_seq;
        self.events_fetching = true;
        self.last_events_fetch = Some(Instant::now());
        if self.calendar_events.is_empty() {
            self.calendar_status = CalendarStatus::Loading;
        }
        Task::perform(
            async move {
                match tokio::task::spawn_blocking(move || events::fetch(&token, from, to)).await {
                    Ok(result) => result,
                    Err(error) => Err(EventsError::Failed(error.to_string())),
                }
            },
            move |result| Message::CalendarEventsLoaded(seq, from, to, result),
        )
    }

    pub(super) fn ensure_calendar_month_loaded(&mut self, month: NaiveDate) -> Task<Message> {
        if !self.options.is_real(Backend::Compositor) || self.any_anchored() {
            return Task::none();
        }
        let Some(token) = self.config.tasks_token.clone() else {
            return Task::none();
        };
        let month = crate::model::calendar::month_start(month);
        let (grid_start, grid_end) = crate::model::calendar::month_grid_bounds(month);
        if self
            .calendar_fetched_range
            .is_some_and(|r| crate::model::calendar::range_covers(r, (grid_start, grid_end)))
            || self.events_fetching
                && crate::model::calendar::range_covers(
                    crate::model::calendar::baseline_fetch_range(self.now.date_naive()),
                    (grid_start, grid_end),
                )
            || self
                .calendar_extra_month
                .as_ref()
                .is_some_and(|(m, _)| *m == month)
            || self.calendar_extra_fetching == Some(month)
        {
            return Task::none();
        }
        self.calendar_extra_fetch_seq += 1;
        let seq = self.calendar_extra_fetch_seq;
        self.calendar_extra_fetching = Some(month);
        Task::perform(
            async move {
                match tokio::task::spawn_blocking(move || {
                    events::fetch(&token, grid_start, grid_end)
                })
                .await
                {
                    Ok(result) => result,
                    Err(error) => Err(EventsError::Failed(error.to_string())),
                }
            },
            move |result| Message::CalendarMonthLoaded(seq, month, result),
        )
    }
}
