use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::time::{Duration, Instant};

use parking_lot::Mutex;

use crate::net::{canonical_ip, ipv6_prefix_64};

const CREATE_WINDOW: Duration = Duration::from_secs(60 * 60);
const GUESS_WINDOW: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct IpKey(IpAddr);

impl IpKey {
    pub fn from_ip(ip: IpAddr) -> Self {
        match canonical_ip(ip) {
            IpAddr::V4(v4) => Self(IpAddr::V4(v4)),
            IpAddr::V6(v6) => Self(IpAddr::V6(ipv6_prefix_64(v6))),
        }
    }
}

#[derive(Debug, Default)]
struct GuessState {
    failures: VecDeque<Instant>,
    blocked_until: Option<Instant>,
}

#[derive(Debug, Default)]
struct State {
    creates: HashMap<IpKey, VecDeque<Instant>>,
    guesses: HashMap<IpKey, GuessState>,
}

/// In-memory per-IP rate limiting.
///
/// The limiter is intentionally simple: per-IP sliding windows only, no global
/// guessing budget, matching the accepted LAN threat model.
#[derive(Debug, Default)]
pub struct RateLimiter {
    state: Mutex<State>,
}

impl RateLimiter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Reserve one create-room attempt. Returns the wait duration when limited.
    pub fn check_create(
        &self,
        ip: IpAddr,
        max_per_hour: u64,
        now: Instant,
    ) -> Result<Instant, Duration> {
        let key = IpKey::from_ip(ip);
        let mut state = self.state.lock();
        let entries = state.creates.entry(key).or_default();
        prune_before(entries, now, CREATE_WINDOW);
        if entries.len() as u64 >= max_per_hour {
            let oldest = entries.front().copied().unwrap_or(now);
            let retry = (oldest + CREATE_WINDOW).saturating_duration_since(now);
            return Err(retry);
        }
        entries.push_back(now);
        Ok(now)
    }

    /// Undo a previously reserved create attempt, e.g. when no room was created.
    pub fn refund_create(&self, ip: IpAddr, token: Instant) {
        let key = IpKey::from_ip(ip);
        let mut state = self.state.lock();
        if let Some(entries) = state.creates.get_mut(&key)
            && let Some(position) = entries.iter().position(|entry| *entry == token)
        {
            entries.remove(position);
        }
    }

    /// Check whether a well-formed invite-code lookup is currently blocked.
    pub fn check_guess(&self, ip: IpAddr, now: Instant) -> Result<(), Duration> {
        let key = IpKey::from_ip(ip);
        let mut state = self.state.lock();
        let Some(entry) = state.guesses.get_mut(&key) else {
            return Ok(());
        };
        if let Some(until) = entry.blocked_until {
            if until > now {
                return Err(until.saturating_duration_since(now));
            }
            entry.blocked_until = None;
        }
        prune_before(&mut entry.failures, now, GUESS_WINDOW);
        Ok(())
    }

    /// Record a failed lookup and enter cooldown once the threshold is reached.
    pub fn record_guess_failure(
        &self,
        ip: IpAddr,
        max_failures: u64,
        cooldown: Duration,
        now: Instant,
    ) {
        let key = IpKey::from_ip(ip);
        let mut state = self.state.lock();
        let entry = state.guesses.entry(key).or_default();
        if let Some(until) = entry.blocked_until {
            if until > now {
                return;
            }
            entry.blocked_until = None;
        }
        prune_before(&mut entry.failures, now, GUESS_WINDOW);
        entry.failures.push_back(now);
        if entry.failures.len() as u64 >= max_failures {
            entry.failures.clear();
            entry.blocked_until = Some(now + cooldown);
        }
    }

    /// Drop idle IP state. Called periodically by the daemon.
    pub fn cleanup(&self, now: Instant) {
        let mut state = self.state.lock();
        state.creates.retain(|_, entries| {
            prune_before(entries, now, CREATE_WINDOW);
            !entries.is_empty()
        });
        state.guesses.retain(|_, entry| {
            if let Some(until) = entry.blocked_until
                && until <= now
            {
                entry.blocked_until = None;
            }
            prune_before(&mut entry.failures, now, GUESS_WINDOW);
            !entry.failures.is_empty() || entry.blocked_until.is_some()
        });
    }
}

fn prune_before(entries: &mut VecDeque<Instant>, now: Instant, window: Duration) {
    while let Some(front) = entries.front() {
        if *front + window <= now {
            entries.pop_front();
        } else {
            break;
        }
    }
}

pub fn retry_after_seconds(duration: Duration) -> u64 {
    let seconds = duration.as_secs();
    if duration.subsec_nanos() > 0 {
        seconds + 1
    } else {
        seconds.max(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    fn ip(last: u8) -> IpAddr {
        IpAddr::V4(Ipv4Addr::new(192, 168, 1, last))
    }

    #[test]
    fn create_limit_slides_over_one_hour() {
        let limiter = RateLimiter::new();
        let ip = ip(10);
        let start = Instant::now();
        for _ in 0..3 {
            limiter.check_create(ip, 3, start).expect("allowed");
        }
        let wait = limiter.check_create(ip, 3, start).expect_err("limited");
        assert_eq!(wait, CREATE_WINDOW);
        limiter
            .check_create(ip, 3, start + CREATE_WINDOW)
            .expect("window slid");
    }

    #[test]
    fn failed_create_can_be_refunded() {
        let limiter = RateLimiter::new();
        let ip = ip(30);
        let start = Instant::now();
        let token = limiter.check_create(ip, 1, start).expect("allowed");
        assert!(limiter.check_create(ip, 1, start).is_err());
        limiter.refund_create(ip, token);
        limiter.check_create(ip, 1, start).expect("refunded");
    }

    #[test]
    fn guess_failures_trigger_cooldown() {
        let limiter = RateLimiter::new();
        let ip = ip(11);
        let start = Instant::now();
        for _ in 0..4 {
            limiter.record_guess_failure(ip, 5, Duration::from_secs(60), start);
            assert!(limiter.check_guess(ip, start).is_ok());
        }
        limiter.record_guess_failure(ip, 5, Duration::from_secs(60), start);
        let wait = limiter.check_guess(ip, start).expect_err("blocked");
        assert_eq!(wait, Duration::from_secs(60));
        limiter
            .check_guess(ip, start + Duration::from_secs(60))
            .expect("cooldown elapsed");
    }

    #[test]
    fn ipv6_addresses_share_a_64_bit_key() {
        let first: IpAddr = "2001:db8:1:2::1".parse().expect("ip");
        let second: IpAddr = "2001:db8:1:2::ffff".parse().expect("ip");
        let other: IpAddr = "2001:db8:1:3::1".parse().expect("ip");
        assert_eq!(IpKey::from_ip(first), IpKey::from_ip(second));
        assert_ne!(IpKey::from_ip(first), IpKey::from_ip(other));
    }

    #[test]
    fn cleanup_removes_idle_entries() {
        let limiter = RateLimiter::new();
        let start = Instant::now();
        limiter.check_create(ip(20), 3, start).expect("allowed");
        limiter.record_guess_failure(ip(21), 5, Duration::from_secs(60), start);
        limiter.cleanup(start + Duration::from_secs(60 * 60 + 1));
        let state = limiter.state.lock();
        assert!(state.creates.is_empty());
        // The single failure aged out of the 60 second window.
        assert!(state.guesses.is_empty());
    }
}
