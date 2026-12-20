---
task_uid: "01ma9hxezt1em02jjx6a1tj7v9"
task: "T2628"
rev: 1
type: "docs"
complexity: "xs"
criteria:
  - id: "C1"
    text: "release-notes/0.4.0.md says, under ## Improved, that Yohen and Hakuji have quieter rainbow variables and bold keywords, and that navigation jumps put the target near the top"
    required: true
    manual: false
  - id: "C2"
    text: "scripts/check-release-version.sh --notes 0.4.0 passes, and fe-workbench's tests::whats_new::the_shipped_notes_are_well_formed passes"
    required: true
    manual: false
---

# Release notes 0.4.0: add the late landings, quieter rainbow variables and bold keywords in Yohen and Hakuji (T2582) and jumps that put the target near the top (T2587)

## Problem

Two user-visible changes landed after the 0.4.0 notes were finished (T2623) and will ship in 0.4.0 (the v0.4.0 tag moves to main after the Windows build fix, pending the USER's word):

- T2582 (7beb1bec7): Yohen and Hakuji draw rainbow variables in softer tints and keywords in bold.
- T2587 (26c8d4001): navigation jumps (go to definition and friends, references, Outline clicks, call hierarchy) put the target near the top of the editor, below the sticky header band, instead of scrolling the minimum.

## Fix

Add one bullet for each under ## Improved in release-notes/0.4.0.md, in the file's voice (short, user-facing, no task ids, no internals like scroll_off or chroma). Keep line 36's jump bullet coherent with the new one (merge them if that reads better). Touch nothing else.
