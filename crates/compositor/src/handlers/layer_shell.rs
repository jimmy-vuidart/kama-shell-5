//! Layer-shell handler: maps panels (dock, launcher, notifications) and their popups onto outputs.
use smithay::desktop::{LayerSurface, PopupKind, layer_map_for_output};
use smithay::output::Output;
use smithay::reexports::wayland_server::protocol::wl_output::WlOutput;
use smithay::wayland::shell::wlr_layer::{
    Layer, LayerSurface as WlrLayerSurface, WlrLayerShellHandler, WlrLayerShellState,
};
use smithay::wayland::shell::xdg::PopupSurface;
use tracing::{debug, warn};

use crate::state::State;

/// Panels of the shell: the side bars and the launchers of the dock.
impl WlrLayerShellHandler for State {
    fn shell_state(&mut self) -> &mut WlrLayerShellState {
        &mut self.protocols.layer_shell_state
    }

    /// A panel goes on the screen its client names, else on the one the
    /// pointer is on, unless a game holds it and another screen is free
    /// (rule 7: the password asked by polkit). It is placed on its first
    /// commit.
    fn new_layer_surface(
        &mut self,
        surface: WlrLayerSurface,
        output: Option<WlOutput>,
        layer: Layer,
        namespace: String,
    ) {
        let named = if let Some(output) = output {
            let Some(known) = Output::from_resource(&output)
                .and_then(|output| self.outputs.iter().find(|screen| screen.output == output))
            else {
                surface.send_close();
                return;
            };
            Some(known.id)
        } else {
            None
        };
        let pointer = || {
            let cursor = self.pointer_screen()?.id;
            self.shell.desk.opening_screen(cursor).ok()
        };
        let first = || self.outputs.first().map(|screen| screen.id);
        let Some(id) = named.or_else(pointer).or_else(first) else {
            warn!(namespace, "no screen to show a panel on");
            surface.send_close();
            return;
        };
        let Some(output) = self.output(id) else {
            return;
        };
        debug!(namespace, ?layer, screen = output.name(), "new panel");
        // The side bar and the launcher always there are what the desktop
        // waits for when the session starts: their coming is timed.
        if matches!(namespace.as_str(), "coquille-dock" | "coquille-home") {
            crate::startup::reached(&format!("{namespace} created on {}", output.name()));
        }
        let panel = LayerSurface::new(surface, namespace);
        if let Err(error) = layer_map_for_output(output).map_layer(&panel) {
            warn!(%error, "cannot show a panel");
        }
    }

    /// A menu of a panel: it stays on the screen of the panel.
    fn new_popup(&mut self, _parent: WlrLayerSurface, popup: PopupSurface) {
        self.unconstrain_popup(&popup);
        if let Err(error) = self.popups.track_popup(PopupKind::Xdg(popup)) {
            tracing::warn!(%error, "cannot track a popup");
        }
    }

    fn layer_destroyed(&mut self, surface: WlrLayerSurface) {
        let found = self.outputs.iter().find_map(|screen| {
            let map = layer_map_for_output(&screen.output);
            let panel = map.layers().find(|panel| *panel.layer_surface() == surface);
            panel.cloned().map(|panel| (screen.id, panel))
        });
        let Some((id, panel)) = found else {
            return;
        };
        debug!(namespace = panel.namespace(), "panel gone");
        self.panel_leaves(&panel, id);
        if let Some(output) = self.output(id) {
            layer_map_for_output(output).unmap_layer(&panel);
        }
        if self.panel_focus.as_ref() == Some(&panel) {
            self.panel_focus = None;
        }
        // Windows take back what the panel reserved; the keyboard returns
        // to the window that had it.
        self.arrange_panels(id);
        self.refresh_pointer_focus();
        if self.idle.has_inhibitors() {
            self.refresh_idle_inhibition();
        }
    }
}
