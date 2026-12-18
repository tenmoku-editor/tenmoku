---
task_uid: "01ma3pjf222aftxenab5x0rjz1"
task: "T2568"
rev: 2
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "fe-config test shade_embedded_setting passes: Settings::default().editor.shade_embedded is true, and [editor] shade_embedded = false turns it off"
    required: true
    manual: false
  - id: "C2"
    text: "fe-workbench tests embedded_shading_setting pass: a window with default settings shades a Markdown fence, and setting shade_embedded = false removes the shading live"
    required: true
    manual: false
  - id: "C3"
    text: "settings.schema.json and settings-template goldens match (UPDATE_GOLDEN unset), and docs/user/src/reference/settings.md is fresh (user_docs_fresh)"
    required: true
    manual: false
  - id: "C4"
    text: "the screenshot examples for fe-gpui, fe-workbench, fe-markdown-view and fe-chat-view pass; any regenerated golden differs from the old one only by the embedded band"
    required: true
    manual: false
---

# Shade embedded code by default: editor.shade_embedded is on unless a user turns it off

## Change

USER request 12-18: turn `editor.shade_embedded` on by default. The faint ground under code in another
language (Markdown fences, HTML `<style>`/`<script>`, template islands in EJS, ERB, Jinja, Handlebars,
Liquid, Razor, Vue, Svelte, Astro) has proved useful, and all 14 bundled themes define
`embedded_background`, with Increase Contrast handled in theme.rs.

- `Settings::default().editor.shade_embedded` becomes `true`. A user's `shade_embedded = false` still
  turns it off live.
- Every "Off by default." wording becomes "On by default.": the doc comment at settings.rs, the en-US
  `settings.ftl` / `settings-template.ftl` text, the qps-ploc fixture, `settings-template.toml` and the
  schema default in `settings.schema.json` (regenerate the goldens with `UPDATE_GOLDEN=1`), and
  `docs/user/src/reference/settings.md` (regenerate with `cargo run -p fastedit --example gen_user_docs`).
- `crates/fe-config/tests/shade_embedded_setting.rs`: the default is now on, and a settings file with
  `shade_embedded = false` turns it off.
- Run the screenshot examples (fe-gpui, fe-workbench, fe-markdown-view, fe-chat-view). If a golden that
  shows a fence, `<script>` or template island changes, inspect it, confirm the band is the only
  difference, and regenerate that golden. A golden whose change is more than the band: stop and ask.
- Other tests that assumed shading off by default (rg for embedded/fence assertions on row grounds):
  set the setting explicitly in the test rather than changing what it checks.
- Add a release-notes line under Improved in the next unreleased release-notes file, if one exists;
  otherwise note it in Implementation notes.

Precedent: 5451d0e4d (T2204) added the setting; copy its file list.

## Implementation notes

- Release note (release-notes/ is out of scope and every file there is already released, up to
  0.4.0-preview.9). Line for the next file, under `## Improved`: "Embedded code, such as Markdown code
  fences, HTML styles and scripts and template islands, is now shaded by default;
  `editor.shade_embedded = false` turns it off."
- No golden changed: the fe-gpui, fe-workbench, fe-markdown-view and fe-chat-view screenshot examples
  pass unchanged. `remote_pill_reconnecting` failed once (158 of 152000 pixels, all on the spinner
  ring, whose angle comes from the wall clock) and the rerun of the whole workbench suite passed.
- Reused the `embedded_shading` test helpers (`open`, `marks`, `settle`, `write`).
  `embedded_shading_setting.rs` now covers a default window and one that starts with the setting off.
- `crates/fe-workbench/src/tests/embedded_shading.rs:115` (out of scope) is named
  `embedded_shading_off_by_default` but sets the flag off itself; it still holds, only the name and
  comment are stale.
