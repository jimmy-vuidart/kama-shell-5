use smithay::backend::renderer::utils::on_commit_buffer_handler;
use smithay::desktop::{PopupKind, WindowSurfaceType, layer_map_for_output};
use smithay::input::pointer::CursorImageStatus;
use smithay::reexports::wayland_server::protocol::{wl_buffer, wl_surface::WlSurface};
use smithay::reexports::wayland_server::{Client, Resource};
use smithay::wayland::buffer::BufferHandler;
use smithay::wayland::compositor::{
    BufferAssignment, CompositorClientState, CompositorHandler, CompositorState, SurfaceAttributes,
    add_blocker, add_pre_commit_hook, get_parent, is_sync_subsurface, with_states,
};
use smithay::wayland::dmabuf::get_dmabuf;
use smithay::wayland::drm_syncobj::DrmSyncobjCachedState;
use smithay::wayland::shm::{ShmHandler, ShmState};
use smithay::xwayland::XWaylandClientData;
use tracing::warn;

use crate::state::{ClientState, State};

impl CompositorHandler for State {
    fn compositor_state(&mut self) -> &mut CompositorState {
        &mut self.compositor_state
    }

    fn client_compositor_state<'a>(&self, client: &'a Client) -> &'a CompositorClientState {
        // Every client is inserted with a `ClientState`, see `main`.
        static FALLBACK: std::sync::OnceLock<CompositorClientState> = std::sync::OnceLock::new();
        // XWayland is a client too, inserted by Smithay with its own data.
        if let Some(state) = client.get_data::<XWaylandClientData>() {
            return &state.compositor_state;
        }
        match client.get_data::<ClientState>() {
            Some(state) => &state.compositor_state,
            None => FALLBACK.get_or_init(CompositorClientState::default),
        }
    }

    /// A client using explicit sync says when its buffer will be ready: its
    /// commit is held until then, so that no half-drawn frame is shown.
    fn new_surface(&mut self, surface: &WlSurface) {
        add_pre_commit_hook::<Self, _>(surface, |state, _dh, surface| {
            let acquire_point = with_states(surface, |states| {
                let point = states
                    .cached_state
                    .get::<DrmSyncobjCachedState>()
                    .pending()
                    .acquire_point
                    .clone();
                let mut attributes = states.cached_state.get::<SurfaceAttributes>();
                let gpu_buffer = matches!(
                    attributes.pending().buffer.as_ref(),
                    Some(BufferAssignment::NewBuffer(buffer)) if get_dmabuf(buffer).is_ok()
                );
                point.filter(|_| gpu_buffer)
            });
            let (Some(acquire_point), Some(client)) = (acquire_point, surface.client()) else {
                return;
            };
            let Ok((blocker, source)) = acquire_point.generate_blocker() else {
                return;
            };
            let watched = state.loop_handle.insert_source(source, move |_, _, state| {
                let dh = state.display_handle.clone();
                let client_state = state.client_compositor_state(&client);
                client_state.blocker_cleared(state, &dh);
                Ok(())
            });
            if watched.is_ok() {
                add_blocker(surface, blocker);
            }
        });
    }

    fn commit(&mut self, surface: &WlSurface) {
        on_commit_buffer_handler::<Self>(surface);

        let mut covers_anew = false;
        let mut drawn_first = None;
        if !is_sync_subsurface(surface) {
            let mut root = surface.clone();
            while let Some(parent) = get_parent(&root) {
                root = parent;
            }
            if let Some(managed) = self.shell.by_surface_mut(&root) {
                managed.window.on_commit();
                let covered = managed.window.bbox().size;
                covers_anew = std::mem::replace(&mut managed.covered, covered) != covered;
                if covered.w > 0 && covered.h > 0 && managed.drawn_at.is_none() {
                    managed.drawn_at = Some(std::time::Instant::now());
                    drawn_first = Some(managed.id);
                }
            }
        }

        // First commit of a toplevel: the model places it, it gets configured.
        self.map_window(surface);
        self.follow_client_size(surface);
        if let Some(id) = drawn_first {
            self.window_drawn(id);
        }
        // What the window covers changed (its first buffer, most of the
        // time): so may have what is under the pointer.
        if covers_anew {
            self.refresh_pointer_focus();
        }

        self.commit_panel(surface);
        self.commit_lock_surface(surface);

        self.popups.commit(surface);
        if let Some(PopupKind::Xdg(popup)) = self.popups.find_popup(surface) {
            if !popup.is_initial_configure_sent() {
                if let Err(error) = popup.send_configure() {
                    warn!(%error, "cannot configure a popup");
                }
            }
        }

        self.queue_redraw_for(surface);
        if self.idle.inhibits_surface(surface) {
            self.refresh_idle_inhibition();
        }
    }

    fn destroyed(&mut self, surface: &WlSurface) {
        self.remove_idle_inhibitors_for(surface);
    }
}

impl State {
    /// A surface drew: only the screens it shows on are drawn again, so
    /// that a video on one screen does not wake the game on another. What
    /// cannot be placed for sure (a menu, an X11 window of its own) asks
    /// for every screen.
    fn queue_redraw_for(&mut self, surface: &WlSurface) {
        let mut root = surface.clone();
        while let Some(parent) = get_parent(&root) {
            root = parent;
        }
        // The pointer's own image.
        if let CursorImageStatus::Surface(cursor) = &self.cursor_status {
            if *cursor == root {
                match self.pointer_screen() {
                    Some(screen) => self.queue_redraw_on(screen.id),
                    None => self.queue_redraw(),
                }
                return;
            }
        }
        // While locked, only lock surfaces (and the cursor above) are visible;
        // hidden desktop windows and panels do not trigger redraws.
        if self.is_locked() {
            if let Some(id) = self.lock_surface_output(&root) {
                self.queue_redraw_on(id);
            }
            return;
        }
        if let Some(managed) = self.shell.by_surface(&root) {
            let geometry = managed.geometry;
            // A hidden window (behind another, minimized, under a game) shows
            // nothing of what it draws.
            if geometry.visible && !geometry.minimized {
                let frame = managed.frame();
                self.queue_redraw_in(crate::shell::around(frame));
            }
            return;
        }
        let panel_output = self.outputs.iter().find_map(|screen| {
            let map = layer_map_for_output(&screen.output);
            map.layer_for_surface(&root, WindowSurfaceType::TOPLEVEL)
                .is_some()
                .then_some(screen.id)
        });
        match panel_output {
            Some(id) => self.queue_redraw_on(id),
            None => self.queue_redraw(),
        }
    }
}

impl BufferHandler for State {
    fn buffer_destroyed(&mut self, _buffer: &wl_buffer::WlBuffer) {}
}

impl ShmHandler for State {
    fn shm_state(&self) -> &ShmState {
        &self.shm_state
    }
}
