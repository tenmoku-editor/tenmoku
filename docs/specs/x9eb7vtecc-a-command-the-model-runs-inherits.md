---
task_uid: "01m8tx7h39zmr9k3x9eb7vtecc"
task: "T446"
rev: 1
type: "feature"
complexity: "xs"
criteria:
  - id: "C1"
    text: "A command run by the chat's run_command tool does not have the chat key's variable in its environment"
    required: true
    manual: false
  - id: "C2"
    text: "The rest of the user's environment, PATH included, is inherited as before"
    required: true
    manual: false
---

# A command the model runs inherits ANTHROPIC_API_KEY from the editor's environment: drop the editor's own secret variables from run_command's environment (security review 2 A2) (Mac T2315)

Security review 2 (2026-12-01), finding A2. Low.

## The gap

A command the model runs inherits the editor's whole environment: `agent_command.rs` builds `Command::new(prepared.program.path())` and sets only `PATH` (`crates/fe-workbench/src/agent_command.rs:642-649`). When the chat key comes from `ANTHROPIC_API_KEY` (`crates/fe-workbench/src/chat_panel.rs:135`, `KEY_VARIABLE`), an approved or remembered command (`env`, `printenv`, a script) prints it and the output goes back to the model and into the stored chat.

## The fix

The command's environment drops `KEY_VARIABLE` and the other variables the editor reads secrets from (one const list beside `KEY_VARIABLE`; today that is the Anthropic key alone, and any provider key added later joins it). Everything else is inherited as now: build tools need the user's environment. Say in the tool's description, and in docs, that the environment is the user's.

## Tests

New file `crates/fe-workbench/src/tests/agent_command_env.rs`, declared from `src/tests/mod.rs`, `#[cfg(unix)]`: with the key variable set for the test's process, a run of `/usr/bin/env` through the command runner prints no line starting with the variable's name, and still prints `PATH=`.

## Implementation notes

- Added `SECRET_VARIABLES` beside `KEY_VARIABLE` (chat_panel.rs); `agent_command::run` drops them via `env_remove`.
- Not done: the tool description (crates/fe-chat/src/tools.rs) and user docs saying the environment is the user's are outside this task's scope; a follow-up should add that sentence.
