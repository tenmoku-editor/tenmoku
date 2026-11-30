---
task_uid: "01m8jqmpf41d67ytvxcn99jxm9"
task: "T2225"
rev: 1
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "cargo run -p fe-gpui --example screenshots on macOS reports ok for every case, including the eight regenerated ones"
    required: true
    manual: false
  - id: "C2"
    text: "Only the eight named golden PNGs change"
    required: true
    manual: false
---

# Regenerate the eight fe-gpui screenshot goldens for operators in one colour (T2217) and bold function definitions

Stack 277 (main 9adb2b8a0) landed T2217 "All operators one colour", which turns operators (`=`, `==`, `->`, `+=`, ...) into the punctuation grey in Yohen. Eight fe-gpui screenshot goldens no longer match on macOS (0.13-0.19% of pixels, limit 0.10%):
multi_line_selection, multi_cursor, three_digit_gutter, minimap, sticky_scroll, minimap_marks, minimap_characters, minimap_left.

The diffs also show function names at their definitions (`fn new`, `fn insert`, `fn get`) drawn bold where the golden has them regular. That change was already on main before stack 277 (the stack touches no theme or drawing code); the goldens were last regenerated at df5e32d98 (styled spans). Regenerate them together.

The fe-workbench goldens all pass and are not in scope.

Steps: `UPDATE_SCREENSHOTS=1 cargo run -p fe-gpui --example screenshots`, keep only the eight PNGs above (restore any other golden it rewrites), then run the example again without the variable and confirm every case is `ok`. Look at each new PNG: operators grey, function definitions bold, nothing else changed.

## Implementation notes

No golden needed regenerating, so this lane changes no PNG. T1894 (4c0cd7b41,
"Breakpoint lane left of the line numbers") already rewrote all fe-gpui goldens,
the eight named here included. It sits on top of both T2217 (29f60103e) and
stack 277 (9adb2b8a0), and is in this lane's base (edb24aa).

Checked on macOS 27.0 at efe220577:

- `UPDATE_SCREENSHOTS=1 cargo run -p fe-gpui --example screenshots` rewrote
  every golden byte for byte (clean `git status` afterwards).
- A run without the variable reported `ok` for all 17 cases.
- The eight named PNGs, viewed: operators are the punctuation grey, and function
  definitions, where a scene shows one, are bold (`three_digit_gutter` shows
  none).

Reused: the existing `screenshots` example (kiln's screenshot harness). No new
code.
