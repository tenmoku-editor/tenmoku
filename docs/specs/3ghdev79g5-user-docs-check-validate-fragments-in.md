---
task_uid: "01m7wxrsgtt4z1aa3ghdev79g5"
task: "T721"
rev: 3
type: "docs"
complexity: "s"
criteria:
  - id: "C1"
    text: "scripts/check-user-docs.sh fails on a relative link whose #fragment names no heading anchor of the target page (or of the same page for a bare #fragment), and passes on valid ones. Anchors are computed only for ATX headings made of ASCII or the checker's listed Unicode letters, digits, spaces and listed punctuation. A fragment that targets a page with a heading outside that set (an entity, a backslash escape, a letter outside the table, a heading in a block quote) fails with \"unsupported heading for the fragment check\"; the checker never guesses an anchor"
    required: true
    manual: false
  - id: "C2"
    text: "scripts/test-check-user-docs.sh has good and bad fragment cases covering duplicate headings and the covered Unicode letters and punctuation, plus one failing case per unsupported heading form (entity, backslash escape, letter outside the table, heading in a block quote); docs/user/README.md states the supported heading subset"
    required: true
    manual: false
  - id: "C3"
    text: "docs/user/README.md and the checker no longer say fragments are unchecked"
    required: true
    manual: false
  - id: "C4"
    text: "Every relative link destination in SUMMARY.md, not only chapter entries, is resolved against SUMMARY's directory (T715 F11), and scripts/test-check-user-docs.sh has a broken tree for a non-chapter SUMMARY link"
    required: true
    manual: false
---

# User docs check: validate #fragments in docs/user links against mdBook heading anchors (T2010 F2) (Mac T2038)

Follow-up of T2010 (helium T715, review F2 carried as a known limit). scripts/check-user-docs.sh checks only the file part of a relative link in docs/user; `#fragment` parts are not checked, and the README and the checker say so.

Validate fragments: a relative link `page.md#anchor` (or `#anchor` within the same page) must name a heading anchor that mdBook generates for that page. Match mdBook's anchor rules: lowercase, punctuation dropped, spaces to `-`, Unicode letters kept, and duplicate headings numbered `-1`, `-2`. Keep the checker POSIX sh with no mdbook needed. Drop the "fragments aren't checked" notes from the README and the checker.

## Helium filing note

- Lent from the Mac as y155. Builds and loops: CARGO_TARGET_DIR inside your worktree, never /tmp.
- Criteria tests need full cargo test paths.
- Ask the lead (`herdr agent prompt wR7:p1 ...`) before rgt finish if a criterion can't be met as written.
  Run rgt finish once, and wait for its result before you report.
- Depends on helium T715 (Mac T2010). T715 makes the checker fail-closed: it rejects reference-style
  links, angle-bracketed destinations and destinations not closed on their line, and skips fenced code. Build
  the fragment check inside that subset, and keep the fail-closed rules and their tests as they are.

## Added by the helium lead: T715 review finding F11 (review 5dsknj)

- SUMMARY.md's relative links outside chapter entries (e.g. a link inside a prefix paragraph or a part title) are
  not resolved by T715's checker. Resolve every relative destination found in SUMMARY.md against its directory,
  as for other pages, and add a broken tree for it.

## Respec rev 3 (Mac lead decision 11-28): fail closed, no follow-up card

- Anchors are computed only for ATX headings made of ASCII or the checker's listed Unicode letters, digits, spaces and listed punctuation. The README states that subset.
- A fragment that targets a page with a heading outside that set fails with "unsupported heading for the fragment check". Outside the set means an entity, a backslash escape, a letter outside the table, or a heading in a block quote. The checker never guesses an anchor.
- Tests: good and bad cases (duplicates, the covered Unicode and punctuation), plus one case per unsupported form.
- The review findings about mdBook anchor fidelity outside that subset are answered by failing closed. No follow-up card.
