---
task_uid: "01m7xyp2412pwvyqsjy93wb17c"
task: "T729"
rev: 3
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "The app installs a plugin from the verified cached index only: a tampered or unsigned index, or a signed index whose serial is below the persisted floor (a remote or network rollback), installs nothing. Known limit: a local writer of the app state folder who removes the persisted floor and restores or lets in an older, genuinely signed index can lower the floor; that is outside the threat model and is recorded in the Implementation notes and at the floor code"
    required: true
    manual: false
  - id: "C2"
    text: "The download is refused past the signed archive size or entry count before it is accepted, and the archive goes through fe_registry::plugins::verified_install / install_listed (hash and listed capabilities checked before unpacking)."
    required: true
    manual: false
  - id: "C3"
    text: "The install prompt shows the registry-listed capabilities; local installs still show 'unsigned'."
    required: true
    manual: false
  - id: "C4"
    text: "New tests against a local fake registry cover a good install, a tampered index, a rollback, an oversized archive and a capability mismatch."
    required: true
    manual: false
  - id: "C5"
    text: "Known limit: no palette command reaches Workbench::install_from_registry yet; the pipeline is wired at launch by main.rs's registry hooks and exercised by the tests, and follow-up T735 adds 'Extensions: Install Plugin from Registry…' (the command files were held by T696)"
    required: true
    manual: false
---

# Install plugins from the signed index in the app: download, cap, verified_install, registry-listed capabilities in the prompt (follow-up of T1709 F1) (Mac T2076)

# Install plugins from the signed index in the app (follow-up of T1709 F1)

T1709 (A7, plugins stage 3 §4.6, docs/decisions/dqsjfernkt-plugins-stage-3.md) added plugin entries to the signed index, `fe_registry::plugins::verified_install` (signature, rollback/serial check, archive hash) and `install_listed` in fe-workbench, but the app has no network path that downloads a plugin archive, so both are reached only from tests. Its codex review F1 asked for the wiring; it was out of that card's scope.

Wire a registry plugin install into the app:

- The app reads plugin entries from the same verified, cached index the grammar registry uses (crates/fastedit/src/grammar_registry.rs), with its persisted serial, so a tampered or rolled-back index installs nothing.
- The archive download is capped by the signed size and entry count before it is accepted, then installed through `verified_install` / `install_listed`, so the hash and the listed capabilities are checked before anything is unpacked.
- The install prompt shows the registry-listed capabilities (§4.6). Local installs stay "unsigned" (T1709 C3).
- Tests use a local fake registry (no real network).

Read §4.6 first. Do not widen --scope; if a file outside it is needed, stop and say so.

## Respec (Mac lead decision 11-28 23:5xZ): C1 local-writer Known limit
- C1 stays fail-closed for every remote case. An index that is tampered, unsigned, or signed with a serial below the persisted floor installs nothing, from the network or from the cache.
- Known limit, outside the threat model (review F1 of round 3): someone who can write the app state folder can remove the persisted floor (registry.serial and its lock-file copy) and restore an older, genuinely signed index, or let an older signed index be fetched. The floor is then re-established lower. A local writer of the state dir can already replace the app's own state, so the rollback check defends against remote and network rollback only. Record this in the spec's Implementation notes and in a comment at the floor code.
- Don't add a migration marker outside the cache dir for this card. Keep the existing fail-closed behaviour and its tests as they are.

## Implementation notes

