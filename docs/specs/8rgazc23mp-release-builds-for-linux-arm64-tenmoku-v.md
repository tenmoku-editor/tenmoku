---
task_uid: "01m8tbmjhqsmhxe48rgazc23mp"
task: "T2284"
rev: 2
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "Workflow: release.yml builds Linux in a linux matrix like windows (x86_64 on ubuntu-24.04, arm64 on ubuntu-24.04-arm), each a native cargo build --release -p fastedit --locked with no --target or sysroot; the x86_64 leg's file names, channels and feed-signer artifact are unchanged; tenmoku-server-sums and publish need the matrix; the publish body's Downloads paragraph names Linux ARM64 (aarch64) AppImage and tar.gz with that build's own oldest glibc; actionlint is clean"
    required: true
    manual: false
  - id: "C2"
    text: "Dry run: a workflow_dispatch run of the lane's release.yml (unchanged since the run) is green on every job, and its Tenmoku-\u003cv\u003e-linux-arm64 artifact holds Tenmoku-\u003cv\u003e-linux-arm64.tar.gz and Tenmoku-\u003cv\u003e-linux-arm64.AppImage, each with a .sha256 that sha256sum -c accepts, plus the feed for \u003cv\u003e's channel set (a preview version: releases.linux-arm64-preview.json listing a Tenmoku-\u003cv\u003e-linux-arm64-preview-full.nupkg present beside it; run 47726750400 on caa69eee3 qualifies). A preview version never reaches stable (velopack-pack.sh), so the stable and both channel sets for arm64 are proven by scripts/test-velopack-pack.sh dry runs, not by a dispatch. The decision file links the run and lists each Linux artifact's size and SHA-256 and both glibc floors"
    required: true
    manual: false
  - id: "C3"
    text: "Smoke: the arm64 leg checks readelf -h says Machine AArch64 for the packed tenmoku, and for both the tar.gz binary and the AppImage runs --version (prints tenmoku \u003cv\u003e) and a 5 s launch under Xvfb with Mesa's Vulkan that is alive with no panic in its log, as the x86_64 leg does (which gains the X86-64 machine check)"
    required: true
    manual: false
  - id: "C4"
    text: "App channel: release_channel(Os::Linux, \"aarch64\") is linux-arm64-stable / linux-arm64-preview, and the AppImage install located on aarch64 reports Some(\"linux-arm64-stable\") with feed URL releases.linux-arm64-stable.json; velopack_update_tests.rs pins these and cargo nextest run -p fastedit velopack_update passes"
    required: true
    manual: false
  - id: "C5"
    text: "Scripts: velopack-pack.sh --linux takes --arch x86_64|arm64 (default x86_64, its dry-run output unchanged) mapping to --runtime linux-x64|linux-arm64, channel linux-\u003carch\u003e-\u003cset\u003e and the arm64 file names, and refuses any other arch; scripts/test-velopack-pack.sh covers arm64 stable, both and preview sets and the refusal; scripts/test-release-workflow.sh checks the matrix runners, the arm64 smoke and ELF steps and the x86_64-only signer upload; scripts/test-publish-preview-feed.sh includes linux-arm64 in its platforms; all three pass"
    required: true
    manual: false
  - id: "C6"
    text: "Docs: README says five platforms incl. Linux ARM64; docs/release/platforms.md lists Tenmoku-X.Y.Z-linux-arm64.AppImage and .tar.gz (Linux on ARM64 with glibc) and its Linux steps work for either arch; docs/release/channels.md adds linux-arm64 to \u003cos\u003e-\u003carch\u003e and counts four Velopack preview feeds; docs/release/macos-signing.md's Releasing list names Linux ARM64; the finish notes list what tenmoku.dev (separate repo) needs: download links for both arm64 files and the install docs' names"
    required: true
    manual: false
  - id: "C7"
    text: "Manual, not required (no fleet host is Linux arm64: neon, argon, helium and vps01 are x86_64): on a real arm64 Linux desktop (Asahi, a Raspberry Pi 5 or an Ampere VM), the first release's linux-arm64 AppImage opens a folder, and Check for Updates reads releases.linux-arm64-stable.json"
    required: true
    manual: false
---

# Release builds for Linux arm64: Tenmoku-<v>-linux-arm64.tar.gz and .AppImage built natively on ubuntu-24.04-arm in a linux matrix beside x86_64, on their own Velopack channels (linux-arm64-stable/-preview) in the feeds and the app

The user (2026-12-01): "We should really be building a Linux arm64 release as well"

