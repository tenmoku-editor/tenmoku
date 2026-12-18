---
task_uid: "01m9f4f0amwcft3ayjmnz60mht"
task: "T895"
rev: 5
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-workbench tests::pull_requests_panel passes: pr.show_panel shows the panel and it joins the rail; it is not offered in a remote window; each segment sends its filter (fake transport) and lists its rows with number, title, Draft and Fork badges, author, refs and updated-ago; the last segment is kept"
    required: true
    manual: false
  - id: "C2"
    text: "fe-workbench tests::pull_requests_panel passes: Enter on a row opens its GitHub URL; signed out shows Set GitHub Token… which runs github.set_token; a 401 invalidates and retries once; rate-limited and non-GitHub-origin states show their text; an untrusted root sends no request and shows the untrusted text"
    required: true
    manual: false
  - id: "C3"
    text: "fe-workbench sidebar_panels_tests and the command catalogue tests pass with the panel and pr.show_panel / pr.refresh; no screenshot golden changes"
    required: true
    manual: false
---

# Pull Requests sidebar panel: the repository's open pull requests as Mine / Review requested / All, each row with number, title, Draft and Fork badges, author, head → base and updated-ago, joining the rail once shown (Mac T2418)

# Pull Requests sidebar panel: the repository's open pull requests, Mine / Review requested / All, with draft, fork and updated-ago on each row

Part 4 of GitHub pull requests (phase 1). A sidebar panel listing the open
pull requests of the root's GitHub repository, read through fe-forge (card
01) with the token from card 03. In this card a row opens the pull request on
GitHub; card 05 makes it open the diff in the editor.

## What the user sees

- **Pull Requests: Show** (`pr.show_panel`) opens the panel; it then joins
  the rail (lazily, as AI Changes does) with a new `git-pull-request` glyph.
- Header: the repository (`owner/name`), a Refresh button (`pr.refresh`).
- A `SegmentedControl` **Mine · Review requested · All** (Mine at first;
  the last choice is kept per window).
- Rows: `#123` (muted), title, a `Draft` badge, a `Fork` badge for a
  cross-repository PR, then a second line: author · `head → base` · updated
  3h ago. Up/Down/Enter and click. Context menu: Open on GitHub, Copy Link.
- States: a spinner while loading; "No open pull requests"; signed out →
  `EmptyState` with **Set GitHub Token…** (runs `github.set_token`) and a
  line on `gh auth login`; rate limited → the reset time; not a GitHub
  remote → "This repository's origin isn't on github.com"; untrusted root →
  `git_untrusted()` (`git_commands.rs:56`), as the Changes panel says it.
- It reads on show (at most once a minute) and on Refresh. No polling.
- Remote windows: not offered (`LOCAL_ONLY`), commands `!remote`.

## What to build

- `crates/fe-workbench/src/pull_requests_panel.rs`: the panel and its
  `SIDEBAR: SidebarPanel` const (fields as `agents_panel.rs:59`), registered
  as AI Changes is: `DockPanel` const (`dock.rs:96-109`, AI Changes at
  `:104`), `PANELS` (`:177`, mind the order asserts at `:191-211`),
  `dock_item!` (`:628`), a `Dock::set_pull_requests` / `pull_requests()`
  pair beside `set_ai_changes` (`:1347-1360`) and its focus arm (`:1694`),
  and `LOCAL_ONLY` (`:231`).
- Repository: `Repo::fetch_remote()` (`fe-git/src/remote.rs:102`)'s URL
  through `fe_git::remote_link::parse_remote` (`remote_link.rs:48`) and the
  `GitHub` provider's `matches` (`:29`) → `fe_forge::RepoId`. The repo is the
  workbench's git state's, opened only under `GitTrust` (`git.rs:285`).
