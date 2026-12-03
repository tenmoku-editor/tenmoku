//! The environment a command the chat runs gets: the user's, less the
//! editor's own secrets.

use crate::agent_command::{Limits, Prepared, Program, RunningCommand};
use crate::chat_panel::KEY_VARIABLE;

#[test]
fn a_command_does_not_inherit_the_chat_key_but_keeps_the_rest() {
    // SAFETY: this variable is read by no other test in this process.
    unsafe { std::env::set_var(KEY_VARIABLE, "sk-test-secret") };
    let prepared = Prepared {
        argv: vec!["/usr/bin/env".to_owned()],
        program: Program::Given("/usr/bin/env".into()),
        cwd: std::env::temp_dir(),
        path: None,
    };
    let ran = RunningCommand::start(prepared, Limits::secs(10))
        .unwrap()
        .wait();
    let text = ran.output.text();
    assert!(
        !text.lines().any(|line| line.starts_with(KEY_VARIABLE)),
        "{text}"
    );
    assert!(!text.contains("sk-test-secret"), "{text}");
    assert!(text.lines().any(|line| line.starts_with("PATH=")), "{text}");
}