## Today (main, v0.2.5)

`.github/workflows/release.yml` builds the app on macos-arm64 (zip + Sparkle), a `windows` matrix
(x64 on windows-2025, arm64 on windows-11-arm: zip + Velopack Setup.exe) and one `linux-x86_64`
job on ubuntu-24.04 (tar.gz from `scripts/package-linux.sh` + AppImage from
`scripts/velopack-pack.sh --linux`, both smoke-tested with `--version` and a 5 s Xvfb launch). The
only arm64 Linux build is tenmoku-server (static musl, the `tenmoku-server` matrix row on
`ubuntu-24.04-arm`), so that runner already works for this repo.

What is x86_64-only today:
- **release.yml**: the `linux-x86_64` job; `tenmoku-server-sums` needs `linux-x86_64` (it takes the
  feed signer `sign_update_feed-linux-x86_64` from it); `publish` needs it and reads its `glibc`
  output into the release body's "Downloads:" paragraph (the release-notes template: the body is
  `release-notes/<v>.md` plus that paragraph).
- **scripts/velopack-pack.sh --linux**: hard-codes `--runtime linux-x64`, channel
  `linux-x86_64-<c>`, and the names `Tenmoku-<v>-linux-x86_64.AppImage`,
  `releases.linux-x86_64-<c>.json`, `Tenmoku-<v>-linux-x86_64-<c>-full.nupkg`.
  `scripts/package-linux.sh` already takes `--arch` (default x86_64); `packaging/linux/install.sh`
  is arch-independent.
