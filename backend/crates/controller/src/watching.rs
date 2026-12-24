//! How a watch's failures are logged. The API server ends watches and
//! connections drop, and each watcher retries on its own, so a failure is a
//! warning only once a watch has kept failing for a while; until then it is
//! a debug line, and the end of a failure that was a warning is noted. A
//! failure ends when the watch yields an event again, or when no failure
//! follows for longer than a watcher's longest backoff: the only sign for a
//! stream that merges several watches, where an event of one says nothing
//! of another.

use std::fmt::Display;
use std::time::Duration;

use tokio::time::Instant;

/// How long a watch keeps failing before it is a warning.
const PATIENCE: Duration = Duration::from_secs(60);

/// Failures further apart than this, longer than a watcher's longest
/// backoff, are separate outages.
const APART: Duration = Duration::from_secs(90);

/// The failures of one watch, named by what it does.
#[derive(Debug)]
pub struct Failures {
    what: &'static str,
    since: Option<Instant>,
    last: Option<Instant>,
    warned: bool,
}

impl Failures {
    /// No failures yet of the watch that does `what`, such as "watching
    /// CRDs".
    pub fn new(what: &'static str) -> Self {
        Self {
            what,
            since: None,
            last: None,
            warned: false,
        }
    }

    /// Logs a failure of the watch.
    pub fn failed(&mut self, error: &impl Display) {
        if self.failed_at(Instant::now()) {
            tracing::warn!(%error, "{} has failed for over a minute; retrying", self.what);
        } else {
            tracing::debug!(%error, "{} failed; retrying", self.what);
        }
    }

    /// Notes that the watch works, and logs it if it was failing. Only for
    /// an event of the watch itself, not of others merged with it.
    pub fn worked(&mut self) {
        if self.worked_now() {
            tracing::info!("{} works again", self.what);
        }
    }

    /// Records a failure at `now`; whether it is a warning.
    fn failed_at(&mut self, now: Instant) -> bool {
        if self.last.is_none_or(|last| now - last > APART) {
            self.since = Some(now);
            self.warned = false;
        }
        self.last = Some(now);
        let warn = !self.warned && self.since.is_some_and(|since| now - since >= PATIENCE);
        self.warned |= warn;
        warn
    }

    /// Ends a failure, if any; whether it was a warning.
    fn worked_now(&mut self) -> bool {
        self.since = None;
        self.last = None;
        std::mem::take(&mut self.warned)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(start: Instant, seconds: u64) -> Instant {
        start + Duration::from_secs(seconds)
    }

    #[test]
    fn a_failure_that_passes_is_no_warning() {
        let start = Instant::now();
        let mut failures = Failures::new("watching");
        assert!(!failures.failed_at(start));
        assert!(!failures.failed_at(at(start, 30)));
        assert!(!failures.worked_now());
    }

    #[test]
    fn a_failure_that_lasts_a_minute_warns_once_and_its_end_is_noted() {
        let start = Instant::now();
        let mut failures = Failures::new("watching");
        assert!(!failures.failed_at(start));
        assert!(!failures.failed_at(at(start, 30)));
        assert!(failures.failed_at(at(start, 60)));
        assert!(!failures.failed_at(at(start, 90)));
        assert!(failures.worked_now());
        assert!(!failures.worked_now());
    }

    #[test]
    fn failures_far_apart_are_separate_outages() {
        let start = Instant::now();
        let mut failures = Failures::new("watching");
        assert!(!failures.failed_at(start));
        assert!(!failures.failed_at(at(start, 100)));
        assert!(!failures.failed_at(at(start, 200)));
        assert!(!failures.failed_at(at(start, 230)));
        assert!(failures.failed_at(at(start, 260)));
        assert!(!failures.failed_at(at(start, 400)));
        assert!(!failures.failed_at(at(start, 430)));
        assert!(failures.failed_at(at(start, 460)));
    }
}
