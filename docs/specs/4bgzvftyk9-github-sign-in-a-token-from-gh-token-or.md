---
task_uid: "01m9cd5w13bj8yne4bgzvftyk9"
task: "T2417"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-workbench tests::github_auth passes: GH_TOKEN beats GITHUB_TOKEN beats the keychain entry (app id, github.github.com) beats gh auth token; a missing, failing or slow gh gives no token and no toast; under test nothing real is read"
    required: true
    manual: false
  - id: "C2"
    text: "fe-workbench tests::github_auth passes: github.set_token shows a masked field, Enter stores the trimmed value in the keychain and clears the field, Escape stores nothing; github.clear_token deletes the entry; invalidate() after a 401 re-resolves once"
    required: true
    manual: false
  - id: "C3"
    text: "fe-workbench chat_key_tests pass with Keychain\u003cS\u003e and keychain() moved to keychain.rs and used by chat_panel.rs; the command catalogue and typed command id tests list github.set_token and github.clear_token"
    required: true
    manual: false
---

# GitHub sign-in: a token from GH_TOKEN or GITHUB_TOKEN, the system keychain, or the gh CLI, with GitHub: Set Token… (masked, kept in the keychain) and GitHub: Clear Token

# GitHub sign-in: a token from GH_TOKEN or GITHUB_TOKEN, the system keychain, or the gh CLI, with GitHub: Set Token… and GitHub: Clear Token

Part 3 of GitHub pull requests (phase 1). The Pull Requests panel (card 04)
needs a GitHub token. Most developers already have one: `GH_TOKEN` /
`GITHUB_TOKEN` in the environment, or the `gh` CLI signed in. Anyone else
pastes a token once, kept in the system keychain exactly as the chat's
Anthropic key is. No OAuth app, no browser round-trip in phase 1 (device flow
needs a registered Tenmoku OAuth App: a later card).

## What to build

`crates/fe-workbench/src/github_auth.rs`:

- `TokenSource` (a GPUI `Global`, settable in tests, like `KeySource`,
  `chat_panel.rs:175-205`): resolves, on the background executor, in order
  1. `GH_TOKEN`, then `GITHUB_TOKEN` (gh's own order);
  2. the keychain entry: service = the app id (`fe_config::paths::app_id().
     reverse_dns`, as `chat_panel.rs:173` `key_service`), account
     `github.github.com` (the naming rule in
     `kiln/crates/kiln-core/src/secrets.rs:9-18`);
  3. `gh auth token --hostname github.com`, when `gh` resolves on the PATH
     programs are run from, run locally with a 5 s deadline and a 4 KiB cap
     through `run_capped` (`external_format.rs:696`, the ProcessHost tools of
     T2060, 8b7bf59b5); its stdout trimmed; a non-zero exit, a timeout or no
     `gh` is "no token from gh", never an error toast.
  The result is `Option<(TokenOrigin::{Env(name), Keychain, GhCli},
  kiln_core::secrets::Secret)>`, cached per window until Set / Clear or a
  401 from fe-forge (`invalidate()`), which re-resolves once.
  Under `cfg(test)` nothing is read unless the test set a source (as
  `KeySource::of` does), so no test reads the developer's token or runs `gh`.
- Commands (a `#[kiln::command]` impl as `lane_diff.rs:31-40` declares its
  own), context `workbench && !remote`:
  - `github.set_token` "GitHub: Set Token…": a modal of
    `fe_ui::PaletteFrame` with a masked `fe_ui::TextField`, built as
    `CredentialPrompt::render` builds it (`git_askpass.rs:322-333`,
    `:395-405`); Enter stores the trimmed text with `SecretStore::set`,
    Escape cancels; the typed text is cleared from the field after.
  - `github.clear_token` "GitHub: Clear Token": deletes the keychain entry
    (env and gh are untouched; the panel says where a token still comes from).
- The lazily opened keychain: move `Keychain<S>` and `keychain()` from
  `chat_panel.rs:209-260` into a new `crates/fe-workbench/src/keychain.rs`
  (`pub(crate)`), and have `chat_panel.rs` use it. Don't write a fourth
  wrapper. (`plugin_manage.rs:324` and `plugin_host.rs:1311` have their own;
  leave them and record them in Implementation notes.)
- Strings in a new `crates/fe-workbench/l10n/en-US/github.ftl`, listed in
  `src/l10n.rs`.

## Precedent

Chat key from env or keychain with Set/Clear API Key: 10fb7375a (T243) and
`chat_panel.rs` module doc `:19-29`. Run a local program with a deadline:
8b7bf59b5.

## Tests (new files)

`crates/fe-workbench/src/tests/github_auth.rs` (add `mod github_auth;` to
`src/tests/mod.rs`), with a `MemoryStore` and a fake gh runner:

- env beats keychain beats gh; `GH_TOKEN` beats `GITHUB_TOKEN`;
- gh missing, failing or past its deadline gives no token and no toast;
- `github.set_token` shows a masked field; Enter stores the trimmed value
  under (app id, `github.github.com`); Escape stores nothing;
- `github.clear_token` deletes it; a later resolve falls through to gh;
- `invalidate()` after a 401 re-resolves once;
- the chat key tests (`chat_key_tests.rs`) still pass with the moved
  keychain wrapper;
- `command_catalog_tests.rs` / `typed_command_ids_tests.rs` list the two
  commands.

## Implementation notes

Record the remaining keychain wrapper copies (`plugin_manage.rs:324`,
`plugin_host.rs:1311`) for a follow-up into `keychain.rs`.

### What was done (T2417 worker)

- **Reused:** `Keychain<S>`, `keychain()` and the chat's `key_service()`
  moved from `chat_panel.rs` into `keychain.rs` (as `Keychain`, `keychain`,
  `service`); `chat_panel.rs` imports them, so `chat_panel_tests.rs`'s
  `super::Keychain` and `tests/agent_actions.rs`'s `key_service()` resolve
  unchanged. gh runs through `external_format::run_capped` and `Stop`
  (T2060) on a `fe_host::LocalProcess` with `run_process::SystemLoginShell`,
  looked up with `fe_lsp::LoginPath::resolve`. The prompt is built as
  `git_askpass::CredentialPrompt` is (`fe_ui::PaletteFrame` + masked
  `fe_ui::TextField` in the shell's modal layer); the commands are declared
  and handled as `lane_diff.rs` does. Tests reuse `tests::executable`,
  `tests::posix_sh`, `tests::open`, `tests::run_command`, `tests::toasts`.
- **Keychain wrapper copies left for a follow-up into `keychain.rs`:**
  `plugin_host.rs:1301-1311` (`static KEYCHAIN` + `struct Keychain(OnceLock<KeychainStore>)`)
  and `plugin_manage.rs:322` (`struct Keychain`). Both are outside this
  card's scope.
- **The cache** is per window (a `Tokens` global keyed by `WindowId`,
  dropped as the window closes); `token(window, cx)` gives a
  `Shared<Task<Option<WindowToken>>>`, a `WindowToken` carrying its
  `generation`. `invalidate(window, generation, cx)` re-resolves only if
  that generation is still the window's, so a burst or a late 401 for a
  replaced token resolves once (review F2). Set and Clear forget every
  window's token (the keychain is the app's), and their writes go through
  one app-wide queue, one at a time in the order asked (review F1).
- **Review F3:** the counting `SecretStore` test fixture is now
  `tests::CountingStore` (`tests/mod.rs`), which also logs writes in order;
  `chat_rail_tests.rs` (outside the listed scope) drops its private copy
  for it.
- `GH_TOKEN`/`GITHUB_TOKEN` are not added to `chat_panel::SECRET_VARIABLES`
  (what the chat's commands don't inherit): a developer's own `gh` in the
  agent's commands relies on them. The lead may want to decide that.
- `docs/user/src/reference/commands.md` gains the `github` rows from
  `cargo run -p fastedit --example gen_user_docs` (outside the listed scope;
  `user_docs_fresh` fails the gate without it, as for earlier command cards).
