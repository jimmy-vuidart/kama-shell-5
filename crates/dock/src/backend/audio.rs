//! Sound, through the PulseAudio interface of PipeWire: the volume of the
//! output, one stream per application playing, and how loud each one is
//! while the mixer is open.
//!
//! Everything goes through `pactl` and `parec`, which PipeWire ships for
//! that purpose: no library to link, nothing to keep in step with the
//! server. On Windows, `subscription()` delegates to `audio_win` (Core Audio).

#![cfg_attr(windows, allow(dead_code, unused_imports))]

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::io::ErrorKind;
use std::process::Stdio;
use std::time::Duration;

use iced::Subscription;
use iced::futures::channel::mpsc::Sender;
use iced::futures::{SinkExt, Stream as FutureStream};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};
use tracing::{debug, info, warn};

use coquille_ipc::MediaKey;

use super::{Audio, AudioSink, Backend, Request, Update};
use crate::model::mixer::Stream;

/// The loudest a PulseAudio volume goes without amplification.
const FULL: f64 = 65536.0;

/// The volume of an object of `pactl`: the loudest of its channels, from 0
/// to 1.
fn volume_of(object: &Value) -> f32 {
    let channels = object["volume"].as_object();
    let loudest = channels
        .into_iter()
        .flat_map(|channels| channels.values())
        .filter_map(|channel| channel["value"].as_f64())
        .fold(0.0, f64::max);
    (loudest / FULL).clamp(0.0, 1.0) as f32
}

/// The streams of `pactl -f json list sink-inputs`, without those nobody
/// listens to (the speech synthesizer keeps one open at all times).
pub fn parse_streams(json: &str) -> Vec<Stream> {
    let inputs: Vec<Value> = serde_json::from_str(json).unwrap_or_default();
    let stream = |input: &Value| {
        let property = |name: &str| input["properties"][name].as_str().unwrap_or_default();
        let program = property("application.process.binary");
        let name = property("application.name");
        if program.starts_with("sd_") || name.starts_with("speech-dispatcher") {
            return None;
        }
        let app = if program.is_empty() { name } else { program };
        // What plays is worth showing only when it says more than "audio".
        let media = property("media.name");
        let vague = ["playback", "audio stream", "audiostream"];
        let media = if vague.contains(&media.to_lowercase().as_str()) {
            ""
        } else {
            media
        };
        Some(Stream {
            id: u32::try_from(input["index"].as_u64()?).ok()?,
            app: app.to_owned(),
            media: media.to_owned(),
            volume: volume_of(input),
            muted: input["mute"].as_bool().unwrap_or(false),
            paused: input["corked"].as_bool().unwrap_or(false),
        })
    };
    inputs.iter().filter_map(stream).collect()
}

/// The output named `default` in `pactl -f json list sinks`: its name for
/// the user, its volume, whether it is muted.
pub fn parse_output(json: &str, default: &str) -> Option<(String, f32, bool)> {
    let sinks: Vec<Value> = serde_json::from_str(json).ok()?;
    let sink = sinks
        .iter()
        .find(|sink| sink["name"].as_str() == Some(default))?;
    let described = sink["description"]
        .as_str()
        .filter(|text| !text.is_empty() && *text != "(null)");
    let nick = sink["properties"]["node.nick"].as_str();
    let name = described.or(nick).unwrap_or(default);
    Some((
        name.to_owned(),
        volume_of(sink),
        sink["mute"].as_bool().unwrap_or(false),
    ))
}

/// The name of the default output in `pactl -f json info`.
pub fn parse_default(json: &str) -> Option<String> {
    let info: Value = serde_json::from_str(json).ok()?;
    info["default_sink_name"].as_str().map(str::to_owned)
}

/// The available output sinks in `pactl -f json list sinks`.
pub fn parse_sinks(json: &str) -> Vec<AudioSink> {
    let sinks: Vec<Value> = serde_json::from_str(json).unwrap_or_default();
    sinks
        .into_iter()
        .filter_map(|sink| {
            let name = sink["name"].as_str()?.to_owned();
            let described = sink["description"]
                .as_str()
                .filter(|text| !text.is_empty() && *text != "(null)");
            let nick = sink["properties"]["node.nick"].as_str();
            let description = described.or(nick).unwrap_or(&name).to_owned();
            Some(AudioSink { name, description })
        })
        .collect()
}

