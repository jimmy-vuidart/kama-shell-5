//! Windows Core Audio backend: default output/mic volume, per-application
//! mixer sessions (`IAudioSessionManager2`), and real-time peak meters
//! (`IAudioMeterInformation`) on a dedicated MTA COM thread.

#![cfg(windows)]

use std::collections::HashMap;
use std::path::Path;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use iced::Subscription;
use iced::futures::channel::mpsc::Sender;
use iced::futures::{SinkExt, Stream as FutureStream};
use tokio::sync::mpsc::unbounded_channel;
use tracing::{debug, info, warn};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Media::Audio::Endpoints::{IAudioEndpointVolume, IAudioMeterInformation};
use windows::Win32::Media::Audio::{
    AudioSessionStateActive, AudioSessionStateInactive, DEVICE_STATE_ACTIVE, IAudioSessionControl2,
    IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator,
    eCapture, eMultimedia, eRender,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize, STGM_READ,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::core::{GUID, Interface, PWSTR};

use super::{Audio, AudioSink, Backend, Request, Update};
use crate::model::mixer::Stream;

const POLL_IDLE: Duration = Duration::from_millis(500);
const POLL_METERS: Duration = Duration::from_millis(65);

pub fn subscription() -> Subscription<Update> {
    Subscription::run(service)
}

fn service() -> impl FutureStream<Item = Update> {
    iced::stream::channel(16, async move |mut output: Sender<Update>| {
        let (req_tx, mut req_rx) = unbounded_channel::<Request>();
        let (worker_req_tx, worker_req_rx) = mpsc::channel::<Request>();
        let (update_tx, mut update_rx) = tokio::sync::mpsc::unbounded_channel::<Update>();

        let _ = output.send(Update::Link(Backend::Audio, req_tx)).await;

        let spawned = thread::Builder::new()
            .name("coquille-win-audio".to_owned())
            .spawn(move || audio_worker(worker_req_rx, update_tx));
        if let Err(err) = spawned {
            warn!(error = %err, "Failed to spawn Windows Core Audio thread");
            return;
        }

        loop {
            tokio::select! {
                req = req_rx.recv() => {
                    let Some(req) = req else {
                        break;
                    };
                    if worker_req_tx.send(req).is_err() {
                        break;
                    }
                }
                upd = update_rx.recv() => {
                    let Some(upd) = upd else {
                        break;
                    };
                    if output.send(upd).await.is_err() {
                        break;
                    }
                }
            }
        }
    })
}

struct MtaGuard(bool);

impl MtaGuard {
    fn new() -> Self {
        // SAFETY: Initializes COM MTA on this dedicated worker thread.
        #[allow(unsafe_code)]
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        Self(hr.is_ok())
    }
}

impl Drop for MtaGuard {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: Matches `CoInitializeEx` on this worker thread.
            #[allow(unsafe_code)]
            unsafe {
                CoUninitialize();
            }
        }
    }
}

