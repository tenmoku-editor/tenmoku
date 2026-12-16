---
task_uid: "01m9z1j6kp3p7vbd93zwryt2x3"
task: "T2523"
rev: 3
type: "chore"
complexity: "m"
criteria: []
---

# Follow-ups from review of T2055

Findings of the review of T2055 that don't block the merge (below merge.block_severity):

- F14 medium crates/fe-project/src/tree.rs:220: Remote case detection can still use the wrong filesystem's behavior. Device/inode pairs identify files within a machine, not across hosts; separate hosts can have identical values, particularly for filesystem roots. Such a collision bypasses the remote probe and assigns the client's case rule to the remote tree, compromising case-only rename and reconciliation behavior.
  fix: Select local detection through explicit host capability or identity, rather than comparing local and remote inode numbers. Determine remote case behavior on the host. Add a fake-host test with matching local device/inode values but opposite case behavior; no privileged mount is necessary.
  instances: crates/fe-project/src/tree.rs:220, crates/fe-project/src/tree.rs:247

- F15 medium crates/fe-project/src/tree.rs:228: The new child-entry probe permanently classifies an empty remote directory, or one containing only names without cased letters, as case-sensitive. It also stops at the first candidate even when that candidate is a dangling symlink and stat cannot resolve it. A case-insensitive project opened in these conditions keeps the incorrect flag after files appear, disabling case-variant reconciliation.
  fix: Obtain the directory's case behavior through a host-side capability, or retain an unknown state with conservative reconciliation and subsequent detection. Skip unusable probe candidates. Cover empty directories, uncased names, and an unusable first candidate with deterministic fake-host tests.
  instances: crates/fe-project/src/tree.rs:228, crates/fe-project/src/tree.rs:234


## Lead note (12-16)

Resized l -> m and narrowed from T2055's inherited scope to where the findings live. Suggested shape: an `FsHost` method with a default (e.g. `fn ignores_case(&self, root: &Path) -> Option<bool> { None }`) that the local host answers from its own file system, so no other `FsHost` impl has to change; `host_ignores_case` uses it instead of the dev/ino comparison (F14), and when the host can't say and the probe finds no usable candidate (empty dir, uncased names, dangling first candidate) it keeps an unknown state and probes again as entries appear (F15). A remote host answering through the server protocol is out of scope; leave it at the default. Tests go in the new crates/fe-project/tests/remote_case_probe.rs with fake hosts.

## Implementation notes

- F14: `FsHost::ignores_case` (default `None`) replaces the device/inode
  comparison. `LocalTreeFs` answers it with `local_ignores_case`, as
  `FileTree::open` does, and `LocalProjectFs` forwards it. `LocalFs` keeps the
  default: fe-host has no `libc` to ask macOS with. Remote hosts keep it too.
- F15: while the host can't say, the tree takes names to ignore case, and each
  `Listing::run_on` probes what it listed (`listing.rs`, moved from `tree.rs`)
  until one can tell. A folder on another volume than the root isn't probed.
- A listed folder isn't listed again through the host just because entries
  appear in it, so an empty remote root finds out when a folder is next listed.
