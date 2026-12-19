---
task_uid: "01ma5pht7qvd0katq15s3nw0kv"
task: "T2611"
rev: 1
type: "docs"
complexity: "s"
criteria:
  - id: "C1"
    text: "release-notes/0.4.0.md exists, covers the areas in the spec, says AI is behind experimental.ai, the platform support and the one-time 0.3.0 Windows/Linux update path, and passes the release-notes check"
    required: true
    manual: false
---

# Draft the 0.4.0 release notes for Stable users from scripts/draft-release-notes.sh --since v0.3.0 (0.4 GA)

## Why
0.4.0 GA plan (USER-approved 12-18): the 0.4.0 notes cover everything since 0.3.0, written for Stable users, who never saw the nine previews.
## Change
- Run `scripts/draft-release-notes.sh --since v0.3.0 --version 0.4.0` and edit the result into `release-notes/0.4.0.md`: grouped by area, user-facing changes only, no card numbers, short lines (the release-notes check's rules, T1947).
- Lead with the big areas: remote SSH windows, debugging, notebooks, databases, CSV tables, folder compare, reading mode, the log viewer parts that ship, git and pull requests.
- Say: AI features are behind the experimental.ai setting (off by default in release builds); macOS is the supported platform, Windows and Linux less tested; Windows is unsigned (SmartScreen steps); 0.3.0 Windows and Linux builds had no update key, so they get the GitHub download page instead of an in-app update this once.
- The notes will need a final pass at the RC for fixes landed after this card; say so at the top of the file in an HTML comment.

## Implementation notes

- **Final pass needed.** These notes need a last pass before the 0.4.0 cut, for
  fixes and features landed after f39140a. The spec asked for that reminder as
  an HTML comment at the top of the file, but
  `tests::whats_new::the_shipped_notes_are_well_formed` rejects raw HTML,
  comments included, so it is recorded here instead.
- **Check AI-off before the cut.** The "AI is now off by default" line describes
  T2600-T2604, which had not landed at f39140a. Remove or reword it if they
  don't land.
- **Log viewer.** Only log mode (L1, L3) is described: no lnav catalogue, follow
  mode or folding has shipped.
- **Grouping.** The check allows only New, Improved and Fixed with flat bullet
  lists, so areas are bold lead-ins and bullet order.
- Sources: `scripts/draft-release-notes.sh --since v0.3.0`, the
  `release-notes/0.3.1-preview.*` and `0.4.0-preview.*` files, and the commits
  since preview.9. No code or helpers added.
