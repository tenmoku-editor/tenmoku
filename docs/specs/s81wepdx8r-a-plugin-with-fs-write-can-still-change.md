---
task_uid: "01m8r67n9kgy7wras81wepdx8r"
task: "T2250"
rev: 2
type: "bugfix"
complexity: "m"
criteria:
  - id: "C1"
    text: "A project-file lsp.python_environment written after trust starts no Python language server until the user allows it in the consent prompt, which names the environment; one there at first trust starts unasked"
    required: true
    manual: false
  - id: "C2"
    text: "A consented project server whose command is a relative path under a workspace root asks again before launching once that file's content changed"
    required: true
    manual: false
  - id: "C3"
    text: "A consented project server whose args name a script file under a workspace root asks again before launching once that script's content changed; unchanged files launch unasked"
    required: true
    manual: false
---

# A plugin with fs.write can still change what a consented project language server runs: lsp.python_environment, a relative command's file under the root, a script named in args (T2243 follow-up)

Follow-up of T2243 (security review F2), from its spec's "Not covered" note (docs/specs/vax57jc2k8-a-plugin-granted-only-fs-write-workspace.md, Implementation notes).

## The defect
T2243 makes a project-file language server ask before a (command, args, env) triple the project file changed after trust starts. A plugin granted only `fs.write:workspace` can still change *what runs* without changing that consented triple, in three ways:

1. **`lsp.python_environment`** (fe-config settings.rs:1725): a project value picks the environment whose `bin` a Python server's program is looked up in. Writing it to `.tenmoku/settings.toml` points pyright/pylsp/ruff at a planted executable.
2. **A relative `command` resolved under the root** (fe-lsp launcher.rs:707-717): with a consented `command = "./tools/ls"`, the plugin replaces the file at that path.
3. **Script files named in `args`** (e.g. `args = ["server.js"]` or `["-m", "pkg"]` under the root): the plugin edits the script; the triple is unchanged.

## The fix
- (1) Treat a project-file `lsp.python_environment` as part of what runs: it joins the consented record (asked about like a changed triple, granted at first trust, with the prompt naming the environment). Reuse T2243's `lsp_consent::project` record and prompt; no new consent store.
- (2) and (3): a consented project server whose executable or a script argument resolves to a file under a workspace root asks again when that file's content changes (record a content hash at consent; compare at launch). Files outside the roots are out of scope (fs.write:workspace can't reach them).
- The prompt says why it's asking ("the file it runs changed").

Scope it to fe-workbench's lsp_consent / lsp_project_consent / lsp_consent_prompt and their tests, plus fe-lsp only if the python env lookup must expose the resolved bin.

## Implementation notes

- **Record.** T2243's `[[project]]` record in the consent file gains `python_environment` (decision and the setting's value) and `[[project.run]]` entries (server name, decision, and each file it runs as path to content hash and canonical path). No new store. `ConsentStore::record_project` now takes a `ProjectRecord` of changes (`ProjectRecord::lay_over`), used for the session's decisions too.
- **Environment (C1).** A project `lsp.python_environment` other than the user's, with no grant, is pending (`Subject::Environment`). Python's servers keep the environment granted before; with none, every Python server is handed `enabled = false`, a running one too, as T2243 stops a built-in. The built-in names come from the new `ServerSpec::builtin_python_names`.
- **Files (C2, C3).** lsp_project_consent/run_files.rs lists them: the program as the launcher finds it (the new `LoginPath::program`, which is `resolve_local`), a Python server's environment's interpreter (added beyond the spec: its shebang scripts and the server run it), and the scripts the arguments name, including Node's extensionless and directory forms and `python -m pkg` (whole package, less `__pycache__`). Only files under a trusted root read this session, the project's folder or the server's root count. "Script" means a script or module extension, a `#!` line, an execute bit, or an interpreter's first file operand, so a server's log or config argument doesn't ask at every launch.
- **Review round 1.**
  - F1: a directory's content (`workspace_tree_hash`, the package walk with a `Walk` option) includes where each symlink resolves and, under a trusted root, what's there, each directory walked once. Extension package hashes are unchanged.
  - F2: the files decided on before, allowed or declined, are tracked: one the arguments still name is read whatever it looks like now, and a missing one is recorded as `missing`, so deleting it asks. `Consented::files` holds the whole `FilesEntry` for the gate to know them.
  - F3: `package.json`'s `main` is resolved as Node does, never reading another `package.json`, so nothing recurses.
  - Also: what `-r`, `--require`, `--import` and `--loader` name is read whatever it looks like, as is the operand after another flag's value, and `env python3 -m pkg` reads the package.
