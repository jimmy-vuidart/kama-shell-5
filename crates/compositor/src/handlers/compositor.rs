//! Wayland `wl_compositor` commit dispatch, routed exclusively by surface role
//! (cursor, lock surface, managed window, layer-shell panel, popup, unmapped).

use smithay::backend::renderer::utils::on_commit_buffer_handler;
use smithay::desktop::PopupKind;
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

fn root_surface(surface: &WlSurface) -> WlSurface {
    let mut root = surface.clone();
    for _ in 0..64 {
        match get_parent(&root) {
            Some(parent) => root = parent,
            None => break,
        }
    }
    root
}

impl CompositorHandler for State {
    fn compositor_state(&mut self) -> &mut CompositorState {
        &mut self.protocols.compositor_state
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
        // Synchronous subsurfaces only become visible when their parent commits.
        if is_sync_subsurface(surface) {
            return;
        }

        let root = root_surface(surface);
        self.dispatch_commit(surface, &root);

        if self.idle.inhibits_surface(surface) {
            self.refresh_idle_inhibition();
        }
    }

    fn destroyed(&mut self, surface: &WlSurface) {
        self.remove_idle_inhibitors_for(surface);
    }
}

impl State {
    fn dispatch_commit(&mut self, surface: &WlSurface, root: &WlSurface) {
        // 1. Pointer cursor surface.
        if let CursorImageStatus::Surface(cursor) = &self.cursor_status
            && *cursor == *root
        {
            match self.pointer_screen() {
                Some(screen) => self.queue_redraw_on(screen.id),
                None => self.queue_redraw(),
            }
            return;
        }

        // 2. Session lock surface.
        let locked = self.is_locked();
        if locked && let Some(output_id) = self.lock_surface_output(root) {
            self.sync_keyboard_focus();
            self.refresh_pointer_focus();
            self.queue_redraw_on(output_id);
            return;
        }

        // 3. Managed toplevel window (or its desync subsurface).
        if let Some(managed) = self.shell.by_surface_mut(root) {
            managed.window.on_commit();
            let covered = managed.window.bbox().size;
            let covers_anew = std::mem::replace(&mut managed.covered, covered) != covered;
            let drawn_first = if covered.w > 0 && covered.h > 0 && managed.drawn_at.is_none() {
                managed.drawn_at = Some(std::time::Instant::now());
                Some(managed.id)
            } else {
                None
            };
            let geometry = managed.geometry;
            let may_resize = *surface == *root
                && geometry.floating
                && !geometry.anchored
                && !managed.user_sized
                && managed.window.x11_surface().is_none();
            let frame = (geometry.visible && !geometry.minimized).then(|| managed.frame());

            if may_resize {
                self.follow_client_size(surface);
            }
            if let Some(id) = drawn_first {
                self.window_drawn(id);
            }
            if covers_anew {
                self.refresh_pointer_focus();
            }
            if !locked && let Some(frame) = frame {
                self.queue_redraw_in(crate::shell::around(frame));
            }
            return;
        }

        // 4. Layer-shell panel (only re-arranged when layer-shell state changed).
        if let Some(output_id) = self.commit_panel_root(root) {
            if !locked {
                self.queue_redraw_on(output_id);
            }
            return;
        }

        // 5. Popup (or its desync subsurface).
        self.popups.commit(surface);
        if let Some(popup) = self.popups.find_popup(root) {
            if let PopupKind::Xdg(xdg) = popup
                && *surface == *root
                && !xdg.is_initial_configure_sent()
                && let Err(error) = xdg.send_configure()
            {
                warn!(%error, "cannot configure a popup");
            }
            if !locked {
                match self.screen_of_surface(root) {
                    Some(output_id) => self.queue_redraw_on(output_id),
                    None => self.queue_redraw(),
                }
            }
            return;
        }

        // 6. First commit of an unmapped toplevel, or an untracked surface (e.g. X11 override-redirect).
        if !self.shell.unmapped.is_empty() && self.map_window(surface) {
            self.follow_client_size(surface);
        }
        if !locked {
            self.queue_redraw();
        }
    }
}

impl BufferHandler for State {
    fn buffer_destroyed(&mut self, _buffer: &wl_buffer::WlBuffer) {}
}

impl ShmHandler for State {
    fn shm_state(&self) -> &ShmState {
        &self.protocols.shm_state
    }
}
