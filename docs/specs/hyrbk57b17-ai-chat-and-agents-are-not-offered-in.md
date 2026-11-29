---
task_uid: "01m7x6f30fcda94ahyrbk57b17"
task: "T2058"
rev: 2
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "A workbench whose location is Remote builds its Dock with `chat: None` and no AgentsPanel; PANELS gains an availability predicate that leaves Agents, Chat and AI changes off a remote window's rail (crates/fe-workbench/src/tests/remote_no_ai.rs)"
    required: true
    manual: false
  - id: "C2"
    text: "`chat.open`, `chat.new`, `chat.ask_about_selection` and the AgentsCommands set are unavailable in a remote window: hidden from the palette (their context gains `!remote`), and a key binding for one, or any ShowChat/ShowAgents/ShowAiChanges dock op, shows \"AI chat and agents aren't available in remote windows yet\" and opens nothing. agent_command (the chat tool) cannot run because no chat turn starts; chat_tool_loop.rs is not changed"
    required: true
    manual: false
  - id: "C3"
    text: "A local window's rail, palette and commands are unchanged (existing rail and chat tests pass)"
    required: true
    manual: false
---

# AI chat and agents are not offered in remote windows: no Agents, Chat or AI changes panels on the rail, their commands unavailable, and a key binding shows a notice (remote 5d)

# No AI in remote windows (remote 5d)

D § 10 ("AI agents and chat (user decision)": the three bullets), design § 4 (rail). The parent T1988 carried this user decision.
The test can build a workbench with a Remote location and a fake HostSet; no connection is needed. Rail-pin tests and `dock.rs` order asserts are sensitive: read dock.rs:172 onwards first.

## Rules
Read the decision sections named above in `docs/decisions/j8wvgszah0-remote-development.md` (and the design file `docs/designs/remote-development.md` where cited) before starting; they are the spec, this card only cuts a slice of them. Do not widen --scope; if a file outside it is needed, stop and respec (notes and choices go in your lane's `docs/decisions/<lane>-*.md`, which is exempt). New tests go in new files, one fn per behaviour, small fixtures, no sleeps for timing (D § 12 spike notes). Gate tests on the affected crates only. Not here: anything the decision assigns to another phase (D § 13).