- **Review round 2.** F4: a directory counts as followed only once it's walked, so a `__pycache__` link left out no longer hides what another link to the same directory leads to. Also: a `-m` module or package decided on and then removed is recorded as `missing`, and the launch gate counts files under the same roots as the settings reads.
- **Which servers are checked.** Those with a consented command, arguments or environment, and Python's in a consented project environment.
- **Where.** Every trusted settings read hashes them off the main thread (`project::Scan::load`), and `ConsentGate` checks them again at each launch (`check_files`). A mismatch refuses the launch and has the settings read again; the read turns it into a pending `Subject::Files` and hands the server `enabled = false`, so allowing it starts it through the manager's own reconcile. A launch passes if every file it runs is as recorded.
- **Legacy records** from T2243 hold no files, so their servers ask once for any workspace file they run, as `Invocation::package_hash` does for old extension grants. A file that can't be read whole never matches, and is asked about once.
- **No new task per gate.** A first version spawned a listener of its own as the first gate was built, and `restore_clean_editors::restored_clean_files_stay_clean` then failed every run (60 of 60), passing without the spawn. That test appears to depend on the test scheduler's order to release a quit window's layout claim before the next launch (inferred from kiln-shell's layout.rs, not traced); it also failed once in an earlier lane's gate (run 01m7y6tyb8dx6v888mwnaahb1r), so it's worth a follow-up.
- **Carried finding T2152 F1** (launcher.rs): already fixed by T2234 (commit 285c1e37e, tests/launcher/regroup_kill.rs); no change.
- **Reused:** the consent file, lock and atomic write (`ConsentStore`), T2243's pending list, prompt and Runs/Argument/interpreter lines, `hash_file`, the gate's wake channel (`wake`, which now also calls `project::read_refused`), the package walk (`package_hash_of`, now able to skip a directory name), `Invocation::runs_arbitrary_code`, fe-lsp's `effective_spec`, `serves_python` and `python_env`, and the LSP tests' `Lsp` harness.
- **Not covered (follow-ups, same root cause):**
  - Python's default environment: with no project `lsp.python_environment` and no project command, a plugin can write `.venv/bin/pyright-langserver` (and `.venv/bin/python`) and a built-in Python server runs it unasked. Likewise a project `languages` entry adding `python` to another server, which then looks its program up in that `.venv` first.
  - A built-in or user server whose bare command a user `PATH` entry finds under the root is not checked, having no project consent.
  - What a script imports or loads beyond what the arguments name: sibling modules, site-packages, `node_modules`, a `#!` interpreter under the root, files named in `NODE_OPTIONS` or code given to `-c`/`-e`.
  - A file under the root that a program other than a listed interpreter runs, if it had no script extension, `#!` line or execute bit when it was consented to (so was never tracked).
  - A symlink in a package leading outside the trusted roots is recorded by where it resolves, not read.
  - Compiled Python in `__pycache__`: it's left out because runs write it, but Python loads a `.pyc` planted there in place of the source if its header matches (or is an unchecked-hash one). Setting `PYTHONPYCACHEPREFIX` outside the workspace for checked servers would close this.
  - A write between the gate's hash and the process opening the file isn't seen: there is no snapshot, unlike extension packages.
  - `notebook_kernel::interpreter` takes the same setting and has no caller yet; a caller should pass it the consented value.