fn audio_worker(
    requests: mpsc::Receiver<Request>,
    updates: tokio::sync::mpsc::UnboundedSender<Update>,
) {
    let _com = MtaGuard::new();
    // SAFETY: Creates the standard Windows `MMDeviceEnumerator` COM object.
    #[allow(unsafe_code)]
    let enumerator: IMMDeviceEnumerator =
        match unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) } {
            Ok(e) => e,
            Err(err) => {
                warn!(error = %err, "CoCreateInstance(MMDeviceEnumerator) failed");
                return;
            }
        };

    info!("Windows Core Audio backend started");
    let mut want_levels = false;
    let mut last_audio: Option<Audio> = None;
    let mut last_full_poll = Instant::now() - POLL_IDLE;

    loop {
        let timeout = if want_levels { POLL_METERS } else { POLL_IDLE };
        let mut need_refresh = false;

        match requests.recv_timeout(timeout) {
            Ok(req) => {
                handle_request(&enumerator, req, &mut want_levels);
                need_refresh = true;
                while let Ok(more) = requests.try_recv() {
                    handle_request(&enumerator, more, &mut want_levels);
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }

        let now = Instant::now();
        if need_refresh || now.duration_since(last_full_poll) >= POLL_IDLE {
            last_full_poll = now;
            let audio = snapshot_audio(&enumerator);
            if last_audio.as_ref() != Some(&audio) {
                last_audio = Some(audio.clone());
                if updates.send(Update::Audio(audio)).is_err() {
                    break;
                }
            }
        }

        if want_levels {
            let levels = sample_levels(&enumerator);
            if updates.send(Update::Levels(levels)).is_err() {
                break;
            }
        }
    }
}

fn handle_request(enumerator: &IMMDeviceEnumerator, req: Request, want_levels: &mut bool) {
    match req {
        Request::Volume(v) => {
            if let Some(ep) = default_endpoint_volume(enumerator, eRender) {
                // SAFETY: Valid COM pointer on MTA thread.
                #[allow(unsafe_code)]
                unsafe {
                    let _ = ep.SetMasterVolumeLevelScalar(v.clamp(0.0, 1.0), &GUID::zeroed());
                }
            }
        }
        Request::Mute(m) => {
            if let Some(ep) = default_endpoint_volume(enumerator, eRender) {
                // SAFETY: Valid COM pointer on MTA thread.
                #[allow(unsafe_code)]
                unsafe {
                    let _ = ep.SetMute(m, &GUID::zeroed());
                }
            }
        }
        Request::MicMute(m) => {
            if let Some(ep) = default_endpoint_volume(enumerator, eCapture) {
                // SAFETY: Valid COM pointer on MTA thread.
                #[allow(unsafe_code)]
                unsafe {
                    let _ = ep.SetMute(m, &GUID::zeroed());
                }
            }
        }
        Request::StreamVolume(ids, v) => {
            for_matching_sessions(enumerator, &ids, |vol| {
                // SAFETY: Valid COM pointer on MTA thread.
                #[allow(unsafe_code)]
                unsafe {
                    let _ = vol.SetMasterVolume(v.clamp(0.0, 1.0), &GUID::zeroed());
                }
            });
        }
        Request::StreamMute(ids, m) => {
            for_matching_sessions(enumerator, &ids, |vol| {
                // SAFETY: Valid COM pointer on MTA thread.
                #[allow(unsafe_code)]
                unsafe {
                    let _ = vol.SetMute(m, &GUID::zeroed());
                }
            });
        }
        Request::Levels(on) => {
            *want_levels = on;
        }
        Request::SelectOutput(_) => {
            // Changing the default audio endpoint has no public Win32 API: open Windows Sound settings.
            if let Err(err) = coquille_apps::open_url("ms-settings:sound") {
                debug!(error = %err, "Could not open ms-settings:sound");
            }
        }
        _ => {}
    }
}

fn default_endpoint_volume(
    enumerator: &IMMDeviceEnumerator,
    flow: windows::Win32::Media::Audio::EDataFlow,
) -> Option<IAudioEndpointVolume> {
    // SAFETY: Standard Core Audio default endpoint activation.
    #[allow(unsafe_code)]
    unsafe {
        let device = enumerator.GetDefaultAudioEndpoint(flow, eMultimedia).ok()?;
        device
            .Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None)
            .ok()
    }
}

fn snapshot_audio(enumerator: &IMMDeviceEnumerator) -> Audio {
    let mut audio = Audio::default();

    // SAFETY: Read-only Core Audio queries on MTA thread.
    #[allow(unsafe_code)]
    unsafe {
        if let Ok(device) = enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia) {
            audio.output_name = device_id(&device).unwrap_or_default();
            audio.output =
                device_friendly_name(&device).unwrap_or_else(|| audio.output_name.clone());
            if let Ok(vol) = device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) {
                audio.volume = vol
                    .GetMasterVolumeLevelScalar()
                    .unwrap_or(0.0)
                    .clamp(0.0, 1.0);
                audio.muted = vol.GetMute().map(|b| b.as_bool()).unwrap_or(false);
            }
            audio.streams = list_streams(&device);
        }

        if let Some(mic) = default_endpoint_volume(enumerator, eCapture) {
            audio.mic_muted = mic.GetMute().map(|b| b.as_bool()).unwrap_or(false);
        }

        if let Ok(collection) = enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)
            && let Ok(count) = collection.GetCount()
        {
            for idx in 0..count {
                if let Ok(dev) = collection.Item(idx)
                    && let Some(name) = device_id(&dev)
                {
                    let description = device_friendly_name(&dev).unwrap_or_else(|| name.clone());
                    audio.sinks.push(AudioSink { name, description });
                }
            }
        }
    }

    audio
}

