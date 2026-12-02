//! An ssh stderr line is cut at 4096 bytes (`MAX_LINE`) in the connection
//! log, and one that never ends takes no more memory than that (security
//! review 2, R2).

#![cfg(unix)]

mod common;

use common::{Host, States, no_prompts, release};
use std::alloc::{GlobalAlloc, Layout, System};
use std::ffi::OsString;
use std::sync::atomic::{AtomicUsize, Ordering};

const MAX_LINE: usize = 4096;

/// Records the largest allocation made, on any thread: stderr is read on
/// one of the connect's own. This file has one test, so nothing else
/// allocates beside it.
struct Largest;

static LARGEST: AtomicUsize = AtomicUsize::new(0);

// SAFETY: each call is the system allocator's, with the same arguments.
unsafe impl GlobalAlloc for Largest {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        LARGEST.fetch_max(layout.size(), Ordering::Relaxed);
        // SAFETY: as the caller's.
        unsafe { System.alloc(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        LARGEST.fetch_max(size, Ordering::Relaxed);
        // SAFETY: as the caller's.
        unsafe { System.realloc(ptr, layout, size) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: as the caller's.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOC: Largest = Largest;

#[test]
fn a_stderr_line_with_no_newline_is_logged_cut_and_memory_stays_bounded() {
    let host = Host::new();
    // An ssh that fails after a line that ends, 10 MiB that go on into a
    // second one, a line of bytes that aren't UTF-8, and 10 MiB with no
    // newline at all.
    let script = "head -c 10485760 /dev/zero | tr '\\0' a >&2; echo >&2; \
                  echo 'between the two' >&2; \
                  head -c 10000 /dev/zero | LC_ALL=C tr '\\0' '\\377' >&2; echo >&2; \
                  head -c 10485760 /dev/zero | tr '\\0' b >&2; exit 255";
    let prelude = ["sh", "-c", script, "sh"].map(OsString::from).to_vec();
    let connector = host.connector(host.transport(prelude), release(Vec::new()), no_prompts());
    LARGEST.store(0, Ordering::Relaxed);
    let failed = connector
        .connect(States::default().recorder())
        .err()
        .unwrap();
    let largest = LARGEST.load(Ordering::Relaxed);

    let lines: Vec<&str> = (failed.log.lines())
        .filter(|line| !line.starts_with("bootstrap: "))
        .collect();
    assert_eq!(lines.len(), 4, "{lines:.40?}");
    assert_eq!(lines[0], "a".repeat(MAX_LINE));
    assert_eq!(lines[1], "between the two");
    // Cut at a whole character.
    assert_eq!(lines[2], "\u{fffd}".repeat(MAX_LINE / 3));
    assert_eq!(lines[3], "b".repeat(MAX_LINE));
    // Nothing near the 10 MiB was ever held.
    assert!(largest < 1 << 20, "{largest} bytes in one allocation");
}
