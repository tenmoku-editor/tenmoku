---
task_uid: "01m8jhxn6bntgdq18zjawgj5ys"
task: "T775"
rev: 1
type: "chore"
complexity: "s"
criteria: []
---

# Follow-ups from review of T635

Findings of the review of T635 that don't block the merge (below merge.block_severity):

- F1 medium crates/fe-syntax/queries/go-injections.scm:98: The new regex calls overlap the existing SQL call rule, violating the required disjoint-name convention. That rule excludes only names ending in f, so regexp.MustCompile(`SELECT a+ FROM t`) captures the same content as both SQL and regex. All four new call names are affected for both raw and interpreted strings. With SQL enabled, competing layers can produce incorrect highlighting.
  fix: Exclude the regex call names from the SQL call rule, and add regression coverage asserting that SQL-looking patterns receive exactly one regex injection for both string forms.
  instances: crates/fe-syntax/queries/go-injections.scm:98, crates/fe-syntax/queries/go-injections.scm:110

## Implementation notes

- F1: the SQL call rule in `go-injections.scm` now excludes `MustCompile`, `Compile`, `MatchString` and
  `MustCompilePOSIX`. As with the printf set, the exclusion is by name, whatever the receiver: a SQL string passed to
  any call of these names (a non-`regexp` `x.Compile(...)`, or the subject of `MatchString`) gets no sql layer.
- Test: `go_sql_looking_pattern_is_only_a_regex` in `tests/regex_injections.rs` reuses that file's parse loop (factored
  into `highlighted`) and the public `Syntax::injected_nodes`. It fails on the old query only with `--features sql`
  (`cargo test -p fe-syntax --features sql --test regex_injections`); `sql` is not a default feature, so the gate's run
  does not catch a regression. A query-level test that runs without it would reuse `injected` in
  `crates/fe-syntax/tests/go_sql_injections.rs:7`, which is outside this task's scope.
