//! Files dropped from other applications.
//!
//! winit does not implement drag-and-drop on Wayland: it never binds a
//! `wl_data_device`, so `window::Event::FileDropped` never comes. Like
//! `smithay-clipboard` (iced's clipboard) does for the selection, a thread
//! opens its own event queue on the window's Wayland connection, binds a data
//! device for each seat and offers to take `text/uri-list` drags. The window
//! is the only surface of the process, so every drag that enters a surface of
//! this client enters it.

use std::ffi::c_void;
use std::io::Read;
use std::os::fd::AsRawFd;
use std::path::PathBuf;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use futures_util::Stream;
use sctk::data_device_manager::data_device::{DataDevice, DataDeviceData, DataDeviceHandler};
use sctk::data_device_manager::data_offer::{DataOfferHandler, DragOffer};
use sctk::data_device_manager::data_source::DataSourceHandler;
use sctk::data_device_manager::{DataDeviceManagerState, WritePipe};
use sctk::reexports::client::globals::registry_queue_init;
use sctk::reexports::client::protocol::wl_data_device::WlDataDevice;
use sctk::reexports::client::protocol::wl_data_device_manager::DndAction;
use sctk::reexports::client::protocol::wl_data_source::WlDataSource;
use sctk::reexports::client::protocol::wl_seat::WlSeat;
use sctk::reexports::client::protocol::wl_surface::WlSurface;
use sctk::reexports::client::{Connection, Proxy, QueueHandle};
use sctk::registry::{ProvidesRegistryState, RegistryState};
use sctk::seat::{Capability, SeatHandler, SeatState};
use sctk::{delegate_data_device, delegate_registry, delegate_seat, registry_handlers};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};
use tracing::{debug, warn};
use wayland_backend::client::Backend;

use crate::backend::clipboard::parse_uri_list;

const URI_LIST: &str = "text/uri-list";
/// Poll slice so shutdown is observed promptly before `wl_display` is destroyed.
const POLL_TIMEOUT_MS: i32 = 100;
/// Maximum payload accepted for a single `text/uri-list` drop (2 MiB).
const MAX_URI_LIST_BYTES: usize = 2 * 1024 * 1024;
/// Maximum wait for a source client to send `text/uri-list` before aborting.
const READ_TIMEOUT: Duration = Duration::from_secs(10);
/// Upper bound on concurrent reader threads for pending drops.
const MAX_READERS: usize = 4;

/// Non-null foreign Wayland `wl_display` handle safe to ferry across threads.
///
/// The caller creating this value guarantees the pointed display remains valid
/// until every listener started from it has been stopped and joined.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ForeignDisplay(NonNull<c_void>);

// SAFETY: Wayland's `wl_display` is thread-safe for distinct event queues; the
// pointer's lifetime invariant is enforced by `ForeignDisplay::new` and `listen`.
#[allow(unsafe_code)]
unsafe impl Send for ForeignDisplay {}

// SAFETY: See `Send` impl above.
#[allow(unsafe_code)]
unsafe impl Sync for ForeignDisplay {}

impl ForeignDisplay {
    /// Wraps a raw `wl_display` pointer.
    ///
    /// # Safety
    /// `ptr` must be a valid, live `wl_display` pointer that remains valid
    /// until the [`ListenerGuard`] returned by [`listen`] is dropped.
    #[allow(unsafe_code)]
    pub const unsafe fn new(ptr: NonNull<c_void>) -> Self {
        Self(ptr)
    }

    pub const fn as_ptr(self) -> NonNull<c_void> {
        self.0
    }
}

/// Signals the drop listener thread (and any in-flight readers) to stop and
/// joins them synchronously on drop, before the foreign `wl_display` closes.
pub struct ListenerGuard {
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for ListenerGuard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ListenerGuard")
            .field("active", &self.handle.is_some())
            .finish()
    }
}

impl Drop for ListenerGuard {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(handle) = self.handle.take()
            && let Err(panic) = handle.join()
        {
            warn!(?panic, "files-dnd thread panicked on shutdown");
        }
    }
}

/// Completion token attached to [`DropEvent::Dropped`].
///
/// Calling [`Self::finish`] with `true` acknowledges the Wayland drop with
/// `wl_data_offer.finish` (after which a `DndAction::Move` source may remove
/// its original item). Passing `false` or dropping the token without calling
/// it destroys the offer without finishing it, leaving source files intact.
#[derive(Debug, Clone)]
pub struct DropCompletion(Arc<Mutex<Option<mpsc::Sender<bool>>>>);

