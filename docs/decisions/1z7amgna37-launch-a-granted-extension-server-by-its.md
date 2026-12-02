# Launch a granted extension server by its in-package spelling

A granted server's command, arguments and flag values bind to
`<snapshot>/<path as spelled in the package>`. They used to bind to the
canonical target recorded for hashing, so a symlinked entrypoint
(`server.sh -> scripts/main.sh`) ran as `scripts/main.sh` and found nothing
relative to `$0`.

Evaluation records the spelling next to the canonical path when the two differ.
Hashing and the containment checks use the canonical target. A launch binds the
recorded spelling and never consults the live directory; the snapshot keeps its
internal symlinks and refuses any that leave it.

- Directories are recorded too, with `directory` in place of a hash. The
  package's root binds to the snapshot's root, so an argument `.` names the
  package, not the workspace.
- `..` is collapsed only after a name that is a real directory. Past a symlink,
  a file or a missing name it is kept, and the snapshot resolves it.
- An unrecorded name with `..` that stays inside the package is bound into the
  snapshot even if nothing is there. Other unrecorded relative names are bound
  only if the snapshot has them, so words such as `typescript` stay as written.
- A stored grant whose arguments name a symlink spelling or a directory no
  longer matches, so it is asked about once more. Other grants are unchanged.
