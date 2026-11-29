# fe-workbench's Lean Goals panel (lean_goals_panel.rs, T2188):
# `workbench-lean-goals-…`. The goals Lean 4's server gives at the caret.

workbench-lean-goals-title = Lean Goals
# $count is how many tactic goals are left at the caret.
workbench-lean-goals-count = { $count ->
    [one] { $count } goal
   *[other] { $count } goals
}
# A tactic proof with every goal done.
workbench-lean-goals-no-goals = No goals
# Above the type the term at the caret is expected to have.
workbench-lean-goals-expected-type = Expected type
workbench-lean-goals-no-goal = No goal at the cursor
workbench-lean-goals-not-lean = Open a Lean file to see its goals
workbench-lean-goals-no-server = No Lean server is running for this file
# Above what was last shown, while Lean elaborates up to the caret.
workbench-lean-goals-waiting = Waiting for Lean…
# The header button that copies what the panel shows.
workbench-lean-goals-copy = Copy
