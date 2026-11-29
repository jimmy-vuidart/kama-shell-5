//! Pure connector hotplug state transitions for known DRM outputs.
//!
//! Kept free of DRM/Smithay handles so every disconnect, reconnect, retry,
//! and redraw gating decision can be tested without hardware.

use std::time::Duration;

/// How many delayed retries to attempt after a reconnect mode set fails
/// before waiting for the next udev change event.
pub const MAX_RECOVERY_ATTEMPTS: u8 = 3;

/// Delay before retrying a failed mode recovery on a returning connector.
pub const RECOVERY_RETRY_DELAY: Duration = Duration::from_millis(500);

/// Connection state of a known screen's DRM connector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Connection {
    /// The connector is plugged in and its DRM surface is active.
    Connected,
    /// The connector is unplugged (or powered off), or waiting to recover
    /// after a failed mode set. No frames are drawn in this state.
    Disconnected {
        /// Consecutive recovery attempts that failed since the connector
        /// started coming back.
        recovery_attempts: u8,
    },
}

impl Connection {
    /// Whether this screen currently has an active DRM surface to draw on.
    pub fn is_connected(self) -> bool {
        matches!(self, Self::Connected)
    }

    /// Whether frames may be drawn on this screen.
    pub fn can_draw(self) -> bool {
        self.is_connected()
    }
}

/// A connector scan transition reduced to what hotplug handling decides on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectorEvent {
    Connected,
    Disconnected,
    Changed,
}

/// What the udev backend must do for a connector event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotplugAction {
    /// Mark the known screen at `index` disconnected and stop drawing on it.
    Disconnect { index: usize },
    /// Re-apply mode setting on the known screen at `index` and redraw it.
    Reconnect { index: usize },
    /// Nothing to change for this connector.
    Noop,
    /// Connector was not part of the startup set; dynamic monitors are out of scope.
    IgnoreUnknown,
}

/// Decides what to do for a scanned connector event against the known screens.
pub fn decide_event<K: PartialEq>(
    known: &[(K, Connection)],
    connector: &K,
    event: ConnectorEvent,
) -> HotplugAction {
    let Some(index) = known.iter().position(|(handle, _)| handle == connector) else {
        return HotplugAction::IgnoreUnknown;
    };
    match (known[index].1, event) {
        (Connection::Connected, ConnectorEvent::Disconnected) => {
            HotplugAction::Disconnect { index }
        }
        (Connection::Disconnected { recovery_attempts }, ConnectorEvent::Disconnected)
            if recovery_attempts > 0 =>
        {
            // Reset pending retry state if the connector dropped again mid-recovery.
            HotplugAction::Disconnect { index }
        }
        (Connection::Disconnected { .. }, ConnectorEvent::Disconnected) => HotplugAction::Noop,
        (Connection::Disconnected { .. }, ConnectorEvent::Connected | ConnectorEvent::Changed) => {
            HotplugAction::Reconnect { index }
        }
        (Connection::Connected, ConnectorEvent::Connected | ConnectorEvent::Changed) => {
            HotplugAction::Noop
        }
    }
}

/// Whether a disconnected screen should retry recovery because a later udev
/// scan still sees its connector physically connected.
pub fn needs_recovery_retry(connection: Connection, connector_is_connected: bool) -> bool {
    !connection.is_connected() && connector_is_connected
}

/// Records a failed recovery attempt and returns the updated state along with
/// whether a delayed retry timer should be armed.
pub fn next_recovery_failure(connection: Connection) -> (Connection, bool) {
    let attempts = match connection {
        Connection::Connected => 1,
        Connection::Disconnected { recovery_attempts } => recovery_attempts.saturating_add(1),
    };
    (
        Connection::Disconnected {
            recovery_attempts: attempts,
        },
        attempts < MAX_RECOVERY_ATTEMPTS,
    )
}

