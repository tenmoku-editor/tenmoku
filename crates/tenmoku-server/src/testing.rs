//! Fault injection for this crate's tests (feature `test-support`).

use fe_remote_proto::SessionToken;
use std::io;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

static REAPERS_FAILING: AtomicUsize = AtomicUsize::new(0);
static SESSION_REAPERS_FAILING: Mutex<Vec<SessionToken>> = Mutex::new(Vec::new());

/// Makes the next `count` session-reaper threads fail to start, in every
/// daemon of this process.
pub fn fail_reaper_threads(count: usize) {
    REAPERS_FAILING.store(count, Ordering::SeqCst);
}

/// Makes the session-reaper thread of `session`'s teardown fail to start,
/// leaving every other session's be: for a test that runs beside others
/// tearing sessions down.
pub fn fail_reaper_thread_of(session: SessionToken) {
    let mut failing = SESSION_REAPERS_FAILING
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    failing.push(session);
}

pub(crate) fn injected_reaper_failure(session: SessionToken) -> io::Result<()> {
    let mut failing = SESSION_REAPERS_FAILING
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some(at) = failing.iter().position(|s| *s == session) {
        failing.remove(at);
        return Err(io::Error::other("injected thread start failure"));
    }
    drop(failing);
    let took =
        REAPERS_FAILING.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1));
    match took {
        Ok(_) => Err(io::Error::other("injected thread start failure")),
        Err(_) => Ok(()),
    }
}