/// How loud a piece of sound is: the peak of its samples (16 bits, little
/// endian), from 0 to 1.
pub fn peak(samples: &[u8]) -> f32 {
    let loudest = samples
        .as_chunks::<2>()
        .0
        .iter()
        .map(|sample| i16::from_le_bytes([sample[0], sample[1]]).unsigned_abs())
        .max()
        .unwrap_or(0);
    f32::from(loudest) / f32::from(i16::MAX.unsigned_abs())
}

/// A volume as `pactl` takes it.
fn percent(volume: f32) -> String {
    format!("{}%", (volume.clamp(0.0, 1.0) * 100.0).round() as u32)
}

async fn pactl(arguments: &[&str]) -> Option<String> {
    let output = Command::new("pactl")
        .env("LC_ALL", "C")
        .args(arguments)
        .stderr(Stdio::null())
        .output()
        .await
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Whether `pactl get-source-mute` says the source is muted.
pub fn parse_source_mute(answer: &str) -> bool {
    answer
        .split_once(':')
        .is_some_and(|(_, value)| value.trim() == "yes")
}

/// What `playerctl` is told for a multimedia key; `None` for the keys of
/// the sound, which are not the players'.
pub fn playerctl_verb(key: MediaKey) -> Option<&'static str> {
    Some(match key {
        MediaKey::PlayPause => "play-pause",
        MediaKey::Pause => "pause",
        MediaKey::Next => "next",
        MediaKey::Previous => "previous",
        MediaKey::Stop => "stop",
        MediaKey::VolumeUp | MediaKey::VolumeDown | MediaKey::Mute | MediaKey::MicMute => {
            return None;
        }
    })
}

/// Tells the players (MPRIS) by `playerctl`; without it, nothing happens.
async fn playerctl(verb: &str) {
    let status = Command::new("playerctl")
        .arg(verb)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await;
    if let Err(error) = status {
        debug!(%error, "playerctl is not there: the media keys do nothing");
    }
}

/// Reads the whole state of the audio server.
async fn read() -> Option<Audio> {
    let default = parse_default(&pactl(&["-f", "json", "info"]).await?)?;
    let sinks_json = pactl(&["-f", "json", "list", "sinks"]).await?;
    let (output, volume, muted) = parse_output(&sinks_json, &default)?;
    let mut sinks = parse_sinks(&sinks_json);
    // The other HDMI outputs of a graphics card, reached by switching its
    // profile.
    if let Some(cards) = pactl(&["-f", "json", "list", "cards"]).await {
        let idle = coquille_ui::audio::idle_outputs(&cards);
        sinks.extend(
            idle.into_iter()
                .filter(|output| !sinks.iter().any(|sink| sink.name == output.sink))
                .map(|output| AudioSink {
                    name: output.sink,
                    description: output.description,
                })
                .collect::<Vec<_>>(),
        );
    }
    let inputs = pactl(&["-f", "json", "list", "sink-inputs"]).await?;
    let mic_muted = pactl(&["get-source-mute", "@DEFAULT_SOURCE@"])
        .await
        .is_some_and(|answer| parse_source_mute(&answer));
    Some(Audio {
        output,
        output_name: default,
        volume,
        muted,
        mic_muted,
        streams: parse_streams(&inputs),
        sinks,
    })
}

async fn apply(request: Request) {
    let flag = |on: bool| if on { "1" } else { "0" };
    match request {
        Request::Volume(volume) => {
            pactl(&["set-sink-volume", "@DEFAULT_SINK@", &percent(volume)]).await;
        }
        Request::Mute(muted) => {
            pactl(&["set-sink-mute", "@DEFAULT_SINK@", flag(muted)]).await;
        }
        Request::SelectOutput(name) => select_output(&name).await,
        Request::MicMute(muted) => {
            pactl(&["set-source-mute", "@DEFAULT_SOURCE@", flag(muted)]).await;
        }
        Request::Media(key) => {
            if let Some(verb) = playerctl_verb(key) {
                playerctl(verb).await;
            }
        }
        Request::StreamVolume(ids, volume) => {
            for id in ids {
                pactl(&["set-sink-input-volume", &id.to_string(), &percent(volume)]).await;
            }
        }
        Request::StreamMute(ids, muted) => {
            for id in ids {
                pactl(&["set-sink-input-mute", &id.to_string(), flag(muted)]).await;
            }
        }
        _ => {}
    }
}