impl DropCompletion {
    fn pair() -> (Self, mpsc::Receiver<bool>) {
        let (tx, rx) = mpsc::channel();
        (Self(Arc::new(Mutex::new(Some(tx)))), rx)
    }

    pub fn finish(&self, accepted: bool) {
        if let Ok(mut slot) = self.0.lock()
            && let Some(tx) = slot.take()
        {
            let _ = tx.send(accepted);
        }
    }
}

/// What a drag from another application does over the window.
#[derive(Debug, Clone)]
pub enum DropEvent {
    /// Files are dragged over the window, at this point of its surface
    /// (logical pixels).
    Hovered { x: f32, y: f32 },
    /// The compositor chose what the drop will do.
    Action { is_move: bool },
    /// They left without being dropped.
    Left,
    /// They were dropped; `is_move` when the source asked them to be moved.
    Dropped {
        paths: Vec<PathBuf>,
        is_move: bool,
        completion: DropCompletion,
    },
}

/// Listens to drags over the window whose Wayland `wl_display` is `display`.
///
/// Drop the returned [`ListenerGuard`] before the window closes to join the
/// listener and all reader threads before `wl_display` is destroyed.
///
/// # Safety
/// `display` must point to a valid, live `wl_display` and remain valid until
/// the returned [`ListenerGuard`] has been dropped.
#[allow(unsafe_code)]
pub unsafe fn listen(display: NonNull<c_void>) -> (impl Stream<Item = DropEvent>, ListenerGuard) {
    let (sender, receiver) = unbounded_channel();
    let stop = Arc::new(AtomicBool::new(false));
    let thread_stop = Arc::clone(&stop);
    // SAFETY: Guaranteed by this function's safety contract.
    let foreign = unsafe { ForeignDisplay::new(display) };
    let handle = match thread::Builder::new()
        .name("files-dnd".to_owned())
        .spawn(move || {
            if let Err(error) = run(foreign, sender, thread_stop) {
                warn!(%error, "files dropped from other applications are not received");
            }
        }) {
        Ok(handle) => Some(handle),
        Err(error) => {
            warn!(%error, "cannot start the drag-and-drop thread");
            None
        }
    };
    let stream = futures_util::stream::unfold(receiver, |mut receiver| async move {
        receiver.recv().await.map(|event| (event, receiver))
    });
    (stream, ListenerGuard { stop, handle })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PollStatus {
    Ready,
    Timeout,
    Closed,
}

fn poll_readable(fd: i32, timeout_ms: i32) -> PollStatus {
    let mut pfd = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    loop {
        // SAFETY: `pfd` points to a single valid `pollfd` for the duration of the call.
        #[allow(unsafe_code)]
        let rc = unsafe { libc::poll(&raw mut pfd, 1, timeout_ms) };
        if rc > 0 {
            if (pfd.revents & (libc::POLLIN | libc::POLLHUP)) != 0 {
                return PollStatus::Ready;
            }
            return PollStatus::Closed;
        }
        if rc == 0 {
            return PollStatus::Timeout;
        }
        if std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
            return PollStatus::Closed;
        }
    }
}

