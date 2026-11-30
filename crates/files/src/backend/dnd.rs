//! Files dropped from other applications.
//!
//! winit does not implement drag-and-drop on Wayland: it never binds a
//! `wl_data_device`, so `window::Event::FileDropped` never comes. Like
//! `smithay-clipboard` (iced's clipboard) does for the selection, a thread
//! opens its own event queue on the window's Wayland connection, binds a data
//! device for each seat and offers to take `text/uri-list` drags. The window
//! is the only surface of the process, so every drag that enters a surface of
//! this client enters it.

use std::io::Read;
use std::path::PathBuf;
use std::thread;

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

/// What a drag from another application does over the window.
#[derive(Debug, Clone, PartialEq)]
pub enum DropEvent {
    /// Files are dragged over the window, at this point of its surface
    /// (logical pixels).
    Hovered { x: f32, y: f32 },
    /// The compositor chose what the drop will do.
    Action { is_move: bool },
    /// They left without being dropped.
    Left,
    /// They were dropped; `is_move` when the source asked them to be moved.
    Dropped { paths: Vec<PathBuf>, is_move: bool },
}

/// Listens to drags over the window whose Wayland `wl_display` is `display`.
///
/// `display` must be the display of a window that lives as long as the
/// program: the files window, whose closing ends the program.
pub fn listen(display: usize) -> impl Stream<Item = DropEvent> {
    let (sender, receiver) = unbounded_channel();
    let spawned = thread::Builder::new()
        .name("files-dnd".to_owned())
        .spawn(move || {
            if let Err(error) = run(display, sender) {
                warn!(%error, "files dropped from other applications are not received");
            }
        });
    if let Err(error) = spawned {
        warn!(%error, "cannot start the drag-and-drop thread");
    }
    futures_util::stream::unfold(receiver, |mut receiver| async move {
        receiver.recv().await.map(|event| (event, receiver))
    })
}

fn run(display: usize, sender: UnboundedSender<DropEvent>) -> Result<(), String> {
    // SAFETY: `display` is the live `wl_display` of the window, owned by winit
    // until the program ends (see `listen`). The backend only borrows it, as
    // `smithay-clipboard` does for iced's clipboard.
    #[allow(unsafe_code)]
    let backend = unsafe { Backend::from_foreign_display(display as *mut _) };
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
    };
    let seats: Vec<WlSeat> = state.seats.seats().collect();
    for seat in seats {
        state.add_device(&qh, &seat);
    }
    loop {
        // The connection ends with the window (or the compositor): nothing
        // left to listen to.
        if let Err(error) = queue.blocking_dispatch(&mut state) {
            debug!(%error, "the Wayland connection closed");
            return Ok(());
        }
        if state.sender.is_closed() {
            return Ok(());
        }
    }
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
}

fn offers_files(offer: &DragOffer) -> bool {
    offer.with_mime_types(|types| types.iter().any(|t| t == URI_LIST))
}

/// Reads the dropped list, then tells the source the drop is over. Runs on
/// its own thread: a source may take its time to write.
fn receive(offer: DragOffer, conn: Connection, sender: UnboundedSender<DropEvent>) {
    let is_move = offer.selected_action == DndAction::Move;
    let pipe = offer.receive(URI_LIST.to_owned());
    let _ = conn.flush();
    let paths = match pipe {
        Ok(mut pipe) => {
            let mut raw = String::new();
            match pipe.read_to_string(&mut raw) {
                Ok(_) => parse_uri_list(&raw).map(|c| c.paths).unwrap_or_default(),
                Err(error) => {
                    warn!(%error, "cannot read the dropped files");
                    Vec::new()
                }
            }
        }
        Err(error) => {
            warn!(%error, "cannot receive the dropped files");
            Vec::new()
        }
    };
    debug!(count = paths.len(), is_move, "files dropped");
    offer.finish();
    offer.destroy();
    let _ = conn.flush();
    let _ = sender.send(if paths.is_empty() {
        DropEvent::Left
    } else {
        DropEvent::Dropped { paths, is_move }
    });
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
        let Some(offer) = Self::offer(device) else {
            let _ = self.sender.send(DropEvent::Left);
            return;
        };
        if !offers_files(&offer) {
            offer.destroy();
            let _ = self.sender.send(DropEvent::Left);
            return;
        }
        self.dropped = true;
        let conn = self.conn.clone();
        let sender = self.sender.clone();
        let spawned = thread::Builder::new()
            .name("files-dnd-read".to_owned())
            .spawn(move || receive(offer, conn, sender));
        if let Err(error) = spawned {
            warn!(%error, "cannot read the dropped files");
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