/// Makes `name` the output: when it is an idle output of a card, its
/// profile first, then once its sink is there.
async fn select_output(name: &str) {
    let cards = pactl(&["-f", "json", "list", "cards"])
        .await
        .unwrap_or_default();
    let idle = coquille_ui::audio::idle_outputs(&cards);
    if let Some(output) = idle.iter().find(|output| output.sink == name) {
        pactl(&["set-card-profile", &output.card, &output.profile]).await;
        // PipeWire makes the sink a moment later.
        for _ in 0..20 {
            let sinks = pactl(&["-f", "json", "list", "sinks"])
                .await
                .unwrap_or_default();
            if parse_sinks(&sinks).iter().any(|sink| sink.name == name) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
    pactl(&["set-default-sink", name]).await;
}

/// Listens to one stream, to tell how loud it is. The sound is read at a
/// low rate and thrown away: only its peak matters.
fn listen(id: u32, levels: UnboundedSender<(u32, f32)>) -> Option<Child> {
    let mut child = Command::new("parec")
        .args(["--raw", "--format=s16le", "--rate=4000", "--channels=1"])
        .args(["--latency-msec=60", "--client-name=coquille-dock"])
        .arg(format!("--monitor-stream={id}"))
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .ok()?;
    let mut sound = child.stdout.take()?;
    tokio::spawn(async move {
        let mut samples = [0_u8; 512];
        let mut carry = 0usize;
        while let Ok(count) = sound.read(&mut samples[carry..]).await {
            if count == 0 {
                break;
            }
            let total = carry + count;
            let even = total & !1;
            if even > 0 && levels.send((id, peak(&samples[..even]))).is_err() {
                break;
            }
            if total & 1 == 1 {
                samples[0] = samples[even];
                carry = 1;
            } else {
                carry = 0;
            }
        }
    });
    Some(child)
}

/// Coalesces queued audio requests so dragging a slider only applies the latest
/// value per target while preserving distinct actions.
fn coalesce_requests(requests: impl IntoIterator<Item = Request>) -> Vec<Request> {
    let mut coalesced: Vec<Request> = Vec::new();
    for request in requests {
        match &request {
            Request::Volume(_) => {
                coalesced.retain(|prev| !matches!(prev, Request::Volume(_)));
            }
            Request::Mute(_) => {
                coalesced.retain(|prev| !matches!(prev, Request::Mute(_)));
            }
            Request::MicMute(_) => {
                coalesced.retain(|prev| !matches!(prev, Request::MicMute(_)));
            }
            Request::SelectOutput(_) => {
                coalesced.retain(|prev| !matches!(prev, Request::SelectOutput(_)));
            }
            Request::StreamVolume(ids, _) => {
                coalesced.retain(
                    |prev| !matches!(prev, Request::StreamVolume(prev_ids, _) if prev_ids == ids),
                );
            }
            Request::StreamMute(ids, _) => {
                coalesced.retain(
                    |prev| !matches!(prev, Request::StreamMute(prev_ids, _) if prev_ids == ids),
                );
            }
            Request::Levels(_) => {
                coalesced.retain(|prev| !matches!(prev, Request::Levels(_)));
            }
            _ => {}
        }
        coalesced.push(request);
    }
    coalesced
}

#[cfg(windows)]
pub fn subscription() -> Subscription<Update> {
    super::audio_win::subscription()
}

#[cfg(not(windows))]
pub fn subscription() -> Subscription<Update> {
    Subscription::run(service)
}

fn service() -> impl FutureStream<Item = Update> {
    iced::stream::channel(64, async move |mut output: Sender<Update>| {
        let (requests, mut asked) = unbounded_channel::<Request>();
        let _ = output.send(Update::Link(Backend::Audio, requests)).await;
        let (level_sender, mut heard) = unbounded_channel::<(u32, f32)>();

        let mut listeners: HashMap<u32, Child> = HashMap::new();
        let mut listening = false;
        let mut levels: HashMap<u32, f32> = HashMap::new();
        let mut state = Audio::default();
        let mut disconnected = false;
        let mut pace = tokio::time::interval(Duration::from_millis(80));
        pace.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

        let drop_listeners = |listeners: &mut HashMap<u32, Child>,
                              levels: &mut HashMap<u32, f32>| {
            for (_, mut child) in listeners.drain() {
                let _ = child.start_kill();
                let _ = child.try_wait();
            }
            levels.clear();
        };

        'connect: loop {
            // What the server says changed; the dock then reads everything
            // again, which is cheap and never out of step.
            let mut events = match Command::new("pactl")
                .env("LC_ALL", "C")
                .arg("subscribe")
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .kill_on_drop(true)
                .spawn()
            {
                Ok(child) => child,
                Err(error) if error.kind() == ErrorKind::NotFound => {
                    warn!("pactl is not there: no sound in the dock");
                    return;
                }
                Err(error) => {
                    if !disconnected {
                        warn!(%error, "cannot reach the audio server, retrying");
                        disconnected = true;
                    }
                    drop_listeners(&mut listeners, &mut levels);
                    tokio::select! {
                        () = tokio::time::sleep(Duration::from_secs(1)) => {}
                        request = asked.recv() => match request {
                            Some(Request::Levels(on)) => listening = on,
                            Some(other) => apply(other).await,
                            None => return,
                        }
                    }
                    continue 'connect;
                }
            };
            let Some(stdout) = events.stdout.take() else {
                let _ = events.start_kill();
                let _ = events.wait().await;
                tokio::time::sleep(Duration::from_secs(1)).await;
                continue 'connect;
            };
            let mut changes = BufReader::new(stdout).lines();
            let mut stale = true;
            loop {
                if stale && asked.is_empty() {
                    stale = false;
                    match read().await {
                        Some(audio) => {
                            if disconnected {
                                info!("the audio server is back");
                                disconnected = false;
                            }
                            // A newer slider move arrived while `pactl` was reading:
                            // skip publishing the stale snapshot and handle it first.
                            if !asked.is_empty() {
                                stale = true;
                                continue;
                            }
                            // One listener per stream while the mixer shows; reap exited children.
                            let ids: Vec<u32> =
                                audio.streams.iter().map(|stream| stream.id).collect();
                            listeners.retain(|id, child| {
                                if !ids.contains(id) {
                                    let _ = child.start_kill();
                                    let _ = child.try_wait();
                                    return false;
                                }
                                let _ = child.try_wait();
                                true
                            });
                            levels.retain(|id, _| ids.contains(id));
                            for id in ids.into_iter().filter(|_| listening) {
                                if let Entry::Vacant(place) = listeners.entry(id)
                                    && let Some(child) = listen(id, level_sender.clone())
                                {
                                    place.insert(child);
                                }
                            }
                            if audio != state {
                                state = audio.clone();
                                let _ = output.send(Update::Audio(audio)).await;
                            }
                        }
                        None => debug!("the audio server does not answer"),
                    }
                }
                tokio::select! {
                    biased;
                    request = asked.recv() => {
                        let Some(first) = request else {
                            drop_listeners(&mut listeners, &mut levels);
                            return;
                        };
                        // While a slider moves, let a short batch gather so intermediate
                        // steps collapse into the latest value before spawning `pactl`.
                        if matches!(first, Request::Volume(_) | Request::StreamVolume(..)) {
                            tokio::time::sleep(Duration::from_millis(30)).await;
                        }
                        let batch = coalesce_requests(
                            std::iter::once(first)
                                .chain(std::iter::from_fn(|| asked.try_recv().ok())),
                        );
                        for request in batch {
                            match request {
                                Request::Levels(on) => {
                                    listening = on;
                                    if !on {
                                        drop_listeners(&mut listeners, &mut levels);
                                    }
                                    stale = true;
                                }
                                other => {
                                    apply(other).await;
                                    stale = true;
                                }
                            }
                        }
                    }
                    Some((id, level)) = heard.recv() => {
                        // The loudest moment since the levels were last sent.
                        let known = levels.entry(id).or_insert(0.0);
                        *known = known.max(level);
                    }
                    _ = pace.tick(), if listening && !levels.is_empty() => {
                        let now: Vec<(u32, f32)> = levels.drain().collect();
                        let _ = output.send(Update::Levels(now)).await;
                    }
                    change = changes.next_line() => match change {
                        Ok(Some(line)) => {
                            let about = ["sink", "source", "server", "card"];
                            stale = about.iter().any(|kind| line.contains(kind));
                        }
                        _ => {
                            if !disconnected {
                                warn!("the audio server hung up, reconnecting");
                                disconnected = true;
                            }
                            let _ = events.start_kill();
                            let _ = events.wait().await;
                            drop_listeners(&mut listeners, &mut levels);
                            tokio::select! {
                                () = tokio::time::sleep(Duration::from_secs(1)) => continue 'connect,
                                request = asked.recv() => match request {
                                    Some(Request::Levels(on)) => listening = on,
                                    Some(other) => apply(other).await,
                                    None => return,
                                }
                            }
                        }
                    },
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mute_of_the_microphone_is_read_from_pactl() {
        assert!(parse_source_mute("Mute: yes\n"));
        assert!(!parse_source_mute("Mute: no\n"));
        assert!(!parse_source_mute(""));
    }

    #[test]
    fn the_players_get_the_playback_keys_only() {
        assert_eq!(playerctl_verb(MediaKey::PlayPause), Some("play-pause"));
        assert_eq!(playerctl_verb(MediaKey::Pause), Some("pause"));
        assert_eq!(playerctl_verb(MediaKey::Next), Some("next"));
        assert_eq!(playerctl_verb(MediaKey::Previous), Some("previous"));
        assert_eq!(playerctl_verb(MediaKey::Stop), Some("stop"));
        assert_eq!(playerctl_verb(MediaKey::VolumeUp), None);
        assert_eq!(playerctl_verb(MediaKey::MicMute), None);
    }

    #[test]
    fn only_the_last_microphone_mute_is_applied() {
        let batch = coalesce_requests([Request::MicMute(true), Request::MicMute(false)]);
        assert!(matches!(batch.as_slice(), [Request::MicMute(false)]));
    }

    const INPUTS: &str = r#"[
      {"index": 178, "mute": false, "corked": false,
       "volume": {"mono": {"value": 65536, "value_percent": "100%"}},
       "properties": {"application.name": "speech-dispatcher-dummy",
                      "application.process.binary": "sd_dummy", "media.name": "playback"}},
      {"index": 201, "mute": false, "corked": true,
       "volume": {"front-left": {"value": 26214}, "front-right": {"value": 32768}},
       "properties": {"application.name": "Firefox",
                      "application.process.binary": "firefox", "media.name": "Guide du raid"}},
      {"index": 205, "mute": true, "corked": false,
       "volume": {"front-left": {"value": 98304}},
       "properties": {"application.name": "mpv Media Player", "media.name": "Playback"}}
    ]"#;

    const SINKS: &str = r#"[
      {"index": 54, "name": "usb-card", "description": "(null)", "mute": true,
       "volume": {"front-left": {"value": 27111}},
       "properties": {"node.nick": "Razer USB Sound Card"}},
      {"index": 253, "name": "hdmi", "description": "Écran Dell", "mute": false,
       "volume": {"front-left": {"value": 36045}, "front-right": {"value": 36045}}}
    ]"#;

    #[test]
    fn streams_are_read_with_their_application_and_volume() {
        let streams = parse_streams(INPUTS);

        assert_eq!(streams.len(), 2);
        assert_eq!(streams[0].id, 201);
        assert_eq!(streams[0].app, "firefox");
        assert_eq!(streams[0].media, "Guide du raid");
        assert!((streams[0].volume - 0.5).abs() < 0.001);
        assert!(streams[0].paused && !streams[0].muted);
    }

    #[test]
    fn a_stream_without_program_goes_by_the_name_of_its_application() {
        let streams = parse_streams(INPUTS);

        assert_eq!(streams[1].app, "mpv Media Player");
        assert_eq!(streams[1].media, "");
        assert!(streams[1].muted);
    }

    #[test]
    fn an_amplified_stream_shows_as_full() {
        let streams = parse_streams(INPUTS);

        assert!((streams[1].volume - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn the_speech_synthesizer_is_not_an_application_playing() {
        assert!(parse_streams(INPUTS).iter().all(|stream| stream.id != 178));
    }

    #[test]
    fn what_is_not_a_list_of_streams_gives_none() {
        assert!(parse_streams("").is_empty());
        assert!(parse_streams("{\"error\": true}").is_empty());
        assert!(parse_streams("[{\"mute\": false}]").is_empty());
    }

    #[test]
    fn the_default_output_is_found_by_its_name() {
        let (name, volume, muted) = parse_output(SINKS, "hdmi").unwrap();

        assert_eq!(name, "Écran Dell");
        assert!((volume - 0.55).abs() < 0.001);
        assert!(!muted);
    }

    #[test]
    fn an_output_without_description_goes_by_its_nickname() {
        let (name, _, muted) = parse_output(SINKS, "usb-card").unwrap();

        assert_eq!(name, "Razer USB Sound Card");
        assert!(muted);
        assert_eq!(parse_output(SINKS, "elsewhere"), None);
    }

    #[test]
    fn the_name_of_the_default_output_is_read() {
        let info =
            r#"{"server_name": "PulseAudio (on PipeWire 1.6.9)", "default_sink_name": "hdmi"}"#;

        assert_eq!(parse_default(info).as_deref(), Some("hdmi"));
        assert_eq!(parse_default("{}"), None);
    }

    #[test]
    fn the_peak_of_a_sound_is_its_loudest_sample() {
        let quiet = 100_i16.to_le_bytes();
        let loud = (-16384_i16).to_le_bytes();
        let samples = [quiet, loud, quiet].concat();

        assert!((peak(&samples) - 0.5).abs() < 0.001);
        assert!(peak(&[]).abs() < f32::EPSILON);
        assert!((peak(&i16::MIN.to_le_bytes()) - 1.0).abs() < 0.001);
    }

    #[test]
    fn volumes_are_given_to_pactl_as_percentages() {
        assert_eq!(percent(0.554), "55%");
        assert_eq!(percent(1.7), "100%");
        assert_eq!(percent(-1.0), "0%");
    }

    #[test]
    fn all_sinks_are_parsed_with_their_names_and_descriptions() {
        let sinks = parse_sinks(SINKS);
        assert_eq!(sinks.len(), 2);
        assert_eq!(sinks[0].name, "usb-card");
        assert_eq!(sinks[0].description, "Razer USB Sound Card");
        assert_eq!(sinks[1].name, "hdmi");
        assert_eq!(sinks[1].description, "Écran Dell");
    }

    #[test]
    fn queued_volume_requests_collapse_to_the_latest_while_keeping_other_actions() {
        let coalesced = coalesce_requests([
            Request::Volume(0.9),
            Request::Volume(0.7),
            Request::Mute(false),
            Request::StreamVolume(vec![12], 0.3),
            Request::StreamVolume(vec![15], 0.8),
            Request::StreamVolume(vec![12], 0.5),
            Request::Volume(0.4),
        ]);
        assert_eq!(coalesced.len(), 4);
        assert!(matches!(coalesced[0], Request::Mute(false)));
        assert!(matches!(
            &coalesced[1],
            Request::StreamVolume(ids, v) if ids == &[15] && (*v - 0.8).abs() < f32::EPSILON
        ));
        assert!(matches!(
            &coalesced[2],
            Request::StreamVolume(ids, v) if ids == &[12] && (*v - 0.5).abs() < f32::EPSILON
        ));
        assert!(matches!(
            coalesced[3],
            Request::Volume(v) if (v - 0.4).abs() < f32::EPSILON
        ));
    }
}
