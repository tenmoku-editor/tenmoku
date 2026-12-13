//! A plugin's call waiting on the main thread in a buffer import: the wait
//! isn't the plugin's own time, so a main thread that stalls past the
//! call's deadline doesn't run the call over it. The wait comes out of the
//! call's program share instead, and a stall past that still fails the
//! import.

use std::{
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use gpui::{TestAppContext, VisualTestContext};
use kiln_plugin::{commands::CommandHost, limits::PROGRAM_DEADLINE, process::ProgramBudget};

use crate::{
    plugin_bridge::{Bridge, CallDeadline, buffer_id, serve, snapshot},
    tests::find_bar::{editor, opened, pane},
};

/// Doesn't take the plugin's jobs for `stall`, as a main thread busy
/// elsewhere, then takes them until `call` returns: what it returned.
fn stall_then_serve<T>(cx: &mut VisualTestContext, stall: Duration, call: JoinHandle<T>) -> T {
    thread::sleep(stall);
    let waited = Instant::now() + Duration::from_secs(30);
    while !call.is_finished() {
        assert!(Instant::now() < waited, "the call didn't return");
        cx.run_until_parked();
        thread::sleep(Duration::from_millis(1));
    }
    let returned = call.join().unwrap();
    cx.run_until_parked();
    returned
}

/// A read the main thread answers 300 ms into a call whose deadline is
/// 100 ms: it gets the text, and the call hasn't overrun.
#[gpui::test]
fn a_stalled_main_thread_leaves_the_call_its_time(cx: &mut TestAppContext) {
    // The plugin calls on a thread of its own.
    cx.executor().allow_parking();
    let (_dir, workbench, cx) = opened(cx, &[("a.txt", "alpha\n")]);
    // Plugins reach only the buffers of a trusted root.
    crate::tests::trust(&workbench, cx);
    let shown = editor(&pane(&workbench, cx), cx);
    let id = TestAppContext::update(cx, |cx| buffer_id(&shown, cx)).unwrap();
    let (bridge, jobs) = Bridge::new();
    let commands = CommandHost::new(Vec::new(), bridge.dispatcher());
    TestAppContext::update(cx, |cx| serve(jobs, &commands, cx));
    let program_runs = ProgramBudget::default();
    let deadline = CallDeadline::new(program_runs.clone());
    let mut buffers = bridge.buffers(deadline.clone(), Duration::ZERO);
    // As the runner starts a call.
    program_runs.arm(PROGRAM_DEADLINE);
    let call_deadline = Instant::now() + Duration::from_millis(100);
    deadline.set(Some(call_deadline));
    let call = thread::spawn(move || {
        let read = (buffers.snapshot(id)).map(|text| text.snapshot.text().to_string());
        (read, Instant::now())
    });
    let (read, returned) = stall_then_serve(cx, Duration::from_millis(300), call);
    assert_eq!(read.as_deref(), Some("alpha\n"));
    let moved = program_runs.extend(Some(call_deadline)).unwrap();
    assert!(
        moved > returned,
        "the call overran: charged {:?}",
        program_runs.spent()
    );
}

/// A main thread stalled past the call's share: the edit waits out the
/// call's deadline and its share and fails, never applied once the main
/// thread comes back, and a read after it fails at once, the call's time
/// spent. What was charged is the share at most.
#[gpui::test]
fn a_stall_past_the_share_still_fails_the_read(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (_dir, workbench, cx) = opened(cx, &[("a.txt", "alpha\n")]);
    // Plugins reach only the buffers of a trusted root.
    crate::tests::trust(&workbench, cx);
    let shown = editor(&pane(&workbench, cx), cx);
    let id = TestAppContext::update(cx, |cx| buffer_id(&shown, cx)).unwrap();
    let version = TestAppContext::update(cx, |cx| snapshot(id, cx))
        .unwrap()
        .version;
    let (bridge, jobs) = Bridge::new();
    let commands = CommandHost::new(Vec::new(), bridge.dispatcher());
    TestAppContext::update(cx, |cx| serve(jobs, &commands, cx));
    let program_runs = ProgramBudget::default();
    let deadline = CallDeadline::new(program_runs.clone());
    let mut buffers = bridge.buffers(deadline.clone(), Duration::ZERO);
    let share = Duration::from_millis(200);
    program_runs.arm(share);
    let started = Instant::now();
    deadline.set(Some(started + Duration::from_millis(50)));
    let call = thread::spawn(move || {
        let edit = vec![(0..0, "beta ".to_owned())];
        let edited = buffers.edit(id, version, edit, fe_buffer::Origin::Host("test".into()));
        let read = buffers.snapshot(id).is_some();
        (edited, read, Instant::now())
    });
    let (edited, read, returned) = stall_then_serve(cx, Duration::from_millis(600), call);
    assert!(edited.is_err(), "{edited:?}");
    assert!(!read);
    // It gave up before the main thread came back.
    assert!(returned < started + Duration::from_millis(600));
    let text = shown.read_with(cx, |editor, _| editor.model().buffer().text().to_string());
    assert_eq!(text, "alpha\n");
    assert!(program_runs.spent() <= share, "{:?}", program_runs.spent());
}
