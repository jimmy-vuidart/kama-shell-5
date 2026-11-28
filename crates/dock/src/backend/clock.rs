//! The clock of the bars: the dock wakes when the minute it shows changes,
//! not every second. Each wake-up redraws every surface of the dock (and
//! the compositor blurs what is behind them), for a clock that only shows
//! hours and minutes.

use std::time::Duration;

use chrono::{DateTime, Local, Timelike};
use iced::Subscription;
use iced::futures::channel::mpsc::Sender;
use iced::futures::{SinkExt, Stream};

/// The longest the clock sleeps at once: a laptop put to sleep does not
/// count the time it slept, so the minute is checked again this often. A
/// check that finds the same minute wakes nothing.
const LONGEST_SLEEP: Duration = Duration::from_secs(15);

/// A little past the minute, so that the clock never wakes just before it.
const PAST_THE_MINUTE: Duration = Duration::from_millis(20);

/// Says when the minute changed.
pub fn subscription() -> Subscription<()> {
    Subscription::run(minutes)
}

fn minutes() -> impl Stream<Item = ()> {
    iced::stream::channel(1, async move |mut output: Sender<()>| {
        let mut shown = minute_of(Local::now());
        loop {
            tokio::time::sleep(sleep_from(Local::now())).await;
            let now = minute_of(Local::now());
            if now != shown {
                shown = now;
                if output.send(()).await.is_err() {
                    return;
                }
            }
        }
    })
}

/// The minute a clock shows at `now`.
fn minute_of(now: DateTime<Local>) -> (i64, u32) {
    (now.timestamp() / 60, now.minute())
}

/// How long to sleep from `now`: until just past the next minute, or
/// [`LONGEST_SLEEP`].
pub fn sleep_from(now: DateTime<Local>) -> Duration {
    // A leap second shows as more than a billion nanoseconds.
    let nanos = now.nanosecond().min(999_999_999);
    let into_minute =
        Duration::from_secs(u64::from(now.second())) + Duration::from_nanos(u64::from(nanos));
    let left = Duration::from_secs(60).saturating_sub(into_minute) + PAST_THE_MINUTE;
    left.min(LONGEST_SLEEP)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(hour: u32, minute: u32, second: u32, millis: u32) -> DateTime<Local> {
        Local
            .with_ymd_and_hms(2026, 11, 28, hour, minute, second)
            .unwrap()
            .with_nanosecond(millis * 1_000_000)
            .unwrap()
    }

    #[test]
    fn the_clock_wakes_just_past_the_next_minute() {
        assert_eq!(sleep_from(at(14, 41, 50, 0)), Duration::from_millis(10_020));
        assert_eq!(sleep_from(at(14, 41, 59, 500)), Duration::from_millis(520));
    }

    #[test]
    fn the_clock_never_sleeps_long() {
        assert_eq!(sleep_from(at(14, 41, 0, 0)), LONGEST_SLEEP);
        assert_eq!(sleep_from(at(14, 41, 30, 0)), LONGEST_SLEEP);
    }

    #[test]
    fn only_a_new_minute_counts() {
        assert_eq!(minute_of(at(9, 5, 1, 0)), minute_of(at(9, 5, 59, 999)));
        assert_ne!(minute_of(at(9, 5, 59, 999)), minute_of(at(9, 6, 0, 0)));
    }
}
