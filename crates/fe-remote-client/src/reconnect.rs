//! When to try a dropped link again (D § 7, "Backoff"): after 1, 2, 4, 8 and
//! 15 s, then every 30 s, until the session's grace ends. The attempt itself
//! is [`Connector::connect_resuming`](crate::Connector::connect_resuming).

use std::time::{Duration, Instant};

/// The first waits, in seconds; each after them is [`STEADY`].
const WAITS: [u64; 5] = [1, 2, 4, 8, 15];

const STEADY: Duration = Duration::from_secs(30);

/// One drop's schedule of waits. The caller passes the time, so it needs no
/// clock of its own, and sleeps as it likes.
#[derive(Clone, Debug)]
pub struct Backoff {
    dropped: Instant,
    grace: Duration,
    /// The waits given out.
    given: usize,
    paused: bool,
}

impl Backoff {
    /// The schedule for a link that dropped at `dropped`, whose session the
    /// server keeps for `grace` from then.
    pub fn new(dropped: Instant, grace: Duration) -> Backoff {
        Backoff {
            dropped,
            grace,
            given: 0,
            paused: false,
        }
    }

    /// The wait before the next attempt, from `now`. `None` while paused,
    /// and once that wait wouldn't end before the grace does, as the
    /// session would be gone by the attempt: then [`Backoff::left`] says how
    /// much of the grace is still to run.
    pub fn next_wait(&mut self, now: Instant) -> Option<Duration> {
        let wait = WAITS
            .get(self.given)
            .map_or(STEADY, |&secs| Duration::from_secs(secs));
        if self.paused || wait >= self.left(now) {
            return None;
        }
        self.given = self.given.saturating_add(1);
        Some(wait)
    }

    /// What is left of the grace at `now`.
    pub fn left(&self, now: Instant) -> Duration {
        self.grace
            .saturating_sub(now.saturating_duration_since(self.dropped))
    }

    /// Whether the grace is over at `now`.
    pub fn is_over(&self, now: Instant) -> bool {
        self.left(now).is_zero()
    }

    /// A sign-in prompt is waiting for the user: no wait is given out until
    /// [`Backoff::resume`], and the schedule stays where it is. The grace
    /// runs on, as the server's does.
    pub fn pause(&mut self) {
        self.paused = true;
    }

    /// The prompt is gone: the schedule goes on from where it was.
    pub fn resume(&mut self) {
        self.paused = false;
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fe_remote_proto::clock::ManualClock;

    const GRACE: Duration = Duration::from_secs(600);

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    /// The waits given when each is waited out in full, in seconds.
    fn waits(backoff: &mut Backoff, clock: &ManualClock) -> Vec<u64> {
        std::iter::from_fn(|| {
            let wait = backoff.next_wait(clock.now())?;
            clock.advance(wait);
            Some(wait.as_secs())
        })
        .collect()
    }

    #[test]
    fn the_waits_double_then_hold_at_30s_until_the_grace_is_over() {
        let clock = ManualClock::new();
        let mut backoff = Backoff::new(clock.now(), GRACE);
        let given = waits(&mut backoff, &clock);
        assert_eq!(given[..7], [1, 2, 4, 8, 15, 30, 30]);
        // The first five come to 30 s, and 18 of 30 s end at 570: one more
        // would end with the grace, too late to resume.
        assert_eq!(given.len(), 23);
        assert!(given[5..].iter().all(|&w| w == 30), "{given:?}");
        assert_eq!(given.iter().sum::<u64>(), 570);
        assert_eq!(backoff.left(clock.now()), secs(30));
        assert!(!backoff.is_over(clock.now()));
        clock.advance(secs(30));
        assert!(backoff.is_over(clock.now()));
        assert_eq!(backoff.next_wait(clock.now()), None);
    }

    #[test]
    fn no_wait_ends_at_or_after_the_grace() {
        let clock = ManualClock::new();
        let mut backoff = Backoff::new(clock.now(), secs(40));
        assert_eq!(waits(&mut backoff, &clock), [1, 2, 4, 8, 15]);
        assert_eq!(backoff.left(clock.now()), secs(10));
    }

    #[test]
    fn the_grace_counts_from_the_drop_not_from_the_waits() {
        let clock = ManualClock::new();
        let mut backoff = Backoff::new(clock.now(), GRACE);
        assert_eq!(backoff.next_wait(clock.now()), Some(secs(1)));
        // An attempt that took long: 2 s from here would end with the grace.
        clock.advance(secs(598));
        assert_eq!(backoff.next_wait(clock.now()), None);
        assert!(!backoff.is_over(clock.now()));
        clock.advance(secs(2));
        assert!(backoff.is_over(clock.now()));
    }

    #[test]
    fn a_pause_holds_the_schedule_where_it_is() {
        let clock = ManualClock::new();
        let mut backoff = Backoff::new(clock.now(), GRACE);
        assert_eq!(backoff.next_wait(clock.now()), Some(secs(1)));
        assert_eq!(backoff.next_wait(clock.now()), Some(secs(2)));
        backoff.pause();
        assert!(backoff.is_paused());
        clock.advance(secs(100));
        assert_eq!(backoff.next_wait(clock.now()), None);
        assert!(!backoff.is_over(clock.now()));
        backoff.resume();
        assert!(!backoff.is_paused());
        assert_eq!(backoff.next_wait(clock.now()), Some(secs(4)));
    }

    #[test]
    fn the_grace_runs_on_through_a_pause() {
        let clock = ManualClock::new();
        let mut backoff = Backoff::new(clock.now(), GRACE);
        backoff.pause();
        clock.advance(GRACE);
        assert!(backoff.is_over(clock.now()));
        backoff.resume();
        assert_eq!(backoff.next_wait(clock.now()), None);
    }
}
