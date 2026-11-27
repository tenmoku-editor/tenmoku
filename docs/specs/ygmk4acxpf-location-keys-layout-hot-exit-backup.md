---
task_uid: "01m877m7kc8j2hhfygmk4acxpf"
task: "T443"
rev: 1
type: "refactor"
complexity: "m"
criteria:
  - id: "C1"
    text: "kiln-core's layout key and TrustStore take a location key as bytes or text (kiln does not depend on fe-host); a local root gives the same key bytes as today, so existing layout and trust files load unchanged (kiln/crates/kiln-core/tests/location_keys.rs)"
    required: true
    manual: false
  - id: "C2"
    text: "Backup and undo store keys use the same scheme; an existing backup under a local root is found after the change (crates/fe-buffer/tests/location_keys.rs)"
    required: true
    manual: false
  - id: "C3"
    text: "A remote location's keys hash its URI, and the window title for a remote location is `app — neon` (crates/fe-workbench/src/tests/location_title.rs); a local window's title is unchanged"
    required: true
    manual: false
---

# Location keys: layout, hot-exit backup, persistent undo and trust keyed by a location's text form, and the window title, with local keys byte-identical to today (remote 1f, keys)

# Location keys and title (remote 1f, keys)

D § 6 (threading table: layout/window state, hot-exit backups, persistent undo, trust, window identity), § 9 (trust keys; the per-host ancestor rule is card 11), § 10 (backups stay local).
kiln crates can't depend on fe-host: give kiln-core a key API (bytes or a string newtype) that fe callers fill from ProjectLocation. Read `kiln/crates/kiln-core/src/{layout,trust}.rs` and `crates/fe-buffer/src/{backup,undo_store}.rs` first.

## Rules
Read the decision sections named above in `docs/decisions/j8wvgszah0-remote-development.md` (and the design file `docs/designs/remote-development.md` where cited) before starting; they are the spec, this card only cuts a slice of them. Do not widen --scope; if a file outside it is needed, stop and respec (notes and choices go in your lane's `docs/decisions/<lane>-*.md`, which is exempt). New tests go in new files, one fn per behaviour, small fixtures, no sleeps for timing (D § 12 spike notes). Gate tests on the affected crates only. Not here: anything the decision assigns to another phase (D § 13).

## Implementation notes

- **kiln-core key API:** `kiln_core::layout::LocationKey`, an enum
  `Local(PathBuf)` / `Remote(String)` (the URI). Its `as_bytes()` is the text
  form and `digest()` the FNV-1a 64 hex, so `LocationKey::Local(root).digest()
  == layout_key(root)` byte for byte. `LayoutStore::at(dir, &key)` sits beside
  `LayoutStore::new(dir, &Path)`, which is unchanged, so callers outside this
  card's scope (workbench.rs, kiln-shell, fastedit reopen) keep working.
- **Trust:** `TrustStore` gains `trust_of_location`, `decide_location`,
  `decided_location` and `set_location`; the `&Path` methods are unchanged
  and `set` delegates. Local decisions stay a `BTreeMap<PathBuf, bool>`
  (component comparison, as before); remote ones are a separate
  `BTreeMap<String, bool>` compared as exact URI text (review round 1, F1:
  `PathBuf` would make `ssh://./neon/…` and `ssh://neon/…` one folder). Both
  share the file's `[folders]` table; on load a key written as a URI
  (`scheme://`, scheme of 2+ chars, so never a drive letter) is remote, which
  no canonical local path is. `set_location` refuses (`InvalidInput`, file
  untouched) a remote key that isn't URI-shaped or a local one that is, since
  either would reload as the other kind. A remote lookup takes only its own
  exact decision: the per-host ancestor rule (D § 9) is card 11's, so until
  then a remote folder never inherits, from a local folder or from its own
  host's ancestors.
- **fe-buffer:** `BackupStore::at(state_dir, &ProjectLocation)` /
  `BackupStore::key` give `<state>/backups/<fnv(text form)>`, the same key as
  the root's layouts (hot_exit's `backups_dir` derives it from the layout file,
  so the two stay equal). `UndoStore` gains `*_location` variants and
  `undo_store::key_of_location`: a local file keys by its absolute path's
  bytes as before, a remote one by its URI, which the record also holds, so a
  remote file never takes the local record at the same path.
- **fe-workbench:** `trust::location_key(&ProjectLocation) -> LocationKey`
  (dead outside tests until remote windows exist, phase 5) and
  `title_bar::location_name`, which `title_bar::name` now goes through, so
  local titles take the new path and stay as they were. A remote name reuses
  Open Recent's `remote_label` (`app — neon`).