fn list_streams(device: &IMMDevice) -> Vec<Stream> {
    let mut streams = Vec::new();
    let mut seen_pids: HashMap<u32, usize> = HashMap::new();

    // SAFETY: Standard `IAudioSessionManager2` enumeration on MTA thread.
    #[allow(unsafe_code)]
    unsafe {
        let Ok(mgr) = device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else {
            return streams;
        };
        let Ok(enumerator) = mgr.GetSessionEnumerator() else {
            return streams;
        };
        let Ok(count) = enumerator.GetCount() else {
            return streams;
        };

        for idx in 0..count {
            let Ok(ctrl) = enumerator.GetSession(idx) else {
                continue;
            };
            let Ok(state) = ctrl.GetState() else {
                continue;
            };
            if state != AudioSessionStateActive && state != AudioSessionStateInactive {
                continue;
            }
            let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else {
                continue;
            };
            let Ok(pid) = ctrl2.GetProcessId() else {
                continue;
            };
            if pid == 0 {
                continue;
            }
            let Ok(vol) = ctrl.cast::<ISimpleAudioVolume>() else {
                continue;
            };
            let volume = vol.GetMasterVolume().unwrap_or(1.0).clamp(0.0, 1.0);
            let muted = vol.GetMute().map(|b| b.as_bool()).unwrap_or(false);
            let paused = state != AudioSessionStateActive;

            if seen_pids.contains_key(&pid) {
                continue;
            }
            let app = process_exe_name(pid).unwrap_or_else(|| format!("pid-{pid}"));
            seen_pids.insert(pid, streams.len());
            streams.push(Stream {
                id: pid,
                app,
                media: String::new(),
                volume,
                muted,
                paused,
            });
        }
    }

    streams
}

fn for_matching_sessions(
    enumerator: &IMMDeviceEnumerator,
    ids: &[u32],
    mut f: impl FnMut(&ISimpleAudioVolume),
) {
    // SAFETY: Standard `IAudioSessionManager2` enumeration on MTA thread.
    #[allow(unsafe_code)]
    unsafe {
        let Ok(device) = enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia) else {
            return;
        };
        let Ok(mgr) = device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else {
            return;
        };
        let Ok(sessions) = mgr.GetSessionEnumerator() else {
            return;
        };
        let Ok(count) = sessions.GetCount() else {
            return;
        };
        for idx in 0..count {
            let Ok(ctrl) = sessions.GetSession(idx) else {
                continue;
            };
            let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else {
                continue;
            };
            if let Ok(pid) = ctrl2.GetProcessId()
                && ids.contains(&pid)
                && let Ok(vol) = ctrl.cast::<ISimpleAudioVolume>()
            {
                f(&vol);
            }
        }
    }
}

fn sample_levels(enumerator: &IMMDeviceEnumerator) -> Vec<(u32, f32)> {
    let mut levels: HashMap<u32, f32> = HashMap::new();
    // SAFETY: Reads `IAudioMeterInformation::GetPeakValue` per active session.
    #[allow(unsafe_code)]
    unsafe {
        let Ok(device) = enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia) else {
            return Vec::new();
        };
        let Ok(mgr) = device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else {
            return Vec::new();
        };
        let Ok(sessions) = mgr.GetSessionEnumerator() else {
            return Vec::new();
        };
        let Ok(count) = sessions.GetCount() else {
            return Vec::new();
        };
        for idx in 0..count {
            let Ok(ctrl) = sessions.GetSession(idx) else {
                continue;
            };
            let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else {
                continue;
            };
            let Ok(pid) = ctrl2.GetProcessId() else {
                continue;
            };
            if pid == 0 {
                continue;
            }
            if let Ok(meter) = ctrl.cast::<IAudioMeterInformation>()
                && let Ok(peak) = meter.GetPeakValue()
            {
                let entry = levels.entry(pid).or_insert(0.0);
                *entry = entry.max(peak.clamp(0.0, 1.0));
            }
        }
    }
    levels.into_iter().collect()
}

fn device_id(device: &IMMDevice) -> Option<String> {
    // SAFETY: `GetId` allocates a CoTaskMem wide string; freed with `CoTaskMemFree`.
    #[allow(unsafe_code)]
    unsafe {
        let ptr: PWSTR = device.GetId().ok()?;
        let text = ptr.to_string().ok();
        CoTaskMemFree(Some(ptr.0.cast()));
        text
    }
}

fn device_friendly_name(device: &IMMDevice) -> Option<String> {
    // SAFETY: Reads `PKEY_Device_FriendlyName` from the read-only property store.
    #[allow(unsafe_code)]
    unsafe {
        let store = device.OpenPropertyStore(STGM_READ).ok()?;
        let prop = store.GetValue(&PKEY_Device_FriendlyName).ok()?;
        let s = prop.to_string();
        (!s.is_empty()).then_some(s)
    }
}

fn process_exe_name(pid: u32) -> Option<String> {
    // SAFETY: Read-only `OpenProcess` + `QueryFullProcessImageNameW`, closed immediately.
    #[allow(unsafe_code)]
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = vec![0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(handle);
        if !ok {
            return None;
        }
        let path_str = String::from_utf16_lossy(&buf[..len as usize]);
        Path::new(&path_str)
            .file_name()
            .and_then(|n| n.to_str())
            .map(|s| s.to_ascii_lowercase())
    }
}
