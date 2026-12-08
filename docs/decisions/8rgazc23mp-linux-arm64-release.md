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

**T2312's hardening applies to both legs:** each enters the `release` environment only when
the run signs (a tag push or a default-branch dispatch), restores no build cache, and uses the
actions pinned to commits, as every other build job does.

**The feed signer** for tenmoku-server-sums (on `ubuntu-24.04`) is uploaded by the x86_64 leg
only, under its old name `sign_update_feed-linux-x86_64`.

## Proof

The `workflow_dispatch` run of release.yml at caa69eee3 (the lane's code, pushed by the user as
`ci/t2284-linux-arm64`):
[actions run 47726750400](https://github.com/tenmoku-editor/tenmoku/actions/runs/47726750400),
green on every job (publish and preview-feed skip on a dispatch). An earlier dispatch of the same
commit, run 47695668290, was green too. The workspace version was `0.4.0-preview.3`.

The arm64 leg (job 146326764836) logged, for the packed `tenmoku`: `machine: AArch64`,
`Tenmoku-0.4.0-preview.3-linux-arm64.tar.gz: OK`, `tenmoku 0.4.0-preview.3`, "the app is alive
after 5 s with no panic"; and for the AppImage: `Tenmoku-0.4.0-preview.3-linux-arm64.AppImage: OK`,
`tenmoku 0.4.0-preview.3`, "the AppImage is alive after 5 s with no panic". The arm runner had
FUSE (with `libfuse2t64` installed as on x86_64), so the AppImage ran as is, with no
`--appimage-extract-and-run`. The x86_64 leg (job 146326764852) logged
`machine: Advanced Micro Devices X86-64` and the same checks. The feeds were signed: the run has
the update key secret.

| Artifact | Size (bytes) | SHA-256 |
| --- | --- | --- |
| `Tenmoku-0.4.0-preview.3-linux-arm64.tar.gz` | 52754224 | `e4970929a92c187f0618461ac6d865f1a4dcdb9a3273e0b885e3e1cd0fbc148b` |
| `Tenmoku-0.4.0-preview.3-linux-arm64.AppImage` | 58997256 | `3e7b05cc9928ef7ee0290750a70890b70affe08b9c95efd574f4bec543127b50` |
| `Tenmoku-0.4.0-preview.3-linux-arm64-preview-full.nupkg` | 58338703 | `a4768522222d0dcc92ca6b85f6c1d1b31be3b7324bf7150abca472b0df3ab405` |
| `Tenmoku-0.4.0-preview.3-linux-x86_64.tar.gz` | 57666317 | `fc1179820380908bfa460d9cb2dbe885a97e2016741ed7ab638eebc50036186a` |
| `Tenmoku-0.4.0-preview.3-linux-x86_64.AppImage` | 63969784 | `36997913ce58034a35de26f8887a78a0a7b5bf957480c405bb7731997286dd09` |
| `Tenmoku-0.4.0-preview.3-linux-x86_64-preview-full.nupkg` | 63332834 | `649960c65367236b014ab880cda228291ab2a8cccaca700e3bbe027362031b0d` |

Downloaded from the run, each `.sha256` checks (`shasum -a 256 -c`), and each
`releases.linux-<arch>-preview.json` lists the `-preview-full.nupkg` beside it with that file's
size and SHA-256, with its `.sig` beside it.

**glibc floors:** x86_64 2.39, arm64 2.39 (each leg's `linux-glibc-<arch>` artifact, and its log:
"needs glibc 2.39 or later; built on glibc 2.39").

**No stable feed in this run, by design.** A preview version packs on the preview channel only
(`--channel-set both` with `X.Y.Z-preview.N`), so this run has no `releases.linux-arm64-stable.json`,
as it has no `releases.linux-x86_64-stable.json`. The stable channel's arm64 pack is shown by
`scripts/test-velopack-pack.sh` (`--linux --arch arm64` dry runs for stable, both and preview, and
a `1.2.3 --channel-set both` pack through a fake vpk leaving `releases.linux-arm64-stable.json`,
`releases.linux-arm64-preview.json` and both `.nupkg` files). The first stable tag's run will carry
both.

## Follow-ups

- ci.yml has no aarch64 Linux job; the first arm64 release build is the only check of the GUI
  crates on aarch64 Linux.
- tenmoku.dev (a separate repo): download links for both arm64 files, and the install docs'
  arm64 names.
- Manual (C7): on a real arm64 Linux desktop, the first release's AppImage opens a folder and
  Check for Updates reads `releases.linux-arm64-stable.json`.
