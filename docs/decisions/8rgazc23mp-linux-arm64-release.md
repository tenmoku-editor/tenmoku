# Linux ARM64 release builds (T2284)

Status: accepted, 2026-12-05.

## Decision

Tenmoku releases ship Linux on ARM64 (aarch64) beside x86_64:
`Tenmoku-<v>-linux-arm64.tar.gz` and `Tenmoku-<v>-linux-arm64.AppImage`, each with a `.sha256`,
and the Velopack feeds `releases.linux-arm64-stable.json` and `releases.linux-arm64-preview.json`
with the `.nupkg` each lists. A release build on `(Linux, aarch64)` checks the
`linux-arm64-stable` channel (or `linux-arm64-preview` under `update.channel = preview`).

**Runner: native, on GitHub's `ubuntu-24.04-arm`.** `.github/workflows/release.yml` builds Linux
in a `linux` matrix the way it builds Windows: `x86_64` on `ubuntu-24.04` and `arm64` on
`ubuntu-24.04-arm`, each `cargo build --release -p fastedit --locked` with no `--target` and no
sysroot. A cross build from x86_64 would need an arm64 sysroot with the -dev packages of
fontconfig, freetype, xkbcommon, wayland, X11/xcb, Vulkan, ALSA and zstd, and a cross clang and
cmake for wasmtime and the vendored C grammars; and it could not run the smoke test (no arm64 to
run on without qemu, and no Vulkan launch under qemu). The repository is public, so the arm
runner costs nothing, and tenmoku-server already builds on it. Native also means the smoke test
runs the real binary: `--version` and a 5 s launch under Xvfb with Mesa's Vulkan, for the tar.gz
binary and the AppImage, plus a `readelf -h` machine check (`AArch64` on arm64,
`Advanced Micro Devices X86-64` on x86_64), as the Windows legs check the PE header.

**Naming: `linux-arm64`**, as `macos-arm64` and `windows-arm64`: the files, the Velopack channels
(`linux-arm64-stable`, `linux-arm64-preview`) and vpk's runtime (`linux-arm64`).
`scripts/velopack-pack.sh --linux --arch x86_64|arm64` maps the arch to the runtime, channel and
names; x86_64 stays the default, so the x86_64 leg's names and channels are unchanged.
tenmoku-server keeps its `linux-aarch64` asset name, which matches `uname -m` for the remote
bootstrap.

**The glibc floor per arch.** A matrix job's outputs are one leg's, so each leg uploads its
oldest glibc as a one-day `linux-glibc-<arch>` artifact (not `Tenmoku-*`, so never attached), and
publish reads both into the release body's Downloads paragraph, refusing to publish without
either.

**The feed signer** for tenmoku-server-sums (on `ubuntu-24.04`) is uploaded by the x86_64 leg
only, under its old name `sign_update_feed-linux-x86_64`.

## Proof

The `workflow_dispatch` run of the lane's release.yml: RUN_LINK

| Artifact | Size (bytes) | SHA-256 |
| --- | --- | --- |
| ARTIFACT_ROWS |

glibc floors: x86_64 GLIBC_X86, arm64 GLIBC_ARM.

## Follow-ups

- ci.yml has no aarch64 Linux job; the first arm64 release build is the only check of the GUI
  crates on aarch64 Linux.
- tenmoku.dev (a separate repo): download links for both arm64 files, and the install docs'
  arm64 names.
- Manual (C7): on a real arm64 Linux desktop, the first release's AppImage opens a folder and
  Check for Updates reads `releases.linux-arm64-stable.json`.
