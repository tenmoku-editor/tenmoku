# Default keys for Update Project, Fetch, Push and New Branch (T480)

All four sit in one chord family, `cmd-k g <letter>` on macOS and
`ctrl-k g <letter>` elsewhere (`secondary-k g`), global (workbench) context.
`g` is for git. The file already uses `secondary-k` chords (`p`, `r`, `v`,
`z`, `m`, `u`, `w`, `f`, ...), and `secondary-k g` was unbound.

| Command | Key | JetBrains-style key it replaces | Collision avoided |
|---|---|---|---|
| `git.update_project` | `secondary-k g u` | `cmd-t` / `ctrl-t` | `secondary-t` is `nav.workspace_symbols` (workbench) |
| `git.push` | `secondary-k g p` | `cmd-shift-k` / `ctrl-shift-k` | bound to `editor.delete_rows` in the editor |
| `git.create_branch` | `secondary-k g b` | `cmd-alt-n` | `project_panel.new_file` on macOS (project panel) |
| `git.fetch` | `secondary-k g f` | none (JetBrains has no default) | none; a natural mnemonic under the same prefix |

A bound key is never taken, so the JetBrains chords are not used. A chord
family avoids all three collisions at once, keeps the four commands
together and discoverable, and costs no single-key chord. Fetch is bound
too: with a family prefix, `f` is natural.

`git_default_keys.rs` checks that each key resolves on macOS and Linux, and
that no other binding in the keymap equals one of these sequences or shares a
prefix with it, so the family holds only these four.

Note: on Linux `ctrl-k` alone is `dock.focus_up` in vim-mode side panels; the
existing `ctrl-k` chords (e.g. `ctrl-k p`) share that limit, so the git family
does not add a new one.
