//! The launch operation (`debug_runs.rs`) against fe-dap's fake adapter: a
//! stop that comes before configuration completes leaves it running.

use fe_dap::{
    Message, SessionState,
    fake::{Fault, FaultKind, Script, THREAD_ID, Trigger},
    protocol::{EventMessage, StoppedBody, event},
};
use gpui::TestAppContext;
use kiln_l10n::tr;

use super::debug_session::{Debug, launch_file, script, trusted};

fn operations(debug: &mut Debug<'_>) -> Vec<String> {
    let workbench = debug
        .cx
        .update(|window, _| window.root::<crate::Workbench>().flatten())
        .expect("the window's workbench");
    let operations = workbench.read_with(debug.cx, |workbench, _| workbench.operations().clone());
    operations.read_with(debug.cx, |operations, _| {
        (operations.list().iter())
            .map(|operation| operation.label.clone())
            .collect()
    })
}

#[gpui::test]
fn a_stop_before_configuration_completes_leaves_the_operation_running(cx: &mut TestAppContext) {
    // On entry the held reply leaves the program stopped, not run to its
    // end, so it has a thread for the early stop.
    let mut debug = trusted(cx, &launch_file(), |root| Script {
        stop_on_entry: true,
        faults: vec![Fault::new(
            "configurationDone",
            FaultKind::ReplyAfter(Trigger::Manual),
        )],
        ..script(root)
    });
    let label = tr!("workbench-debug-operation", name = "main").to_string();
    debug.start("main");
    let fake = debug.fake(0);
    debug.until("configurationDone", |_| {
        fake.commands()
            .iter()
            .any(|command| command == "configurationDone")
    });
    let stopped = StoppedBody {
        reason: "entry".into(),
        thread_id: Some(THREAD_ID),
        ..Default::default()
    };
    fake.send(Message::Event(EventMessage::new::<event::Stopped>(
        0, &stopped,
    )));
    debug.wait_state("the early stop", |state| *state == SessionState::Stopped);
    assert_eq!(
        operations(&mut debug),
        std::slice::from_ref(&label),
        "configuration isn't complete"
    );

    fake.release();
    debug.until("the operation's end", |debug| {
        !operations(debug).contains(&label)
    });
}
