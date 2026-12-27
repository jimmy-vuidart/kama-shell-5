//! A PipeWire video producer using negotiated shared-memory buffers. Its
//! event loop and buffer copies run outside the compositor thread.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io::Cursor;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use coquille_model::Rect;
use pipewire as pw;
use pw::properties::properties;
use pw::spa::buffer::DataType;
use pw::spa::param::{ParamType, format::*, video::*};
use pw::spa::pod::{Object, Pod, Property, Value, object, property, serialize::PodSerializer};
use pw::spa::sys::*;
use pw::spa::utils::{Direction, Fraction, Rectangle, SpaTypes};
use pw::stream::{StreamBox, StreamFlags, StreamState};
use tracing::{info, warn};

use super::portal::End;
use super::{Prompt, StreamInfo};

pub(super) const FPS: u32 = 24;
pub(super) const FRAME_INTERVAL: Duration = Duration::from_nanos(1_000_000_000 / FPS as u64);
const LOOP_INTERVAL: Duration = Duration::from_millis(10);
const STARTUP_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Default)]
pub(super) struct Frames {
    pub wanted: AtomicBool,
    pub next: Mutex<Option<tiny_skia::Pixmap>>,
}

pub(super) fn start(
    prompt: Prompt,
    rect: Rect,
    size: Rectangle,
    frames: Arc<Frames>,
) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("screencast-pipewire".into())
        .spawn(move || {
            let session = prompt.session;
            if let Err(error) = run(size, rect, &frames, &session, prompt.reply) {
                warn!(%error, "ScreenCast PipeWire stream ended");
                session.end(End::Failed);
            }
        })?;
    Ok(())
}

fn run(
    size: Rectangle,
    rect: Rect,
    frames: &Arc<Frames>,
    session: &Arc<super::portal::Session>,
    reply: tokio::sync::oneshot::Sender<StreamInfo>,
) -> anyhow::Result<()> {
    pw::init();
    let main_loop = pw::main_loop::MainLoopRc::new(None)?;
    let context = pw::context::ContextRc::new(&main_loop, None)?;
    let core = context
        .connect_rc(None)
        .context("cannot connect to PipeWire")?;

    let failed = Rc::new(Cell::new(false));
    let core_error = failed.clone();
    let _core_listener = core
        .add_listener_local()
        .error(move |id, _, _, message| {
            if id == pw::sys::PW_ID_CORE {
                warn!(%message, "PipeWire connection failed");
                core_error.set(true);
            }
        })
        .register();

    let registry = core.get_registry()?;
    let serials = Rc::new(RefCell::new(HashMap::new()));
    let registry_serials = serials.clone();
    let removed = serials.clone();
    let _registry_listener = registry
        .add_listener_local()
        .global(move |global| {
            if global.type_ == pw::types::ObjectType::Node
                && let Some(serial) = global
                    .props
                    .and_then(|props| props.get(*pw::keys::OBJECT_SERIAL))
                    .and_then(|serial| serial.parse::<u64>().ok())
            {
                registry_serials.borrow_mut().insert(global.id, serial);
            }
        })
        .global_remove(move |id| {
            removed.borrow_mut().remove(&id);
        })
        .register();

    let stream = StreamBox::new(
        &core,
        "coquille-screencast",
        properties! {
            *pw::keys::MEDIA_TYPE => "Video",
            *pw::keys::MEDIA_CATEGORY => "Capture",
            *pw::keys::MEDIA_ROLE => "Screen",
            *pw::keys::NODE_DESCRIPTION => "Partage d’écran de coquille",
        },
    )?;
    let stride = i32::try_from(size.width.checked_mul(4).context("stream too wide")?)?;
    let bytes = stride
        .checked_mul(i32::try_from(size.height)?)
        .context("stream too large")?;
    let buffers = encode(buffer_params(stride, bytes))?;
    let format_error = failed.clone();
    let process_frames = frames.clone();
    let process_session = session.clone();
    let buffer_error = failed.clone();
    let _listener = stream
        .add_local_listener_with_user_data(())
        .param_changed(move |stream, (), id, param| {
            if id != ParamType::Format.as_raw() {
                return;
            }
            if let Some(param) = param {
                let mut format = VideoInfoRaw::default();
                if format.parse(param).is_err()
                    || format.format() != VideoFormat::RGBx
                    || format.size() != size
                    || stream.update_params(&mut [as_pod(&buffers)]).is_err()
                {
                    format_error.set(true);
                }
            }
        })
        .process(move |stream, ()| {
            let Some(mut buffer) = stream.dequeue_buffer() else {
                return;
            };
            let Some(data) = buffer.datas_mut().first_mut() else {
                buffer_error.set(true);
                return;
            };
            let mut length = 0;
            let frame = process_frames.next.lock().unwrap().take();
            if let Some(frame) = frame.filter(|_| !process_session.ended()) {
                let pixels = frame.data();
                if let Some(target) = data
                    .data()
                    .and_then(|target| target.get_mut(..pixels.len()))
                {
                    target.copy_from_slice(pixels);
                    length = pixels.len() as u32;
                } else {
                    buffer_error.set(true);
                }
            }
            let chunk = data.chunk_mut();
            *chunk.offset_mut() = 0;
            *chunk.stride_mut() = stride;
            *chunk.size_mut() = length;
        })
        .register()?;
    let format = encode(video_format(size))?;
    stream.connect(
        Direction::Output,
        None,
        StreamFlags::DRIVER | StreamFlags::MAP_BUFFERS,
        &mut [as_pod(&format)],
    )?;

    let start = Instant::now();
    let mut reply = Some(reply);
    let mut queued = None;
    while !session.ended() {
        main_loop.loop_().iterate(LOOP_INTERVAL);
        if failed.get() {
            bail!("PipeWire rejected the stream or disconnected");
        }
        let state = stream.state();
        if let StreamState::Error(message) = state {
            bail!("{message}");
        }
        if let Some(ready) = reply.take() {
            let node = stream.node_id();
            let serial = serials.borrow().get(&node).copied();
            if let Some(serial) =
                serial.filter(|_| matches!(state, StreamState::Paused | StreamState::Streaming))
            {
                if ready.send(StreamInfo { node, serial, rect }).is_err() {
                    break;
                }
                info!(node, "ScreenCast PipeWire node ready");
            } else if start.elapsed() >= STARTUP_TIMEOUT {
                bail!("no PipeWire node after starting ScreenCast");
            } else {
                reply = Some(ready);
            }
        } else if state == StreamState::Unconnected {
            bail!("PipeWire stream disconnected");
        }

        // Trigger only when a consumer is connected. If no buffer could be
        // dequeued, keep the same frame and retry at most once per interval.
        if state == StreamState::Streaming {
            let available = frames.next.lock().unwrap().is_some();
            frames.wanted.store(!available, Ordering::Relaxed);
            if available && queued.is_none_or(|since: Instant| since.elapsed() >= FRAME_INTERVAL) {
                stream.trigger_process()?;
                queued = Some(Instant::now());
            }
        } else {
            frames.wanted.store(false, Ordering::Relaxed);
            frames.next.lock().unwrap().take();
        }
    }
    Ok(())
}

