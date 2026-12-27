//! Timing and frame gating for interrupted DRM connections.

use std::time::{Duration, Instant};

pub const RECOVERY_RETRY_DELAY: Duration = Duration::from_millis(500);
pub const MAX_RECOVERY_RETRIES: u8 = 3;
pub const DISCONNECT_GRACE: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Connection {
    Connected,
    Interrupted(Instant),
}

impl Connection {
    pub fn is_connected(self) -> bool {
        matches!(self, Self::Connected)
    }

    pub fn expired(self, now: Instant) -> bool {
        matches!(self, Self::Interrupted(since) if now.duration_since(since) >= DISCONNECT_GRACE)
    }
}

pub fn should_draw_screen(active: bool, connection: Connection, idle: bool, due: bool) -> bool {
    active && connection.is_connected() && idle && due
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interrupted_outputs_stop_drawing_at_once_and_keep_their_slot_for_the_grace_period() {
        let now = Instant::now();
        let connection = Connection::Interrupted(now);
        assert!(!should_draw_screen(true, connection, true, true));
        assert!(!connection.expired(now + RECOVERY_RETRY_DELAY));
        assert!(connection.expired(now + DISCONNECT_GRACE));
        assert!(!Connection::Connected.expired(now + DISCONNECT_GRACE));
        assert!(should_draw_screen(true, Connection::Connected, true, true));
        assert!(!should_draw_screen(
            false,
            Connection::Connected,
            true,
            true
        ));
    }
}
