---
task_uid: "01ma3rq1djtn7cf80h5fnhyavk"
task: "T2575"
rev: 2
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "fe-config test bundled_italics passes: each bundled theme's italic names are exactly the card's table, and VS Code Dark Modern and both VS Code 2026 themes set none"
    required: true
    manual: false
  - id: "C2"
    text: "existing fe-config theme tests (syntax_styles, yohen_hakuji_values, theme token tests) pass; the only change allowed is the style count in syntax_styles.rs yohen_and_hakuji_set_italic_comments_and_bold_function_definitions, from markup().len() + 2 to + 7 for the card's 5 new Yohen/Hakuji italics"
    required: true
    manual: false
  - id: "C3"
    text: "the fe-gpui and fe-workbench screenshot examples pass; each regenerated golden differs from the old one only by italic faces"
    required: true
    manual: false
---

# Bundled themes italicise self/this, parameters, generics, attributes and labels; Tenmoku themes italicise comments; Monokai and Catppuccin get their upstream italics back

## Change

USER-approved 12-18 ("apply recommendations"): italics for code that is a different kind from the text
around it, in the bundled themes' `[syntax_style]` tables (crates/fe-config/themes/*.toml). Kohiki, Yohen
and Hakuji already set `comment = "italic"` and `function.definition = "bold"`; the others set none.

- **Tenmoku Dark, Tenmoku Light, Tenmoku Ember** gain a `[syntax_style]` table: `comment`,
  `variable.builtin` (self, this, super, cls), `variable.parameter`, `type.parameter` (generics),
  `attribute` (`#[derive]`, `@decorator`, annotations) and `label` (lifetimes, loop labels), all
  `"italic"`. Add `function.definition = "bold"` only if the three Kohiki-family themes' comment says it
  is a family rule; otherwise leave it out.
- **Yohen, Hakuji, Kohiki** add `variable.builtin`, `variable.parameter`, `type.parameter`, `attribute`
  and `label` as `"italic"` beside their existing entries.
- **VS Code Monokai** restores upstream's italics where fe-syntax now has the name:
  `variable.parameter` and `type.builtin` (upstream support.type) italic. Update its "Left out: font
  styles (...)" comment to say what is now kept and what is still left out.
- **Catppuccin (all four)**: `comment` and `variable.parameter` italic, upstream's defaults. Update their
  "Scopes with no highlight name are left out: font styles (...)" comments the same way.
- **VS Code Dark Modern, VS Code 2026 Dark/Light**: no change (upstream has no italics).
- Doc comments keep their existing behaviour (DOC_EMPHASIS adds markup faces to the comment style).
- A new test, crates/fe-config/tests/bundled_italics.rs, loads each bundled theme and checks the table
  above: which names are italic, and that the three VS Code themes set none.
- Run the screenshot examples. Goldens that draw code in a bundled theme will change where a comment,
  parameter, self, generic, attribute or label shows: inspect each, confirm italics are the only
  difference, and regenerate it. A golden with any other difference: stop and ask.

Later, once T2571 (cursive) lands, a theme may switch some of these to `cursive`; that is not this card.

## Implementation notes

- `function.definition = "bold"` is left out of the Tenmoku themes: the Kohiki-family comment states
  the style but doesn't call it a family rule.
- `syntax_styles.rs`'s Yohen and Hakuji style count is `markup().len() + 7`, as revision 2 allows.
- Goldens: compared renders with the base and new themes. Only the regenerated goldens differ, by
  italic faces. `which_key_popup.png` keeps main's
  9×2 px at (607, 646), a clipped glyph top whose colour had already drifted within tolerance.
  Left alone as older drift within tolerance: `markdown_fence.png`, `plugin_panel_grid_{dark,light}.png`.
- Reused `fe_config::themes::bundled_themes` in the new test.
- After rebasing on T2571, also regenerated `cursive_spans.png`, again italics only.