fn video_format(size: Rectangle) -> Object {
    object!(
        SpaTypes::ObjectParamFormat,
        ParamType::EnumFormat,
        property!(FormatProperties::MediaType, Id, MediaType::Video),
        property!(FormatProperties::MediaSubtype, Id, MediaSubtype::Raw),
        property!(FormatProperties::VideoFormat, Id, VideoFormat::RGBx),
        property!(FormatProperties::VideoSize, Rectangle, size),
        property!(
            FormatProperties::VideoFramerate,
            Fraction,
            Fraction { num: FPS, denom: 1 }
        ),
    )
}

fn buffer_params(stride: i32, bytes: i32) -> Object {
    object!(
        SpaTypes::ObjectParamBuffers,
        ParamType::Buffers,
        Property::new(SPA_PARAM_BUFFERS_buffers, Value::Int(4)),
        Property::new(SPA_PARAM_BUFFERS_blocks, Value::Int(1)),
        Property::new(SPA_PARAM_BUFFERS_size, Value::Int(bytes)),
        Property::new(SPA_PARAM_BUFFERS_stride, Value::Int(stride)),
        Property::new(
            SPA_PARAM_BUFFERS_dataType,
            Value::Int(1 << DataType::MemFd.as_raw())
        ),
    )
}

fn encode(object: Object) -> anyhow::Result<Vec<u8>> {
    let (bytes, _) = PodSerializer::serialize(Cursor::new(Vec::new()), &Value::Object(object))
        .map_err(|error| anyhow::anyhow!("could not encode PipeWire parameter: {error:?}"))?;
    Ok(bytes.into_inner())
}

fn as_pod(bytes: &[u8]) -> &Pod {
    Pod::from_bytes(bytes).expect("locally serialized PipeWire parameter")
}