fn run(
    display: ForeignDisplay,
    sender: UnboundedSender<DropEvent>,
    stop: Arc<AtomicBool>,
) -> Result<(), String> {
    // SAFETY: `display` is a live `wl_display` kept valid until `ListenerGuard`
    // joins this thread (see `listen`). The backend only borrows it.
    #[allow(unsafe_code)]
    let backend = unsafe { Backend::from_foreign_display(display.as_ptr().cast().as_ptr()) };
    let conn = Connection::from_backend(backend);
    let (globals, mut queue) = registry_queue_init::<State>(&conn).map_err(|e| e.to_string())?;
    let qh = queue.handle();
    let manager = DataDeviceManagerState::bind(&globals, &qh).map_err(|e| e.to_string())?;
    let mut state = State {
        registry: RegistryState::new(&globals),
        seats: SeatState::new(&globals, &qh),
        manager,
        devices: Vec::new(),
        dropped: false,
        sender,
        conn: conn.clone(),
        stop: Arc::clone(&stop),
        readers: Vec::new(),
    };
    let seats: Vec<WlSeat> = state.seats.seats().collect();
    for seat in seats {
        state.add_device(&qh, &seat);
    }
    let result = loop {
        state.reap_finished_readers();
        if let Err(error) = queue.dispatch_pending(&mut state) {
            debug!(%error, "the Wayland connection closed");
            break Ok(());
        }
        if stop.load(Ordering::Acquire) || state.sender.is_closed() {
            break Ok(());
        }
        let _ = conn.flush();
        let Some(guard) = queue.prepare_read() else {
            continue;
        };
        let fd = guard.connection_fd().as_raw_fd();
        match poll_readable(fd, POLL_TIMEOUT_MS) {
            PollStatus::Ready => {
                if let Err(error) = guard.read() {
                    debug!(%error, "the Wayland connection closed");
                    break Ok(());
                }
            }
            PollStatus::Timeout => drop(guard),
            PollStatus::Closed => {
                drop(guard);
                break Ok(());
            }
        }
    };

    // Signal and join all reader threads before returning to `ListenerGuard::drop`.
    stop.store(true, Ordering::Release);
    for handle in state.readers.drain(..) {
        let _ = handle.join();
    }
    result
}

struct State {
    registry: RegistryState,
    seats: SeatState,
    manager: DataDeviceManagerState,
    devices: Vec<DataDevice>,
    /// A drop is being read: the `leave` that follows it ends nothing, the
    /// files come with `Dropped` (or `Left` if they cannot be read).
    dropped: bool,
    sender: UnboundedSender<DropEvent>,
    conn: Connection,
    stop: Arc<AtomicBool>,
    readers: Vec<JoinHandle<()>>,
}

impl State {
    fn add_device(&mut self, qh: &QueueHandle<Self>, seat: &WlSeat) {
        if self.devices.iter().all(|d| d.data().seat() != seat) {
            self.devices.push(self.manager.get_data_device(qh, seat));
        }
    }

    fn offer(device: &WlDataDevice) -> Option<DragOffer> {
        device.data::<DataDeviceData>()?.drag_offer()
    }

    fn reap_finished_readers(&mut self) {
        let mut i = 0;
        while i < self.readers.len() {
            if self.readers[i].is_finished() {
                let _ = self.readers.swap_remove(i).join();
            } else {
                i += 1;
            }
        }
    }
}

fn offers_files(offer: &DragOffer) -> bool {
    offer.with_mime_types(|types| types.iter().any(|t| t == URI_LIST))
}

fn read_uri_list_bounded(pipe: &mut (impl Read + AsRawFd), stop: &AtomicBool) -> Option<String> {
    let deadline = Instant::now() + READ_TIMEOUT;
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        if stop.load(Ordering::Acquire) {
            return None;
        }
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            warn!("timed out reading dropped files");
            return None;
        };
        let slice_ms = remaining.as_millis().min(POLL_TIMEOUT_MS as u128) as i32;
        match poll_readable(pipe.as_raw_fd(), slice_ms.max(1)) {
            PollStatus::Timeout => continue,
            PollStatus::Closed => break,
            PollStatus::Ready => match pipe.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    if bytes.len() + n > MAX_URI_LIST_BYTES {
                        warn!("dropped uri-list exceeds size limit");
                        return None;
                    }
                    bytes.extend_from_slice(&chunk[..n]);
                }
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(error) => {
                    warn!(%error, "cannot read the dropped files");
                    return None;
                }
            },
        }
    }
    String::from_utf8(bytes).ok()
}

/// Reads the dropped list, forwards it to the UI, and only calls
/// `wl_data_offer.finish` once the transfer succeeds.
fn receive(
    offer: DragOffer,
    conn: Connection,
    sender: UnboundedSender<DropEvent>,
    stop: Arc<AtomicBool>,
) {
    let is_move = offer.selected_action == DndAction::Move;
    let pipe = offer.receive(URI_LIST.to_owned());
    let _ = conn.flush();
    let paths = match pipe {
        Ok(mut pipe) => read_uri_list_bounded(&mut pipe, &stop)
            .and_then(|raw| parse_uri_list(&raw).map(|c| c.paths))
            .unwrap_or_default(),
        Err(error) => {
            warn!(%error, "cannot receive the dropped files");
            Vec::new()
        }
    };
    debug!(count = paths.len(), is_move, "files dropped");
    if stop.load(Ordering::Acquire) || paths.is_empty() {
        offer.destroy();
        let _ = conn.flush();
        if !stop.load(Ordering::Acquire) {
            let _ = sender.send(DropEvent::Left);
        }
        return;
    }

    let (completion, done_rx) = DropCompletion::pair();
    if sender
        .send(DropEvent::Dropped {
            paths,
            is_move,
            completion,
        })
        .is_err()
    {
        offer.destroy();
        let _ = conn.flush();
        return;
    }

    let accepted = loop {
        if stop.load(Ordering::Acquire) {
            break false;
        }
        match done_rx.recv_timeout(Duration::from_millis(POLL_TIMEOUT_MS as u64)) {
            Ok(ok) => break ok,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break false,
        }
    };

    if accepted {
        offer.finish();
    }
    offer.destroy();
    let _ = conn.flush();
}

