//! Sound and brightness: the mixer, the outputs, the volumes kept per
//! application, media keys and the on-screen display.

use super::*;

impl Dock {
    /// Handles the messages of this part of the program (see `update`).
    pub(super) fn handle_sound(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::ToggleMixer => {
                if let Some(popover) = &mut self.popover {
                    popover.mixer = !popover.mixer;
                    let shown = popover.mixer;
                    self.request(Request::Levels(shown));
                }
                Task::none()
            }
            Message::Toggle(toggle) => {
                match toggle {
                    Toggle::Network => self.request(Request::Network(!self.network.on)),
                    Toggle::Bluetooth => self.request(Request::Bluetooth(!self.bluetooth.on)),
                    Toggle::DoNotDisturb => {
                        self.do_not_disturb = !self.do_not_disturb;
                        return self.sync_toasts();
                    }
                    // Kept for when there is a night light: for now it only
                    // remembers its position.
                    Toggle::NightLight => self.night_light = !self.night_light,
                }
                // Simulated, the theme already changed.
                self.follow_icon_style()
            }
            Message::Volume(volume) => {
                self.audio_changed_at = Some(Instant::now());
                self.request(Request::Volume(mixer::clamp(volume)));
                if self.audio.muted && volume > 0.0 {
                    self.request(Request::Mute(false));
                }
                Task::none()
            }
            Message::SliderHover(key) => {
                self.slider_hover = key;
                Task::none()
            }
            Message::VolumeMute => {
                self.request(Request::Mute(!self.audio.muted));
                Task::none()
            }
            Message::SelectOutput(name) => {
                self.request(Request::SelectOutput(name));
                Task::none()
            }
            Message::Brightness(level) => {
                self.request(Request::Brightness(
                    level.clamp(services::MIN_BRIGHTNESS, 1.0),
                ));
                Task::none()
            }
            Message::StreamVolume(key, volume) => {
                let volume = mixer::clamp(volume);
                let line = self
                    .mixer_lines()
                    .into_iter()
                    .find(|line| line.identity.key == key);
                if let Some(line) = line {
                    self.audio_changed_at = Some(Instant::now());
                    self.request(Request::StreamVolume(line.streams, volume));
                    if self.volumes.remember(&key, volume, line.muted) {
                        self.save_volumes();
                    }
                }
                Task::none()
            }
            Message::StreamMute(key) => {
                let line = self
                    .mixer_lines()
                    .into_iter()
                    .find(|line| line.identity.key == key);
                if let Some(line) = line {
                    self.request(Request::StreamMute(line.streams, !line.muted));
                    if self.volumes.remember(&key, line.volume, !line.muted) {
                        self.save_volumes();
                    }
                }
                Task::none()
            }
            _ => Task::none(),
        }
    }

    /// The lines of the mixer.
    pub fn mixer_lines(&self) -> Vec<mixer::Line> {
        mixer::lines(&self.audio.streams, &|name| self.identify(name))
    }

    /// The audio output choices visible in the launcher selector.
    pub fn visible_sinks(&self) -> Vec<OutputChoice> {
        let mut choices: Vec<OutputChoice> = self
            .audio
            .sinks
            .iter()
            .filter(|sink| self.config.is_audio_sink_visible(&sink.name))
            .map(|sink| {
                let label = self
                    .config
                    .audio_sink_nick(&sink.name)
                    .unwrap_or(&sink.description)
                    .to_owned();
                OutputChoice {
                    name: sink.name.clone(),
                    label,
                }
            })
            .collect();
        if choices.is_empty()
            && (!self.audio.output_name.is_empty() || !self.audio.output.is_empty())
        {
            let label = self
                .config
                .audio_sink_nick(&self.audio.output_name)
                .unwrap_or(&self.audio.output)
                .to_owned();
            choices.push(OutputChoice {
                name: self.audio.output_name.clone(),
                label,
            });
        }
        choices
    }

    /// The currently active output choice.
    pub fn current_output_choice(&self) -> Option<OutputChoice> {
        let visible = self.visible_sinks();
        if let Some(found) = visible.iter().find(|c| {
            (!self.audio.output_name.is_empty() && c.name == self.audio.output_name)
                || c.label == self.audio.output
        }) {
            return Some(found.clone());
        }
        visible.into_iter().next()
    }

    pub(super) fn save_volumes(&self) {
        let path = self.options.state_dir.join("volumes.json");
        if let Err(error) = self.volumes.save(&path) {
            warn!(%error, "cannot save the volumes of applications");
        }
    }

    /// A multimedia key, forwarded by the compositor: the keys of the sound
    /// change it here, so that the mixer follows at once; the others go to
    /// the players.
    pub(super) fn media_key(&mut self, key: MediaKey) -> Task<Message> {
        match key {
            MediaKey::VolumeUp | MediaKey::VolumeDown => {
                let up = key == MediaKey::VolumeUp;
                let volume = mixer::volume_step(self.audio.volume, up);
                self.audio_changed_at = Some(Instant::now());
                self.request(Request::Volume(volume));
                if up && self.audio.muted {
                    self.request(Request::Mute(false));
                }
                self.show_osd(Reading::Volume {
                    level: volume,
                    muted: self.audio.muted,
                })
            }
            MediaKey::Mute => {
                self.request(Request::Mute(!self.audio.muted));
                self.show_osd(Reading::Volume {
                    level: self.audio.volume,
                    muted: self.audio.muted,
                })
            }
            MediaKey::MicMute => {
                self.request(Request::MicMute(!self.audio.mic_muted));
                self.show_osd(Reading::Microphone {
                    muted: self.audio.mic_muted,
                })
            }
            MediaKey::PlayPause
            | MediaKey::Pause
            | MediaKey::Next
            | MediaKey::Previous
            | MediaKey::Stop => {
                self.request(Request::Media(key));
                Task::none()
            }
        }
    }

    /// Shows the indicator of the hardware keys for a moment, on the dock's
    /// screen, never over a game.
    pub(super) fn show_osd(&mut self, reading: Reading) -> Task<Message> {
        let preferred = self.docks().first().map(|(screen, _)| *screen);
        let screens: Vec<OutputRole> = self.snapshot.screens.iter().map(|s| s.role).collect();
        let screens = if screens.is_empty() {
            vec![OutputRole::Center]
        } else {
            screens
        };
        let Some(screen) = osd::screen_for(preferred, &screens, &self.anchored_roles()) else {
            self.osd = None;
            return self.close_osd();
        };
        self.osd = Some(Osd::new(reading, screen, Instant::now()));
        if self.osd_surface.is_some_and(|(_, on)| on == screen) {
            return Task::none();
        }
        let close = self.close_osd();
        let (id, open) = surfaces::open_surface(
            SurfaceSpec {
                role: SurfaceRole::Osd {
                    width: osd::WIDTH,
                    height: osd::HEIGHT,
                    margin_bottom: osd::MARGIN,
                },
                output: self.output_for_bar(screen),
                namespace: OSD_NAMESPACE.to_owned(),
            },
            self.snapshot.theme.is_dark(),
        );
        self.osd_surface = Some((id, screen));
        close.chain(open)
    }

    pub(super) fn close_osd(&mut self) -> Task<Message> {
        match self.osd_surface.take() {
            Some((id, _)) => window::close(id),
            None => Task::none(),
        }
    }
}
