# T2055 (remote 5a) rev 4: the tree's root opens on this machine

Written 2026-12-01 by the T2055 worker, partway through rev 4. The card's
rule is "if a file outside it is needed, stop and respec". This blocks C3's
"the tree lists".

## What's wrong

The first scope note (`003jbfnfs2-remote-window-scope.md`) said the tree
follows the window's hosts. That is only half true:

- **The root** opens on this machine.
  - `ProjectPanel::start` (`crates/fe-workbench/src/project_panel.rs:556`)
    calls `FileTree::open(&root, options)`.
  - `FileTree::open` (`crates/fe-project/src/tree.rs:199-262`)
    canonicalizes, stats and lists the root with `std::fs`
    (`dunce::canonicalize`, `fs::metadata`, `listing::open_dirs`,
    `listing.run()`).
- **Folders below the root** list through the window's `FsHost`.
  `reconcile` (`project_panel.rs:1155`) calls `listing.run_on(&*host)`.

So in a remote window on `ssh://neon/home/me/src/app`, the panel looks for
`/home/me/src/app` on this Mac. It shows an error, or the wrong folder if
one by that name happens to exist. No listing reaches the host. A test
over an in-process server would pass against this machine's files and never
go through the remote. That is the false pass the first note warned about.

Disk sync (`check_open_files` → `hosts.fs.stat`/`read`) does go through
the window's host. The "a host-side change reloads a clean buffer" half of
C3 is unaffected.

## What it needs

1. **`crates/fe-project/src/tree.rs`:** add `FileTree::open_on(root,
   options, host: &dyn FsHost)`. It would:
   - canonicalize and stat the root through `host`;
   - take `ignores_case` as false, or from a host stat;
   - use no global excludes (a remote host reads its own,
     `ListRequest::global_excludes`);
   - fill the root with `listing.run_on(host)`.

   `open` stays for its callers. This is about 40 lines plus a test.
2. **`crates/fe-workbench/src/project_panel.rs`:** in `start`, open through
   `self.hosts.fs` (`FileTree::open_on`). The local host lists as `open`
   does, so local windows behave the same. This is one call site.

## Options

1. **Recommended:** add those two files to T2055. C3's tree test then
   expands the root and a subfolder over an in-process server. The server
   serves a path that doesn't exist on this machine (a path-mapping
   `FsHost` on the server side), so a local read can't stand in for it.
2. Move "the tree lists" to T2260, which already owns tab open/save
   through the window's FsHost. C3 here would be only "a host-side change
   reloads a clean buffer".

## Where rev 4 stands

Committed on `lane/003jbfnfs2`, building and clippy-clean:

- `d6dd3518b` — remote_window.rs:
  - one `RemoteLink` per host, a pending HostSet that waits for the first
    connect;
  - an ssh dialer with the window's askpass, plus a test dialer seam;
  - the `remote.dev_server` read;
  - Show Log, `open_remote`, `attach_remote`.

  remote_pill.rs: the seven states, their tooltip, menu, accessible name
  and announcement. The pill is in the title bar left of project ▾, and
  remote recents work.
- `d138ba3c9` — the CLI, IPC handoff, reopen and recent/start-page ways in
  now open remote folders. location_handoff.rs: 39/39 pass.

Still to do, whichever option is chosen:

- the pill tests (C2);
- the remote_window tests (C1 sharing and file URIs, C3, C4);
- the screenshot golden (C5);
- Implementation notes.