- **The app**: `crates/fastedit/src/velopack_update.rs` `release_channel()` maps only
  `(Linux, "x86_64")` to `linux-x86_64-stable|preview`; `(Linux, "aarch64")` is `None`, and
  `velopack_update_tests.rs` asserts that (`preview_channel_names_per_os_and_arch`, the AppImage
  locate test's `locate("aarch64", …).channel == None`). An arm64 AppImage built today would have
  no update channel, so Check for Updates would never find its feed.
- **Feeds**: Velopack serves Linux updates from `releases/latest/download/releases.<os>-<arch>-stable.json`
  and the rolling `preview` release's `releases.<os>-<arch>-preview.json`
  (`docs/release/channels.md`). `scripts/publish-preview-feed.sh` is generic over
  `releases.*-preview.json` (it refuses only a feed that disappears), so it needs no change; its
  test's `platforms=` list is x86_64/windows only. Sparkle is macOS-only and untouched.
- **Docs**: README "Install" says four platforms; `docs/release/platforms.md` table and Linux
  section; `docs/release/channels.md` `<os>-<arch>` list and "the three Velopack preview feeds";
  `docs/release/macos-signing.md` "Releasing" list.

Checked for this card: the pinned vpk (`velopack = "=1.3.39-g8d2844f"`) ships
`vendor/UpdateNix_arm64` and `vendor/appimagekit-runtime-aarch64` beside the x64 ones, so
`vpk pack --runtime linux-arm64` needs no appimagetool download and no vpk bump. Grammar wasm,
fonts, icons and licence texts are arch-independent. ci.yml has no aarch64 Linux job, so this is
the first aarch64 build of the GUI crates (blade/Vulkan, wasmtime, the vendored C grammars).

## Change

**Naming.** `linux-arm64` everywhere in the app's names, as `macos-arm64` and `windows-arm64`:
`Tenmoku-<v>-linux-arm64.tar.gz` / `.AppImage`, Velopack channels `linux-arm64-stable` and
`linux-arm64-preview`, vpk runtime `linux-arm64`. tenmoku-server keeps its existing
`linux-aarch64` asset name (it matches `uname -m` for the remote bootstrap; do not rename it).

**Runner: native on GitHub's `ubuntu-24.04-arm`**, not a cross build. The repo is public, so the
arm runner is free, and tenmoku-server already uses it. A cross build from x86_64 would need an
arm64 sysroot with the -dev packages of fontconfig, freetype, xkbcommon(-x11), wayland, X11/xcb,
Vulkan, ALSA and zstd, a cross clang/cmake setup for wasmtime and the C grammars, and could not
run the smoke test (no arm64 to run on without qemu, and no Vulkan launch under qemu). Native
avoids all of that and the smoke test runs the real binary.

1. **release.yml**: turn `linux-x86_64` into a `linux` matrix the way `windows` is one
   (`name: linux-${{ matrix.arch }}`, `fail-fast: false`): `arch: x86_64` on `ubuntu-24.04`,
   `arch: arm64` on `ubuntu-24.04-arm`, a per-arch `Swatinem/rust-cache` key, the same apt
   packages (ports has them all for arm64, incl. `mesa-vulkan-drivers`, `xvfb`, `squashfs-tools`,
   `fuse3`, `libfuse2t64`), the same native `cargo build --release -p fastedit --locked --bin
   tenmoku --example sign_update_feed` with the same feed URLs and public key baked in, then
   `package-linux.sh --arch ${{ matrix.arch }}` and `velopack-pack.sh --linux --arch
   ${{ matrix.arch }} … --channel-set both`. Every file name in the steps takes the arch from the
   matrix. The x86_64 leg's files and channels are byte-for-byte the names they are today.
   - Smoke test each leg as today (tar.gz binary and AppImage: `sha256sum -c`, `--version` prints
     `tenmoku <v>`, 5 s Xvfb launch alive with no panic), plus an ELF machine check like the
     Windows PE check: `readelf -h` of the packed `tenmoku` says `AArch64` on arm64 and
     `Advanced Micro Devices X86-64` on x86_64. If the arm runner has no usable FUSE, run the
     AppImage with `--appimage-extract-and-run` there and say why in a comment; don't skip it.
   - Matrix job outputs are not per-leg, so the glibc floor can't stay a job output: each leg
     uploads its glibc in a small non-`Tenmoku-*` artifact (e.g. `linux-glibc-<arch>`,
     retention-days 1, so publish never attaches it) or another way that keeps one value per arch.
     A second copy-pasted job is acceptable only if the matrix turns out worse; say why.
   - The feed-signer artifact `sign_update_feed-linux-x86_64` is uploaded by the x86_64 leg only
     (`if: matrix.arch == 'x86_64'`); `tenmoku-server-sums` and `publish` need `linux`.
   - Publish's "Downloads:" paragraph names Linux on x86_64 and on ARM64 (aarch64), an AppImage
     or a portable archive for each, each with its own oldest glibc.
2. **scripts/velopack-pack.sh --linux**: add `--arch x86_64|arm64` (default `x86_64`, so the
   x86_64 command line is unchanged), mapping to `--runtime linux-x64|linux-arm64`, channel
   `linux-<arch>-<c>` and the file names; refuse any other arch. Update `--help`.
   `scripts/package-linux.sh`: help text only if needed (it already takes `--arch`).
3. **The app**: `release_channel()` maps `(Os::Linux, "aarch64")` to `linux-arm64-preview` /
   `linux-arm64-stable`; fix the doc comment ("the three"). Update the tests that pin the list:
   `preview_channel_names_per_os_and_arch` (move `(Linux, "aarch64")` from the None list into the
   table), the AppImage locate test (aarch64 now `Some("linux-arm64-stable")`), the feed-URL test
   (`releases.linux-arm64-stable.json`), and any other list of channels in
   `velopack_update_tests.rs`. Nothing else in the updater should be arch-specific; if it is, say so.
4. **Tests**: `scripts/test-velopack-pack.sh` covers `--linux --arch arm64` dry runs for stable,
   both and preview sets (and refuses `--arch aarch64` or `x64`), with the x86_64 expectations
   unchanged. `scripts/test-release-workflow.sh` checks the `linux` matrix (x86_64 on
   ubuntu-24.04, arm64 on ubuntu-24.04-arm), the arm64 leg's smoke steps, the ELF check, the
   signer upload being x86_64-only, and the jobs list and `needs` lines. Add `linux-arm64` to
   `scripts/test-publish-preview-feed.sh`'s `platforms=` list so the preview-feed job is shown to
   carry `releases.linux-arm64-preview.json` and its `.nupkg`.
5. **Docs**: README ("five platforms", with Linux ARM64); `docs/release/platforms.md` (table rows
   for `linux-arm64.AppImage` and `.tar.gz`: "Linux on ARM64 (aarch64) with glibc", the feed list,
   and the Linux section's commands written for either arch, e.g. `Tenmoku-X.Y.Z-linux-<arch>`
   with the two arch names); `docs/release/channels.md` (`<os>-<arch>` adds `linux-arm64`, "four
   Velopack preview feeds"); `docs/release/macos-signing.md` "Releasing" list. A short decision
   file `docs/decisions/<lane>-linux-arm64-release.md`: the runner choice and why, the naming,
   the dispatch run link, each Linux artifact's size and SHA-256, and both glibc floors.

## Not in scope

- tenmoku-server (already ships linux-aarch64), Sparkle, Windows, macOS.
- A CI (ci.yml) aarch64 Linux job: worth a follow-up card if the first arm64 build needed fixes.
- Signing the Linux builds (none are signed today).
- `release-notes/<v>.md`: the next release's author mentions the new download; the template
  paragraph in release.yml is this card's.
- tenmoku.dev (a separate repo): its download page needs Linux ARM64 AppImage and tar.gz links
  (and, if it picks a Linux download from the browser, an arch check via
  `navigator.userAgentData.getHighEntropyValues(['architecture'])` with x86_64 as the fallback and
  an explicit ARM64 link), and its install docs need the arm64 file names. Note it in the finish
  notes for the lead to file there.
- Source fixes for an aarch64 compile or launch failure outside scope: if the first arm64 build
  fails in crates/ or vendor/, stop, record the exact error in the decision file, and block for a
  respec rather than widening scope.

## Testing and proof

Run `scripts/test-velopack-pack.sh`, `scripts/test-release-workflow.sh`,
`scripts/test-publish-preview-feed.sh`, actionlint, and the velopack_update tests
(`cargo nextest run -p fastedit velopack_update`). Prove the workflow end to end with a
`workflow_dispatch` run of release.yml on the lane branch (`gh workflow run release.yml --ref
<branch>` after pushing the branch to origin: **ask the lead before pushing**), and link the green
run in the decision file. A dispatch publishes nothing, so the "feed lists them" proof is the
arm64 artifact's `releases.linux-arm64-stable.json` and `-preview.json` naming the `.nupkg` files
beside them (signed `.sig` files appear when the run has the update key secret, as for x86_64).

This is a workflow edit, so it needs the user's risk approval at review, as T1908 and T1909 did.
No new secrets or variables: the arm64 leg reuses `TENMOKU_UPDATE_PUBLIC_KEY`,
`TENMOKU_UPDATE_PRIVATE_KEY`, `TENMOKU_UPDATE_FEED(_PREVIEW)`.

No host in the fleet is Linux arm64 (neon, argon, helium and vps01 are all x86_64), so the
real-desktop check is a non-required manual criterion for the user at the first release.

Scope overlap: T2247 (ready, waits on blocked T2245) also changes `velopack_update.rs`,
`velopack_update_tests.rs`, `velopack-pack.sh`, `test-release-workflow.sh` and `release.yml`;
whichever lands second rebases. No dependency is needed in either direction.

## Implementation notes

- release.yml: `linux` matrix (x86_64 on ubuntu-24.04, arm64 on ubuntu-24.04-arm), modelled on
  the existing `windows` matrix (name, `fail-fast: false`, a `machine` per leg for the ELF
  check as windows has for the PE check). Rebased onto T2312's hardening: both legs enter the
  `release` environment when the run signs, restore no build cache, and use the pinned actions. The glibc floor moved from a job
  output to a one-day `linux-glibc-<arch>` artifact per leg; publish downloads them into
  `linux-glibc/` (outside `dist/`, so never attached) and refuses a missing or empty one. The
  signer upload is `if: matrix.arch == 'x86_64'`, same artifact name. The tar.gz smoke step now
  also runs `sha256sum -c`.
- Reused: `scripts/package-linux.sh --arch` as is (no change), and in `velopack-pack.sh` the
  existing `channels_for`/`vpk_pack`/`sign_feed` with `--arch` mapped to vpk's runtime.
- velopack_update.rs: only `release_channel()` was arch-specific; nothing else in the updater is.
- Proof: dispatch run 47726750400 at caa69eee3 (pushed and dispatched by the user). The version
  was 0.4.0-preview.3, so only the preview feeds exist in it, by design; the stable arm64 feed is
  shown by scripts/test-velopack-pack.sh. See docs/decisions/8rgazc23mp-linux-arm64-release.md.
- The arm runner had working FUSE: the AppImage smoke runs it directly, no extract-and-run.
- For tenmoku.dev (separate repo): download links for `Tenmoku-<v>-linux-arm64.AppImage` and
  `Tenmoku-<v>-linux-arm64.tar.gz` (and, if the page picks a Linux download from the browser, an
  arch check via `navigator.userAgentData.getHighEntropyValues(['architecture'])` with x86_64 as
  the fallback and an explicit ARM64 link); the install docs need the arm64 file names
  (`Tenmoku-X.Y.Z-linux-arm64.AppImage`, `.tar.gz`, folder `Tenmoku-X.Y.Z-linux-arm64/`).
- Follow-up worth filing: a ci.yml aarch64 Linux job (no build fixes were needed this time).
