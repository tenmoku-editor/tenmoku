---
task_uid: "01ma5rn6zaa100ehzpvjdtwmqa"
task: "T563"
rev: 1
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "without_ai_bindings leaves no binding to an AI command and every other binding as it was: without_ai_bindings_drops_the_chat_and_inline_edit_keys, without_ai_bindings_keeps_every_other_binding"
    required: true
    manual: false
  - id: "C2"
    text: "without_ai_items drops Chat and Set Up AI Chat and keeps every other item in order: without_ai_items_drops_chat_and_set_up_ai_chat"
    required: true
    manual: false
  - id: "C3"
    text: "config::shipped with [experimental] ai = false is clean and has no AI keys or menu items: the_ai_off_config_is_clean_and_has_no_ai_keys_or_menu_items"
    required: true
    manual: false
  - id: "C4"
    text: "The full tables stay the default: chat_keys_and_menu, the_shipped_config_is_clean and reference_pages_are_up_to_date pass unchanged"
    required: true
    manual: false
---

# AI off by default 3: with experimental.ai off the shipped keymap drops the AI keys (ctrl-cmd-i, secondary-i) and the menus drop Chat and Set Up AI Chat (Mac T2602)

# AI off by default 3: with `experimental.ai` off, the shipped keymap has no AI keys (ctrl-cmd-i, secondary-i) and the menus no Chat or Set Up AI Chat

## Problem

With AI off (card 2) the keys and menu items still lead to it:

- `ctrl-cmd-i` (`ctrl-alt-i` off macOS) → `chat.open` in `workbench`
  (crates/fe-keymap/keymaps/fastedit.toml:2821) and `secondary-i` →
  `ai.inline_edit` in the editor (fastedit.toml:2992). Their contexts don't
  name `remote`, on purpose: in a remote window the key reaches the handler,
  which shows the remote notice (`tests::remote_no_ai`). Adding `ai` to the
  binding contexts would change that, and trips the binding pins
  (fe-keymap/tests/chat_bindings.rs, inline_edit_binding.rs, fe-gpui's
  `keymap_tests::default_keymap_matches_the_old_table`) and
  docs/user/src/reference/keyboard-shortcuts.md.
- The View menu's Chat (`chat.open`) and Set Up AI Chat (`chat.setup`)
  (crates/fe-keymap/menus/fastedit.toml:385-390). kiln's menus can't hide
  an item by context: every item is enabled
  (kiln/crates/kiln-platform/src/menus.rs:8-12), and the bar is app-wide.

The AI state is fixed for the run, so the shipped tables can simply leave
these out at launch.

## Change

- **fe-keymap.** A new `crates/fe-keymap/src/ai.rs` (`pub mod ai` in
  src/lib.rs): `is_ai_command(id)`, true for `chat.*`, `agent.*`,
  `ai.inline_edit`, `ai.show_changes`, `problems.ask_agent`,
  `problems.explain`, `runs.ask_agent_about_failure`,
  `terminal.send_block_to_agent`, `ai.changes_revert` and
  `git.draft_commit_message` (the commands cards 2, 4 and 5 hide);
  `without_ai_bindings(keymap: &str) -> String` and
  `without_ai_items(menus: &str) -> String`, which drop each
  `[[bindings]]` / `[[menus.items]]` whose `command` is one, through
  toml_edit (already a dependency), leaving the rest byte for byte.
  `DEFAULT` and `MENUS` (lib.rs:86, :100) stay as they are, so
  keyboard-shortcuts.md and every pin keep the full tables.
- **fastedit.** `config::shipped` (crates/fastedit/src/config.rs:39), with
  `experimental.ai_enabled()` false, passes `without_ai_bindings(DEFAULT)`
  to `.keymap(…)` and `without_ai_items(MENUS)` to `.menus(…)`
  (config.rs:46, :48). The Linux in-window menu bar is built from the same
  bar. A user's own keymap may still bind an AI command; card 2's refusal
  and card 4's contexts answer that.

## Tests

New crates/fe-keymap/tests/ai_off_keys.rs, after tests/chat_bindings.rs
(reuse its `stack`/`run` pattern):

- `without_ai_bindings_drops_the_chat_and_inline_edit_keys`: on macOS and
  Linux, `ctrl-cmd-i`/`ctrl-alt-i` in `workbench` and `secondary-i` in
  `workbench, editor` dispatch nothing; no binding left names an AI command.
- `without_ai_bindings_keeps_every_other_binding`: the non-AI bindings are
  the same list as `DEFAULT`'s.
- `without_ai_items_drops_chat_and_set_up_ai_chat`: no menu item's command
  is an AI command; every other item stays, in order.

New crates/fastedit/tests/ai_off_config.rs (the `#[path]` pattern of
tests/shipped_config.rs):

- `the_ai_off_config_is_clean_and_has_no_ai_keys_or_menu_items`:
  `config::shipped` over a store with `[experimental] ai = false` passes
  `kiln::testing::assert_clean_config`, its `menu_bar_for` has no
  `chat.open` or `chat.setup`, and its `keymap_for` binds no AI command.

Unchanged and passing: `chat_keys_and_menu`, the `inline_edit_binding`
tests, `the_shipped_config_is_clean`, `reference_pages_are_up_to_date`.
