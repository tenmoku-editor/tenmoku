//! Fault injection for this crate's tests (feature `test-support`).

use fe_remote_proto::SessionToken;
use std::io;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, PoisonError};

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

static HOLD_POLLS_FAILING: AtomicUsize = AtomicUsize::new(0);

/// Makes the next `count` waits of a resumable pty that holds its exited
/// or terminated shell fail, in every daemon of this process.
pub fn fail_pty_hold_polls(count: usize) {
    HOLD_POLLS_FAILING.store(count, Ordering::SeqCst);
}

pub(crate) fn injected_hold_poll_failure() -> io::Result<()> {
    let took =
        HOLD_POLLS_FAILING.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1));
    match took {
        Ok(_) => Err(io::Error::other("injected poll failure")),
        Err(_) => Ok(()),
    }
}

static PUMP_POLLS_FAILING: AtomicUsize = AtomicUsize::new(0);

/// Makes the next `count` waits of a pty's loop fail, in every daemon of
/// this process.
pub fn fail_pty_pump_polls(count: usize) {
    PUMP_POLLS_FAILING.store(count, Ordering::SeqCst);
}

pub(crate) fn injected_pump_poll_failure() -> io::Result<()> {
    let took =
        PUMP_POLLS_FAILING.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1));
    match took {
        Ok(_) => Err(io::Error::other("injected poll failure")),
        Err(_) => Ok(()),
    }
}

static KEPT_PAUSING: Mutex<bool> = Mutex::new(false);
static KEPT_RESUMED: Condvar = Condvar::new();
static KEPT_PAUSED: AtomicUsize = AtomicUsize::new(0);

/// While on, a resumable pty's Open stops just after the session keeps the
/// pty, before it answers the client, in every daemon of this process.
pub fn pause_kept_ptys(on: bool) {
    *KEPT_PAUSING.lock().unwrap_or_else(PoisonError::into_inner) = on;
    KEPT_RESUMED.notify_all();
}

/// How many Opens have stopped at [`pause_kept_ptys`]'s pause so far.
pub fn kept_ptys_paused() -> usize {
    KEPT_PAUSED.load(Ordering::SeqCst)
}

pub(crate) fn kept_pty_pause() {
    let mut pausing = KEPT_PAUSING.lock().unwrap_or_else(PoisonError::into_inner);
    if *pausing {
        KEPT_PAUSED.fetch_add(1, Ordering::SeqCst);
    }
    while *pausing {
        pausing = (KEPT_RESUMED.wait(pausing)).unwrap_or_else(PoisonError::into_inner);
    }
}
