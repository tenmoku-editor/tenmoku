# Shared components

What already exists, so you do not write a second copy. Search the concept
(`rg`) as well: the component you want may be named differently. If one nearly
fits, extend it (see `AGENTS.md`, "Reuse before you write"). Paths are from the
repo root.

## UI (kiln-ui)

| Component | File | Use it for | Don't write |
|---|---|---|---|
| `Button` | `kiln/crates/kiln-ui/src/controls.rs` | A text button: `.primary()`, `.on_click`, tooltip for a key | A div with `on_click` and hover colours |
| `IconButton` | `kiln/crates/kiln-ui/src/icon_button.rs` | An icon-only button or toggle (`.selected`), with a name for screen readers and a tooltip | An `svg()` in a clickable div |
| `List` | `kiln/crates/kiln-ui/src/list.rs` | Rows from a `ListDelegate` over `uniform_list`, with selection and confirm | Your own selection state and scroll handling |
| `nav_key`, `step_wrapping` | `kiln/crates/kiln-ui/src/nav.rs` | Turning a key into "select row N" / confirm, and stepping a selection with wrap | A match on up/down/home/end per list |
| `Tree` | `kiln/crates/kiln-ui/src/tree.rs` | Expandable nodes from a `TreeModel`, chevrons and keys included | A flat `List` with hand-made indentation |
| `DataTable`, `TableModel` | `kiln/crates/kiln-ui/src/data_table.rs` | A virtualised grid of a `TableModel`, sortable headers, cell focus, copy and in-place cell editing | A grid of divs over `uniform_list`, or a cell editor of your own |
| `TextField` | `kiln/crates/kiln-ui/src/text_field.rs` | A single-line input, optionally masked | A key handler that edits a `String` |
| `Tooltip` | `kiln/crates/kiln-ui/src/tooltip.rs` | A hover label with a muted shortcut, via GPUI's `.tooltip(…)` | A hover-positioned div |
| `EmptyState` | `kiln/crates/kiln-ui/src/empty_state.rs` | The icon, heading and hint of a list or panel with nothing in it | A centred text block per panel |
| `MenuPanel` | `kiln/crates/kiln-ui/src/menu_bar.rs` | A menu's items with shortcuts, disabled items and a11y nodes | A list of rows styled as a menu |
| `PopupMenu` | `kiln/crates/kiln-ui/src/popup_menu.rs` | A context or dropdown menu that returns focus to its opener | An absolutely positioned menu |
| `FloatSurface`, `float_shadow` | `kiln/crates/kiln-ui/src/roles.rs` | What floats over content: `.float_surface(…)` gives `surface.raised`, a 1 px `border.control` edge and the float shadow (`.float_surface_flat(…)` without the shadow, for a tooltip) | `.bg(surface.panel)` with `shadow_lg()`, or a `BoxShadow` of your own |
| `Spinner` | `kiln/crates/kiln-ui/src/spinner.rs` | A turning `Icon::LoaderCircle`, paced together with the others | Your own rotate animation or ticker |

## Chrome (kiln-shell)

| Component | File | Use it for | Don't write |
|---|---|---|---|
| `Picker`, `PickerDelegate` | `kiln/crates/kiln-shell/src/picker.rs` | A query box over fuzzy-matched rows: command palette, file open, any chooser | A modal with an input and a `List` |
| `FilteredRows` | `kiln/crates/kiln-shell/src/picker.rs` | A delegate's rows with those matching the query and their matched indices | A filter loop in the delegate |
| `subsequence` | `kiln/crates/kiln-shell/src/fuzzy.rs` | Fuzzy subsequence match returning the matched char indices | A new matcher |
| `KeyHints` | `kiln/crates/kiln-shell/src/key_hints.rs` | The keys that run a command in a context stack, for labels and tooltips | A hard-coded shortcut string |

## App plumbing (kiln-core, kiln-plugin)

| Component | File | Use it for | Don't write |
|---|---|---|---|
| `ProcessTree` | `kiln/crates/kiln-core/src/platform/process_tree.rs` | Running a program and all it starts, killed together and on drop | `Child::kill` on the program alone, a bare `setsid`/job object |
| `replace_file` | `kiln/crates/kiln-core/src/platform/fs.rs` | Renaming over a target, including on Windows | `fs::rename` over an existing file |
| `write_atomic` | `kiln/crates/kiln-core/src/platform/fs.rs` | Writing a file via a temp file and rename (`WriteOptions`) | Temp-file-and-rename by hand |
| `path_util` (`canonical_or_self`) | `kiln/crates/kiln-core/src/path_util.rs` | Canonicalising without failing; `.`/`..` by spelling | `canonicalize().unwrap_or(…)`, `dunce` |
| `AppPaths` | `kiln/crates/kiln-core/src/paths.rs` | The app's config and state directories, resolved once | `dirs::config_dir()` plus a name |

## Test support

| Component | File | Use it for | Don't write |
|---|---|---|---|
| `draw`, `press`, `type_text` | `crates/fe-test-support/src/lib.rs` | In fe-* crates: draw a frame, press keys, type text in a `VisualTestContext` | A local `draw_frame` or key loop |
| `executable_script` | `crates/fe-test-support/src/script.rs` | Unix only: an executable script standing in for a tool | `fs::write` plus `set_permissions` |
| `kiln::testing` | `kiln/crates/kiln/src/testing.rs` | The same for kiln's own crates, which can't depend on an fe-* crate | A second harness in a kiln crate |
