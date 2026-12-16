---
task_uid: "01ma01yk1y7r5keeaewpqqcn5g"
task: "T2536"
rev: 1
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "tests::ssh_sign_in::a_passphrase_prompt_names_the_host passes: a connect's passphrase prompt shows Sign in to neon, ssh's text verbatim, a masked field, OK and Cancel"
    required: true
    manual: false
  - id: "C2"
    text: "tests::ssh_sign_in::an_unknown_host_asks_to_connect passes: ssh's unknown-host text shows in full with its fingerprint line, no field, and Connect answers yes; Cancel declines and the connect fails as a refused sign-in"
    required: true
    manual: false
  - id: "C3"
    text: "tests::git_askpass and tests::remote_connect_cancel pass unchanged (git's prompts look as before; one prompt at a time across windows)"
    required: true
    manual: false
---

# Open Remote 1: ssh's sign-in prompts in the sign-in modal, titled with the host, ssh's text verbatim, and Connect answering yes to an unknown host (remote 5b)

# Open Remote 1: ssh's sign-in prompts in the sign-in modal: titled with the host, ssh's text verbatim, Connect answering yes to an unknown host

Part 1 of 6 split from T2056 (remote 5b; full slice: `rgt task show T2056`). Design § 2.5, D § 1 (prompts
through askpass: one modal at a time, `git_askpass.rs`, naming the host). Remote git's prompts (T2072) build on
this modal.

## Change

A remote connect's ssh prompts already reach `git_askpass.rs`'s `CredentialPrompt` through
`RemoteLink::sign_in` / `signing_in` (T2055). Make them read as design § 2.5 says:

- Titled with the host ("Sign in to neon"), ssh's prompt text shown verbatim (not only as a placeholder).
- Passphrase or password: the masked field, OK and Cancel; never stored (unchanged).
- Unknown host ("Are you sure you want to continue connecting (yes/no/[fingerprint])?"): the full ssh text,
  fingerprint line included and selectable, with **Connect** (answers `yes`) and Cancel, no text field.
  Recognise it by ssh's wording; fe-git's `AskpassRequest` is unchanged.
- One prompt at a time across windows, as git's are (unchanged). Git's own prompts look as they do today.

Not here: ssh notices (`SSH_ASKPASS_PROMPT=none`, a security-key touch), which fe-git's helper answers at once
and never shows; a follow-up card if wanted.

## Tests

New file `crates/fe-workbench/src/tests/ssh_sign_in.rs` (declared in `src/tests/mod.rs`).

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

## Implementation notes

- Reused: `PaletteFrame`, `TextField`, `Button`, the modal layer and one-at-a-time queue in `git_askpass.rs`,
  `EditorView` (read-only, no gutter, soft wrap, as `structural_search.rs` sets one up) for the selectable
  unknown-host text, `notebook_tests::until`, `tests::remote_window`'s `app`/`open_window`/`choose`.
- `prompter` takes an `Asker` (`Git` or `Ssh`); git's prompts render and behave as before.
- The unknown host's title is "Unknown host: neon", as design-system.md "The sign-in prompt" words it.
- `ModalLayer` hides a modal once its own focus handle loses focus, even to a child, so an ssh prompt's modal
  focus is a wrapper that never holds focus itself. It therefore stays drawn while its window is inactive.
- Escape and Tab of an ssh prompt are taken by a keystroke interceptor: the read-only editor binds both.
- `dial_on_a_thread` (test builds only, `remote_window.rs`) lets a test's `set_dialer` dial wait on a prompt
  through the window's own connect; GPUI's test thread would otherwise run the dial and deadlock.
- The askpass helper stand-in in `tests/ssh_sign_in.rs` is a short variant of `remote_connect_cancel.rs`'s
  `Asking` (private there, and that file is out of scope): share them if a third one is needed.
