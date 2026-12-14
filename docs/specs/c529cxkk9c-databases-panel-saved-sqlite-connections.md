---
task_uid: "01m9cd4y8n0f51qsc529cxkk9c"
task: "T2408"
rev: 2
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-workbench test tests::databases_panel::adding_a_database_lists_its_schema passes: users and orders under Tables, active_users under Views, users' columns with id INTEGER PK, its indexes and triggers"
    required: true
    manual: false
  - id: "C2"
    text: "fe-workbench tests tests::databases_panel::connections_persist_and_reload, ::a_bad_file_is_refused, ::remove_closes_and_forgets and ::refresh_shows_new_tables pass"
    required: true
    manual: false
  - id: "C3"
    text: "fe-workbench test tests::databases_panel::remote_windows_offer_no_databases passes: no Databases rail button in a remote window, and database.show shows the not-available toast"
    required: true
    manual: false
  - id: "C4"
    text: "sidebar_panels_tests, command_catalog_tests and typed_command_ids_tests list the panel and the database.* commands; cargo nextest run -p fastedit --test user_docs_fresh passes"
    required: true
    manual: false
---

# Databases panel: saved SQLite connections in the sidebar, each expanding into its tables, views, columns, indexes and triggers, kept in the state dir and not offered in remote windows

# Databases panel: saved SQLite connections and their tables, views, columns, indexes and triggers in the sidebar

Card 4 of 10 of phase 1 of the database feature (user request 2026-12-09:
"What about a whole database plugin?"). This adds a **Databases** panel to the
activity rail, shown on first use as Lean Goals is. It lists the user's saved
SQLite connections. Each one expands lazily into its schema, read off the UI
thread through `fe-db` (card 2). Connections are kept in the state directory,
never in settings or the project. Remote windows don't offer the panel.

## What to build

### `crates/fe-workbench/src/databases_store.rs`

The connection list, one per app and shared by every window.

- `Connection` has these fields. The flags are stored now, so card 7 needs no
  migration.
  - `id`: a random 10-char id;
  - `name`;
  - `engine: Engine::Sqlite { path }`;
  - `read_only: bool`;
  - `production: bool`.
- Persisted at `<state dir>/databases/connections.json` (`fe_config::paths::state_dir`),
  written with `kiln_core::platform::fs::write_atomic` (`create_dirs`) when it
  changes, and read at startup. An unreadable file is logged and treated as
  empty. It is never overwritten until the user changes the list, so a newer
  build's file isn't destroyed.
- Each connection's open `fe_db::Database` is made on first expand or first
  use and closed when the connection is removed.
- Its cached `fe_db::Schema` has `refresh(id)` and `schema(id)`. The schema is
  what card 10's completion reads.

### `crates/fe-workbench/src/databases_panel.rs`

A sidebar panel registered as Lean Goals is:

- a `SIDEBAR` const;
- the `DockPanel` const;
- `Dock::set_databases`, made by its first command.

Its title is "Databases" and its icon `database`. It is added to `LOCAL_ONLY`
(`dock.rs:231`), so `SidebarPanel::offered(remote)` leaves it out of remote
windows.

- **The tree** is a kiln-ui `Tree` over a `TreeModel`
  (`kiln/crates/kiln-ui/src/tree.rs:31`). Don't hand-roll rows with
  `uniform_list` as `outline_panel.rs` does.
  - connection, with a `read-only` / `production` badge (kiln-ui `badge.rs`);
  - then each database (`main`, attached), shown only when there's more than
    one;
  - then "Tables" and "Views";
  - then each table, its detail showing its column count;
  - then "Columns", whose rows are `name  TYPE  PK NOT NULL = default` with
    the detail dimmed, plus "Indexes" (`name (a, b) UNIQUE`) and "Triggers".

  Expanding a connection reads its schema, showing "Loading…" until it comes.
  An error shows as the connection's detail on the error tone, and **Refresh**
  retries.
- **Empty state** (kiln-ui `empty_state.rs`): "No databases yet", with an
  **Add SQLite Database…** button.
- **Commands** (typed, in `workbench_commands.rs`; titles in `commands.ftl`;
  context `!remote`):
  - `database.show`, "Database: Show Databases";
  - `database.add_sqlite`, "Database: Add SQLite Database…": the OS file
    dialog (`cx.prompt_for_paths`). The file must exist and have the SQLite
    header; otherwise the message is "Not a SQLite database: <name>". It is
    added read-write, named after the file stem, and expanded;
  - `database.remove`, "Database: Remove Connection" (the selected one; the
    file is untouched);
  - `database.rename`, "Database: Rename Connection…", using the input the
    tree's rename uses;
  - `database.refresh`, "Database: Refresh";
  - `database.copy_name`, "Database: Copy Name" (the selected node's
    identifier).

  Each acts on the selected node, or says "Select a connection first". The
  panel's ⋯ menu and its context menu offer them.
- In a remote window, running any `database.*` command shows the toast
  "Databases aren't available in remote windows yet", as T2058's
  `refuse_remote_ai` does. Extend that helper with a parameter for the
  message; don't copy it.
