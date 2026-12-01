# Multiple debug sessions: design calls (T497, debugger D23)

`startDebugging` child sessions in fe-dap (`crates/fe-dap/src/session.rs`,
`session/actor.rs`), several sessions in the workbench's `Debugger`
(`crates/fe-workbench/src/debug_session.rs`) and `debug.show_session` as a
switcher (`debug_session/commands.rs`). The module docs are the reference;
these are the calls `r1b9dw3g0g-debugger.md` (§2 reverse requests, §5's
session label menu, §9 "Later", §13 "Scope") left open.

- **fe-dap hands the child to the host.** The client now says
  `supportsStartDebuggingRequest`. An adapter's `startDebugging` becomes
  `DapEvent::StartDebugging { options, reply }`: the child's
  `SessionOptions` are the parent's (adapter, cwd, breakpoints, the
  exception filters chosen since, log mode, timeouts) with the child's
  `configuration` as its arguments, verbatim (no `launch_defaults` merged
  under it: js-debug's child configuration is complete), and its
  `request`. The host starts it with `Session::start` as any session and
  answers with `ChildReply::started`/`failed`; a dropped reply answers
  "child sessions are not supported", which is true of a host that ignores
  the event. fe-dap keeps no parent/child link: each `Session` is
  independent, and stopping one stops none of its children.
- **How a child reaches its adapter.** Over TCP (js-debug's
  `dapDebugServer.js`) the child connects to the port its parent's adapter
  listens on (`AdapterTransport::Port`, already the "connect only, the
  host's process" transport of D21b), as VS Code does with a server
  descriptor. A stdio adapter's child runs an adapter process of its own
  from the same spec. `AdapterIo::port` was already reported; the actor now
  keeps it.
- **fe-dap's catalogue isn't in this card's scope**, so its three new
  answers reuse its keys: "the debug session is ending"
  (`dap-run-in-terminal-ending`), "X isn't supported"
  (`dap-reverse-unsupported`, for a `request` other than launch or attach)
  and "child sessions are not supported" (`dap-start-debugging-refused`,
  for a dropped reply). The workbench answers with its own words
  (`workbench-debug-session-over`, `workbench-debug-untrusted`).
- **One start's tree per window.** The window holds the start's session and
  the children its adapter asks for, theirs too. A new start (or a rerun)
  still replaces them all, as it replaced the one session before: Runs
  (`debug_runs.rs`) follows one debug run per window, and independent
  concurrent starts would need it to follow several. That is a follow-up,
  not this card: js-debug, the card's reason, needs only the tree.
- **The UI follows one session.** `Debugger` keeps `sessions` and a
  `focused` id, and every accessor that said "the session" (state,
  controls, stop location, verification, `session()`, `session_id()`,
  configuration, log, exception filters) now reads the focused one. So the
  toolbar, the run widget, the gutter, hover, Call Stack, Variables and the
  console follow it with no change to their code.
- **`DebuggerEvent`s are the followed session's.** Its consumers outside
  this card's scope (`debug_runs.rs`, `debug_gutter.rs`, `debug_test.rs`)
  match on it exhaustively, so it keeps its shape. Events of a session not
  followed aren't told; a switch tells the new one's state, its stop if
  stopped, and `Breakpoints(path)` for every file either session has
  verification for, so each consumer redraws as if it had changed. A
  second event type, `SessionsEvent`, carries what only this card's code
  needs: `Focused { from, to }` and the output of sessions not followed.
- **What moves the focus.** The user's pick in `debug.show_session`; a stop
  of a session while the followed one isn't stopped (VS Code's rule, and
  js-debug's case: its parent is a launcher that never stops); and a
  followed child's end, which hands the focus to its parent (or the nearest
  live ancestor). A child starting doesn't take it.
- **Stop.** `debug.stop` stops the followed session and its descendants; a
  session that ends, on its own or stopped, has its descendants stopped. An
  ended child is dropped from the list (its end isn't told: Runs would end
  the run); the start's session stays, ended, as before.
- **Console per session.** The console's entries are per session: those of
  sessions not followed are put away (output keeps arriving into them) and
  shown again when followed; the input history is shared. The tool window
  shows once per start, not per child.
- **Exception filters.** A toggle applies to every session of the adapter,
  as the chosen filters were already per adapter.
- **The switcher.** `debug.show_session` lists the sessions not ended, each
  child indented under its parent, the followed one marked "current" when
  there are several (its accessible name too); one session reads as it did
  in v1. The run widget's session menu (§5's "menu once multi-session
  exists") gains Switch Session…, which opens the same picker, while there
  are several. No new command.
- **A child's name** is its configuration's `name` (js-debug names each
  target), else "‹parent› (child)".

## Review round 1

- **F1, ancestry.** A child that ends goes (`Debugger::retire`) only after
  its children are re-parented to its parent, and the UI, if it followed
  it, follows the nearest live ancestor, else the start's session
  (`fallback`). So the followed id always names a kept session.
- **F2, the gutter's wait.** The gutter (`debug_gutter.rs`, out of scope)
  waits for `awaited_generation` and compares `answered_generation`. Those
  were per-session send counters, which don't compare across a switch. They
  now count the store's changes of the file (`Running::changes`), which
  every session counts alike (a child starts from its parent's count), and
  each send records the change it carries. The per-session send numbers
  stay for "only the last send's reply counts".
- **F3.** Picking a session says where it's stopped ("Stopped at line N"),
  or "Running".
- **F4.** A child's going is told (`SessionsEvent::Retired`), and the
  console drops its put-away entries and evaluations.
