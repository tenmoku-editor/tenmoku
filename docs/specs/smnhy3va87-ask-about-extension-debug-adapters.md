---
task_uid: "01m8wk962d268p5nsmnhy3va87"
task: "T800"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "An extension debug adapter awaiting consent is asked about through lsp_consent_prompt.rs's existing queue (extended, not copied): allowing it lets the adapter launch, declining keeps it held, and a test shows both"
    required: true
    manual: false
  - id: "C2"
    text: "After a change that revokes consent (the package changes), the prompt asks again, and a test shows the renewed ask and grant"
    required: true
    manual: false
  - id: "C3"
    text: "{\"stage\":\"vet\"}"
    required: true
    manual: false
  - id: "C4"
    text: "{\"stage\":\"test\"}"
    required: true
    manual: false
---

# Ask about extension debug adapters through the consent prompt queue, so a user can allow or decline one and is asked again on a change (follow-up of T662 F21)

# Ask about extension debug adapters through the consent prompt queue

The follow-up of T662's review finding F21. On 2026-12-03 the lead filed this as its own card, following the
user's standing ruling on T662 to narrow it and file the rest.

## Problem

T662 gates extension-contributed debug adapters by lsp_consent.rs's consent rules (grant, decline, ask again
on a change), but nothing in the app asks about a pending adapter or calls grant/decline. So no user can allow
an extension adapter, and "a change asks again" can't be reached. D14 (installing adapters) depends on this.

## What to build

Extend the existing consent prompt queue in `crates/fe-workbench/src/lsp_consent_prompt.rs`, which already
serves LSP servers, project settings and run files, to pending debug adapters as well. Don't copy it
(AGENTS.md, "Reuse before you write"). Put the strings in `crates/fe-workbench/l10n/en-US/debug.ftl`. If the
Workbench call that polls the prompt needs a one-line change, add its file to scope with `rgt task respec --scope`.

## Not in this card

Running adapters from package snapshots (T799).

## Implementation notes

- **Reused, extended.** `lsp_consent_prompt.rs`'s queue (`ConsentPrompt`, `Asking`, `ask_in`, `next_waiting`,
  `ask_waiting`) takes a fourth kind, `Waiting::Adapter`. The text comes from helpers now shared by the server's
  and the adapter's prompts (`push_invocations`, `push_scripts`, `invocation_text`, `shown`), and the decisions are
  the existing `grant_extension_adapter` and `decline_extension_adapter`. The tests use `lsp_consent_prompt_tests.rs`'s
  `window`, `init`, `extension` and `invocation`, and `fe_dap::fake::FakeLauncher` behind `debug_consent::gate`.
- **Keys.** `Asking` is keyed by `AskKey`, since an extension's server and adapter may share a name.
- **Looking at links.** `pending_adapter_consents` looks at each adapter's links and, when one moved, starts the
  evaluation again. The queue's observer runs while an evaluation is under way, so calling it there would restart the
  evaluation for ever. The observer asks `debug_consent::undecided_adapter`, which doesn't look. The window's
  activation looks, once.
- **Can't be allowed.** Granting an unverifiable invocation is refused, so an Allow would be asked again at once.
  Such a prompt says so and has only Don't Allow. A button's answer is now matched by whether it allows, at its index.
- **Found by the tests.** `set_debug_consent_file` cleared the old file's decisions and left the adapters undecided
  until the new file was read, so a granted one would have been asked about. It now drops what was worked out, too.
- **Escaped text.** What an extension's server or adapter runs is shown with control and bidirectional characters
  escaped, as a project's already was.
- The Workbench already holds the `ConsentPrompt`, so no other file changed.
- A declined adapter is asked about again only when it changes. Offering declined adapters in the extensions list, as
  its servers are, is `extensions_picker.rs`, outside this card's scope.