- Strings go in a new `crates/fe-workbench/l10n/en-US/databases.ftl`, listed in
  `src/l10n.rs`.

## Files

- `crates/fe-workbench/src/databases_store.rs`
- `crates/fe-workbench/src/databases_panel.rs`
- `crates/fe-workbench/src/tests/databases_panel.rs`
- `crates/fe-workbench/src/tests/mod.rs`
- `crates/fe-workbench/src/lib.rs`
- `crates/fe-workbench/src/dock.rs`
- `crates/fe-workbench/src/workbench.rs`
- `crates/fe-workbench/src/workbench_commands.rs`
- `crates/fe-workbench/src/sidebar_panels_tests.rs`
- `crates/fe-workbench/src/command_catalog_tests.rs`
- `crates/fe-workbench/src/typed_command_ids_tests.rs`
- `crates/fe-workbench/src/l10n.rs`
- `crates/fe-workbench/l10n/en-US/databases.ftl`
- `crates/fe-workbench/l10n/en-US/commands.ftl`
- `crates/fe-workbench/Cargo.toml` (`fe-db`)
- `Cargo.lock`
- `docs/user/src/reference/commands.md`

## Precedent

- The Lean Goals panel (86e129764, T2188): `dock.rs`, `workbench.rs`,
  `workbench_commands.rs`, `sidebar_panels_tests.rs`, `l10n.rs`, a `.ftl`, and
  `commands.md`.
- Remote gating: T2058 (ecbb281a6), `LOCAL_ONLY`, `!remote`, and the toast.

## Reuse

- kiln-ui `Tree`/`TreeModel`/`TreeRow` (`tree.rs:31`, `:83`, `tree_row.rs:64`),
  `badge.rs`, `empty_state.rs`.
- `dock.rs` `LOCAL_ONLY` (`:231`) and `offered` (`:237`).
- `write_atomic` (`kiln/crates/kiln-core/src/platform/fs.rs:169`).
- `state_dir` (`crates/fe-config/src/paths.rs:82`).
- The tree's rename input (`project_panel_ops.rs`).

## Tests (new file `crates/fe-workbench/src/tests/databases_panel.rs`; fixture databases made through `fe_db`)

- `adding_a_database_lists_its_schema`: `database.add_sqlite` with a fixture
  path (the dialog stubbed as other picker tests do). Expanding shows Tables
  (`users`, `orders`), Views (`active_users`), and `users`'s Columns with
  `id INTEGER PK`, plus Indexes and Triggers.
- `connections_persist_and_reload`: add two and rename one. A new store read
  from the same state dir has both, with the name and flags. The file holds no
  key other than those listed above.
- `a_bad_file_is_refused`: a text file gives "Not a SQLite database: notes.db"
  and nothing is added.
- `remove_closes_and_forgets`: the file is still on disk, and the list and
  state file no longer have it.
- `refresh_shows_new_tables`: `CREATE TABLE` through `fe_db` directly, then
  Refresh, and the table shows.
- `remote_windows_offer_no_databases`: in a remote window (the `remote_no_ai`
  test setup) the rail has no Databases button, and `database.show` shows the
  toast.
- `sidebar_panels_tests` lists the panel; `command_catalog_tests` and
  `typed_command_ids_tests` list the commands; `user_docs_fresh` passes after
  `commands.md` is regenerated.

## Implementation notes

- **Reused:** kiln-ui `Tree`/`TreeModel`, now with default `TreeModel::detail`
  and `TreeModel::badge` (drawn through the existing `TreeRow::detail`/`badge`
  in a `BadgeTone`'s colour) and `TreeEvent::ContextMenu`, raised from the
  existing `TreeRow::on_secondary_click`. Also kiln-ui `EmptyState`, `Button`,
  `PopupMenu` (`take_focus`, as `project_panel_new_menu.rs` uses it),
  `TextField` (the project tree's rename input), `write_atomic`, and the
  `StateDir` global pattern of `debug_breakpoints.rs`.
- **Remote:** `refuse_remote_ai(op)` became `refuse_remote(op, notice)`;
  `dock::remote_notice(op)` gives the Databases text for the Databases panel
  and the AI text otherwise. `run_dock_op`, `chat.new` and the `database.*`
  commands call it.
- **Tests:** they reuse `remote_no_ai::opened` (now `pub(super)`), for local
  windows too, and `terminal_tabs_tests::until` to wait for fe-db's worker
  threads (`allow_parking`). Fixtures are made through `fe_db`, which never
  creates a file, so an empty file is written first.
- **Rename** opens its `TextField` in a strip over the tree, as `Tree` has
  no inline editor.
- **⋯ menu** is a header `PaneAction`, so the header shows it beside the
  dock's own ⋯; right-clicking a row opens the same menu at the pointer.
- **Writes** of `connections.json` are synchronous on the UI thread: they
  happen only when the user adds, removes or renames a connection, and the
  file is small. Opening and schema reads run off the UI thread.