impl DataDeviceHandler for State {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        device: &WlDataDevice,
        x: f64,
        y: f64,
        _: &WlSurface,
    ) {
        self.dropped = false;
        let Some(offer) = Self::offer(device) else {
            return;
        };
        if offers_files(&offer) {
            offer.accept_mime_type(offer.serial, Some(URI_LIST.to_owned()));
            // A drop copies unless the source can only move.
            offer.set_actions(DndAction::Copy | DndAction::Move, DndAction::Copy);
            let _ = self.sender.send(DropEvent::Hovered {
                x: x as f32,
                y: y as f32,
            });
        } else {
            offer.accept_mime_type(offer.serial, None);
        }
    }

    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {
        if !std::mem::take(&mut self.dropped) {
            let _ = self.sender.send(DropEvent::Left);
        }
    }

    fn motion(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        device: &WlDataDevice,
        x: f64,
        y: f64,
    ) {
        if Self::offer(device).is_some_and(|offer| offers_files(&offer)) {
            let _ = self.sender.send(DropEvent::Hovered {
                x: x as f32,
                y: y as f32,
            });
        }
    }

    fn selection(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {}

    fn drop_performed(&mut self, _: &Connection, _: &QueueHandle<Self>, device: &WlDataDevice) {
        self.reap_finished_readers();
        let Some(offer) = Self::offer(device) else {
            let _ = self.sender.send(DropEvent::Left);
            return;
        };
        if !offers_files(&offer) {
            offer.destroy();
            let _ = self.sender.send(DropEvent::Left);
            return;
        }
        if self.readers.len() >= MAX_READERS {
            warn!("too many concurrent external drops, ignoring");
            offer.destroy();
            let _ = self.sender.send(DropEvent::Left);
            return;
        }
        self.dropped = true;
        let conn = self.conn.clone();
        let sender = self.sender.clone();
        let stop = Arc::clone(&self.stop);
        match thread::Builder::new()
            .name("files-dnd-read".to_owned())
            .spawn(move || receive(offer, conn, sender, stop))
        {
            Ok(handle) => self.readers.push(handle),
            Err(error) => {
                warn!(%error, "cannot read the dropped files");
                let _ = self.sender.send(DropEvent::Left);
            }
        }
    }
}

impl DataOfferHandler for State {
    fn source_actions(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &mut DragOffer,
        _: DndAction,
    ) {
    }

    fn selected_action(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &mut DragOffer,
        action: DndAction,
    ) {
        let _ = self.sender.send(DropEvent::Action {
            is_move: action == DndAction::Move,
        });
    }
}

/// This program never starts a Wayland drag itself (the compositor carries
/// its drags), so no source exists.
impl DataSourceHandler for State {
    fn accept_mime(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlDataSource,
        _: Option<String>,
    ) {
    }

    fn send_request(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlDataSource,
        _: String,
        _: WritePipe,
    ) {
    }

    fn cancelled(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}

    fn dnd_dropped(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}

    fn dnd_finished(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}

    fn action(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource, _: DndAction) {}
}

impl SeatHandler for State {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seats
    }

    fn new_seat(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: WlSeat) {
        self.add_device(qh, &seat);
    }

    fn new_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat, _: Capability) {}

    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: WlSeat,
        _: Capability,
    ) {
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, seat: WlSeat) {
        self.devices.retain(|d| d.data().seat() != &seat);
    }
}

impl ProvidesRegistryState for State {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }

    registry_handlers![SeatState];
}

delegate_registry!(State);
delegate_seat!(State);
delegate_data_device!(State);
