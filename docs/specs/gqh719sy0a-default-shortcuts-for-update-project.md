---
task_uid: "01m8jsez2rvk7xktgqh719sy0a"
task: "T480"
rev: 1
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "git.update_project, git.push and git.create_branch (and git.fetch unless the record says why not) have macos and default bindings in fastedit.toml"
    required: true
    manual: false
  - id: "C2"
    text: "No chosen binding shadows or replaces an existing one in its context; git_default_keys.rs proves each resolves and none collides"
    required: true
    manual: false
  - id: "C3"
    text: "docs/decisions/\u003clane\u003e-git-default-keys.md names each key, the collision it avoided and the reasoning"
    required: true
    manual: false
---

# Default shortcuts for Update Project, Push, Fetch and New Branch, chosen free of existing bindings on macOS and Linux/Windows (Mac T2199)

User asked (11-28, filing the branch-menu cards): file a keymap card so git.update_project, git.push, git.fetch and git.create_branch have default shortcuts. Today they have none, so the shortcut column that T2197 adds to the branches menu would be mostly empty. The user picked "File a keymap card" in place of "No defaults".

Add default bindings for these four commands to `crates/fe-keymap/keymaps/fastedit.toml`, in the global (workbench) context, with `macos` and `default` (Linux/Windows) variants, following how the file writes other bindings.

Starting point, inspired by JetBrains and not copied: update project cmd-t / ctrl-t, push cmd-shift-k / ctrl-shift-k, new branch cmd-alt-n / ctrl-alt-n. Several of those are already taken in fastedit.toml: cmd-shift-k at line ~299, cmd-alt-n at ~1332, and cmd-t is likely the symbol or file picker. A taken key is never stolen. Pick a free chord, or a chord sequence under one git prefix, e.g. a `cmd-k g` family if the file already uses cmd-k sequences.

For each command, write in the decision record (`docs/decisions/<lane>-git-default-keys.md`) the key you chose and why, what it would have collided with, and why that collision is avoided. Fetch may stay unbound if no key is natural; say so in the record.

Test: a new `crates/fe-keymap/tests/git_default_keys.rs` asserts that each chosen binding resolves to its command on macOS and on default, and that none of them shadows an existing binding in the same context. Use the keymap's own conflict or lookup API, as existing keymap tests do.
