---
task_uid: "01m90tjsd2x82xymzegbh5h0y7"
task: "T812"
rev: 1
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "cargo nextest run -p fe-lsp registry::css passes"
    required: true
    manual: false
  - id: "C2"
    text: "40 consecutive runs of css_settings_sections_come_from_user_settings pass"
    required: true
    manual: false
  - id: "C3"
    text: "open_css picks the css server's launch by name, not launch 1, with a comment saying why"
    required: true
    manual: false
---

# Flaky test: fe-lsp css_settings_sections_come_from_user_settings reads the first launch, which is the css-variables add-on about 1 run in 3 (follow-up of Mac T1742)

Flaky test: `fe-lsp tests::registry::css::css_settings_sections_come_from_user_settings` (crates/fe-lsp/src/tests/registry/css.rs). It failed the helium sync gate of mac fb2c370df (run 01m90r2e5nzq1jec0p5m7xds0q): `left: Null, right: Object {"validate": false}` at css.rs:140.

Cause (test-only): since Mac T1742 (on helium since c2effc0df) opening a.css also starts the css-variables add-on, on its own thread, so the two launches come in either order. `open_css` reads `configuration(&fake, 1, ..)`, which is whichever server launched first; when css-variables wins the answer is Null. Alone it fails about 1 in 3 runs. The sibling css_variables test already sorts launch names for this reason.

Fix (test-only, css.rs): in `open_css`, wait until `fake.launches() == 2`, find the launch whose `spec.name == NAME`, and use that index for `wait_initialized_at` and `configuration`, with a comment saying why. A patch that does this (passed 40/40): /tmp/claude-1001/-home-daryl-code-fastedit-lanes/0145e895-50c5-4b28-9b20-e6f07417d3d1/scratchpad/sync-fix.patch

No regression test (test-only fix). Prove it with repeated runs. Mac has the same race; this card is batched to Mac as a follow-up of Mac T1742.
