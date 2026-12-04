---
task_uid: "01m8pdzpj20hmrgrq15txv9gkr"
task: "T436"
rev: 3
type: "bugfix"
complexity: "s"
criteria:
  - id: "C1"
    text: "An AppImage install keeps its Velopack packages in $XDG_CACHE_HOME (else ~/.cache)/velopack/\u003cid\u003e/packages, never under /var/tmp, and with neither isn't located for updates"
    required: true
    manual: false
  - id: "C2"
    text: "The packages directory is created 0700; an existing one of the user's with group or other write is set to 0700, and one owned by another user is refused with no download"
    required: true
    manual: false
  - id: "C3"
    text: "The Windows and macOS layouts are unchanged and the updater still applies the package it verified"
    required: true
    manual: false
---

# The Linux AppImage updater keeps verified packages under world-writable /var/tmp/velopack, where another local user can swap one before it's applied: keep them in a 0700 per-user cache directory (security review F4) (Mac T2245)

Security review F4 (Medium, plausible, on main c775f7299). Linux AppImage installs only; the layout code and its tests are plain Rust that build and run on any OS.

## The defect

The AppImage layout keeps Velopack's packages in `/var/tmp/velopack/<id>/packages` (crates/fastedit/src/velopack_update.rs:626, `appimage_layout`), as velopack's own locator does, with no check of who owns it or its mode. `/var/tmp` is world-writable. The verified package is checked by path (`check_package`, :724-737), then `wait_exit_then_apply_updates` (:916) has UpdateNix apply it after the app exits. Another local user who creates `/var/tmp/velopack/<id>/packages` first (mode 0777, or owned by them) can swap the `.nupkg` between the check and the apply: a time-of-check to time-of-use swap that gets their code installed as the user's Tenmoku.

## The fix

Keep the AppImage's packages in a directory only the user can write:

