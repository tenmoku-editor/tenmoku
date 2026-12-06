---
task_uid: "01m96fwht1pk5e899rwtnsvw5m"
task: "T524"
rev: 1
type: "docs"
complexity: "xs"
criteria:
  - id: "C1"
    text: "docs/components.md exists, has the four sections, and is at most 150 lines: `wc -l docs/components.md` prints 150 or less"
    required: true
    manual: false
  - id: "C2"
    text: "Every path it names exists: `rg -o '`(crates|kiln|docs)/[^`]+`' docs/components.md | tr -d '`' | xargs -n1 test -e` prints nothing"
    required: true
    manual: false
  - id: "C3"
    text: "Each component named in Files is a row if its definition exists (`rg -n 'pub struct EmptyState|pub fn step_wrapping|pub struct KeyHints|pub fn write_atomic|pub fn tooltip_text|pub struct FilteredRows|pub fn canonical_or_self' kiln/crates` names it), and no row names one that does not"
    required: true
    manual: false
  - id: "C4"
    text: "AGENTS.md links `docs/components.md` in step 1 of 'Reuse before you write': `rg -n 'docs/components.md' AGENTS.md` finds it"
    required: true
    manual: false
---

# docs/components.md: a one-page catalogue of the shared components, linked from AGENTS.md

Source: reuse audit 2026-11-26 (`/Users/daryl/.local/share/fastedit-lead/plans/reuse/reuse-audit-2026-11-26.md`), 'Suggested contributor / worker guidance'; the user approved acting on it. Every file:line below was re-checked on `main`.

# docs/components.md

A one-page catalogue of the shared components, so `rg` is not the only way to find them (audit pattern 1: the abstraction lives in a place the author did not look). T2149's `AGENTS.md` ("Reuse before you write", step 1) points at it.

## Files
- `docs/components.md` (new), at most about 150 lines. Four sections, one table each: **UI (kiln-ui)**, **Chrome (kiln-shell)**, **App plumbing (kiln-core, kiln-plugin)**, **Test support**. Each row: the name, its file (in backticks, relative to the repo root), when to use it, and what not to write instead. Cover what exists on main when this runs, at least: `Button`, `IconButton`, `List` and `nav_key`/`step_wrapping`, `Tree`, `TextField`, `Tooltip` with `tooltip_text`, `EmptyState`, `MenuPanel` and `PopupMenu` if landed, `Spinner` (T2123), `Picker`/`PickerDelegate`/`FilteredRows`/`subsequence`, `KeyHints`, `ProcessTree` (and `ProcessHost` if landed), `replace_file`/`write_atomic`, `path_util`, `AppPaths`, and `fe-test-support` (`draw`, `press`, `type_text`, `executable_script`). Omit a row whose component has not landed.
- `AGENTS.md`: one sentence in step 1 of "Reuse before you write": see `docs/components.md` for what exists.

## Reuse
Describes the components the cards of the 2026-11-26 reuse audit created; this card runs last and waits for them.

## Rules
Do not widen --scope; if a file outside it is needed, stop and respec (notes and choices go in your lane's `docs/decisions/<lane>-*.md`, which is exempt). New tests go in new files, one fn per behaviour, small fixtures, no sleeps for timing. Gate tests on the affected crates only. Behaviour of the migrated sites does not change. In `## Implementation notes` name the existing components you reused or extended, and record any copy you found but could not migrate with its file:line.

## Argon notes
Lent from the Mac as zzz114. The commit subject must end with "(Mac T2167)" exactly once (the argon task number goes after it as usual).

## Implementation notes

Reused nothing new; the catalogue describes existing components. Omitted rows: `ProcessHost` (not on main) and a standalone `tooltip_text` (only a `TabBar` item method at `kiln/crates/kiln-ui/src/tab_bar.rs:319`, not a shared component; `Tooltip` is the row). No copies found.
