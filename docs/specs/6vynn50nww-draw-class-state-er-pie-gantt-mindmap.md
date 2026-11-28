---
task_uid: "01m8ew2zr7h8zrad6vynn50nww"
task: "T2182"
rev: 1
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "`each_enabled_type_draws_a_diagram` (crates/fe-markdown-view/tests/mermaid_types.rs): one small sample each of class, state, ER, pie, gantt, mindmap, gitGraph, journey and timeline draws `md-diagram-\u003cn\u003e` with no `md-diagram-\u003cn\u003e-error`, and `mermaid_svg` gives each with no `\u003cforeignObject\u003e`"
    required: true
    manual: false
  - id: "C2"
    text: "`cargo deny check licenses bans sources` passes with deny.toml unchanged, and `cargo tree -p fe-markdown-view -e features` lists no `layout-elk`, `merman-layout-elk` or `diagram-zenuml`"
    required: true
    manual: false
  - id: "C3"
    text: "On the Mac: new scenes markdown_mermaid_types_dark and markdown_mermaid_types_light have reviewed goldens, and both screenshot examples (fe-markdown-view, fe-workbench) pass with every other golden unchanged"
    required: true
    manual: false
---

# Draw class, state, ER, pie, gantt, mindmap, gitGraph, journey and timeline Mermaid diagrams in the Markdown preview

## Problem

T2181 draws ```mermaid flowchart and sequence fences in the Markdown preview through merman, with only `diagram-flowchart` and `diagram-sequence` compiled in; every other type falls back to the code and the "unsupported" note. The user asked for Mermaid diagrams in the preview (2026-11-27); the other common types are the rest of that.

## Change

- Enable merman's `diagram-class`, `diagram-state`, `diagram-er`, `diagram-pie`, `diagram-gantt`, `diagram-mindmap`, `diagram-git-graph`, `diagram-journey` and `diagram-timeline` in the root `Cargo.toml`'s `merman` entry, plus a layout feature if one needs it; never `layout-elk` (EPL-2.0) and not `diagram-zenuml` (T2181's unsupported-type test uses it).
- `crates/fe-markdown-view/src/mermaid.rs`: map any type-specific theme variable those types need (pie slice colours, gantt bars, git branch colours) from `MarkdownStyle`, so each reads in the dark and light themes.
- Tests: one new file, `crates/fe-markdown-view/tests/mermaid_types.rs`, one small sample per type, table-driven.
- Screenshots: one new pair of scenes, `markdown_mermaid_types_dark` and `markdown_mermaid_types_light`, in `crates/fe-markdown-view/examples/screenshots/scenes.rs`, with new goldens; T2181's and the preview's goldens do not change.

## Rules

As T2181: no scope widening, ask before cargo builds, run both screenshot examples on the Mac, not `linux-ok`. Name in `## Implementation notes` any type that draws badly through usvg; leave it disabled rather than ship it broken, and say so.

## Implementation notes

All nine types are enabled; none is left disabled. `zenuml` is still
unsupported.

### Features

The nine `diagram-*` features, and `layout-cytoscape`, Mermaid's own mind map
layout (without it merman lays mind maps out with dagre). It adds one crate,
`manatee` 0.11.0 (MIT OR Apache-2.0). `deny.toml` and THIRD_PARTY.md are
unchanged. `cargo tree -p fe-markdown-view | wc -l` goes from 1513 to 1520.

### What needed repairing

merman's `resvg_safe` SVG still held things GPUI's renderer drew wrongly;
`repair` in `mermaid.rs` rewrites them:

- Labels were clipped at both ends: merman puts each in a viewport as wide as
  its own width estimate, which is short of the font drawn.
- Deep mind map branches had no line: Mermaid's rule gives them a negative
  stroke width, which a browser ignores.
- Gantt grid lines were black in both themes (`stroke="currentColor"`).

Journey actors are coloured with the `actor0`–`actor5` theme variables.
merman appends site config arrays to Mermaid's defaults rather than replacing
them, so `journey.actorColours` has no effect.

The flowchart and sequence goldens are unchanged.

### What still draws imperfectly

All readable, so left enabled:

- Class, state and ER: boxes are sized from the same short estimate, so a long
  name runs a few pixels past its box, and a long edge label meets the line
  ends. Short names fit. Better measurement means a text measurement policy of
  our own, which also moves flowchart and sequence layout unless it's chosen
  per type.
- Gantt: no "today" line, since merman's deterministic clock puts it at 1970,
  off the chart. With the default date format a short chart's axis labels
  overlap; the scene sets `axisFormat`.
- A diagram wider than the preview (journey, timeline, often Gantt) is scaled
  to fit but keeps its natural height, leaving blank space, and its thinnest
  lines can drop out. This is how T2181 sizes the image
  (`mermaid.rs`, `render`); changing it moves T2181's goldens, so it's a
  follow-up.

### Screenshot scenes

The types scenes are 1440×960 in four columns: one above another, nine
diagrams are taller than a window can be on this Mac (about 1050 points).

### Reuse

Reused `hex` and `is_dark` in `mermaid.rs` and GPUI's `Hsla::opacity`. Not
used: `over` in `kiln/crates/kiln-core/src/theme/tokens.rs:565` takes kiln's
`Color` and this crate doesn't depend on kiln-core; `lane_palette` in
`crates/fe-workbench/src/git_log.rs:280` picks theme signal colours, which
`MarkdownStyle` doesn't carry.

Copied, for a follow-up: the three-pass settle loop in
`tests/mermaid_types.rs:76`, also at `tests/mermaid.rs:49`,
`tests/render.rs:51`, `tests/scroll.rs:48`, `tests/code_scroll.rs:56`,
`tests/compact.rs:84`, `tests/element.rs:93` and
`tests/painted_runs.rs:45` (all in `crates/fe-markdown-view`). It belongs in
a test support module there, outside this task's scope.