/// Whether a screen may start drawing a frame right now.
pub fn should_draw_screen(active: bool, connection: Connection, idle: bool, due: bool) -> bool {
    active && connection.can_draw() && idle && due
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disconnecting_a_known_connected_screen_marks_it_for_disconnect() {
        let known = [(1u32, Connection::Connected), (2, Connection::Connected)];
        assert_eq!(
            decide_event(&known, &2, ConnectorEvent::Disconnected),
            HotplugAction::Disconnect { index: 1 }
        );
    }

    #[test]
    fn repeated_disconnect_on_idle_disconnected_screen_is_a_noop() {
        let known = [(
            1u32,
            Connection::Disconnected {
                recovery_attempts: 0,
            },
        )];
        assert_eq!(
            decide_event(&known, &1, ConnectorEvent::Disconnected),
            HotplugAction::Noop
        );
    }

    #[test]
    fn disconnect_while_retrying_recovery_resets_via_disconnect() {
        let known = [(
            1u32,
            Connection::Disconnected {
                recovery_attempts: 2,
            },
        )];
        assert_eq!(
            decide_event(&known, &1, ConnectorEvent::Disconnected),
            HotplugAction::Disconnect { index: 0 }
        );
    }

    #[test]
    fn reconnecting_a_known_disconnected_screen_triggers_recovery() {
        let known = [
            (1u32, Connection::Connected),
            (
                2,
                Connection::Disconnected {
                    recovery_attempts: 0,
                },
            ),
        ];
        assert_eq!(
            decide_event(&known, &2, ConnectorEvent::Connected),
            HotplugAction::Reconnect { index: 1 }
        );
        // An EDID update arriving as `Changed` after a failed initial connect
        // also retries recovery.
        assert_eq!(
            decide_event(&known, &2, ConnectorEvent::Changed),
            HotplugAction::Reconnect { index: 1 }
        );
    }

    #[test]
    fn connected_or_changed_on_already_connected_screen_is_a_noop() {
        let known = [(1u32, Connection::Connected)];
        assert_eq!(
            decide_event(&known, &1, ConnectorEvent::Connected),
            HotplugAction::Noop
        );
        assert_eq!(
            decide_event(&known, &1, ConnectorEvent::Changed),
            HotplugAction::Noop
        );
    }

    #[test]
    fn unknown_connector_events_are_ignored() {
        let known = [(1u32, Connection::Connected)];
        assert_eq!(
            decide_event(&known, &99, ConnectorEvent::Connected),
            HotplugAction::IgnoreUnknown
        );
        assert_eq!(
            decide_event(&known, &99, ConnectorEvent::Disconnected),
            HotplugAction::IgnoreUnknown
        );
        assert_eq!(
            decide_event(&known, &99, ConnectorEvent::Changed),
            HotplugAction::IgnoreUnknown
        );
    }

    #[test]
    fn recovery_retries_are_bounded() {
        let state = Connection::Disconnected {
            recovery_attempts: 0,
        };
        let (state, retry1) = next_recovery_failure(state);
        assert_eq!(
            state,
            Connection::Disconnected {
                recovery_attempts: 1
            }
        );
        assert!(retry1);

        let (state, retry2) = next_recovery_failure(state);
        assert_eq!(
            state,
            Connection::Disconnected {
                recovery_attempts: 2
            }
        );
        assert!(retry2);

        let (state, retry3) = next_recovery_failure(state);
        assert_eq!(
            state,
            Connection::Disconnected {
                recovery_attempts: 3
            }
        );
        assert!(!retry3);
    }

    #[test]
    fn retry_check_only_fires_when_disconnected_screen_is_physically_connected() {
        let disconnected = Connection::Disconnected {
            recovery_attempts: 1,
        };
        assert!(needs_recovery_retry(disconnected, true));
        assert!(!needs_recovery_retry(disconnected, false));
        assert!(!needs_recovery_retry(Connection::Connected, true));
        assert!(!needs_recovery_retry(Connection::Connected, false));
    }

    #[test]
    fn disconnected_screens_are_skipped_by_redraw() {
        let disconnected = Connection::Disconnected {
            recovery_attempts: 0,
        };
        assert!(should_draw_screen(true, Connection::Connected, true, true));
        assert!(!should_draw_screen(true, disconnected, true, true));
        assert!(!should_draw_screen(
            false,
            Connection::Connected,
            true,
            true
        ));
        assert!(!should_draw_screen(
            true,
            Connection::Connected,
            false,
            true
        ));
        assert!(!should_draw_screen(
            true,
            Connection::Connected,
            true,
            false
        ));
    }
}
