---
task_uid: "01m9na3ftdrd6wwdgfwh2er3bd"
task: "T533"
rev: 3
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "`RemoteLauncher` implements fe-lsp's ServerLauncher: launch spawns through ProcessHost and its ServerIo is the child's channel; `finds` asks the host's `which` (crates/fe-remote-client/tests/remote_lsp_launcher.rs runs a fake server from fe-lsp's test fixtures on an in-process server)"
    required: true
    manual: false
  - id: "C2"
    text: "A remote window's workbench uses RemoteLauncher wrapped by the existing ConsentGate (set_server_launcher is App-global today: make the choice per workbench), and a local window still uses LocalLauncher (crates/fe-workbench/src/tests/remote_lsp.rs)"
    required: true
    manual: false
---

# Remote language servers: a RemoteLauncher for fe-lsp over ProcessHost, chosen for remote windows under the consent gate, with "on neon" in the status tooltip (remote 6b) (Mac T2069)

# Remote language servers (remote 6b)

D § 5 ("Launchers that already exist get remote impls": fe-lsp ServerLauncher at launcher.rs:241, set_server_launcher, ConsentGate), § 2.2 (opaque payloads, host paths), § 9 (trust gates launch as before). Design § 5 (Language servers).
lsp.rs is also in ready T1739 and T1741: rebase. Pausing and resyncing a server over a dropped link is T1991.

## Rules
Read the decision sections named above in `docs/decisions/j8wvgszah0-remote-development.md` (and the design file `docs/designs/remote-development.md` where cited) before starting; they are the spec, this card only cuts a slice of them. Do not widen --scope; if a file outside it is needed, stop and respec (notes and choices go in your lane's `docs/decisions/<lane>-*.md`, which is exempt). New tests go in new files, one fn per behaviour, small fixtures, no sleeps for timing (D § 12 spike notes). Gate tests on the affected crates only. Not here: anything the decision assigns to another phase (D § 13).

## Implementation notes

- **RemoteLauncher** (`crates/fe-remote-client/src/lsp_launcher.rs`) is built on fe-host's
  `ProcessHost` (spawn, `which`, `login_path`) and `FsHost` (`stat`, for `finds` of a command
  with a directory), so it works over any window's hosts, `RemoteHost` or the workbench's
  `PendingHost`. Reused: `ProcSpec::on_login_path` for the server's `PATH`, fe-lsp's
  `lsp-server-not-found` message (so fe-lsp's install hint still wraps it), `blocking::Unblock`
  for the async pipes (as fe-lsp does on Windows), and the shape of fe-lsp's `LocalProcess`
  for the exit wait (a thread reaping through `ProcessExit::wait`, kill through `ProcessKill`).
  `pid()` is `None`: the memory report must not read a host pid here.
- Host calls go over the link, so a launch's lookup and spawn run on a thread of their own:
  the launch returns as soon as its `LaunchCancel` fires, the worker checks it again after
  the lookups and before it asks the host to spawn (so a stopped launch starts nothing),
  and a program whose spawn was already asked for is dropped there, which ends it on the
  host. `finds` gives up after
  `SERVER_FIND_WITHIN` (10 s; `finding_within` for tests).
- Lookup: a bare command is the host's `which` on its login `PATH`; with a `PATH` in the
  spec's env, the bare name goes to the host to look up on that (`finds` asks `/bin/sh -c
  'command -v'` there with that `PATH`); a command with a `/` is under the root unless
  absolute. Known limits: a leading `~` isn't expanded (the host's home isn't known here).
- **Per-workbench choice** (`crates/fe-workbench/src/lsp.rs`, `Workbench::server_launcher`):
  a remote window gets `RemoteLauncher` over its `hosts.process`/`hosts.fs`, a local one the
  app's `set_server_launcher` launcher, else `LocalLauncher`; `ConsentGate` wraps either.
  `ConsentGate::finds` (lsp_consent.rs) now asks its inner launcher, so a remote window's
  add-ons (ruff) are looked for on its host; before, fe-lsp's default (a local lookup)
  answered for every launcher. The old "no server in a remote window"
  trust override is gone: servers start under the host's trust keys
  (`Workbench::trust_keys`).
- **Consent in a remote window** is kept to what this machine can check: extensions' servers
  (packages on this machine, granted and snapshot here) aren't handed to a remote window's
  manager, the project file isn't read (so no project-defined server runs and nothing is
  withheld), and the gate gets no project file. Only the user's own settings' servers run
  there. A remote window's gate is `ConsentGate::on_host()`: a launch its app-global grants
  match (by name, command and arguments, such as a user's server spelled as an extension's)
  is refused with PermissionDenied (`workbench-extensions-lsp-consent-on-host`) before any
  snapshot binding, so no path to this machine's package or snapshot reaches the host, and
  nothing is recorded or asked again for it. Follow-up: host-qualified consent records and
  remote extension packages (contents verified on the host).
- Remote windows resolve the root and each file through `hosts.fs` (`Resolver`), on a thread
  of their own (a host call can wait on the link; an executor thread mustn't). A name that
  doesn't resolve is a new file only if its folder's listing hasn't it (`FsHost::list_dir`,
  which RemoteHost has; `read_link` it hasn't): a dangling symlink resolves to nothing, as
  here, and so does a name whose folder can't be listed; the paths servers give
  diagnostics for are kept as given (no round trip per event on the server thread).
- Follow-ups outside this card's scope (review round 1 F4, F5): fe-lsp's own disk reads for a
  remote root (Python environment discovery, which can pick this process's `VIRTUAL_ENV`;
  marker-root search; rust-analyzer exclusions; navigation's `File::open` of unopened targets)
  need a host seam in fe-lsp; watched-file and file-operation notifications
  (lsp_watched_files.rs, lsp_file_operations.rs) still resolve and stat on this machine.
- A remote window's jdtls gets no java-debug bundles (`set_java_bundles` and the manager's
  start both skip a remote window): the jar is found on this machine, at a path the host
  doesn't have. Follow-up: find java-debug on the host.
- Workspace edits in a remote window (review F10, `workspace_edit.rs`): only open files take
  them. An edit with a closed-file target or a create/rename/delete anywhere in it (any
  `Depends` branch included) is refused whole before anything changes
  (`workbench-workbench-edit-on-host`), pushed or asked for by the user, since those read,
  write and stat files on this machine. An open buffer is matched by its host-resolved
  path (`Workbench::lsp_resolved`, the resolver's per-buffer cache), not by local
  `resolve`. Neither the root's canonicalization nor the opened-files set (which resolves
  locally) is asked for unless a closed file is edited. Follow-up: write closed files, and
  make file operations, through the window's `FsHost` off the UI thread, then lift the
  refusal.
- Status tooltip: in a remote window each tooltip starts with "Running on <host>"
  (`workbench-lsp-status-on-host`).
- C1 test: fe-lsp's `FakeServer` answers through a host program (`/bin/sh` relaying its stdio
  to two FIFOs in the root), so `initialize`/`initialized` and stop cross the real channel.
- Reused fe-test-support's `park_then_draw` in tests/remote_lsp.rs. Copy left:
  `executable` in crates/fe-remote-client/tests/remote_lsp_launcher.rs:50 repeats
  fe-test-support's `executable_script` (crates/fe-test-support/src/script.rs:12), which
  fe-remote-client can't use: fe-test-support depends on GPUI. Shared home: a GPUI-free
  test-support module (fe-host's or fe-test-support split).
