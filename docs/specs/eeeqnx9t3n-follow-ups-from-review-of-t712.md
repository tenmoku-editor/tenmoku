---
task_uid: "01m922ttjkw02c52eeeqnx9t3n"
task: "T821"
rev: 2
type: "chore"
complexity: "m"
criteria: []
---

# Follow-ups from review of T712

Findings of the review of T712 that don't block the merge (below merge.block_severity):

- F2 medium crates/fe-structural/src/scan.rs:402: The match cap still applies only after find_all has collected every match and edits has searched and checked every replacement. A file can consume substantial time and memory or time out without returning results even when the remaining match budget is small.
  fix: Bound matching and rewrite work by the remaining match budget, while detecting an additional match to set truncated. If that requires files outside the permitted scope, stop and escalate the scope constraint as the spec directs.
  instances: crates/fe-structural/src/scan.rs:402, crates/fe-structural/src/scan.rs:410, crates/fe-structural/src/scan.rs:436

- F3 medium crates/fe-structural/src/scan.rs:527: Row construction checks the deadline only before every 256th row and never after the last row. Building the edits map, counting lines in large or overlapping matches, and copying captures can each take substantial time; a file can therefore finish after its deadline and still reserve and deliver results.
  fix: Check cancellation and the deadline during potentially large work and again after row construction, before reserving or delivering matches.
  instances: crates/fe-structural/src/scan.rs:518, crates/fe-structural/src/scan.rs:527, crates/fe-structural/src/scan.rs:554, crates/fe-structural/src/scan.rs:558, crates/fe-structural/src/scan.rs:565

- F5 medium crates/fe-structural/src/scan.rs:363: Rejecting every NUL byte also skips valid UTF-8 source files containing a NUL, such as one in a string or comment, and incorrectly counts them as non_utf8. The encoding requirement permits valid UTF-8.
  fix: Detect likely UTF-16 without treating every valid UTF-8 file containing a NUL as non-UTF-8, and cover a valid UTF-8 source containing a NUL.
  instances: crates/fe-structural/src/scan.rs:363

- F6 low crates/fe-structural/src/scan.rs:546: Truncating before stripping a trailing carriage return removes a literal carriage return at byte 512 even when the match continues on the same line, so first_line loses a byte that is not part of a line ending.
  fix: Strip a carriage return only when it actually precedes the first newline, then truncate the first line on a character boundary.
  instances: crates/fe-structural/src/scan.rs:546

## Implementation notes

- F2: `Pattern::find_up_to` (find_all is it with no limit) and the crate's
  `Pattern::edits_for`, which `edits` now goes through; the scan searches once.
- F3: `rows` paces its asks by the work done (`Pace`, scan.rs).
- F5 reuses `fe_text::FileEncoding::detect`, the editor's BOM-less UTF-16 rule.
- F6: `fe_structural::first_line`, which fe-workbench's copy is replaced with.
- Carried T714 F2: the scan takes `MatchRow::identity`; fe-workbench's
  `identity` moved there as `match_identity`, and its reread is gone.
- Carried T714 F4: `scan_project` leaves dismissed files out the way it did
  dirty ones, ahead of the cap and the counts. The dismissals are handed to
  the run (`StructuralState::carried`) before it starts.
- Carried T818 F1: `is_suffix` takes no MISSING node.
