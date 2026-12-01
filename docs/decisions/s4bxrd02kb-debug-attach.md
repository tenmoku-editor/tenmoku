# Attach by pid and with a process picker (debugger D20, T496)

Card D20 of `docs/decisions/r1b9dw3g0g-debugger.md` (§4 attach, §10 ptrace).
`request = "attach"` configurations now start, by a `pid` or with a process
picker. These are the calls the record left open.

## The configuration

- **`Request::Attach(Option<Pid>)`**, with `Pid::Id(u32)` or `Pid::Pick`. The
  pid lives in the request rather than in a new `LaunchConfig` field, so
  every `LaunchConfig` literal built for a launch (debug-test configs, the
  detected ones) stays as it is.
- **`pid`** in `launch.toml` is a positive number, a decimal string, or
  `"pick"`. `${command:pickProcess}` (and codelldb's
  `${command:pickMyProcess}`) also mean a pick, in either file.
- **launch.json** reads an attach's process from `processId`, else `pid`:
  debugpy, delve, cppdbg and js-debug name it `processId`, while lldb-dap and
  codelldb name it `pid`. For an attach these are typed, so they don't go to
  the passthrough map. A launch passes them through as written, as before.
- **What an attach can't do yet** is listed, with the reason it can't start:
  - an attach with no process;
  - `host` or `port` in `launch.toml` (remote attach is later);
  - an attach under the `java` adapter, since java-debug attaches only by
    host and port.
- **Fields the request doesn't read are reported as ignored**, but the entry
  is kept. On an attach that's `args`, `env`, `console` and `stop_on_entry`
  (`stopOnEntry`); on a launch it's `pid`, `host` and `port`.

## The arguments

An attach is sent:

- the adapter's `launch_defaults`, its `name` and `program` (if given: an
  LLDB adapter loads its symbols from it);
- the pid under the adapter's key: `processId` for debugpy and delve, `pid`
  otherwise (lldb-dap, codelldb, and user adapters, whose `adapter_args` can
  add another key);
- `mode = "local"` for delve;
- the LLDB `initCommands`, then `adapter_args`.

It is not sent `args`, `cwd`, `env`, `stopOnEntry` or a console key. The
`StartRequest` is `Attach`.

## The picker

- **`process_picker.rs`** lists the processes running as the user, without
  Tenmoku itself or kernel threads (an empty command line), sorted by name
  and then pid.
  - On Linux they come from `/proc`: a process is the user's when they own
    its `/proc/<pid>`, as they own `/proc/self`. This needs no `unsafe` call
    to `getuid`.
  - Other Unixes run `ps -x -o pid= -o command=`. Windows lists none.
- **The picker isn't tied to the debugger**: it takes `on_pick(pid)` and
  `on_dismiss` callbacks.
- **The pick is the start's first step.** It comes after the trust and
  blocker checks and before the pre-launch task.
  - The picker shows on a `window.defer`, as `debug.start_with_args` shows
    the configuration picker, because a start is often confirmed from inside
    another picker's update.
  - Picking a process carries the same numbered start on. Dismissing the
    picker gives the start up. A start that was given up meanwhile (by
    `debug.stop` or a new start) ignores a later pick.
  - Every start picks afresh, reruns included, as VS Code does.

## The ptrace toast

- **An attach that fails names the process and the scope.** On Linux, when
  an attach fails with a ptrace or permission error from any adapter, the
  toast names the process, `kernel.yama.ptrace_scope` and its value, and
  says that at 1 a debugger can attach only to programs it launched.
  - Any adapter counts, not only native ones, because debugpy attaches by
    pid through gdb.
  - The session records the pid it attached to (`Running::attach`) so the
    failure handler knows the session was an attach.
- **A launch's refusal is unchanged.**
