---
task_uid: "01m933ygm123zs19914bq16wfg"
task: "T2372"
rev: 1
type: "chore"
complexity: "s"
criteria:
  - id: "C1"
    text: "Every language-icons scene is at most 480×640 logical pixels and still shows every icon row the scene shows today"
    required: true
    manual: false
  - id: "C2"
    text: "The screenshot example passes against re-recorded 2x goldens on the Mac (cargo run -p fe-workbench --example screenshots)"
    required: true
    manual: false
---

# The language-icons screenshot scene fits the 1x CI runner's screen (at most 480×640), so GH CI check's screenshot step goes green again

GH CI `check` (macOS, 1x runner) has been red on every main push since T2263 at the step "Screenshots match their goldens": `language_icons_dark/light: size 480×653 differs from the golden's 960×1800` (run 47503893082, step 13). T2263 added crates/fe-workbench/examples/screenshots/language_icons_scene.rs with `SIZE = 480×900`. The runner's screen is too short, so macOS shrinks the window to 653 px tall, and no golden can match. Every scene that passes there is at most 640 px tall (e.g. icons_scene.rs:19, 480×640).

Fix: make the language-icons scene fit in at most 480×640, either by splitting its rows into two scenes (the new marks, and the families) or by laying them out in columns. Then re-record its goldens on the Mac at 2x, as the other goldens were recorded. Register any new scene the way language_icons is registered in scenes.rs and main.rs. Keep every icon row it shows today.

## Implementation notes

- Split into two 480×640 scenes: `language_icons` (the 19 new marks) and `language_icons_families` (the 7 families), dark and light. Both reuse `scenes.rs` `check_tree`; `language_icons_scene::check` runs both, so `scenes.rs` needed no change.
- The 1x runner itself was not exercised; GH CI on main is the confirmation.
