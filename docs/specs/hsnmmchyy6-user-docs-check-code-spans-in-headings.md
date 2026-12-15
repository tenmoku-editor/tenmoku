---
task_uid: "01m9vkw5psc66drwhsnmmchyy6"
task: "T2503"
rev: 1
type: "chore"
complexity: "s"
criteria:
  - id: "C1"
    text: "scripts/check-user-docs.sh exits 0 on main's docs/user (the settings.md#clipboard, #emmet and #remoteports links pass)"
    required: true
    manual: false
  - id: "C2"
    text: "scripts/test-check-user-docs.sh passes, with new cases: a code-span heading's anchor, a passing link to it, a failing wrong fragment to it, and an unbalanced backtick still reported unsupported"
    required: true
    manual: false
  - id: "C3"
    text: "docs/user/README.md's Supported heading subset lists code spans and how their anchor is formed"
    required: true
    manual: false
---

# User docs check: code spans in headings anchor as mdBook does, so links into the generated settings reference pass (Docs red since 12-10)

The Docs workflow has failed on every main commit since 12-10 (last green e7185a216), so the published user docs stopped updating. `scripts/check-user-docs.sh` fails with:

    unsupported heading for the fragment check in editing.md: reference/settings.md#clipboard (line 7 of the target)
    unsupported heading for the fragment check in editing.md: reference/settings.md#emmet (line 7 of the target)
    unsupported heading for the fragment check in terminal.md: reference/settings.md#remoteports (line 7 of the target)

The links are right. The generated settings reference (`gen_user_docs`) writes every heading as a code span (`` ## `agents` ``, `` ## `remote.ports` ``), and the checker's supported heading subset (docs/user/README.md "Supported heading subset") rejects code spans, so any fragment into that page fails.

Fix: add inline code spans to the supported subset. mdBook 0.5 builds the anchor from the heading's text with the backticks removed and then drops punctuation as usual, so `` ## `remote.ports` `` → `remoteports` and `` ## `editor.tab_size` `` → `editortab_size` (check the exact rule against mdBook 0.5's `normalize_id`, as the README's existing rules do). Keep refusing anything the checker can't compute exactly (e.g. a code span containing a backtick, or unbalanced backticks). Update the README's subset text to match.

Do not change the generator or the links. Add cases to scripts/test-check-user-docs.sh: a code-span heading anchors correctly, a link to it passes, a wrong fragment to it fails, and an unbalanced backtick still fails as unsupported.

## Implementation notes

- The anchor rule was read from mdBook 0.5.4 (`mdbook-html/src/utils.rs`, `id_from_content`). Inside a code span all ASCII punctuation is literal and dropped, which `` `debug.adapters.<name>` `` in settings.md needs.
- The test script's two fake-utility cases left `PATH` changed under macOS `sh`, failing 23 later cases on the base too; `PATH` is now restored by hand.
- Reused the existing `anchors` scanner and the test script's `good`/`expect` helpers.
