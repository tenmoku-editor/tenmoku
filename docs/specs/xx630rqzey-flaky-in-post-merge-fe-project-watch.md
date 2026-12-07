---
task_uid: "01m98f2g4astb1dsxx630rqzey"
task: "T853"
rev: 1
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "cargo nextest show-config test-groups --profile ci lists fe-project::watch_search_host a_hosted_watch_delivers_the_watchers_changes and fe-remote-client::remote_watch_search a_watch_delivers_host_side_changes_as_fs_change_batches and a_watch_watches_again_on_the_next_connection_with_a_rescan under fsevents"
    required: true
    manual: false
  - id: "C2"
    text: "The fsevents group comment in .config/nextest.toml names the hosted and remote watch tests among the real-FSEvents tests it keeps apart from the floods"
    required: true
    manual: false
---

# Flaky in post_merge: fe-project watch_search_host a_hosted_watch_delivers_the_watchers_changes and fe-remote-client remote_watch_search a_watch_delivers_host_side_changes_as_fs_change_batches / a_watch_watches_again_on_the_next_connection_with_a_rescan run beside the 100k-file FSEvents floods: put them in the fsevents test group (Mac T2389)

## Why

Three real-FSEvents delivery tests are missing from nextest's `fsevents` test group
(.config/nextest.toml, `[test-groups.fsevents]`, max-threads = 1), so in post_merge's full run
(`--profile ci --ignore-default-filter`) they run while `tests::finder::a_100k_file_index_bounds_query_work`
and `tests::large::a_100k_file_tree_loads_lazily` write 100k files. The group's own comment says why
that fails: a 100k-file flood makes FSEvents drop a burst of events with no drop or rescan flag, so
no delivery wait can pass.

- fe-project::watch_search_host `a_hosted_watch_delivers_the_watchers_changes`
  (`ProjectWatcher` on the real FSEvents; T2104's rewrite-until-named loop still ran out at 64 s and 111 s)
- fe-remote-client::remote_watch_search `a_watch_delivers_host_side_changes_as_fs_change_batches`
- fe-remote-client::remote_watch_search `a_watch_watches_again_on_the_next_connection_with_a_rescan`
  (both: `no change came: Timeout` at 30 s, remote_watch_search.rs:86)

Evidence (12-07, Mac load 80-144): post_merge runs 01m9801ebj49gf7geznk80wskk and
01m9825j0bnb93fafvq4xcbtyc (T2384) and 01m97t9jxd6htawyq2y94qwvrt (bbbd3c76c, before T2384) each
failed one or more of these, completing just after the 100k-file tests in the log. Never in a gate
(the gate's default-filter leaves the 100k tests out). Copied binaries pass alone in ~0.1 s, 5 of 5,
at load ~64. watch_search_host failed 4 post_merge runs on 11-23 before T2104 too.

## Change

Add the three tests to the `[[profile.default.overrides]]` that sets `test-group = "fsevents"`
(profile ci inherits it), and add them to the group comment's list. Test config only; no code change.

## Implementation notes

- Extended the existing `fsevents` test-group override; no new group or code.
- C1's command needs `--workspace`: `default-members` is only `crates/fastedit`,
  so without it every group shows "(no matches)".
