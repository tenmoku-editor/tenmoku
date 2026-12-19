---
task_uid: "01ma3rs3pq6e9e40qca14jgvav"
task: "T2576"
rev: 2
type: "feature"
complexity: "xs"
criteria:
  - id: "C1"
    text: "fe-config test bundled_italics passes, pinning variable.builtin, attribute, label and type.parameter as cursive and comment and variable.parameter as italic in the six house themes, and Monokai/Catppuccin unchanged"
    required: true
    manual: false
  - id: "C2"
    text: "the fe-gpui and fe-workbench screenshot examples pass with every golden unchanged"
    required: true
    manual: false
---

# House themes draw self/this, attributes, labels and generics cursive (italic without a cursive font); comments and parameters stay italic

## Change

USER-approved 12-18: once cursive exists (T2570 config, T2571 rendering) and T2575 has set the bundled
themes' italics, switch the short "meta" tokens from `italic` to `cursive` in the six house themes:
Tenmoku Dark, Tenmoku Light, Tenmoku Ember, Yohen, Hakuji and Kohiki.

| Name | Style | Why |
|---|---|---|
| `variable.builtin` (self, this, super, cls) | cursive | short, implicit names, the classic cursive token |
| `attribute` (`#[derive]`, `@decorator`, annotations) | cursive | metadata about the code, rare per screen |
| `label` (lifetimes, loop labels) | cursive | short and rare; `'a` reads well in script |
| `type.parameter` (generics) | cursive | mostly one or two letters in signatures |
| `comment` | italic (unchanged) | long prose is slower to read in a script face, and doc comments' Markdown italic and bold would collide with it |
| `variable.parameter` | italic (unchanged) | appears on most lines of a body; script there is noise |

- Monokai and Catppuccin keep upstream's `italic`. Their upstream themes mean italic, not script.
- Without `editor.cursive_font_family` set, `cursive` draws as italic (T2570/T2571), so users with no
  cursive font see no change.
- Extend crates/fe-config/tests/bundled_italics.rs (T2575's test) to pin the cursive names.
- Screenshot goldens draw with no cursive family, so they don't change. Check they pass unchanged.

## Implementation notes

- The six theme files and `crates/fe-config/tests/bundled_italics.rs` are done; fe-config tests pass.
- C2: the fe-gpui `cursive_spans` scene sets a cursive family over the Tenmoku Dark palette, so
  `cursive_keywords` (`crates/fe-gpui/examples/screenshots/scenes.rs`, added to scope) now draws the
  palette's own cursive names as italic. Every golden is unchanged.
- `docs/design-language.md` (the syntax-style paragraph) doesn't mention `cursive`; out of scope.