- Requests on the background executor through `fe_forge::GitHub` with
  `NetTransport`; under test, a fake transport set as a global (as
  `update_check.rs`'s `UpdateSource` does), so no test touches the network.
  A 401 calls `github_auth::invalidate()` and retries once.
- Widgets (kiln-ui, via `fe_ui`): `List` (`list.rs:217`),
  `SegmentedControl` (`segmented.rs:45`, used in `problems_panel.rs:1097`),
  `Spinner` (`spinner.rs:113`), `Badge`/`BadgeTone` (`badge.rs:80`, `:29`),
  `EmptyState` (`empty_state.rs:30`), `PopupMenu` for the row menu
  (`popup_menu.rs:149`). Updated-ago: `commit_rows::ago`
  (`commit_rows.rs:27`, widen it to `pub(crate)`); don't add a fourth `ago`.
  Badges are neutral/accent, never the agents' Oil spot.
- Glyph: `kiln/crates/kiln-ui/assets/icons/git-pull-request.svg` (Lucide)
  and its `Icon` arm in `kiln/crates/kiln-ui/src/file_icons.rs`, with both
  THIRD_PARTY.md files, as `shield-alert` landed in c5b544483.
- Strings in `l10n/en-US/github.ftl` (card 03) and the panel title in
  `dock.ftl`.

## Precedent

AI Changes panel joining the rail lazily: d81f8fb0d (dock.rs,
sidebar_panels_tests.rs, workbench.rs, lib.rs, command tests). Agents panel
for the SidebarPanel const and badge: a3c90ebf8. Chat panel's glyph and
THIRD_PARTY lines: 10fb7375a.

## Tests (new files)

`crates/fe-workbench/src/tests/pull_requests_panel.rs` (add to
`src/tests/mod.rs`) on a temp repo whose origin is
`https://github.com/octo/hello.git`, a fake transport replying with
fe-forge's fixtures:

- `pr.show_panel` shows it and it joins the rail; it isn't offered in a
  remote window;
- each segment sends its filter and shows its rows; the last segment is kept;
- a row shows number, title, Draft and Fork badges, author, refs, ago;
- Enter on a row opens its URL (a recorded `open_url`);
- signed out shows the Set GitHub Token… empty state, which runs
  `github.set_token`; 401 retries once after `invalidate`;
- rate-limited and non-GitHub-origin states;
- an untrusted root makes no request and shows the untrusted text;
- `sidebar_panels_tests.rs` and the command catalogue tests updated.

## Implementation notes

- **Which remote.** The repository is the remote `Repo::fetch_remote()`
  picks (HEAD's upstream's, else `origin`), as the spec says. fe-git had
  no public accessor for a remote's URL, so review round 1 (F1) added
  `Repo::remote_url(name)` to `fe-git/src/remote_link.rs` (the config as
  it is now, sharing `commit_web_url`'s reopen); the panel runs its URL
  through `remote_link::parse_remote` and the `GitHub` provider's
  `matches`. Tested with a branch tracking `upstream` while `origin` is a
  GitHub fork, and while `origin` is on gitlab.com. (Round 0 read
  `origin` through `commit_web_url` instead; that's gone.)
- **Review round 1, F2 and F3.** One click on a row opens it
  (`click_confirms`), rows keyed by URL so a press and a release across a
  re-read aren't a click. A token set or cleared (`github_auth::forget_all`)
  bumps a `TokenChanged` global the panel observes: it reads at once if
  it shows, else as it next shows.
- **Reused.** `List`/`ListRow` (rows two lines high), `SegmentedControl`,
  `Spinner`, `EmptyState`, `Button`, `PopupMenu` (as `git_log_menu.rs`
  opens a row menu), `BadgeTone::colors` for the Draft (neutral) and Fork
  (accent) labels, `commit_rows::ago`/`now` (already `pub(crate)`, so
  `commit_rows.rs` is unchanged), `github_auth::token`/`invalidate`,
  `git_untrusted()`, the `dock_item!` macro with a `PaneAction` for
  Refresh, and the `UpdateSource` pattern for `ForgeTransport` (a global;
  under test a transport that refuses everything unless a test sets one).
- **Labels.** kiln-ui's `Badge` is an icon-corner count or dot, with no
  text form, so the Draft and Fork labels are a small local `badge()` in
  the panel using `BadgeTone::colors`, as `problems_panel.rs:1067` draws
  its lane chips. Follow-up: a text `Badge` (or `Chip`) in kiln-ui for
  both (`problems_panel.rs:1067`, `pull_requests_panel.rs` `badge`).
- **Commands.** `pr.show_panel` and `pr.refresh` are declared on a marker
  type in `pull_requests_panel.rs` with app `on_action` listeners, as
  `github_auth.rs` does, since `workbench_commands.rs` is outside the
  scope; context `workbench && !remote`. A remote window's
  `show_pull_requests` does nothing, and `Dock::set_pull_requests` refuses
  the panel there (`LOCAL_ONLY`).
- **Reading on show.** `Workbench::render` calls `follow_pull_requests`
  (beside `follow_lean_goals`), so a rail click shows it and reads too. It
  reads as it comes to show unless it read the same root (git state id and
  trust) and segment under a minute ago; a new segment or root reads at
  once; Refresh always. `Workbench::git_id` (workbench.rs) gives the root's
  git state id, which the panel keys reads by.
- **Fake transport.** The test module has its own small `FakeGitHub`
  (queued replies, recorded bodies and `authorization`); fe-forge's
  `tests/support/mod.rs` `FakeTransport` is an integration-test module of
  another crate and reads fixtures relative to fe-forge's manifest, so it
  can't be shared without a `test-support` feature on fe-forge. Follow-up
  if a third user appears.
- **Cargo.lock and THIRD_PARTY.md** were added to the scope by respec at
  the end, after T873 released them (the lead's note).
- **After rebasing onto the Databases and Undo Tree panels.** Databases
  (also order 110, lazy and local-only) and then Undo Tree (order 120,
  lazy) landed first, so Pull Requests takes order 130 and stays last on
  the rail; `dock.rs`'s order asserts and `LAZY_TOOLS` list all three,
  `LOCAL_ONLY` Databases and Pull Requests. `dock::remote_notice` gained a Pull Requests arm
  (`workbench-pr-remote`) so a show op reaching a remote window doesn't
  say AI chat is unavailable.
