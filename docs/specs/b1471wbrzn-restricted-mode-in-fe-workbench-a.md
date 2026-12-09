---
task_uid: "01m9b61t57avw07ab1471wbrzn"
task: "T2399"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "Tests tests::restricted_mode::an_untrusted_folder_shows_restricted_mode and tests::restricted_mode::trusted_and_unresolved_windows_draw_as_before pass (cargo nextest run -p fe-workbench): with a trust file and the root decided Untrusted, status item trust is a filled pill (restricted.ground/restricted.text) with the shield icon leftmost on the left side and the tree's root row draws the shield glyph, with the title bar off too; a trusted root, an unresolved root, no root and no trust file draw neither and reserve no space (the root row's children and bounds match the trusted case)"
    required: true
    manual: false
  - id: "C2"
    text: "Test tests::restricted_mode::trusting_clears_it_at_once passes: after Trust This Folder, here or in a second window on the same folder, the next frame has no pill or glyph; Untrust brings them back on the next frame; each change is announced politely once, and the initial resolve is not announced"
    required: true
    manual: false
  - id: "C3"
    text: "Test tests::restricted_mode::manage_trust_reviews_the_roots_decision passes: clicking the pill or the tree glyph runs workbench.manage_trust, which shows the trust prompt; Trust records the root Trusted; Stay Restricted or Escape leaves an undecided root undecided and an Untrusted one Untrusted; in a trusted window Untrust records Untrusted and Keep Trusted or Escape changes nothing; with no root, an unresolved root or the first-open prompt showing it shows nothing"
    required: true
    manual: false
  - id: "C4"
    text: "Test tests::restricted_mode::restricted_mode_is_named_and_described passes (fe_ui::nodes): the pill and the tree glyph are buttons named Restricted Mode whose description names the root's full path and says its code won't run; fe-workbench::l10n.ui_text_is_in_the_catalogue and cargo nextest run -p fastedit --test user_docs_fresh pass, and the pill and tree tooltip follow a locale change"
    required: true
    manual: false
---

# Restricted Mode in fe-workbench: a Restricted Mode status bar pill and a shield on the project tree's root row while the window's folder isn't trusted, and Manage Folder Trust… to review it (T2326 part 3)

# Restricted Mode in fe-workbench: the status bar pill, the project tree root's shield, and Manage Folder Trust…

Part 3 of 4 of Restricted Mode (split from T2326, sized l). User request
(12-02): "a striking visual indicator when a folder isn't trusted". This
card gives every platform its sign (the status pill and the tree marker) and
the review command; part 4 (T2326) adds the title bar band and chip on top.
Uses the `restricted` tokens (part 1) and kiln-shell's
`RootTrust::restricted()`, flip hook, accessors, `StatusItem::description`
and `Icon::ShieldAlert` (part 2).

## Today

The only sign is the language-server status item
(`crates/fe-workbench/src/lsp.rs` `untrusted_status`), and only for a marker
root outside the window root. A window whose own root is untrusted looks
like a trusted one. There is no way to review a folder's trust except File >
Trust This Folder / Untrust This Folder.

## When it shows

