---
task_uid: "01m7th3cc23j0dvc67vkt8nanf"
task: "T2013"
rev: 5
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "The Help menu (today only What's New) reads: Documentation, Keyboard Shortcuts, Report an Issue..., separator, What's New (existing). Commands: `help.open_documentation` opens https://tenmoku.dev/docs, `help.report_issue` opens https://github.com/tenmoku-editor/tenmoku/issues/new/choose (the repo's issue templates; with the running version and OS passed as query parameters only where bug_report.yml has fields for them: read it; otherwise plain), `help.open_keyboard_shortcuts` runs the existing in-app editor (`workbench.open_keyboard_shortcuts`), which works offline; all three are in the command palette with sentence-case titles and no default keybinding."
    required: true
    manual: false
  - id: "C2"
    text: "URLs are constants in crates/fe-workbench/src/help_links.rs, https only, opened through `cx.open_url` as the other links do; nothing is fetched. Tests in crates/fe-workbench/tests/help_menu.rs (a fake URL opener): `documentation_opens_the_docs_url`, `report_issue_opens_the_chooser_with_the_version`, `keyboard_shortcuts_opens_the_editor_not_a_url`, `help_urls_are_https_and_on_known_hosts`; crates/fe-keymap/tests/menu_help.rs: the menu's order and ids."
    required: true
    manual: false
  - id: "C3"
    text: "l10n: titles in keymap.ftl and commands.ftl; the existing pins (fe-keymap tests/l10n.rs, typed_command_ids_tests.rs, command_catalog_tests.rs) are updated for the new ids, which is why they are in scope."
    required: true
    manual: false
  - id: "C4"
    text: "The macOS native Help menu and the Windows/Linux in-window menu bar follow the same menus file, proven in tests (tests/help_menu.rs chooses each item through the macOS native menu model and through the in-window bar). Looking at it on screen, including macOS Help search, is the human check T2505, not this card's."
    required: true
    manual: false
---

# Help menu: Documentation, Keyboard Shortcuts and Report an Issue (help 4)

# Help menu

Today the Help menu has one item (What's New, `app.show_whats_new`). Read crates/fe-keymap/menus/fastedit.toml (the Help menu near the end), crates/fe-workbench/src/workbench_commands.rs around `app.show_whats_new` (line 646) and `workbench.open_keyboard_shortcuts` (2093), crates/fe-keymap/tests/menu_whats_new.rs (the test model), .github/ISSUE_TEMPLATE/. Depends on T1741 only because it also edits workbench_commands.rs (a ready card); drop the dependency if T1741 has landed.

Docs URL is https://tenmoku.dev/docs, where HD3's GitHub Actions pipeline publishes the book (user decision 2026-11-20). Keep that constant; no fallback URL. Until HD3's first stable-tag publish the page may 404: say in the finish note whether tenmoku.dev/docs served the book when this card finished.


Read the files named before starting. Do not widen --scope; if a file outside it is needed, stop and respec. New tests go in new files.

## Implementation notes

- Reused `crash_notice::encode` (now `pub(crate)`), `whats_new::running_version`,
  `Workbench::open_keyboard_shortcuts`, the `keymap-menu-keyboard-shortcuts`
  label, and the `tests/support` window harness.
- Palette titles are `Help: …` in sentence case, so `help.open_keyboard_shortcuts`
  does not read the same as `Open Keyboard Shortcuts`.
- `os` is the standard library's OS and arch names (`macos aarch64`), as the
  crash report sends. Whether GitHub's chooser page carries the `version` and
  `os` parameters on to the chosen form was not checked.
- `https://tenmoku.dev/docs` answered 404 on 2026-12-14.
- C4: `tests/help_menu.rs` installs the macOS and the Linux/Windows menus and
  chooses each new item: through the native menu model's actions, and through
  the menu bar drawn in the window. Human check still open, on any platform:
  nobody has looked at the menu on screen, including macOS's Help search field.
