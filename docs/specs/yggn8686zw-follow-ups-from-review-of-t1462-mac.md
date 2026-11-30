---
task_uid: "01m8pjng177226hpyggn8686zw"
task: "T493"
rev: 1
type: "chore"
complexity: "s"
criteria: []
---

# Follow-ups from review of T1462 (Mac T2082)

Findings of the review of T1462 that don't block the merge (below merge.block_severity):

- F6 medium extensions/grammars/solidity/highlights.scm:164: The new rule treats every identifier call with named arguments as a struct constructor, overriding its function capture with @type. Ordinary calls such as set({value: 2, key: 3}) use this same syntax, as documented in [Solidity's named-parameter examples](https://docs.soliditylang.org/en/latest/control-structures.html#function-calls-with-named-parameters), so this introduces incorrect function highlighting.
  fix: Constrain the type override so named arguments alone do not imply a constructor; retain function highlighting for ordinary named-argument calls and add one alongside the struct-constructor sample in the regenerated golden.
  instances: extensions/grammars/solidity/highlights.scm:164