- **Index and serial.** `crates/fastedit/src/plugin_registry_install.rs` reads the grammar registry's cached pair, checked again on each read, and calls `fe_registry::plugins::verified_entry` with a floor from `Cache::floor`. The floor is the highest serial a commit has kept, in `<state dir>/registry.serial` beside the cache directory. The floor has a second copy in the text of the commit's lock file, `index.json.lock`. That is the only file in the cache directory where it can be kept, because the directory's file list is pinned by T1484's tests. A cache from before this change has neither copy, so its own verified serial becomes the floor under the commit's lock (migration). The floor fails closed (review F1, rounds 1 and 2): a copy that can't be read, isn't a number or can't be written refuses the install. So does a serial file that is gone while the lock file says the floor was kept, which is not taken for a legacy cache. In that last case every commit fails too, so neither a pair put back on disk nor an older fetched index can lower the floor. Removing the whole `registry/` directory starts afresh. A commit writes the floor before it renames the pair into place, so a failed write leaves the cache as it was. A commit interrupted after that leaves the floor ahead of the cache: installs are refused as a rollback until the listing's refresh lands the next commit. The grammar cache's own rules (T1484) are unchanged: a pair that doesn't verify is no cache, and any verified index may replace it. The listing refreshes through `grammar_registry::refresh` when the cache is missing, doesn't verify, is older than `MAX_AGE`, or is behind the floor.
- **Download.** The install reads the entry again from the verified cache and refuses one that differs from what the prompt showed (`InstallError::registry_changed`) before downloading anything. It then checks `PluginEntry::check_limits` and fetches through `fe_net::grammar_fetch::fetch_bounded`, with `max_bytes` set to the entry's size: the download is refused on a larger `Content-Length`, or once more bytes than that have been read. After the download, the cache and floor are read again, and three steps run under the cache's shared lock (`Cache::with_signed`, review F2): `verified_install`, the check that the entry is still the one shown, and `fe_workbench::Installed::from_registry`. An index another launch commits during the download is therefore seen, or waits until the plugin is placed. `Installed::from_registry` repeats the caps, size and hash. Before anything is unpacked (review F3), a dry pass of the unpacker reads the archive bytes the way unpacking would, with every limit and refusal, but writes nothing. It holds each `extension.toml` it finds, at the top level or one folder deep and in any case, to the listed capabilities. Then it unpacks no more entries than listed and checks the placed manifest's id, version and capabilities.
- **Archive URL.** `PluginEntry::tag()` is `<id>-<first 16 hex of sha256>`, as a language's tag is, and `PluginEntry::url(template)` fills in the compiled-in `url_template`. The publisher side, which is not built yet, must upload archives under that tag.
- **Workbench seam.** `fe-workbench/src/lib.rs` is outside the scope, so the API hangs off types it already exports: `Workbench::set_plugin_registry(cx, listing, install)`, which `main.rs` sets at launch, `Workbench::install_from_registry(id)`, `Installed::from_registry`, and `InstallError::registry_*` constructors for localized refusals. fe-workbench now depends on fe-registry for `PluginEntry`.
- **Prompt.** The prompt is "Install the plugin <name> <version> from the registry?". Its detail lists id, licence and size, "The registry signed it…", the installed version it replaces (if any), and each listed capability with its description. Local installs still show "Unsigned (installed from a file)" in Show Installed (T1709 C3). A registry install leaves the marker and shows as signed.
- **Tests.** `plugin_registry_install_tests.rs` runs against a loopback fake registry (HTTP server, test keys). It covers a good install, a tampered, unsigned or wrongly-keyed index, and a rollback (an older index served, and one put back on disk). It also covers a cache from before the floor, an unreadable or unwritable floor, an interrupted commit, and an oversized archive (with and without `Content-Length`). The remaining cases are a hash mismatch, too many entries, a capability mismatch, an entry changed since the prompt or during the download, and a newer API minor. `grammar_registry::cache_read_tests` covers the floor's migration, failures (including a kept floor gone missing) and locking. `a_kept_floor_gone_missing_installs_nothing` removes an established floor, then puts back an older pair and fetches an older index. `plugin_manage_tests.rs` covers the prompt text, the prompt-then-Install/Cancel flow, and a capability mismatch refused with nothing unpacked (`.zip` and `.tar.gz`, top level, nested and upper case).
- **Known limit (C5):** no palette command reaches `Workbench::install_from_registry` yet. `main.rs` sets the registry hooks at launch (`plugin_registry_install::Registry::of_app` and `plugin_registry_install::set`), and the tests above exercise the pipeline. Follow-up T735, which depends on T729, adds "Extensions: Install Plugin from Registry…". The command files are held by T696.
- **Known limit (floor gone missing):** if the floor was kept and `<state dir>/registry.serial` is later removed, plugin installs and every grammar index refresh fail closed, and the app keeps using the cached grammar index. They stay that way until the user deletes `<state dir>/registry/`, after which the cache starts afresh and the next refresh sets the floor again. The lead accepted this cost so that a removed floor can never be rebuilt from an older index.
- **Known limit (local writer, C1):** the floor defends against remote and network rollback only, meaning an older signed index served by the registry or fetched over the network. Someone who can write the app state folder can remove the persisted floor (`registry.serial` and its copy in `index.json.lock`, for example by restoring an older `registry/` folder), then put back or let in an older, genuinely signed index. The cache then reads as one from before the floor, and the floor is set again, lower. This is outside the threat model, because such a writer can already replace the app's own state; the lead decided it after review F1 of round 3. No marker outside the cache folder is kept for it. The fail-closed behaviour and its tests are unchanged, and a comment at `KeptCopies` in `grammar_registry.rs` records the limit.
