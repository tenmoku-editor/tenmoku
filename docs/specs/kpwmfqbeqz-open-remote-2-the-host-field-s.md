---
task_uid: "01ma0e8cqkfvksjakpwmfqbeqz"
task: "T547"
rev: 1
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "tests::remote_connect_hosts::config_hosts_follow_include passes on fixture configs: concrete Host names from ~/.ssh/config and its Includes, patterns with * or ? skipped, several names on one Host line each listed, HostName given where the config has one"
    required: true
    manual: false
  - id: "C2"
    text: "tests::remote_connect_hosts::suggestions_in_order passes: recent hosts (from Open Recent's remote entries) most recent first, then ssh config hosts, then typed history, each host once, each with its source"
    required: true
    manual: false
  - id: "C3"
    text: "tests::remote_connect_hosts::typed_history_persists passes: a recorded host is first on the next load, the list capped"
    required: true
    manual: false
---

# Open Remote 2: the Host field's suggestions, recent hosts then ~/.ssh/config hosts (Include followed, patterns skipped, HostName) then typed history, and which values are ssh hosts (remote 5b) (Mac T2537)

# Open Remote 2: the Host field's suggestions (recent hosts, ~/.ssh/config hosts with Include and HostName, typed history) and what is a valid ssh host

Part 2 of 6 split from T2056 (remote 5b; full slice: `rgt task show T2056`). Design § 2.1. No UI: part 3's
Host step shows these.

## Change

New `crates/fe-workbench/src/remote_connect_hosts.rs` (mod line in `lib.rs`):

- **Suggestions**, in order, de-duplicated by host: recent hosts, most recent first (the hosts of Open Recent's
  remote entries, `fe_config::recent::RecentList`, read only); the concrete `Host` names in `~/.ssh/config`,
  read locally, following `Include` (relative paths from `~/.ssh`, globs expanded), skipping patterns with `*`
  or `?`, each with its `HostName` when the config gives one; then typed history. Each suggestion says its
  source (recent, ssh config, typed). The config path is a parameter so tests use fixture files.
- **Typed history**: hosts the user connected to by typing, kept in the app's state dir
  (`kiln_core::paths::AppPaths`, written with `write_atomic`), newest first, capped (say 50).
- **Validation**: `neon`, `me@box`, `me@box:2222` and `ssh://me@box:2222/srv/app` are hosts (the last also
  gives `/srv/app` for the Folder step); a space, an empty value or another scheme (`http://x`) is "Not an ssh
  host".

## Tests

New file `crates/fe-workbench/src/tests/remote_connect_hosts.rs` (declared in `src/tests/mod.rs`) on fixture
config files in a temp dir.

## Rules (from T2056)

Read the decision sections named in `docs/decisions/j8wvgszah0-remote-development.md` and the design files
`docs/designs/remote-development.md` § 2 and § 3 and `docs/design/design-system.md` ("The Open Remote sheet")
before starting; they are the spec, this card cuts a slice of them. Do not widen --scope; if a file outside it
is needed, block and ask (notes and choices go in your lane's `docs/decisions/<lane>-*.md`, which is exempt).
New tests go in new files, one fn per behaviour, small fixtures, no sleeps for timing (D § 12 spike notes).
Tests drive connects through `crate::set_dialer` and reuse `src/tests/remote_window.rs`'s stand-ins
(`Served`, `neon`, `app`) and `src/tests/remote_connect_cancel.rs`'s askpass session helpers rather than
copies. Gate tests on the affected crates only. Not here: anything the decision assigns to another phase (D § 13).

Reuse before writing: kiln-ui `TextField`/`text_input`, `List`, `Spinner`, `Button` (`.primary()`),
`IconButton`, `Tooltip`; the modal layer (`kiln_shell::ModalId`, as `git_askpass.rs` uses); the link and its
connect in `remote_window.rs` (no second connect path).
