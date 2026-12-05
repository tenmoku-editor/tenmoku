---
task_uid: "01m916zm4d1f2jp4jbxk1qgxp0"
task: "T815"
rev: 2
type: "bugfix"
complexity: "s"
criteria:
  - id: "C1"
    text: "Regression test tests::draft_type_change::a_file_that_became_a_symlink_is_drafted_from_not_left_out (new src/tests/draft_type_change.rs, base API only, unix): a committed file staged as a symlink; Draft from diff sends its patch (both of git's headers for that one path) and doesn't list it as left out. At base it fails on a bare assert! or assert_eq!"
    required: true
    manual: false
  - id: "C2"
    text: "The guard in staged_diff (git_commit.rs ~703) still answers Denied when the patch has a header for any other path: a patch is accepted only if every diff --git header names this file's path (a test with a crafted second path)"
    required: true
    manual: false
  - id: "C3"
    text: "The reverse change, a symlink staged as a file, is drafted from too (second test in the same file)"
    required: true
    manual: false
---

# Draft from diff leaves out a file that became a symlink (or a symlink that became a file): its two diff --git headers read as an unvetted file (T1592 review F8; T2254 part 1) (Mac T2345)

# Draft from diff leaves out a file that became a symlink (or a symlink that became a file): its two diff --git headers read as an unvetted file (T1592 review F8; T2254 part 1)

Split from T2254 (rev 1), part 1: "Also carries T1592 F8 (fw/git_commit.rs)". T1592 (Draft from diff, eebe25a99) review r2, medium F8, carried:

> a file↔symlink type change gives two `diff --git` headers for one path, so the "more than one header → Denied" guard wrongly drops it.

The guard, in `staged_diff` (crates/fe-workbench/src/git_commit.rs ~700):

```rust
let headers = patch.lines().filter(|line| line.starts_with("diff --git "));
if headers.count() > 1 {
    return Ok(StagedDiff::Denied);
}
```

Keep what it guards: no file that `chat_context::refusal` didn't vet may reach the model. fe-git passes `--literal-pathspecs` (memory: a literal pathspec also matches files under a same-named directory), so check each header's paths, not the count. Tests: follow `src/tests/draft_commit_message.rs` (its `git` helper and the scripted provider).

No dependency: it can land before the rest of T2254. Git and the regression rules below apply.

## Working rules (every T2254 child)

- Reuse T2243's consent machinery: `ConsentStore` and `forget_untrusted` (crates/fe-workbench/src/lsp_consent.rs, lsp_project_consent.rs), the native prompt and its `Waiting` queue (crates/fe-workbench/src/lsp_consent_prompt.rs). T2251's landing (3236045ff) is the closest precedent: it added a consent kind in lsp_consent.rs, a prompt kind in lsp_consent_prompt.rs and strings in extensions.ftl.
- What changed since trust comes from T2253's record (the program-running hooks and config keys recorded at first trust, across every config file git reads). Don't record anything again here.
- Tests: a real repository set up like `src/tests/draft_commit_message.rs`'s `git` helper (`GIT_CONFIG_GLOBAL=/dev/null`, `GIT_CONFIG_NOSYSTEM=1`), the root trusted with `set_root_trust(true, cx)` (T2242 will make untrusted roots run no git, so trust it either way). The hook or program writes a marker to an absolute path outside the root. Answer the prompt with `cx.simulate_prompt_answer(..)` and read it with `cx.pending_prompt()`, as `src/tests/run_consent.rs` does.
- Regression tests go in the new `src/tests/<name>.rs` this card names, declared from `src/tests/mod.rs` (the declaring line is the only mod.rs change), and compile against the base API only: the regression stage overlays every `**/tests/**` and `**/*_tests.rs` file onto the base. The first check that fails at base is a bare `assert!(..)` or an `assert_eq!` (a custom-message `assert!` reads as an error, not a failure). A test-only switch goes in that test file, read from the fix under `#[cfg(test)]`. Tests that need the fix's new API go in a `#[cfg(test)] mod tests` inside the new src file, not in `tests/` or a `*_tests.rs` file.
- If the change needs a file outside the scope, stop and ask for a respec. Linux-OK.

## Implementation notes

- `staged_diff`'s header count is replaced by `names_only`: every `diff --git`
  header must name the file's path, plain or quoted.
- Quoted headers are decoded with the existing `git_blame::unquote`
  (crates/fe-workbench/src/git_blame.rs), not a second copy. It needs
  `pub(super)`: git_blame.rs was added to the scope (rev 2) for that.
- The tests needing `names_only` are `header_tests` in git_commit.rs.
- For a follow-up: `tests/draft_type_change.rs` copies three helpers that are
  private to `tests/draft_commit_message.rs`, outside the scope. They should
  move to the crate's test support module (crates/fe-workbench/src/tests):
  - `git`: draft_commit_message.rs:25, draft_type_change.rs:20
  - `draw`: draft_commit_message.rs:142, draft_type_change.rs:100
  - `dispatch`: draft_commit_message.rs:149, draft_type_change.rs:107