- `appimage_layout` puts `PackagesDir` at `$XDG_CACHE_HOME/velopack/<id>/packages` when `XDG_CACHE_HOME` is set and absolute, else `<home>/.cache/velopack/<id>/packages`, `home` being the `$HOME` `Install::locate` already reads and passes to `locate_at`. Keep `locate_at`'s signature: the regression test calls it with `home` given for Linux. With no home (and no usable `XDG_CACHE_HOME`) the AppImage isn't located (no update), never `/var/tmp`.
- Before a check downloads into it (`check_and_download`, or where the directory is first made), create it and its `velopack/<id>` parents 0700 if missing. If it exists, its owner must be the user (`MetadataExt::uid` == `getuid`) and it must have no group or other write bit; a directory of the user's own with group/other write is set to 0700; one owned by anyone else is refused with a logged reason and no download.
- The apply is given the package by its path (velopack's `wait_exit_then_apply_updates` passes `apply --package <PackagesDir>/<file>`), so UpdateNix applies from the new place. Check whether UpdateNix also extracts into its own default `/var/tmp/velopack/<id>/packages/VelopackTemp` (velopack's locator.rs:553); if it does and there's no way to pass it the new directory, say so in the hand-in for the lead.
- The old `/var/tmp/velopack/<id>` is left alone (it may not be the user's to delete).
- The Windows and macOS layouts are unchanged.

## Tests

Every file under a `tests/` directory or named `*_tests.rs` is carried to the base for the regression run and must compile there, edited existing ones included. Tests that need the fix's new APIs go in a `#[cfg(test)]` module of a src file not named `*_tests.rs` (or one declared from a src file outside `tests/`).

The fastedit crate is a binary, so its tests are modules of main.rs. Regression test, a new file `crates/fastedit/src/velopack_packages_dir_tests.rs` declared from main.rs beside `velopack_update_tests` (`#[cfg(test)] mod velopack_packages_dir_tests;`; main.rs is a test-support path, and its diff in this task is that line only). Base APIs only: build its own AppImage tree (velopack_update_tests.rs's `appimage_tree` is private to that file; copy the few lines: `<mount>/usr/bin/<exe>`, `UpdateNix`, `sq.version` with an id, the AppImage file).

`appimage_packages_dir_is_private_to_the_user`: `Install::locate_at(Os::Linux, "x86_64", &exe, Some(&appimage), Some(home.path()))`; `assert!(!config.PackagesDir.starts_with("/var/tmp"))`, then that it ends with `velopack/<id>/packages` and starts with `home` or `$XDG_CACHE_HOME`.

Other tests (may use the fix's new functions; declare them outside the regression file if they need new APIs): `appimage_install_is_located_through_appimage` (velopack_update_tests.rs:945) expects the new place, with `home` given (it compiles at base as written that way, since `locate_at` keeps its signature); on unix, a missing packages directory is created 0700; one of the user's with mode 0777 is set to 0700; and the ownership check refuses one whose owner isn't the user (test the check on a given uid, as one can't chown in a test).

## Implementation notes

- `appimage_layout` now takes `home` and uses `$XDG_CACHE_HOME` (absolute) else `<home>/.cache`; with neither the AppImage isn't located. `Install::prepare_packages_dir` (Linux only) runs `ensure_private_dir` before each check/download, in both the headless and in-app paths: parents created 0700; an existing dir must be the user's own real directory (symlinks refused), and group/other write is reset to 0700; anyone else's is refused (`Refusal::PackagesDirNotPrivate`) with no download.
- Reused `Refusal`/`Error` plumbing; no new helpers duplicated.
- For the lead: the velopack Rust crate derives its own temp dir from `PackagesDir` (velopack-1.3.39 locator.rs:207, `PackagesDir/VelopackTemp`), so that follows the new location. The `UpdateNix` binary is a separate executable I couldn't inspect here; if it computes its own default `/var/tmp/velopack/<id>/packages/VelopackTemp` instead, there's no flag we pass to change that. Worth checking on a real AppImage.
- The old `/var/tmp/velopack/<id>` is left alone.
- Review round 1: every directory from the cache down (`velopack`, `<id>`, `packages`) is checked (real dir, the user's, tightened to 0700); if any was group/other-writable the packages directory's contents are deleted, since they may be planted; `check_package` refuses a non-regular file. Directory creation reuses kiln-core's `create_private_dir` (kiln/crates/kiln-core/src/platform/fs.rs:30).
- Review round 2: the cache and its resolved ancestors must be owned by the user or root and not group/other-writable (unless sticky), else refused. A loosened `velopack`/`<id>`/`packages` directory is renamed aside and replaced by a fresh 0700 one (durable across a failed or interrupted cleanup), and `check_package` accepts only a regular file owned by the user with one link.
- Review round 3: `prepare_packages_dir` now runs before the manager is built and stores the resolved packages path in the config, so download and apply use the checked path whatever happens to a link in the cache path afterwards. A loosened directory is renamed aside before any chmod (a failed rename or a cut-short run leaves it untrusted for the retry); `check_package` also rejects a group/other-writable package.
- Review round 4: `check_package` no longer rejects a group/other-writable package, since velopack creates downloads by the umask (0664 under 0002) and would have had every update refused; the directory's 0700 and the quarantine of exposed ones carry that protection. It still requires a regular file owned by the user with one link.
- Review round 5: the packages directory and its parents under the cache must be exactly private (no group/other access at all, not only no write); any other is renamed aside and replaced, so a verified package, which velopack makes 0664 under umask 0002, is never reachable by another user, and a cached package from an exposed directory is replaced by a fresh inode. macOS keeps velopack's own layout (C3) and gets no directory preparation; only its `check_package` ownership/link check applies.
- Review round 6: macOS gets the same preparation (`~/Library/Caches/velopack/<id>/packages`, path unchanged, only its mode and trust: made 0700, an exposed one replaced) so a package verified there isn't reachable by another user either; the layout itself is as before (C3). Windows is untouched. Preparation applies only to a `.../velopack/<id>/packages` path. Test: `the_mac_packages_dir_is_made_private_where_it_is`. Not run on a Mac here; the code is plain unix.
