//! How long starting takes: each step of the start is logged with the time
//! since the process began and what it cost, to see where a slow login
//! spends its seconds (the black screen between the login screen and the
//! desktop).

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use tracing::info;

static BEGAN: OnceLock<Instant> = OnceLock::new();

/// Marks the beginning of the process: called first thing in `main`.
pub fn begin() {
    BEGAN.get_or_init(Instant::now);
}

/// Runs `work`, then logs how long it took.
pub fn timed<T>(step: &str, work: impl FnOnce() -> T) -> T {
    let started = Instant::now();
    let value = work();
    info!(
        at_ms = millis(since_start()),
        took_ms = millis(started.elapsed()),
        "startup: {step}"
    );
    value
}

/// Logs that `step` is reached.
pub fn reached(step: &str) {
    info!(at_ms = millis(since_start()), "startup: {step}");
}

fn since_start() -> Duration {
    BEGAN.get_or_init(Instant::now).elapsed()
}

fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_timed_step_gives_back_what_it_did() {
        begin();
        assert_eq!(timed("adding", || 2 + 2), 4);
    }
}
