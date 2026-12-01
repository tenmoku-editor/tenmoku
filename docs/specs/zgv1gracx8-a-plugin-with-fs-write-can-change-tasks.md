---
task_uid: "01m8r67zdd3z8bwyzgv1gracx8"
task: "T2251"
rev: 6
type: "bugfix"
complexity: "l"
criteria: []
---

# A plugin with fs.write can change tasks.toml, launch.toml or .vscode/launch.json after trust: ask before a changed task or launch configuration runs (T2243 follow-up A)

Follow-up of T2243 (security review F2). Split from its rev 2 after the worker's survey (commit bea952b90): this card is the tasks and launch configurations part. The git part is two cards of their own (see "Out of scope").

## The defect
A plugin granted only `fs.write:workspace` can write `.tenmoku/tasks.toml`, `.tenmoku/launch.toml` and `.vscode/launch.json` under a trusted root. Each names programs the editor runs (Run Task, `:make`, pre-launch tasks, the automatic `git.pre_commit_checks`, Debug/launch). T2243's grant-time warning names these files, but nothing asks when one changes after trust.

## The fix
Extend T2243's rule (lsp_consent::project: grant what's there at first trust, ask before anything changed since) to task and launch configuration entries: one whose command/program/args/env changed since trust asks once before it runs. Gate at the two places every start goes through, `Workbench::run_task_with` (task_run.rs) and `start_config` (debug_session.rs), so `:make` and pre-launch tasks are covered too. The automatic pre-commit check never prompts: a changed check waits for consent and says so (changes.ftl). Record at first trust in workbench_root.rs.

Existing code to reuse: `ConsentStore` and `forget_untrusted` (fw/lsp_consent.rs, fw/lsp_project_consent.rs), and the prompt's `Waiting` queue (fw/lsp_consent_prompt.rs).

## Out of scope
- Git hooks and program-running `.git/config` keys: the record and automatic reads (fe-git) and the asks on git actions are separate cards (T2253, T2254).

### Audit: tasks and launch configurations

| File | Read at | Run at | In rev 2 scope |
|---|---|---|---|
| `.tenmoku/tasks.toml` | `task_defs::load`: fw/task_commands.rs:84, fw/pre_commit_checks.rs:680, fw/debug_session.rs:947 | `Workbench::run_task_with`, fw/task_run.rs:408. Callers: fw/task_commands.rs:478,508,533, fw/run_widget.rs:596, fw/quickfix_fill.rs:381 (`:make`), fw/debug_session.rs:1194 (pre-launch) | task_run.rs, debug_session.rs and quickfix_fill.rs are not |
| `.tenmoku/tasks.toml`, automatic | the same, for `git.pre_commit_checks` labels | `RunProcess::start`, fw/pre_commit_checks.rs:436, each time the staged set changes, with no user action | yes |
| `.tenmoku/launch.toml`, `.vscode/launch.json` | `launch_defs::load`, fw/debug_session.rs:953 | `start_config`, fw/debug_session.rs:1138, reached from `start_named` (:1038, rerun) and `start_debug_configuration` (:1115, picker at fw/debug_session/picker.rs:255) | debug_session.rs and picker.rs are not |

- fw/task_run.rs:408 and fw/debug_session.rs:1138 are the two places every start goes through. Gating the in-scope callers instead leaves `:make` and pre-launch tasks open, and no launch start is in scope.
- `.vscode/launch.json` names programs too, and a plugin can write it: it belongs in the rule, though the spec doesn't name it.
- Test lenses and debug-test build their own tasks and configurations (fw/test_commands.rs:268, fw/debug_test.rs:437,520); they don't load tasks.toml or launch.toml.
- `tasks.rerun_last` replays the `Task` last run, not a new read.
- A terminal tab's rerun and a project `[debug.adapters]` need nothing: the tab keeps its task, and a project file can't set an adapter (fe-config/src/debug_settings.rs:3-5).

## Implementation notes

Paths are under `crates/`; `fw/` is `fe-workbench/src/`.

**The rule** is in fw/run_consent.rs (module docs). A consent is to an entry's `Runs`, keyed by (canonical folder, file, name): a task's shell line or argv, `cwd` and `env`; a configuration's also its adapter, request, pre-launch task and `adapter_args` (keys in order). `group`, `default`, `problem_matcher`, `console` and `stop_on_entry` aren't part of it. `.vscode/launch.json` is covered as the two `.tenmoku` files are.

**Where it's gated.**
- `Workbench::run_task_with` (fw/task_run.rs) holds a task, and runs it once allowed, so a held `:make` still fills its list.
- `start_config` (fw/debug_session.rs) gates the configuration and its pre-launch task together, before either runs. The arguments a start adds now go on after the gate, so they aren't part of the consent.
- fw/pre_commit_checks.rs never asks: the row says it didn't run, and a decision starts the round over.

