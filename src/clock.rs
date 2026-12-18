use std::sync::Mutex;
use std::time::{Duration, Instant};

use time::Duration as TimeDuration;
use time::OffsetDateTime;
use time::macros::format_description;

/// Wall-clock and monotonic time source.
pub trait Clock: Send + Sync {
    fn now_wall(&self) -> OffsetDateTime;
    fn now_mono(&self) -> Instant;
}

#[derive(Debug, Default, Clone, Copy)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_wall(&self) -> OffsetDateTime {
        let now = OffsetDateTime::now_utc();
        now.replace_nanosecond(0).unwrap_or(now)
    }

    fn now_mono(&self) -> Instant {
        Instant::now()
    }
}

/// Deterministic clock used by unit and in-process tests.
#[derive(Debug)]
pub struct ManualClock {
    base_mono: Instant,
    state: Mutex<ManualClockState>,
}

#[derive(Debug)]
struct ManualClockState {
    base_wall: OffsetDateTime,
    elapsed: Duration,
}

impl ManualClock {
    pub fn new(start: OffsetDateTime) -> Self {
        Self {
            base_mono: Instant::now(),
            state: Mutex::new(ManualClockState {
                base_wall: start.replace_nanosecond(0).unwrap_or(start),
                elapsed: Duration::ZERO,
            }),
        }
    }

    pub fn advance(&self, duration: Duration) {
        let mut state = self.state.lock().expect("manual clock lock poisoned");
        state.elapsed += duration;
    }
}

impl Clock for ManualClock {
    fn now_wall(&self) -> OffsetDateTime {
        let state = self.state.lock().expect("manual clock lock poisoned");
        state.base_wall + TimeDuration::try_from(state.elapsed).unwrap_or(TimeDuration::ZERO)
    }

    fn now_mono(&self) -> Instant {
        let state = self.state.lock().expect("manual clock lock poisoned");
        self.base_mono + state.elapsed
    }
}

pub fn format_timestamp(value: OffsetDateTime) -> String {
    let format = format_description!("[year]-[month]-[day]T[hour]:[minute]:[second]Z");
    value
        .format(&format)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::datetime;

    #[test]
    fn manual_clock_advances_both_clocks() {
        let clock = ManualClock::new(datetime!(2026-12-18 03:00:00 UTC));
        let mono = clock.now_mono();
        clock.advance(Duration::from_secs(90));
        assert_eq!(clock.now_wall(), datetime!(2026-12-18 03:01:30 UTC));
        assert_eq!(
            clock.now_mono().duration_since(mono),
            Duration::from_secs(90)
        );
    }

    #[test]
    fn timestamps_are_utc_seconds() {
        let value = datetime!(2026-12-18 03:05:00.123 UTC);
        assert_eq!(format_timestamp(value), "2026-12-18T03:05:00Z");
    }
}