Exactly while `RootTrust::restricted()` is true (part 2). This covers a
folder window and a lone-file window (root = the file's parent), and a remote
window (T2302 keeps it untrusted, so it shows, which is true). Nothing
animates, nothing moves, no space is reserved when trusted; the sign appears
and goes on the frame after the change. Drive it from the `TrustHost` flip
hook in `crates/fe-workbench/src/trust.rs` (`impl TrustHost for Workbench`).

## What it looks like

1. **Status bar pill**, on every platform. Status item id `trust` (a
   `verbatim!` const), leftmost on the left side: a filled pill
   (`StatusFill { background: restricted.ground, foreground: restricted.text }`)
   with the shield-alert icon and "Restricted Mode", command
   `workbench.manage_trust`, the detail as its tooltip and description. Set
   with `set_item` as `status_bar.rs`'s agents item is.
2. **Project tree root row** (`project_panel.rs`, the `project-root` row):
   after the folder name, the 14 px shield-alert glyph in `restricted.icon`,
   as a small named button that runs `workbench.manage_trust`, with the
   detail as its tooltip. It doesn't steal focus from the tree on mouse-down.
   Trusted, the row is drawn exactly as today.

The detail names the window's root (full path, or the location's text form
with its host for a remote root), says why ("Tenmoku won't run this folder's
code: its language servers, tasks and debug configurations stay off"), and
that activating it reviews trust.

## Manage Folder Trust…: `workbench.manage_trust`

A new typed command in `workbench_commands.rs` titled "Manage Folder Trust…"
(`command-workbench-manage_trust` in `commands.ftl`), not in any menu (so
fe-keymap's menu pins stay untouched). It shows the trust prompt for the
window's resolved root (T2073's wording and host for a remote root):

- **Restricted:** the first-open question and detail
  (`workbench-extensions-trust-question` / `-detail`), buttons **Trust** and
  **Stay Restricted**. Escape means Stay Restricted and leaves the decision
  as it was (no Untrusted decision is written for an undecided folder).
- **Trusted:** a question asking whether to stop trusting the folder,
  buttons **Untrust** and **Keep Trusted**. Escape means Keep Trusted.
- The answer is recorded as the root's own decision with `decide`, for every
  window. With no root, an unresolved root, or the first-open prompt showing,
  it does nothing.

## Accessibility and strings

- The pill and the tree glyph are buttons named "Restricted Mode" with the
  detail as their AccessKit description.
- When Restricted Mode turns on or off while the window is open (here or in
  another window), announce it politely (`fe_ui::announce`); not on the
  initial resolve.
- Label, detail and announcements in `chrome.ftl` (`workbench-chrome-restricted-…`),
  the review prompt in `extensions.ftl`'s trust section, the title in
  `commands.ftl`. `tr!`/`text!`, static debug selectors (no `format!` in
  `debug_selector`, T2195). The stored status item and tree tooltip follow a
  locale change (rebuild on the active locale changing, or resolve at draw;
  T1560 F1).

## Tests

New file `crates/fe-workbench/src/tests/restricted_mode.rs`, declared in
`src/tests/mod.rs`, with a temp trust file and `fe_ui::nodes` for AccessKit.
The title bar is left alone here (part 4). `docs/user/src/reference/commands.md`
is regenerated (`cargo nextest run -p fastedit --test user_docs_fresh`).

## Out of scope

- The title bar band and chip, and the screenshots: part 4 (T2326).
- An untrusted LSP marker root outside a trusted window root: it keeps
  today's LSP status item.
- A trusted-folders management editor; menu entries for the command.

## Implementation notes

- **Driven from the flip hook.** `impl TrustHost for Workbench` gains
  `restricted_changed`, and `root_decided` now also calls
  `Workbench::show_restricted` (trust.rs), which pushes the state to the
  status bar (`StatusBar::set_restricted`) and the current project panel
  (`ProjectPanel::set_restricted`). A re-root replaces the panel before
  `resolve_trust`, so the new panel gets the new root's state from the
  flips that follow.
- **No announcement on the first resolve.** `Workbench` (workbench.rs) is
  outside this card's scope, so the status bar also holds the resolved root
  it was last told of (`StatusBar::trust_root`). A flip is announced only
  when that root equals the current resolved root. On a root's first
  resolve the flip comes before `root_decided`, so it isn't announced.
- **Text resolved at draw.** `trust::Restricted` holds only the root's
  `LocationKey`. Its label and detail are `tr!`'d as the bar builds its
  items (`status_bar::restricted_item`, as `agents_item` is) and as the tree
  renders, so both follow a locale change (T1560 F1) and a theme change.
- **Reused:** kiln-shell's `StatusItem` with `.fill`, `.icon`, `.name`,
  `.description` and `.tooltip` (part 2); kiln-shell's `RootTrust::folder`,
  `restricted`, `asking` and `trusted`; `TrustPrompt::text` (via
  `trust::prompt()`) for the restricted review's question and detail,
  remote wording included; `decide_location` to record the answer;
  `fe_ui::node_with`/`States`, `fe_ui::Tooltip`, `fe_ui::announce`;
  `dispatch_invocation`, as status items dispatch.
- **Not reused:** kiln-ui's `IconButton` (kiln/crates/kiln-ui/src/icon_button.rs:32)
  for the tree's shield. It draws a 16 px glyph in `list.icon` inside a
  22 px focusable square and can't take an icon colour, an icon size or an
  AccessKit description. The spec needs a 14 px glyph in `restricted.icon`
  that doesn't take focus. So the shield is a small `div` + `svg` +
  `node_with` in project_panel.rs (`restricted_shield`). Follow-up for the
  lead: give `IconButton` `icon_color`, `icon_size`, `description` and a
  no-focus option, then use it here. kiln-ui is outside this card's scope.
- The operation-in-progress slot now goes after `trust` as well as after
  the vim mode and recording, so the pill stays leftmost while an
  operation runs.
- Escape on both review prompts is the prompt's cancel button (Stay
  Restricted / Keep Trusted), which decides nothing. The tests answer
  with that button, since the test platform has no Escape for prompts.
- The tests use a fake `qps-ploc` catalogue for the label and the detail,
  as dock_titles_locale.rs does. The `en-XA` pseudo-locale needs a
  process-wide env var.
- **Round 1, F1: the pill beside Vim's command line.** While `:`, `/` or
  `?` takes the bar's place, `StatusBar::render` now draws the `trust`
  pill leftmost, before the line, in the same landmark. It follows trust
  changes made while the line is open. The fix is in status_bar.rs's
  render, not vim_line.rs, which is outside scope. Test:
  `tests::restricted_mode::the_pill_stays_beside_vims_command_line`.
- **Round 1/2, F3: the trust fixture is shared.** `trust_tests.rs`'s
  private `trust_file` and `folder` moved to the crate's test support,
  `src/tests/mod.rs`: `trust_file` (folders trusted),
  `trust_file_deciding` (each folder trusted or untrusted; called again,
  it adds) and `trust_folder`. `trust_tests.rs` now imports them, with its
  two copies and their imports deleted: a scope expansion of a few lines
  in that file. `restricted_mode.rs`'s `Folders` only wraps them.
- **Round 1/2, F2: disputed.** Using `IconButton` means changing kiln-ui's
  public API (an icon colour, an icon size, a description and no focus on
  press) in the kiln workspace, which is outside this card's scope and
  affects every caller. The copy is one small element, recorded above as
  a kiln-ui follow-up.
- **Round 2, F4: a press on the pill while Vim's line is open.** The
  line's press-outside handler (vim_line.rs, capture phase) cancelled the
  line on mouse-down, and the redraw moved the pill to the bar before
  mouse-up, so the click was lost. The pill beside the line now runs
  `workbench.manage_trust` from its own capture-phase mouse-down. It is
  drawn before the line, so its handler runs first and stops the press,
  leaving the line open under the prompt. The test presses, draws a
  frame, releases, and expects the prompt for `:`, `/` and `?`. It fails
  without the handler.
