//! The audio outputs as `pactl` lists them, matched with their nicknames
//! and visibility in `config.toml`.

use super::*;

/// An audio output device known to PipeWire/PulseAudio.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioDeviceCard {
    pub name: String,
    pub description: String,
    pub nick: Option<String>,
    pub visible: bool,
    pub active: bool,
}

pub(super) fn parse_raw_sinks(json: &str, cards_json: &str) -> Vec<ParsedSink> {
    let mut sinks: Vec<ParsedSink> = coquille_ui::audio::parse_sinks(json);
    for idle in coquille_ui::audio::idle_outputs(cards_json) {
        if !sinks.iter().any(|sink| sink.name == idle.sink) {
            sinks.push(ParsedSink {
                name: idle.sink,
                description: idle.description,
            });
        }
    }
    sinks
}

/// Parses the output of `pactl -f json list sinks`, with the idle HDMI
/// outputs of `pactl -f json list cards` after them
/// (`coquille_ui::audio`), and matches them with the current settings.
#[cfg(test)]
pub fn parse_audio_sinks(
    json: &str,
    cards_json: &str,
    default_sink: Option<&str>,
    settings: &Settings,
) -> Vec<AudioDeviceCard> {
    let parsed = PactlSinks {
        sinks: parse_raw_sinks(json, cards_json),
        default_sink: default_sink.map(str::to_owned),
    };
    parsed.cards(settings)
}

/// What `pactl` says about the audio outputs, already parsed and ready to
/// match against `config.toml` settings.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PactlSinks {
    pub sinks: Vec<ParsedSink>,
    /// The name of the default sink.
    pub default_sink: Option<String>,
}

impl PactlSinks {
    /// The audio outputs matched with the settings.
    pub fn cards(&self, settings: &Settings) -> Vec<AudioDeviceCard> {
        self.sinks
            .iter()
            .map(|sink| AudioDeviceCard {
                name: sink.name.clone(),
                description: sink.description.clone(),
                nick: settings.audio_sink_nick(&sink.name).map(str::to_owned),
                visible: settings.is_audio_sink_visible(&sink.name),
                active: self
                    .default_sink
                    .as_deref()
                    .is_some_and(|def| def == sink.name),
            })
            .collect()
    }
}

/// Asks `pactl` for the audio outputs. Blocking: never call it on the UI thread.
pub fn query_audio_sinks() -> PactlSinks {
    #[cfg(windows)]
    {
        PactlSinks::default()
    }
    #[cfg(not(windows))]
    {
        use coquille_ui::audio::{answer, pactl, parse_default};
        // Each one off the UI thread, in the C locale, failures as nothing.
        let ask = |arguments: &[&str]| pactl(arguments).output().ok().and_then(answer);
        let default_sink = ask(&["-f", "json", "info"]).and_then(|info| parse_default(&info));
        let json = ask(&["-f", "json", "list", "sinks"]).unwrap_or_default();
        let cards_json = ask(&["-f", "json", "list", "cards"]).unwrap_or_default();
        PactlSinks {
            sinks: parse_raw_sinks(&json, &cards_json),
            default_sink,
        }
    }
}