**Which entries are gated.** Only ones read from the folder's own files. `Source::File` alone isn't enough: Go and pytest test runs build `Source::File` tasks (fw/test_runnables.rs:459), and tests build both kinds by hand. A field on `Task` would touch every constructor, most out of scope, so `task_defs::load` and `launch_defs::load` note what they read: the folder, and each entry's file, name and `Runs`. The gate applies to an entry noted for the window's folder (review round 1, F2; it replaced a process-wide set of names). Two limits: a made task that runs exactly what the folder's file says under its name is gated as that entry; and code that changed what an entry runs between its read and its start would have to note the result. None does today.

**When the record is made** (round 1, F1). `load` reads the consent file and, with no record, the three files on the main thread, inside the window's `TrustChanged` handler. The plugin host widens plugins' `fs` roots with a call it defers from that event, so it runs afterwards. The read takes only regular files up to 4 MiB, and only the tasks file and the two launch files, not the build files detection reads. This relies on `plugin_host::workspace_changed` staying deferred; `a_task_written_as_soon_as_the_folder_is_trusted_waits_for_consent` covers the read being done by the end of the trusting update, not the plugin host's order.

**Choices worth checking.**
- Don't Allow keeps what was granted before: putting the old command back runs it unasked. Running a refused entry again says it was refused and doesn't ask, as T2243's rule does.
- The held start's prompt shows in the window that started it, active or not. Server prompts still wait for the active window.
- The record is made from an `observe_new` hook in fw/run_consent.rs, as fw/debug_session.rs follows trust, not in fw/workbench_root.rs: `Workbench::new` (out of scope) calls nothing there that could subscribe once. fw/workbench_root.rs is unchanged.
- Untrusting forgets through `lsp_project_consent::forget_untrusted`, so it runs when that does.

**Tests.** fw/tests/run_consent.rs, on the debug tests' harness (`debug_session::trusted`) and `terminal_tabs_tests::{run, until}` (round 1, F3), and one in fw/tests/pre_commit_checks.rs. Four existing test files rewrote a tasks file after trusting the folder; they now answer the prompt, or trust the folder again: fw/task_commands_tests.rs, fw/tests/run_widget_b3.rs, fw/tests/run_widget_debug.rs, fw/tests/pre_commit_checks.rs.

**Reused:** `ConsentStore`, its lock and atomic write; `forget_untrusted`; the prompt's `Waiting` queue, `push_before`, `lines_text`, `push_interpreter` and the project footer.

**Not covered (follow-ups).**
- The content of a workspace file a consented command runs (a script, a program under the root), as T2250 covers for language servers.
- Detected tasks and configurations: what Makefile, package.json or Cargo.toml make them run.
- A folder with no record of its own (a subfolder of a trusted one, opened for the first time after a plugin wrote into it) consents to what's there, as T2243's project settings do.

### Audit: git (for T2253 and T2254)

Probed with a scratch test and script (not committed), git 2.42.1, a program planted in the repository's own config or hooks:

| Call | Ran | User action needed |
|---|---|---|
| `Repo::status_split`, `Repo::status` (gix, in process; fw/git.rs:748 on each refresh) | `filter.<name>.clean` | no |
| `Repo::listed_files` (`git ls-files`), `has_staged` and `staged_patch` (`git diff --cached`) | `core.fsmonitor` | files picker, commit, draft |
| auto-fetch's `git fetch` (fw/git_auto_fetch.rs:471) | `reference-transaction` hook | no |
| `git add` (stage) | `post-index-change` hook | stage |
| `git blame` (fw/git_blame.rs:1183) | `diff.<name>.textconv` | line commit |

So the spec's "they run only on a user action" doesn't hold: a plugin that writes `.git/config` and `.git/info/attributes` gets a program run by the next status refresh once a tracked file's stat changes. gix `blame`, gix open and `for-each-ref` ran neither the filter nor the fsmonitor.

- Where git runs: fe-git/src/cli.rs:73 (every CLI call of fe-git), gix in fe-git/src/index.rs and lib.rs, and spawns outside fe-git at fw/git_remote.rs:660,711, fw/git_stage.rs:1010, fw/git_blame.rs:1183, fw/pre_commit_checks.rs:656 (already passes `core.fsmonitor=false`) and fe-acp/src/claude.rs:332.
- Callers that run hooks or filters: fw/git_commit.rs, git_stage.rs, git_branch.rs, git_branch_menu.rs, git_stash.rs, git_remote.rs, git_auto_fetch.rs.
- The record has to cover more than `.git/hooks` and `.git/config`: the common git directory of a linked worktree, `config.worktree`, files named by `include.path`/`includeIf`, the `core.hooksPath` directory, and a `.git` created after trust. Keys include `core.hooksPath`, `core.fsmonitor`, `core.sshCommand`, `core.askPass`, `core.gitProxy`, `credential.*.helper`, `filter.*.{clean,smudge,process}`, `diff.external`, `diff.*.{command,textconv}`, `merge.*.driver`, `gpg.program`, `gpg.*.program`, `remote.*.{uploadpack,receivepack,vcs}`, `url.*.insteadOf` and `protocol.*.allow`. This list is from git's documentation and is not exhaustively traced.
- Aliases need no check as far as the editor goes: git ignores an alias that hides a built-in command, and the calls seen here name built-ins.
