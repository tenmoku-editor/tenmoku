#!/bin/sh
# Checks for the release workflow (.github/workflows/release.yml) and its signing script:
# actionlint, the workflow's trigger, its build jobs (runners, smoke steps, artifacts) and publish
# job (needs, tag pushes only), tag check (and fixture runs of check-release-version.sh on a temp
# copy of the layout, its release notes rules among them), build and publish steps (the body from
# release-notes/<version>.md, the appcast's --notes-file), where its secrets and
# write permission appear, the Windows and Linux packaging scripts (a run of package-linux.sh on
# a fixture binary), the signing script's hygiene, a run of the signing script with no
# secrets against a fixture bundle (a copy of /usr/bin/true, as test-bundle-macos.sh does), the
# Sparkle steps, a run of make-appcast.sh on that bundle's zip, and the Velopack (vpk) steps: vpk
# at the crate's pin, the Setup.exe and AppImage packs (velopack-pack.sh --linux --dry-run runs),
# their smoke steps, the feeds' signing key and the publish guard for their .sig files; and
# preview tags (vX.Y.Z-preview.N): the preview appcast written for stable and preview versions,
# no appcast.xml for a preview, the preview feeds baked in and packed, publish's --prerelease
# --latest=false for a preview and --latest for a new stable, and the stale-feed guard over the
# preview files; and tenmoku-server: its three builds (static musl for Linux) and sums jobs, runs of
# build-tenmoku-server.sh on fixture binaries (the five asset names, the signing with a fake signer,
# its refusals), the stale-signature guard over SHA256SUMS.sig, and that no app job, packaging
# script, bundle, archive or AppImage pack holds the server.
# Prints one line per check and exits non-zero on the first failure. macOS only; needs
# actionlint (brew install actionlint).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/.." && pwd)
wf="$root/.github/workflows/release.yml"
sign="$here/sign-notarize-macos.sh"
t=$(mktemp -d)
trap 'rm -rf "$t"' EXIT

fail() {
	echo "FAIL: $*"
	exit 1
}
ok() { echo "ok: $*"; }
has() { grep -q -E -- "$1" "$wf" || fail "release.yml lacks /$1/ ($2)"; }

# C1: actionlint.
command -v actionlint >/dev/null 2>&1 || fail "actionlint not installed (brew install actionlint)"
# concurrency's queue key (queue: max, GitHub's documented option to keep every pending run) is
# newer than actionlint 1.7.12, the latest release, which reports it as an unknown key: that one
# report only is ignored.
actionlint -ignore 'unexpected key "queue" for "concurrency" section' "$wf" ||
	fail "actionlint .github/workflows/release.yml"
ok "actionlint"

# C3: trigger, runner, build, bundle, sign, publish.
has "^  push:$" "push trigger"
has "^    tags: \['v\*'\]$" "v* tags"
has "^  workflow_dispatch:" "manual trigger"
has "^    runs-on: macos-latest$" "arm64 runner"
has "run: cargo build --release -p fastedit --locked$" "release build"
has "scripts/bundle-macos.sh" "bundling"
has "run: scripts/sign-notarize-macos.sh " "signing"
has "gh release create " "release creation"
has "gh release upload " "upload to an existing release"
ok "trigger, runner, build, bundle, sign and gh release steps"

# A tag must name the version the binary is built with: Check for Updates compares that one.
# And it must have its release notes: the release's body and the appcast's description.
has 'run: scripts/check-release-version.sh "\$GITHUB_REF_NAME"$' "tag and Cargo version check"
version_job=$(awk -v j="  version:" '/^jobs:$/ { in_jobs = 1 } in_jobs && $0 == j { on = 1; next } on && /^  [^ ]/ { exit } on' "$wf")
tag_step=$(printf '%s\n' "$version_job" | awk '/- name: Check the tag is Cargo.toml.s version and has its release notes$/ { on = 1; print; next } on && /^      - / { exit } on')
printf '%s\n' "$tag_step" | grep -q -x "        if: github.ref_type == 'tag'" || fail "the version job's tag check is not on tag pushes"
printf '%s\n' "$tag_step" | grep -q -x '        run: scripts/check-release-version.sh "$GITHUB_REF_NAME"' ||
	fail "the version job's tag check does not run check-release-version.sh on the tag"
grep -q 'check_notes "$version"$' "$here/check-release-version.sh" || fail "check-release-version.sh does not check the tag's notes"
awk '
	/check-release-version.sh/ && !checked { checked = NR }
	/cargo build --release/ && !built { built = NR }
	END { exit !(checked && built && checked < built) }
' "$wf" || fail "the tag is not checked before the build"
# check-release-version.sh in a temp copy of the layout: scripts/, Cargo.toml, release-notes/.
lay="$t/layout"
mkdir -p "$lay/scripts" "$lay/release-notes"
cp "$here/check-release-version.sh" "$lay/scripts/"
check="$lay/scripts/check-release-version.sh"
version=1.2.3
printf '[workspace]\nmembers = []\n\n[workspace.package]\nversion = "%s"\nedition = "2024"\n' "$version" >"$lay/Cargo.toml"
notes="$lay/release-notes/$version.md"
good='## New

- Something a user would notice.

## Improved

- Faster, with `code` and a [link](https://example.test/).

## Fixed

- A fix.'
printf '%s\n' "$good" >"$notes"
"$check" "v$version" >"$t/check.log" 2>&1 || { cat "$t/check.log"; fail "the tag v$version was refused with good notes"; }
grep -q "release-notes/$version.md is well formed" "$t/check.log" || fail "no notes line: $(cat "$t/check.log")"
for tag in "v$version.1" "v9$version" "$version" "v$version-rc1" v "" v1.2; do
	if "$check" "$tag" >/dev/null 2>&1; then
		fail "check-release-version.sh took the tag '$tag' at Cargo.toml's version $version"
	fi
done
# passes WHAT: the notes now in place pass. The check has line rules only (fe-workbench's
# tests::whats_new owns the Markdown grammar), so text that only looks like a block passes.
passes() {
	"$check" --notes "$version" >"$t/check.log" 2>&1 || { cat "$t/check.log"; fail "good notes with $1 were refused"; }
	ok "good notes with $1 pass"
}
printf '## New\n\n- `code` starts this bullet, and ```three``` backticks make a span too.\n- Keys like `<C-w>` and `# x` sit in code spans.\n' >"$notes"
passes "inline code spans"
printf '## New\n\n- | now works as a search character, as does a | b.\n' >"$notes"
passes "a literal |"
printf '## New\n\n- = and == are told apart.\n- Searching for\n  = =\n  now works.\n' >"$notes"
passes "= in bullets"
printf '## New\n\n- Search for ![ now works, and \\![alt](file) is text.\n' >"$notes"
passes "a literal !["
printf '## New\n\n- ####### seven hashes, ## two mid-line, and #tags are text.\n' >"$notes"
passes "runs of #"
cat >"$notes" <<'EOF'
## New

- Parent
  - Child

    A paragraph in Child.

  Back in Parent.
- - A child on its parent's line

      Its own paragraph.

## Fixed

* Starred.
  + With a plus inside.
EOF
passes "nested lists with paragraphs"
for shipped in "$root"/release-notes/*.md; do
	v=$(basename "$shipped" .md)
	"$here/check-release-version.sh" --notes "$v" >"$t/check.log" 2>&1 ||
		{ cat "$t/check.log"; fail "the shipped release-notes/$v.md was refused"; }
done
ok "a tag must be v plus Cargo.toml's version, checked before the build; good notes pass, the shipped ones too"

# refused WHAT RULE: the notes now in place fail the tag, naming the file and RULE.
refused() {
	if "$check" "v$version" >"$t/check.log" 2>&1; then
		fail "notes with $1 passed"
	fi
	grep -q -F "release-notes/$version.md" "$t/check.log" || fail "$1: the file is not named: $(cat "$t/check.log")"
	grep -q -F -- "$2" "$t/check.log" || fail "$1: the rule '$2' is not named: $(cat "$t/check.log")"
	ok "notes with $1 are refused: $(grep -F -- "$2" "$t/check.log" | head -n 1)"
}
rm "$notes"
refused "no file" "is missing"
: >"$notes"
refused "an empty file" "is empty"
printf '\n \n' >"$notes"
refused "only blank lines" "is empty"
printf '# Tenmoku 1.2.3\n\n%s\n' "$good" >"$notes"
refused "an H1" "release-notes/1.2.3.md:1: an H1 (# Tenmoku 1.2.3)"
printf '%s\n\n## Internal (delete before release)\n\n- Flake: a test.\n' "$good" >"$notes"
refused "an Internal heading" "release-notes/1.2.3.md:13: the draft's heading \"## Internal (delete before release)\""
printf '%s\n\n## Unsorted\n\n- Something.\n' "$good" >"$notes"
refused "an Unsorted heading" "release-notes/1.2.3.md:13: the draft's heading \"## Unsorted\""
printf '## Fixed\n\n- A fix ]]> that ends CDATA.\n' >"$notes"
refused "]]>" "release-notes/1.2.3.md:3: holds ]]>"
"$check" "v$version.1" >"$t/check.log" 2>&1 && fail "a wrong tag passed"
grep -q "isn't v$version" "$t/check.log" || fail "a wrong tag's message: $(cat "$t/check.log")"
ok "a wrong tag is still refused for the tag, before its notes are read"

# A manual run only warns: the version job's dispatch step, run on the layout with no notes.
dispatch=$(printf '%s\n' "$version_job" | awk '/- name: Check the release notes \(a warning on a manual run\)$/ { on = 1; print; next } on && /^      - / { exit } on')
printf '%s\n' "$dispatch" | grep -q -x "        if: github.ref_type != 'tag'" || fail "the notes warning step is not for manual runs"
printf '%s\n' "$dispatch" | grep -q -x '          VERSION: ${{ steps.version.outputs.version }}' || fail "the notes warning step lacks the version"
printf '%s\n' "$dispatch" | awk '/^        run: \|$/ { on = 1; next } on { sub(/^          /, ""); print }' >"$t/dispatch-step.sh"
rm -f "$notes"
(cd "$lay" && VERSION=$version bash -e "$t/dispatch-step.sh") >"$t/dispatch.log" 2>&1 ||
	{ cat "$t/dispatch.log"; fail "a manual run without notes failed the version job"; }
grep -q "^::warning::release-notes/$version.md is missing or malformed" "$t/dispatch.log" || fail "no warning: $(cat "$t/dispatch.log")"
printf '%s\n' "$good" >"$notes"
(cd "$lay" && VERSION=$version bash -e "$t/dispatch-step.sh") >"$t/dispatch.log" 2>&1 || fail "a manual run with notes failed"
grep -q '::warning' "$t/dispatch.log" && fail "a manual run with good notes warned: $(cat "$t/dispatch.log")"
ok "a manual run without notes warns and goes on"

# contents: write twice, in the publish and preview-feed jobs' own permissions (job keys sit at 4
# spaces).
[ "$(grep -c 'contents: write' "$wf")" -eq 2 ] || fail "contents: write appears other than twice"
awk '
	/^  [A-Za-z0-9_-]+:/ { job = $1 }
	/^    permissions:/ { perms = (job == "publish:" || job == "preview-feed:") ; next }
	/^    [A-Za-z_-]+:/ { perms = 0 }
	/contents: write/ { found = 1; if (!perms || $0 !~ /^      contents: write$/) bad = 1 }
	END { exit !(found && !bad) }
' "$wf" || fail "contents: write is not under jobs.publish.permissions and jobs.preview-feed.permissions"
grep -q -x 'permissions:' "$wf" && grep -A1 -x 'permissions:' "$wf" | grep -q -x '  contents: read' ||
	fail "the workflow's default permissions are not contents: read"
ok "contents: write only in the publish and preview-feed jobs' permissions; the rest read"

# The jobs: one per platform, then publish, then preview-feed (scripts/test-publish-preview-feed.sh
# checks that one). job NAME prints that job's lines.
job() { awk -v j="  $1:" '/^jobs:$/ { in_jobs = 1 } in_jobs && $0 == j { on = 1; next } on && /^  [^ ]/ { exit } on' "$wf"; }
# step JOB NAME prints that step of the job, from its name line to the next step.
step() { job "$1" | awk -v n="      - name: $2" 'index($0, n) == 1 { on = 1; print; next } on && /^      - / { exit } on'; }
jobs=$(awk '/^jobs:$/ { on = 1; next } on && /^  [A-Za-z0-9_-]+:$/' "$wf" | tr -d ' :' | tr '\n' ' ')
[ "$jobs" = "version macos-arm64 windows linux tenmoku-server tenmoku-server-sums publish preview-feed " ] || fail "the jobs are: $jobs"
job_has() { job "$1" | grep -q -E -- "$2" || fail "job $1 lacks /$2/ ($3)"; }
job_has macos-arm64 "^    runs-on: macos-latest$" "Apple Silicon runner"
job_has windows "^    name: windows-\\\$\{\{ matrix.arch \}\}$" "a job per arch, named windows-<arch>"
job_has windows "^    runs-on: \\\$\{\{ matrix.runner \}\}$" "the arch's runner"
job "windows" | awk '
	/- arch: x64$/ { a = "x64" } /- arch: arm64$/ { a = "arm64" }
	/runner:/ { r[a] = $2 } /target:/ { t[a] = $2 }
	END { exit !(r["x64"] == "windows-2025" && t["x64"] == "x86_64-pc-windows-msvc" &&
		r["arm64"] == "windows-11-arm" && t["arm64"] == "aarch64-pc-windows-msvc") }
' || fail "the windows matrix is not x64 on windows-2025 and arm64 on windows-11-arm"
job_has windows "cargo build --release -p fastedit --locked --target \\\$\{\{ matrix.target \}\} --bin tenmoku --example sign_update_feed$" "the arch's build"
job_has windows "scripts/package-windows.ps1 -Arch " "packaging"
# Linux (T2284): a matrix like windows', each arch built natively on its own runner.
job_has linux "^    name: linux-\\\$\{\{ matrix.arch \}\}$" "a job per arch, named linux-<arch>"
job_has linux "^    runs-on: \\\$\{\{ matrix.runner \}\}$" "the arch's runner"
job_has linux "^      fail-fast: false$" "one arch's failure does not cancel the other"
job linux | awk '
	/- arch: x86_64$/ { a = "x86_64" } /- arch: arm64$/ { a = "arm64" } /- arch: / { n++ }
	/^ +runner: / { r[a] = $2 } /^ +machine: / { m[a] = $0; sub(/^ *machine: /, "", m[a]) }
	END { exit !(n == 2 && r["x86_64"] == "ubuntu-24.04" && m["x86_64"] == "Advanced Micro Devices X86-64" &&
		r["arm64"] == "ubuntu-24.04-arm" && m["arm64"] == "AArch64") }
' || fail "the linux matrix is not x86_64 on ubuntu-24.04 and arm64 on ubuntu-24.04-arm, with their ELF machines"
job_has linux "run: cargo build --release -p fastedit --locked --bin tenmoku --example sign_update_feed$" "the native release build"
job linux | grep -q -e '--target\|sysroot\|CARGO_BUILD_TARGET\|cross' && fail "the linux build is not native: $(job linux | grep -n -e '--target\|sysroot\|CARGO_BUILD_TARGET\|cross')"
job_has linux "scripts/package-linux.sh --arch \\\$\{\{ matrix.arch \}\} " "packaging for the arch"
job_has linux "mesa-vulkan-drivers xvfb$" "Xvfb and software Vulkan"
ok "jobs version, macos-arm64, windows (x64 on windows-2025, arm64 on windows-11-arm), linux (x86_64 on ubuntu-24.04, arm64 on ubuntu-24.04-arm), publish"

# Each build job needs the version, smoke-tests its binary before uploading, and uploads its
# files as an artifact on every run, the dispatch included.
for j in macos-arm64 windows linux; do
	body=$(job "$j")
	echo "$body" | grep -q -x '    needs: version' || fail "$j does not need the version job"
	smoke=$(echo "$body" | awk '/^      - name: Smoke test/ { on = 1; print; next } on && /^      - / { exit } on')
	[ -n "$smoke" ] || fail "$j has no smoke step"
	echo "$smoke" | grep -q -e '--version' || fail "$j's smoke step does not run --version"
	echo "$smoke" | grep -q 'tenmoku $VERSION\|tenmoku $env:VERSION' || fail "$j's smoke step does not compare the version"
	echo "$smoke" | grep -q 'if:' && fail "$j's smoke step is conditional"
	echo "$body" | awk '/Smoke test/ && !s { s = NR } /actions\/upload-artifact@/ && !u { u = NR } END { exit !(s && u && s < u) }' ||
		fail "$j does not smoke-test before uploading"
	# The first upload step: the Tenmoku-* artifact.
	upload=$(echo "$body" | awk '!on && /^      - name: Upload/ { on = 1; print; next } on && /^      - / { exit } on')
	echo "$upload" | grep -q 'if:' && fail "$j's upload is conditional: a dispatch must upload too"
	echo "$upload" | grep -q -E '^          name: Tenmoku-\$\{\{ (needs\.version|steps\.bundle)\.outputs\.version \}\}-' ||
		fail "$j's artifact is not named Tenmoku-<v>-..."
	echo "$upload" | grep -q -x '          if-no-files-found: error' || fail "$j's upload allows no files"
done
job windows | grep -q -F "throw \"tenmoku.exe is for machine" || fail "the windows smoke step does not check the exe's machine"
job windows | grep -q -x '          RUSTFLAGS: -C target-feature=+crt-static' ||
	fail "the windows build does not link the C runtime statically"
job windows | grep -q -F '& $dumpbin /nologo /dependents $exe' || fail "the windows smoke step does not list the exe's DLLs"
job windows | grep -q -F "throw \"tenmoku.exe needs the Visual C++ runtime" ||
	fail "the windows smoke step does not refuse a Visual C++ runtime import"
linux_smoke=$(job linux | awk '/- name: Smoke test/ { on = 1 } on && /- name: Upload/ { exit } on')
for word in 'Xvfb :99' 'DISPLAY=:99' 'sleep 5' 'kill -0 "$app"' "grep -n 'panicked'" \
	'sha256sum -c "$NAME.tar.gz.sha256"' 'machine=$(readelf -h "$bin" | sed -n '; do
	echo "$linux_smoke" | grep -q -F -- "$word" || fail "the linux smoke step lacks $word"
done
# The ELF check, on every leg (the matrix's machine), like windows' PE check.
step linux "Smoke test the packed binary" | grep -q -F -- "[ \"\$machine\" = '\${{ matrix.machine }}' ] || { echo \"::error::tenmoku is for machine" ||
	fail "the linux smoke step does not check the binary's ELF machine against the matrix's"
[ "$(job linux | grep -E '^ +if: ')" = "        if: matrix.arch == 'x86_64'" ] ||
	fail "a linux step other than the signer upload is conditional: every leg smoke-tests and uploads"
# Each leg's glibc floor, in its own artifact (matrix outputs are not per leg), never a Tenmoku-* one.
job linux | grep -q -F 'echo "$glibc" >"$RUNNER_TEMP/glibc/${{ matrix.arch }}"' || fail "the linux job does not keep its minimum glibc"
glibc_up=$(step linux "Upload the glibc floor for publish")
for line in '          name: linux-glibc-${{ matrix.arch }}' '          path: ${{ runner.temp }}/glibc/${{ matrix.arch }}' \
	'          retention-days: 1' '          if-no-files-found: error'; do
	printf '%s\n' "$glibc_up" | grep -q -x -F -- "$line" || fail "the glibc upload lacks: $line"
done
job linux | grep -q -E '^    outputs:' && fail "the linux matrix has job outputs: they would be one leg's"
# The feed signer: one copy, the x86_64 leg's, for tenmoku-server-sums on ubuntu-24.04.
signer_up=$(step linux "Upload the feed signer for the server sums job")
printf '%s\n' "$signer_up" | grep -q -x -F "        if: matrix.arch == 'x86_64'" || fail "the signer upload is not x86_64-only"
printf '%s\n' "$signer_up" | grep -q -x -F '          name: sign_update_feed-linux-x86_64' || fail "the signer artifact is renamed"
ok "each build job smoke-tests --version (linux also a 5 s launch under Xvfb) before uploading its artifact"

# Velopack: vpk at the velopack crate's pin, in the Windows and Linux jobs, packing what the
# portable smoke step checked into Setup.exe or the AppImage and its feed, then installing or
# launching that before the upload.
pin=$(sed -n 's/^velopack = { version = "=\([^"]*\)".*/\1/p' "$root/Cargo.toml")
[ -n "$pin" ] || fail "no pinned velopack version in Cargo.toml"
feed_default="\${{ vars.TENMOKU_UPDATE_FEED || format('https://github.com/{0}/releases/latest/download', github.repository) }}"
# gated NAME is the one form a secret takes: read only when the version job says this run signs.
gated() { printf "%s: \${{ needs.version.outputs.sign == 'true' && secrets.%s || '' }}" "$1" "$1"; }
for j in windows linux; do
	body=$(job "$j")
	echo "$body" | grep -q -x -E '      - uses: actions/setup-dotnet@[0-9a-f]{40} # v5' || fail "$j does not set up .NET for vpk"
	install=$(step "$j" "Install vpk at the velopack crate's pin")
	echo "$install" | grep -q 'dotnet tool install vpk --version "\?\$pin"\? --tool-path ' || fail "$j does not install vpk at \$pin"
	echo "$install" | grep -q 'velopack = ' || fail "$j does not read the pin from Cargo.toml"
	build=$(step "$j" "Build the release binary")
	echo "$build" | grep -q -F -- "TENMOKU_UPDATE_FEED: $feed_default" || fail "$j does not bake in the feed"
	echo "$build" | grep -q -F -- 'TENMOKU_UPDATE_PUBLIC_KEY: ${{ vars.TENMOKU_UPDATE_PUBLIC_KEY }}' ||
		fail "$j does not bake in the public key variable"
	echo "$body" | awk '
		/- name: Smoke test the (zipped|packed) binary/ && !p { p = NR }
		/- name: Pack (Setup.exe|the AppImage)/ && !k { k = NR }
		/- name: Smoke test (Setup.exe|the AppImage)/ && !s { s = NR }
		/actions\/upload-artifact@/ && !u { u = NR }
		END { exit !(p && k && s && u && p < k && k < s && s < u) }
	' || fail "$j does not pack after the portable smoke step, then smoke-test the pack, then upload"
	pack=$(echo "$body" | awk '/- name: Pack (Setup.exe|the AppImage)/ { on = 1; print; next } on && /^      - / { exit } on')
	echo "$pack" | grep -q -F -- "$(gated TENMOKU_UPDATE_PRIVATE_KEY)" ||
		fail "$j's pack step does not get the feed signing secret"
	echo "$pack" | grep -q -F 'TENMOKU_UPDATE_PUBLIC_KEY: ${{ vars.TENMOKU_UPDATE_PUBLIC_KEY }}' ||
		fail "$j's pack step does not get the public key to check the signer against"
	echo "$pack" | grep -q 'sign_update_feed' || fail "$j's pack step does not pass the signer"
	echo "$pack" | grep -q 'if:' && fail "$j's pack step is conditional: a dispatch must pack too"
done
step windows "Pack Setup.exe" | grep -q 'scripts/velopack-pack.ps1 -Arch \${{ matrix.arch }} ' || fail "the windows job does not run velopack-pack.ps1"
step linux "Pack the AppImage" | grep -q 'scripts/velopack-pack.sh --linux --arch \${{ matrix.arch }} ' || fail "the linux job does not run velopack-pack.sh --linux --arch <arch>"
setup_smoke=$(step windows "Smoke test Setup.exe")
for word in "-ArgumentList '--silent'" '$env:LOCALAPPDATA Tenmoku' "current\\tenmoku.exe" '--version' \
	'Start Menu\Programs' 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall' \
	'QuietUninstallString' "throw \"the uninstall left \$exe\"" 'the uninstall left the Add/Remove Programs entry'; do
	printf "%s\n" "$setup_smoke" | grep -q -F -- "$word" || fail "the Setup.exe smoke step lacks $word"
done
appimage_smoke=$(step linux "Smoke test the AppImage")
for word in 'sha256sum -c "$NAME.AppImage.sha256"' 'appimage="$PWD/dist/$NAME.AppImage"' '"$appimage" --version' 'Xvfb :98' 'DISPLAY=:98' 'sleep 5' 'kill -0 "$app"' "grep -n 'panicked'"; do
	printf "%s\n" "$appimage_smoke" | grep -q -F -- "$word" || fail "the AppImage smoke step lacks $word"
done
job linux | grep -q 'apt-get install -y squashfs-tools fuse3 libfuse2t64' || fail "the linux job lacks vpk's mksquashfs or FUSE"
ok "windows and linux install vpk $pin, bake in the feed and key, pack, then install or launch the pack before uploading"

# The feeds' signing secret reaches only the two pack steps and the server's sums step, through env:.
[ "$(grep -c 'secrets\.TENMOKU_UPDATE_PRIVATE_KEY' "$wf")" -eq 3 ] ||
	fail "secrets.TENMOKU_UPDATE_PRIVATE_KEY appears other than in the two pack steps and the sums step"
if grep -n 'TENMOKU_UPDATE_PRIVATE_KEY' "$wf" | grep -v -x -E "[0-9]+:          TENMOKU_UPDATE_PRIVATE_KEY: .*" |
	grep -v -F 'set TENMOKU_UPDATE_PRIVATE_KEY, or delete that asset first' | grep -v -E '^[0-9]+: *#'; then
	fail "the lines above read the feed signing key in the workflow; only the pack and sums scripts may"
fi
ok "TENMOKU_UPDATE_PRIVATE_KEY reaches the pack steps and the server's sums step through env: only"

# The channels: velopack-pack.sh and .ps1 pack on the ones the app reads (release_channel).
rs="$root/crates/fastedit/src/velopack_update.rs"
for c in windows-x64-stable windows-arm64-stable linux-x86_64-stable linux-arm64-stable; do
	grep -q -F "Some(\"$c\")" "$rs" || fail "velopack_update.rs does not read channel $c"
done
ps1="$here/velopack-pack.ps1"
for word in "'--channel', \"windows-\$Arch-\$kind\"" "'--packId', 'Tenmoku'" "'--runtime', \"win-\$Arch\"" \
	"'--shortcuts', 'StartMenuRoot'" "'--noPortable'" "'--delta', 'None'" 'Remove-Item Env:TENMOKU_UPDATE_PRIVATE_KEY' \
	'$private | & $Signer sign $feed' 'if ($signed -cne $public)' '"Tenmoku-$Version-windows-$Arch-Setup.exe"'; do
	grep -q -F -- "$word" "$ps1" || fail "velopack-pack.ps1 lacks $word"
done
ok "velopack-pack.ps1 packs Tenmoku per user with a Start menu shortcut on windows-<arch>-<kind>, the key on stdin only (channel sets: test-velopack-pack.sh)"

# velopack-pack.sh --linux, dry: its vpk and signer commands, and its key checks.
mkdir -p "$t/appdir/Licenses"
cp /usr/bin/true "$t/appdir/tenmoku"
linux_pack() { env -u TENMOKU_UPDATE_PRIVATE_KEY_FILE VPK=/opt/vpk "$here/velopack-pack.sh" --linux --pack-dir "$t/appdir" \
	--version 1.2.3 --out "$t/vpkout" --dry-run "$@"; }
TENMOKU_UPDATE_PRIVATE_KEY='' TENMOKU_UPDATE_PUBLIC_KEY='' linux_pack >"$t/vpk.log" 2>&1 ||
	{ cat "$t/vpk.log"; fail "velopack-pack.sh --linux --dry-run exited non-zero"; }
for word in "/opt/vpk " " pack --packId Tenmoku --packVersion 1.2.3 " " --mainExe tenmoku " \
	" --channel linux-x86_64-stable --runtime linux-x64 " " --delta None " "releases.linux-x86_64-stable.json is left unsigned"; do
	grep -q -F -- "$word" "$t/vpk.log" || fail "velopack-pack.sh --linux --dry-run lacks '$word': $(cat "$t/vpk.log")"
done
TENMOKU_UPDATE_PRIVATE_KEY=secretseed TENMOKU_UPDATE_PUBLIC_KEY=AbCd= linux_pack --signer /opt/sign_update_feed >"$t/vpk.log" 2>&1 ||
	{ cat "$t/vpk.log"; fail "velopack-pack.sh --linux --dry-run with a key exited non-zero"; }
grep -q -x -F "<private key from TENMOKU_UPDATE_PRIVATE_KEY> | /opt/sign_update_feed sign $t/vpkout/releases.linux-x86_64-stable.json" "$t/vpk.log" ||
	fail "the feed is not signed with the key on stdin: $(cat "$t/vpk.log")"
grep -q secretseed "$t/vpk.log" && fail "velopack-pack.sh printed the private key"
if TENMOKU_UPDATE_PRIVATE_KEY=secretseed TENMOKU_UPDATE_PUBLIC_KEY='' linux_pack --signer /opt/s >"$t/vpk.log" 2>&1; then
	fail "a private key with no public key was packed"
fi
if TENMOKU_UPDATE_PRIVATE_KEY=secretseed TENMOKU_UPDATE_PUBLIC_KEY=AbCd= linux_pack >"$t/vpk.log" 2>&1; then
	fail "a private key with no --signer was packed"
fi
if TENMOKU_UPDATE_PRIVATE_KEY='' linux_pack --channel stable >"$t/vpk.log" 2>&1; then
	fail "velopack-pack.sh --linux took another channel"
fi
shellcheck "$here/velopack-pack.sh" >/dev/null 2>&1 || ! command -v shellcheck >/dev/null || fail "shellcheck velopack-pack.sh"
TENMOKU_UPDATE_PRIVATE_KEY='' TENMOKU_UPDATE_PUBLIC_KEY='' linux_pack --arch arm64 >"$t/vpk.log" 2>&1 ||
	{ cat "$t/vpk.log"; fail "velopack-pack.sh --linux --arch arm64 --dry-run exited non-zero"; }
grep -q -F -- " --channel linux-arm64-stable --runtime linux-arm64 " "$t/vpk.log" ||
	fail "velopack-pack.sh --linux --arch arm64 does not pack linux-arm64-stable on runtime linux-arm64: $(cat "$t/vpk.log")"
ok "velopack-pack.sh --linux packs Tenmoku on linux-x86_64-stable (linux-arm64-stable with --arch arm64) and signs the feed only with both keys"

# Publish: after every build job, on tag pushes only, and the only job with gh release.
publish_job=$(job publish)
echo "$publish_job" | grep -q -x '    needs: \[version, macos-arm64, windows, linux, tenmoku-server-sums\]' || fail "publish does not need every build job"
echo "$publish_job" | grep -q -x "    if: github.event_name == 'push' && github.ref_type == 'tag'" ||
	fail "publish is not limited to tag pushes"
echo "$publish_job" | grep -q -E 'actions/download-artifact@[0-9a-f]{40} # v8' || fail "publish does not download the build jobs' files"
echo "$publish_job" | grep -q -x '          merge-multiple: true' || fail "publish does not merge the artifacts into dist/"
for j in version macos-arm64 windows linux tenmoku-server tenmoku-server-sums; do
	job "$j" | grep -q 'gh release' && fail "$j runs gh release: only publish may"
done
# The body: the tag's notes file then the downloads text, as --notes-file on create and edit.
first_step=$(echo "$publish_job" | awk '/^    steps:$/ { on = 1; next } on && /^      - / { print; exit }')
echo "$first_step" | grep -q -x -E '      - uses: actions/checkout@[0-9a-f]{40} # v7' || fail "publish does not check out first: $first_step"
echo "$publish_job" | grep -q -x '          ref: ${{ github.ref }}' || fail "publish does not check out the tag"
echo "$publish_job" | grep -q -x '          persist-credentials: false' || fail "publish's checkout keeps the token"
echo "$publish_job" | grep -q -F 'notes="release-notes/$version.md"' || fail "publish does not read release-notes/<version>.md"
echo "$publish_job" | grep -q -F 'gh release create "$GITHUB_REF_NAME" dist/* --verify-tag \' &&
	echo "$publish_job" | grep -q -F -- '--title "Tenmoku $GITHUB_REF_NAME" --notes-file "$body"' ||
	fail "gh release create does not take --notes-file"
echo "$publish_job" | grep -q -x -F '            gh release edit "$GITHUB_REF_NAME" --notes-file "$body" "$@"' ||
	fail "a re-run does not set the body with gh release edit --notes-file"
if grep -n -e '--generate-notes' "$wf"; then
	fail "release.yml still generates notes (line above)"
fi
if echo "$publish_job" | grep -n -e '--notes "'; then
	fail "publish still passes --notes text (line above)"
fi
for word in 'needing glibc $glibc_x86_64 or later' 'needing glibc $glibc_arm64 or later' 'Linux on ARM64 (aarch64)'; do
	echo "$publish_job" | grep -q -F "$word" || fail "the release notes do not say: $word"
done
printf '%s\n' "$(step publish "Download the Linux builds' glibc floors")" | grep -q -x '          pattern: linux-glibc-\*' ||
	fail "publish does not download the Linux legs' glibc floors"
for word in windows-x64-Setup.exe windows-arm64-Setup.exe linux-x86_64.AppImage linux-x86_64.tar.gz linux-arm64.AppImage linux-arm64.tar.gz; do
	echo "$publish_job" | grep -q -F "$word" || fail "the release notes do not name $word"
done
ok "publish needs every build job (the linux matrix too), runs on tag pushes only, and is the only job that publishes"

# No secret inside a run: block; each secret is a gated env-style KEY: line.
awk '
	{ indent = match($0, /[^ ]/) - 1 }
	inrun && ($0 ~ /^ *$/ || indent > runindent) { if ($0 ~ /secrets\./) bad = 1; next }
	{ inrun = 0 }
	/^ *(- )?run:/ { inrun = 1; runindent = index($0, "run:") - 1; if ($0 ~ /secrets\./) bad = 1 }
	END { exit bad }
' "$wf" || fail "a secret appears inside a run: block"
if grep -n 'secrets\.' "$wf" | grep -v -E "^[0-9]+:          [A-Z_]+: \\$\{\{ needs\.version\.outputs\.sign == 'true' && secrets\.[A-Z_]+ \|\| '' \}\}$"; then
	fail "the lines above use a secret other than as a step env: value"
fi
for s in MACOS_CERTIFICATE MACOS_CERTIFICATE_PASSWORD MACOS_SIGN_IDENTITY APPLE_ID APPLE_TEAM_ID \
	APPLE_APP_PASSWORD; do
	grep -q -F -- "$(gated "$s")" "$wf" || fail "release.yml does not pass secret $s"
done
ok "the six secrets reach the signing step through env: only"
[ "$(grep -c 'secrets\.SPARKLE_ED_PRIVATE_KEY' "$wf")" -eq 1 ] ||
	fail "secrets.SPARKLE_ED_PRIVATE_KEY appears other than once"
grep -q -F -- "$(gated SPARKLE_ED_PRIVATE_KEY)" "$wf" ||
	fail "release.yml does not pass secret SPARKLE_ED_PRIVATE_KEY"
ok "SPARKLE_ED_PRIVATE_KEY reaches one step through env: only"

# The private key goes to sign_update on stdin and nowhere else. Its only two reads are the
# skip test and the printf into the pipe.
sign_line='signature=$(printf '"'"'%s'"'"' "$SPARKLE_ED_PRIVATE_KEY" | "$SPARKLE_TOOLS/sign_update" --ed-key-file - -p "dist/$name")'
grep -q -F -- "$sign_line" "$wf" || fail "sign_update does not get the key on stdin as expected"
[ "$(grep 'sign_update' "$wf" | grep -c -v 'sign_update_feed')" -eq 1 ] || fail "sign_update appears other than once"
reads=$(grep -E '\$\{?SPARKLE_ED_PRIVATE_KEY' "$wf" | grep -v -F -- "$sign_line" |
	grep -v -x -F -- '          if [ -z "$SPARKLE_ED_PRIVATE_KEY" ]; then' || true)
[ -z "$reads" ] || fail "the private key is read other than on sign_update's stdin: $reads"
if grep -n 'set -x' "$wf"; then
	fail "release.yml traces its shell (line above)"
fi
ok "sign_update gets the key on stdin only, never as an argument or in an echo"
if grep -n -E 'sign_update|PRIVATE_KEY' "$here/make-appcast.sh"; then
	fail "make-appcast.sh must not touch the private key (lines above)"
fi
ok "make-appcast.sh does not touch the private key"

# Signing is limited to tag pushes and manual runs of the default branch, in the release
# environment; no job restores a build cache; every action is pinned to a commit.
sign_output="      sign: \${{ (github.event_name == 'push' && github.ref_type == 'tag') || (github.event_name == 'workflow_dispatch' && github.ref == format('refs/heads/{0}', github.event.repository.default_branch)) }}"
job version | grep -q -x -F -- "$sign_output" || fail "the version job's sign output is not tag pushes and default-branch dispatches"
for j in macos-arm64 windows linux tenmoku-server-sums; do
	job "$j" | grep -q -x -F -- "    environment: \${{ needs.version.outputs.sign == 'true' && 'release' || '' }}" ||
		fail "$j is not in the release environment when it signs"
done
for j in publish preview-feed; do
	job "$j" | grep -q -x '    environment: release' || fail "$j is not in the release environment"
done
for j in version tenmoku-server; do
	job "$j" | grep -q 'secrets\.' && fail "$j reads a secret outside the release environment"
done
if grep -n -E 'uses: .*cache' "$wf"; then
	fail "release.yml restores a cache (line above)"
fi
"$here/check-workflows.sh" || fail "an action is not pinned to a commit"
ok "secrets are read only when signing, in the release environment; no cache; actions pinned"

# The Sparkle steps, in order: fetch, bundle, zip, skip test, sign, appcast, publish.
in_order() {
	awk -v a="$1" -v b="$2" '
		index($0, a) && !x { x = NR }
		index($0, b) && !y { y = NR }
		END { exit !(x && y && x < y) }
	' "$wf" || fail "$3"
}
in_order 'scripts/fetch-sparkle.sh' 'scripts/bundle-macos.sh' "Sparkle is not fetched before bundling"
in_order 'ditto -c -k' 'sign_update' "the zip is not made before it is signed"
in_order 'skipping Sparkle signing' 'sign_update' "the skip does not come before signing"
in_order 'sign_update' 'scripts/make-appcast.sh' "the appcast is not written after signing"
in_order 'scripts/make-appcast.sh' 'gh release' "the appcast is not written before publishing"
ok "fetch, bundle, zip, sign, appcast and publish run in that order"
# The bundle step's env:, from its id line to its run: line.
bundle_env=$(awk '/^        id: bundle$/ { on = 1 } on && /^        run:/ { exit } on' "$wf")
for line in 'SPARKLE_FRAMEWORK: ${{ steps.sparkle.outputs.framework }}' \
	"TENMOKU_FEED_URL: \${{ vars.TENMOKU_FEED_URL || format('https://github.com/{0}/releases/latest/download/appcast.xml', github.repository) }}" \
	'TENMOKU_ED_PUBLIC_KEY: ${{ vars.SPARKLE_ED_PUBLIC_KEY }}'; do
	echo "$bundle_env" | grep -q -F -- "$line" || fail "the bundle step's env: lacks $line"
done
ok "the bundle step gets the framework, the feed URL and the public key"
has "vars\.DOWNLOAD_URL_PREFIX \|\| format\('https://github.com/\{0\}/releases/download/v\{1\}'" "download URL default"
# dist/* in both gh release commands is what carries appcast.xml.
has "--out dist/appcast.xml" "the appcast is written into dist/"
has 'gh release upload "\$GITHUB_REF_NAME" dist/\* ' "appcast.xml goes up with an existing release"
has 'gh release create "\$GITHUB_REF_NAME" dist/\* ' "appcast.xml goes up with a new release"
ok "appcast.xml is written to dist/ and uploaded with the zip"

# The appcast step passes the version's notes file when there is one.
has 'notes="release-notes/\$VERSION.md"' "the appcast step's notes file"
has '--out dist/appcast.xml "\$@"$' "the appcast step passes its --notes-file"
has 'set -- --notes-file "\$notes"$' "the appcast step's --notes-file"

# The real bodies of the sign and publish steps, against a fake gh that logs what it is asked.
step_body() {
	awk -v name="- name: $1" '
		index($0, name) { on = 1 }
		on && /^        run: \|$/ { body = 1; next }
		# The body ends at the first line indented less than it: the next step, job or comment.
		body && /[^ ]/ && !/^          / { exit }
		body { sub(/^          /, ""); print }
	' "$wf"
}
step_body "Sign the zip for Sparkle" >"$t/sign-step.sh"
step_body "Publish the GitHub Release" >"$t/publish-step.sh"
[ -s "$t/sign-step.sh" ] && [ -s "$t/publish-step.sh" ] || fail "could not extract the sign and publish steps"
mkdir "$t/bin"
cat >"$t/bin/gh" <<'EOF'
#!/bin/sh
case "$*" in
"release view "*" --json "*)
	[ -z "$FAKE_ASSETS_FAIL" ] || exit 1
	printf '%s\n' "$FAKE_ASSETS"
	;;
"release view "*) exit "$FAKE_VIEW_RC" ;;
*)
	echo "$*" >>"$FAKE_GH_LOG"
	# The body it was given, as the last such command left it.
	while [ $# -gt 0 ]; do
		[ "$1" != --notes-file ] || cp "$2" "$FAKE_GH_LOG.body"
		shift
	done
	;;
esac
EOF
chmod +x "$t/bin/gh"

# The sign step in a checkout-like folder: a fake sign_update, and a make-appcast.sh stub that
# logs its arguments; with and without the version's notes file.
mkdir -p "$t/signrun/scripts" "$t/signrun/dist" "$t/tools"
printf '#!/bin/sh\ncat >/dev/null\necho AbCd==\n' >"$t/tools/sign_update"
printf '#!/bin/sh\necho "$@" >>"$APPCAST_ARGS"\n' >"$t/signrun/scripts/make-appcast.sh"
chmod +x "$t/tools/sign_update" "$t/signrun/scripts/make-appcast.sh"
: >"$t/signrun/dist/Tenmoku-1.2.3-macos-arm64.zip"
# sign_run [VERSION]: the sign step for VERSION (default 1.2.3); make-appcast.sh's calls, one a
# line, in $t/appcast.args.
sign_run() {
	rm -f "$t/appcast.args"
	(cd "$t/signrun" && SPARKLE_ED_PRIVATE_KEY=fake SPARKLE_TOOLS="$t/tools" VERSION="${1:-1.2.3}" \
		DOWNLOAD_URL_PREFIX=https://example.test/dl APPCAST_ARGS="$t/appcast.args" bash -e "$t/sign-step.sh") >"$t/signrun.log" 2>&1 ||
		{ cat "$t/signrun.log"; fail "the sign step failed"; }
}
sign_run
grep -q -e '--out dist/appcast.xml$' "$t/appcast.args" &&
	grep -q -e '--out dist/appcast-preview.xml --channel-feed preview$' "$t/appcast.args" ||
	fail "no notes file, yet make-appcast.sh got: $(cat "$t/appcast.args")"
grep -q 'no release-notes/1.2.3.md: the appcast has no description' "$t/signrun.log" || fail "no line for the missing notes: $(cat "$t/signrun.log")"
mkdir -p "$t/signrun/release-notes"
printf '## Fixed\n\n- A fix.\n' >"$t/signrun/release-notes/1.2.3.md"
sign_run
grep -q -e '--out dist/appcast.xml --notes-file release-notes/1.2.3.md$' "$t/appcast.args" &&
	grep -q -e '--out dist/appcast-preview.xml --channel-feed preview --notes-file release-notes/1.2.3.md$' "$t/appcast.args" ||
	fail "make-appcast.sh did not get the notes file: $(cat "$t/appcast.args")"
ok "the appcast step passes release-notes/\$VERSION.md as --notes-file when it is there"
# A stable version: appcast.xml and appcast-preview.xml, both for the one zip. A preview: only
# appcast-preview.xml, on the preview feed.
[ "$(wc -l <"$t/appcast.args" | tr -d ' ')" = 2 ] || fail "a stable version's appcasts: $(cat "$t/appcast.args")"
[ "$(grep -c -F -- '--zip dist/Tenmoku-1.2.3-macos-arm64.zip --version 1.2.3 --download-url https://example.test/dl/Tenmoku-1.2.3-macos-arm64.zip --signature AbCd== ' "$t/appcast.args")" = 2 ] ||
	fail "a stable version's appcasts are not both of its zip: $(cat "$t/appcast.args")"
ok "a stable version writes appcast.xml and appcast-preview.xml (--channel-feed preview)"
: >"$t/signrun/dist/Tenmoku-1.2.3-preview.1-macos-arm64.zip"
printf '## Fixed\n\n- A fix.\n' >"$t/signrun/release-notes/1.2.3-preview.1.md"
sign_run 1.2.3-preview.1
[ "$(cat "$t/appcast.args")" = '--zip dist/Tenmoku-1.2.3-preview.1-macos-arm64.zip --version 1.2.3-preview.1 --download-url https://example.test/dl/Tenmoku-1.2.3-preview.1-macos-arm64.zip --signature AbCd== --out dist/appcast-preview.xml --channel-feed preview --notes-file release-notes/1.2.3-preview.1.md' ] ||
	fail "a preview version's appcasts: $(cat "$t/appcast.args")"
ok "a preview version writes appcast-preview.xml only, never appcast.xml"
# The tag the publish step runs for.
tag=v1.2.3
# stage [appcast] [FILE...]: a fresh dist/ holding $tag's zip, appcast.xml when $1 is "appcast",
# and each FILE (empty); and $tag's notes.
stage() {
	rm -rf "$t/run" "$t/gh.log" "$t/gh.log.body" "$t/runner"
	mkdir -p "$t/run/dist" "$t/run/release-notes" "$t/runner" "$t/run/linux-glibc"
	# Each Linux leg's glibc floor, as publish downloads them; distinct, so each lands in its place.
	echo 2.39 >"$t/run/linux-glibc/x86_64"
	echo 2.38 >"$t/run/linux-glibc/arm64"
	: >"$t/gh.log"
	: >"$t/run/dist/Tenmoku-${tag#v}-macos-arm64.zip"
	[ "${1-}" != appcast ] || : >"$t/run/dist/appcast.xml"
	[ $# -eq 0 ] || shift
	for f in "$@"; do : >"$t/run/dist/$f"; done
	printf '%s\n' "$good" >"$t/run/release-notes/${tag#v}.md"
}
# Runs the publish step in a fresh dist/ (stage's arguments).
publish() {
	stage "$@"
	publish_again
}
# The publish step again on the same folder.
publish_again() {
	(cd "$t/run" && PATH="$t/bin:$PATH" GITHUB_REF_NAME=$tag FAKE_GH_LOG="$t/gh.log" RUNNER_TEMP="$t/runner" \
		GH_REPO=owner/repo bash -e "$t/publish-step.sh") >"$t/publish.log" 2>&1
}
# The body gh was last given: the notes file, a blank line, then the downloads paragraph.
body_is_notes() {
	[ -f "$t/gh.log.body" ] || fail "$1: gh got no --notes-file"
	{
		printf '%s\n\n' "$good"
		echo "Downloads: macOS on Apple Silicon (macos-arm64.zip); Windows on x64 or ARM64, an installer (windows-x64-Setup.exe, windows-arm64-Setup.exe) or a portable zip (windows-x64.zip, windows-arm64.zip); Linux on x86_64, an AppImage (linux-x86_64.AppImage) or a portable archive (linux-x86_64.tar.gz), both needing glibc 2.39 or later; Linux on ARM64 (aarch64), an AppImage (linux-arm64.AppImage) or a portable archive (linux-arm64.tar.gz), both needing glibc 2.38 or later. The releases.*.json and .nupkg files are the Windows and Linux update feeds. The tenmoku-server archives are the remote development server for Linux (x86_64, aarch64) and macOS hosts, which Tenmoku installs on a host itself after checking them against the signed SHA256SUMS. How to install, update and uninstall each, and to open a build the OS warns is unsigned: https://github.com/owner/repo/blob/v1.2.3/docs/release/platforms.md"
	} >"$t/body.expected"
	cmp -s "$t/body.expected" "$t/gh.log.body" || fail "$1: the body is not the notes then the downloads: $(diff "$t/body.expected" "$t/gh.log.body")"
}

# A signed release, then a rerun with the secret gone: the sign step skips, the publish refuses.
FAKE_VIEW_RC=0 FAKE_ASSETS='Tenmoku-1.2.3-macos-arm64.zip
appcast.xml' FAKE_ASSETS_FAIL=''
export FAKE_VIEW_RC FAKE_ASSETS FAKE_ASSETS_FAIL
SPARKLE_ED_PRIVATE_KEY='' bash -e "$t/sign-step.sh" >"$t/skip.log" 2>&1 || fail "the sign step did not skip on an empty secret"
grep -q 'skipping Sparkle signing' "$t/skip.log" || fail "no skip line: $(cat "$t/skip.log")"
ok "an empty secret skips Sparkle signing: $(cat "$t/skip.log")"
if publish none; then
	fail "a rerun with no appcast over a release that has one was not refused"
fi
grep -q 'has an appcast.xml and this run made none' "$t/publish.log" || fail "no reason given: $(cat "$t/publish.log")"
[ ! -s "$t/gh.log" ] || fail "the refused rerun still changed the release: $(cat "$t/gh.log")"
ok "a rerun with no appcast over a signed release is refused and uploads nothing"

publish appcast || { cat "$t/publish.log"; fail "a signed rerun of a signed release failed"; }
grep -q '^release upload v1.2.3 .*dist/appcast.xml .*--clobber' "$t/gh.log" || fail "the signed rerun: $(cat "$t/gh.log")"
grep -q "^release edit v1.2.3 --notes-file $t/runner/" "$t/gh.log" || fail "the rerun did not set the body: $(cat "$t/gh.log")"
body_is_notes "the rerun"
ok "a signed rerun replaces appcast.xml with the zip and sets the body from the notes file"

FAKE_ASSETS='Tenmoku-1.2.3-macos-arm64.zip'
publish none || { cat "$t/publish.log"; fail "an unsigned rerun of an unsigned release failed"; }
grep -q '^release upload v1.2.3 ' "$t/gh.log" || fail "the unsigned rerun: $(cat "$t/gh.log")"
ok "an unsigned rerun of an unsigned release still uploads"

# The same guard for a Velopack feed's .sig.
FAKE_ASSETS='Tenmoku-1.2.3-macos-arm64.zip
releases.linux-x86_64-stable.json
releases.linux-x86_64-stable.json.sig'
if publish none; then
	fail "a rerun with no feed signature over a release that has one was not refused"
fi
grep -q 'has releases.linux-x86_64-stable.json.sig and this run made none' "$t/publish.log" ||
	fail "no reason given: $(cat "$t/publish.log")"
[ ! -s "$t/gh.log" ] || fail "the refused rerun still changed the release: $(cat "$t/gh.log")"
: >"$t/run/dist/releases.linux-x86_64-stable.json.sig"
publish_again || { cat "$t/publish.log"; fail "a signed rerun of a signed feed failed"; }
grep -q '^release upload v1.2.3 .*dist/releases.linux-x86_64-stable.json.sig .*--clobber' "$t/gh.log" ||
	fail "the signed feed rerun: $(cat "$t/gh.log")"
ok "a rerun with no feed .sig over a signed feed is refused; a signed one replaces it"
FAKE_ASSETS='Tenmoku-1.2.3-macos-arm64.zip'

FAKE_ASSETS_FAIL=1
if publish none; then
	fail "the upload went ahead though the release's assets could not be listed"
fi
[ ! -s "$t/gh.log" ] || fail "an unlisted release was changed: $(cat "$t/gh.log")"
ok "a release whose assets cannot be listed is left alone"
FAKE_ASSETS_FAIL=''

FAKE_VIEW_RC=1
publish appcast || { cat "$t/publish.log"; fail "a new signed release failed"; }
grep -q '^release create v1.2.3 .*dist/appcast.xml ' "$t/gh.log" || fail "the new release: $(cat "$t/gh.log")"
grep -q -e "--notes-file $t/runner/" "$t/gh.log" || fail "the new release has no --notes-file: $(cat "$t/gh.log")"
grep -q -e '--generate-notes' "$t/gh.log" && fail "the new release generates notes: $(cat "$t/gh.log")"
body_is_notes "the new release"
ok "a new release is created with appcast.xml and the notes file then the downloads as its body"
# A notes file with no newline at its end still gets a blank line before the downloads.
printf '%s' "$good" >"$t/run/release-notes/1.2.3.md"
publish_again || { cat "$t/publish.log"; fail "a new release from notes with no final newline failed"; }
body_is_notes "notes with no final newline"
FAKE_VIEW_RC=0
publish_again || { cat "$t/publish.log"; fail "a rerun from notes with no final newline failed"; }
grep -q "^release edit v1.2.3 --notes-file " "$t/gh.log" || fail "the rerun did not set the body: $(cat "$t/gh.log")"
body_is_notes "a rerun from notes with no final newline"
FAKE_VIEW_RC=1
ok "notes with no final newline still get a blank line before the downloads, on create and on a rerun"
# A body that can't be written stops the step before any gh call, whichever bash runs it (3.2's
# -e lets a failed redirect of a { } group go on).
: >"$t/gh.log"
if (cd "$t/run" && PATH="$t/bin:$PATH" GITHUB_REF_NAME=v1.2.3 FAKE_GH_LOG="$t/gh.log" RUNNER_TEMP="$t/absent" \
	GH_REPO=owner/repo bash -e "$t/publish-step.sh") >"$t/publish.log" 2>&1; then
	fail "the publish step went on with no body written"
fi
grep -q 'could not write the release body' "$t/publish.log" || fail "no reason given: $(cat "$t/publish.log")"
[ ! -s "$t/gh.log" ] || fail "an unwritten body still changed the release: $(cat "$t/gh.log")"
ok "a body that cannot be written stops the publish step before gh"

rm "$t/run/release-notes/1.2.3.md" "$t/gh.log.body"
: >"$t/gh.log"
if publish_again; then
	fail "a tag with no notes file was published"
fi
grep -q 'no release-notes/1.2.3.md at v1.2.3' "$t/publish.log" || fail "no reason given: $(cat "$t/publish.log")"
[ ! -s "$t/gh.log" ] || fail "a release with no notes was changed: $(cat "$t/gh.log")"
ok "publish refuses a tag with no notes file and changes nothing"
# A Linux leg's glibc floor missing (or empty) stops the step before gh: the paragraph would
# name no glibc for it.
for arch in x86_64 arm64; do
	stage
	: >"$t/run/linux-glibc/$arch"
	[ "$arch" = arm64 ] && rm "$t/run/linux-glibc/$arch"
	if publish_again; then
		fail "the publish step went on with no glibc floor for linux-$arch"
	fi
	grep -q -x -F "::error::no glibc floor for linux-$arch" "$t/publish.log" || fail "no reason given: $(cat "$t/publish.log")"
	[ ! -s "$t/gh.log" ] || fail "a missing glibc floor still changed the release: $(cat "$t/gh.log")"
done
ok "publish stops before gh when a Linux leg's glibc floor is missing or empty"

# Preview tags (vX.Y.Z-preview.N): the trigger takes them, the version job's check passes one at
# Cargo.toml's version, and they build in the same four jobs (no job is limited to stable tags).
trigger=$(sed -n "s/^    tags: \\['\\(.*\\)'\\]$/\\1/p" "$wf")
preview_tag=v1.2.3-preview.1
# shellcheck disable=SC2254 # the trigger's glob, as a pattern
case "$preview_tag" in $trigger) ;; *) fail "the trigger's tags '$trigger' do not take $preview_tag" ;; esac
printf '[workspace]\nmembers = []\n\n[workspace.package]\nversion = "%s"\nedition = "2024"\n' 1.2.3-preview.1 >"$lay/Cargo.toml"
printf '%s\n' "$good" >"$lay/release-notes/1.2.3-preview.1.md"
"$check" v1.2.3-preview.1 >"$t/check.log" 2>&1 || { cat "$t/check.log"; fail "the version job's check refused v1.2.3-preview.1"; }
"$check" v1.2.3 >/dev/null 2>&1 && fail "v1.2.3 passed at Cargo.toml's 1.2.3-preview.1"
if grep -n -E '^ +if: .*(preview|GITHUB_REF_NAME|github\.ref_name)' "$wf"; then
	fail "a job or step above is conditional on the tag's name: a preview builds as a stable does"
fi
ok "a preview tag triggers the workflow, passes the version job's check and runs the same jobs"

# The macOS bundle step's preview feed, the Velopack builds' preview feed, and the packs' channels.
echo "$bundle_env" | grep -q -F -- "TENMOKU_PREVIEW_FEED_URL: \${{ vars.TENMOKU_PREVIEW_FEED_URL || format('https://github.com/{0}/releases/download/preview/appcast-preview.xml', github.repository) }}" ||
	fail "the bundle step does not set the preview appcast's URL"
job_has macos-arm64 'scripts/bundle-macos.sh --version "\$\{GITHUB_REF_NAME#v\}"$' "the tag's version, a preview's too, to the bundle"
preview_feed="TENMOKU_UPDATE_FEED_PREVIEW: \${{ vars.TENMOKU_UPDATE_FEED_PREVIEW || format('https://github.com/{0}/releases/download/preview', github.repository) }}"
for j in windows linux; do
	step "$j" "Build the release binary" | grep -q -F -- "$preview_feed" || fail "$j does not bake in the preview feed"
done
step windows "Pack Setup.exe" | grep -q -e '-ChannelSet both$' || fail "the windows pack does not pass -ChannelSet both"
step linux "Pack the AppImage" | grep -q -e '--channel-set both$' || fail "the linux pack does not pass --channel-set both"
ok "the builds bake in the preview feeds; the packs put a stable on both channels and a preview on its own"

# publish's flags: a preview is a prerelease and never latest, on create and re-run; a new
# stable is latest, and a stable re-run leaves latest alone.
FAKE_VIEW_RC=1 FAKE_ASSETS=''
publish appcast || { cat "$t/publish.log"; fail "a new stable release failed"; }
grep -q -e '^release create v1.2.3 .* --latest$' "$t/gh.log" || fail "a new stable release is not --latest: $(cat "$t/gh.log")"
grep -q -e '--prerelease\|--latest=false' "$t/gh.log" && fail "a new stable release is a prerelease: $(cat "$t/gh.log")"
FAKE_VIEW_RC=0
publish appcast || { cat "$t/publish.log"; fail "a stable rerun failed"; }
grep -q -e '^release edit v1.2.3 --notes-file [^ ]*$' "$t/gh.log" || fail "a stable rerun changed more than the body: $(cat "$t/gh.log")"
ok "a new stable release is created --latest; a stable rerun sets only the body"
tag=v1.2.3-preview.1
FAKE_VIEW_RC=1
publish none appcast-preview.xml releases.linux-x86_64-preview.json || { cat "$t/publish.log"; fail "a new preview release failed"; }
grep -q -e '^release create v1.2.3-preview.1 .*dist/appcast-preview.xml .* --title Tenmoku v1.2.3-preview.1 --notes-file [^ ]* --prerelease --latest=false$' "$t/gh.log" ||
	fail "a new preview release is not a prerelease off latest: $(cat "$t/gh.log")"
grep -q -e ' --latest$\|--latest ' "$t/gh.log" && fail "a new preview release is marked latest: $(cat "$t/gh.log")"
FAKE_VIEW_RC=0
publish none appcast-preview.xml || { cat "$t/publish.log"; fail "a preview rerun failed"; }
grep -q -e '^release upload v1.2.3-preview.1 .*--clobber$' "$t/gh.log" &&
	grep -q -e '^release edit v1.2.3-preview.1 --notes-file [^ ]* --prerelease --latest=false$' "$t/gh.log" ||
	fail "a preview rerun is not kept a prerelease off latest: $(cat "$t/gh.log")"
ok "a preview is created, and kept on a rerun, --prerelease --latest=false"
# A preview carries the preview feeds only: an appcast.xml or a -stable feed is an upload bug.
for f in appcast.xml releases.linux-x86_64-stable.json releases.windows-x64-stable.json; do
	for FAKE_VIEW_RC in 0 1; do
		if publish none appcast-preview.xml "$f"; then
			fail "a preview release with $f was published"
		fi
		grep -q "the preview v1.2.3-preview.1 has dist/$f" "$t/publish.log" || fail "no reason given: $(cat "$t/publish.log")"
		[ ! -s "$t/gh.log" ] || fail "a preview with $f changed the release: $(cat "$t/gh.log")"
	done
done
ok "a preview release with appcast.xml or a -stable feed is refused and changes nothing"

# The stale-feed guard covers the preview feeds: a rerun that made no appcast-preview.xml, or no
# preview feed .sig, over a release that has one is refused; one that made them replaces them.
FAKE_VIEW_RC=0
for tag in v1.2.3-preview.1 v1.2.3; do
	FAKE_ASSETS="Tenmoku-${tag#v}-macos-arm64.zip
appcast-preview.xml"
	if [ "$tag" = v1.2.3 ]; then
		FAKE_ASSETS="$FAKE_ASSETS
appcast.xml"
		set -- appcast
	else
		set -- none
	fi
	if publish "$@"; then
		fail "$tag: a rerun with no appcast-preview.xml over a release that has one was not refused"
	fi
	grep -q 'has an appcast-preview.xml and this run made none' "$t/publish.log" || fail "$tag: no reason given: $(cat "$t/publish.log")"
	[ ! -s "$t/gh.log" ] || fail "$tag: the refused rerun still changed the release: $(cat "$t/gh.log")"
	publish "$@" appcast-preview.xml || { cat "$t/publish.log"; fail "$tag: a signed rerun of a signed preview appcast failed"; }
	grep -q "^release upload $tag .*dist/appcast-preview.xml .*--clobber" "$t/gh.log" || fail "$tag: the signed rerun: $(cat "$t/gh.log")"
	FAKE_ASSETS="Tenmoku-${tag#v}-macos-arm64.zip
releases.windows-arm64-preview.json
releases.windows-arm64-preview.json.sig"
	if publish none releases.windows-arm64-preview.json; then
		fail "$tag: a rerun with no preview feed signature over a release that has one was not refused"
	fi
	grep -q "has releases.windows-arm64-preview.json.sig and this run made none" "$t/publish.log" ||
		fail "$tag: no reason given: $(cat "$t/publish.log")"
	[ ! -s "$t/gh.log" ] || fail "$tag: the refused rerun still changed the release: $(cat "$t/gh.log")"
	publish none releases.windows-arm64-preview.json releases.windows-arm64-preview.json.sig ||
		{ cat "$t/publish.log"; fail "$tag: a signed rerun of a signed preview feed failed"; }
	grep -q "^release upload $tag .*dist/releases.windows-arm64-preview.json.sig .*--clobber" "$t/gh.log" ||
		fail "$tag: the signed preview feed rerun: $(cat "$t/gh.log")"
done
tag=v1.2.3 FAKE_ASSETS=''
ok "a rerun of a stable or preview tag with no appcast-preview.xml or preview feed .sig over a signed one is refused"

# C5: no tracing, no echo of secret-named variables.
if grep -n -E "set -x|echo.*(PASSWORD|CERTIFICATE|APPLE_APP)" "$sign"; then
	fail "sign-notarize-macos.sh traces or echoes a secret-named variable (lines above)"
fi
ok "sign-notarize-macos.sh has no set -x and echoes no secret-named variable"
grep -q 'echo "skipping notarization: ' "$sign" || fail "no notarization skip line in sign-notarize-macos.sh"
ok "the notarize step has its own skip line"

# C4: with no secrets the script skips, exits 0 and leaves a verifiable ad-hoc bundle.
cp /usr/bin/true "$t/tenmoku"
SIGN_IDENTITY=- "$here/bundle-macos.sh" --binary "$t/tenmoku" --out "$t/out" --version 1.2.3 \
	--feed-url https://example.test/appcast.xml --ed-public-key AbCd= >"$t/bundle.log" 2>&1 ||
	{ cat "$t/bundle.log"; fail "bundle-macos.sh exited non-zero"; }
app="$t/out/Tenmoku.app"
env -i PATH=/usr/bin:/bin:/usr/sbin:/sbin HOME="$HOME" TMPDIR="${TMPDIR:-/tmp}" \
	"$sign" "$app" "$t/notarize.zip" >"$t/sign.log" 2>&1 ||
	{ cat "$t/sign.log"; fail "sign-notarize-macos.sh with no secrets exited non-zero"; }
grep -q "skipping Developer ID signing and notarization" "$t/sign.log" ||
	fail "no skip line: $(cat "$t/sign.log")"
ok "no secrets: $(head -n 1 "$t/sign.log")"
# An empty secret, as Actions passes for a missing one, counts as absent.
MACOS_CERTIFICATE='' "$sign" "$app" "$t/notarize.zip" >"$t/empty.log" 2>&1 ||
	{ cat "$t/empty.log"; fail "sign-notarize-macos.sh with an empty certificate exited non-zero"; }
grep -q "skipping Developer ID signing and notarization" "$t/empty.log" || fail "empty secret not skipped"
ok "an empty certificate secret is skipped too"
[ ! -e "$t/notarize.zip" ] || fail "the skip path wrote a zip"
codesign --verify --strict "$app" || fail "codesign --verify --strict after the skip"
codesign -dvv "$app" 2>&1 | grep -q '^Signature=adhoc$' || fail "the bundle is no longer ad-hoc signed"
ok "the bundle stays ad-hoc signed and verifies"

if "$sign" "$t" "$t/notarize.zip" >"$t/bad.log" 2>&1; then
	fail "a non-bundle path exited 0"
fi
ok "a non-bundle path is refused: $(cat "$t/bad.log")"

# make-appcast.sh on the zip the workflow would make from that bundle.
ditto -c -k --keepParent "$app" "$t/app.zip"
"$here/make-appcast.sh" --zip "$t/app.zip" --version 1.2.3 --download-url https://example.test/app.zip \
	--signature AbCd== --out "$t/appcast.xml" >"$t/appcast.log" 2>&1 ||
	{ cat "$t/appcast.log"; fail "make-appcast.sh on the fixture zip exited non-zero"; }
appcast() { xmllint --xpath "string(//*[local-name()='$1']$2)" "$t/appcast.xml"; }
min=$(/usr/libexec/PlistBuddy -c 'Print :LSMinimumSystemVersion' "$app/Contents/Info.plist")
[ "$(appcast version '')" = 1.2.3 ] || fail "the appcast's version is $(appcast version '')"
[ "$(appcast minimumSystemVersion '')" = "$min" ] || fail "the appcast's minimum system is not the bundle's $min"
[ "$(appcast enclosure /@length)" = "$(wc -c <"$t/app.zip" | tr -d ' ')" ] ||
	fail "the appcast's length is not the zip's size"
ok "make-appcast.sh takes the version and minimum system from a real bundle's zip"

# The Windows and Linux archives carry the licence texts bundle-macos.sh ships: each of its
# ship lines appears in package-linux.sh as is and in package-windows.ps1 as a Join-Path.
grep -E '^ship "\$root/' "$here/bundle-macos.sh" >"$t/ships"
[ -s "$t/ships" ] || fail "no ship lines in bundle-macos.sh"
while IFS= read -r line; do
	grep -q -x -F -- "$line" "$here/package-linux.sh" || fail "package-linux.sh does not ship: $line"
	src=$(echo "$line" | sed -E 's|^ship "\$root/([^"]*)" ([^ ]*)$|\1|' | tr / '\\')
	as=$(echo "$line" | sed -E 's|^ship "\$root/([^"]*)" ([^ ]*)$|\2|' | tr / '\\')
	grep -q -F -- "Ship (Join-Path \$root '$src') '$as'" "$here/package-windows.ps1" ||
		fail "package-windows.ps1 does not ship $src as $as"
done <"$t/ships"
for f in "$here/package-linux.sh" "$here/package-windows.ps1"; do
	grep -q 'vendor' "$f" && grep -q 'extensions' "$f" && grep -q 'OFL.txt' "$f" ||
		fail "$(basename "$f") does not ship the grammars' and fonts' licences"
done
ok "package-linux.sh and package-windows.ps1 ship bundle-macos.sh's licence texts"

# package-linux.sh on a fixture binary: one folder with the binary, desktop entry, icon,
# installer and licences, and a .sha256 that checks.
cp /usr/bin/true "$t/linux-tenmoku"
"$here/package-linux.sh" --binary "$t/linux-tenmoku" --version 1.2.3 --out "$t/linux" >"$t/linux.log" 2>&1 ||
	{ cat "$t/linux.log"; fail "package-linux.sh exited non-zero"; }
[ "$(tail -n 1 "$t/linux.log")" = "$t/linux/Tenmoku-1.2.3-linux-x86_64.tar.gz" ] ||
	fail "package-linux.sh did not print the archive: $(cat "$t/linux.log")"
(cd "$t/linux" && shasum -a 256 -c Tenmoku-1.2.3-linux-x86_64.tar.gz.sha256 >/dev/null) || fail "the .sha256 does not check"
tar -tzf "$t/linux/Tenmoku-1.2.3-linux-x86_64.tar.gz" >"$t/linux.list"
grep -v -q '^Tenmoku-1.2.3-linux-x86_64/' "$t/linux.list" && fail "the archive has files outside its one folder"
for f in tenmoku dev.tenmoku.tenmoku.desktop dev.tenmoku.tenmoku.svg install.sh Licenses/LICENSE \
	Licenses/NOTICE Licenses/THIRD_PARTY.md Licenses/tree-sitter-LICENSE.txt; do
	grep -q -x "Tenmoku-1.2.3-linux-x86_64/$f" "$t/linux.list" || fail "the archive lacks $f"
done
grep -q -E '^Tenmoku-1.2.3-linux-x86_64/Licenses/fonts/[^/]+/OFL.txt$' "$t/linux.list" || fail "the archive lacks the fonts' OFL.txt"
tar -xzf "$t/linux/Tenmoku-1.2.3-linux-x86_64.tar.gz" -C "$t/linux"
[ -x "$t/linux/Tenmoku-1.2.3-linux-x86_64/tenmoku" ] && [ -x "$t/linux/Tenmoku-1.2.3-linux-x86_64/install.sh" ] ||
	fail "the binary or install.sh is not executable in the archive"
grep -q -x 'Exec=tenmoku %F' "$root/packaging/linux/dev.tenmoku.tenmoku.desktop" || fail "the desktop entry's Exec line changed"
grep -q -x 'StartupWMClass=dev.tenmoku.tenmoku' "$root/packaging/linux/dev.tenmoku.tenmoku.desktop" ||
	fail "the desktop entry's window class is not the app id"
ok "package-linux.sh packs one folder with the binary, desktop entry, icon, installer and licences"

# install.sh into a fake home, then --uninstall.
home="$t/home"
mkdir -p "$home"
HOME="$home" XDG_DATA_HOME='' PATH=/usr/bin:/bin "$t/linux/Tenmoku-1.2.3-linux-x86_64/install.sh" >"$t/install.log" 2>&1 ||
	{ cat "$t/install.log"; fail "install.sh exited non-zero"; }
[ "$(readlink "$home/.local/bin/tenmoku")" = "$t/linux/Tenmoku-1.2.3-linux-x86_64/tenmoku" ] ||
	fail "install.sh did not link ~/.local/bin/tenmoku"
grep -q -x -F "Exec=\"$t/linux/Tenmoku-1.2.3-linux-x86_64/tenmoku\" %F" "$home/.local/share/applications/dev.tenmoku.tenmoku.desktop" ||
	fail "the installed desktop entry does not run the unpacked binary"
[ -f "$home/.local/share/icons/hicolor/scalable/apps/dev.tenmoku.tenmoku.svg" ] || fail "install.sh did not install the icon"
HOME="$home" XDG_DATA_HOME='' "$t/linux/Tenmoku-1.2.3-linux-x86_64/install.sh" --uninstall >/dev/null ||
	fail "install.sh --uninstall exited non-zero"
[ -z "$(find "$home" -type f -o -type l)" ] || fail "--uninstall left: $(find "$home" -type f -o -type l)"
ok "install.sh installs for the user and --uninstall removes it"

# A folder name with every character the Desktop Entry spec or sed treats specially: the Exec
# line quotes the path ( \" \` \$ \\ ), doubles those backslashes, and writes % as %%.
odd=$(printf 'A b&c|d"e%sf\\g%%h$i`j' "'")
escaped=$(printf 'A b&c|d\\\\"e%sf\\\\\\\\g%%%%h\\\\$i\\\\`j' "'")
mkdir -p "$t/odd/$odd"
cp -R "$t/linux/Tenmoku-1.2.3-linux-x86_64" "$t/odd/$odd/"
rm -rf "$home" && mkdir -p "$home"
HOME="$home" XDG_DATA_HOME='' PATH=/usr/bin:/bin "$t/odd/$odd/Tenmoku-1.2.3-linux-x86_64/install.sh" >"$t/install.log" 2>&1 ||
	{ cat "$t/install.log"; fail "install.sh in an oddly named folder exited non-zero"; }
[ "$(readlink "$home/.local/bin/tenmoku")" = "$t/odd/$odd/Tenmoku-1.2.3-linux-x86_64/tenmoku" ] ||
	fail "install.sh linked $(readlink "$home/.local/bin/tenmoku")"
exec_line=$(grep '^Exec=' "$home/.local/share/applications/dev.tenmoku.tenmoku.desktop")
[ "$exec_line" = "Exec=\"$t/odd/$escaped/Tenmoku-1.2.3-linux-x86_64/tenmoku\" %F" ] ||
	fail "the Exec line for folder '$odd' is: $exec_line"
[ -z "$(find "$home/.local/share/applications" -name '.*')" ] || fail "install.sh left its staged desktop entry"
ok "install.sh escapes a folder named $odd for the desktop entry"

[ -f "$root/crates/fastedit/tests/version_flag.rs" ] || fail "no crates/fastedit/tests/version_flag.rs"
ok "crates/fastedit/tests/version_flag.rs covers the --version the smoke steps run"

# The Releasing section: the notes file drafted, edited and committed with the bump, and no
# generated notes.
section_notes=$(awk '/^## / { on = ($0 ~ /^## Releasing/) } on' "$root/docs/release/macos-signing.md")
for word in scripts/draft-release-notes.sh release-notes/X.Y.Z.md 'version bump' '--notes-file' appcast; do
	echo "$section_notes" | grep -q -F -- "$word" || fail "the Releasing section does not name $word"
done
echo "$section_notes" | grep -q -i 'generated notes' && fail "the Releasing section still says generated notes"
ok "the Releasing section has the draft, edit and commit-with-the-bump steps, and no generated notes"

# C6: the Releasing section names the secrets and the tag format.
doc="$root/docs/release/macos-signing.md"
section=$(awk '/^## / { on = ($0 ~ /^## Releasing/) } on' "$doc")
[ -n "$section" ] || fail "macos-signing.md has no Releasing section"
for word in MACOS_CERTIFICATE MACOS_CERTIFICATE_PASSWORD MACOS_SIGN_IDENTITY APPLE_ID APPLE_TEAM_ID \
	APPLE_APP_PASSWORD vX.Y.Z; do
	echo "$section" | grep -q -F -- "$word" || fail "the Releasing section does not name $word"
done
ok "the Releasing section names the six secrets and vX.Y.Z"
for word in SPARKLE_ED_PRIVATE_KEY SPARKLE_ED_PUBLIC_KEY TENMOKU_FEED_URL DOWNLOAD_URL_PREFIX appcast.xml reinstall; do
	echo "$section" | grep -q -F -- "$word" || fail "the Releasing section does not name $word"
done
ok "the Releasing section names Sparkle's secret, variables and appcast, and what key loss means"
# tenmoku-server (remote 4c; docs/decisions/j8wvgszah0-remote-development.md § 3, § 4): every tag,
# stable and preview, builds three archives and a signed SHA256SUMS over them, and no app bundle,
# installer or Velopack package holds the server.
server=$(job tenmoku-server)
printf '%s\n' "$server" | grep -q -x '    needs: version' || fail "tenmoku-server does not need the version job"
printf '%s\n' "$server" | grep -q -x '    name: tenmoku-server-${{ matrix.asset }}' || fail "the tenmoku-server jobs are not named by asset"
printf '%s\n' "$server" | grep -q -x '    runs-on: ${{ matrix.runner }}' || fail "tenmoku-server does not run on its asset's runner"
rows=$(printf '%s\n' "$server" | awk '/- asset:/ { a = $3 } /runner:/ && a { r = $2 } /target:/ && a { print a, r, $2; a = "" }' | tr '\n' ';')
[ "$rows" = "linux-x86_64 ubuntu-24.04 x86_64-unknown-linux-musl;linux-aarch64 ubuntu-24.04-arm aarch64-unknown-linux-musl;macos-arm64 macos-latest aarch64-apple-darwin;" ] ||
	fail "the tenmoku-server matrix is not linux-x86_64 and linux-aarch64 on musl, natively, and macos-arm64: $rows"
printf '%s\n' "$server" | grep -q 'if:' && fail "a tenmoku-server step is conditional: every tag and dispatch builds all three"
step tenmoku-server "Install toolchain" | grep -q -x '          rustup target add ${{ matrix.target }}' || fail "tenmoku-server does not add its target"
step tenmoku-server "Build and pack tenmoku-server" | grep -q -x -F \
	'        run: scripts/build-tenmoku-server.sh --target ${{ matrix.target }} --version "$VERSION" --out dist' ||
	fail "tenmoku-server does not build and pack through build-tenmoku-server.sh"
server_smoke=$(step tenmoku-server "Smoke test the packed binary")
for word in 'tar -xzf "dist/tenmoku-server-$VERSION-${{ matrix.asset }}.tar.gz"' '"$smoke/tenmoku-server" --version' \
	'want="tenmoku-server $VERSION+$(git rev-parse --short=12 HEAD)"' '[ "$got" = "$want" ]'; do
	printf '%s\n' "$server_smoke" | grep -q -F -- "$word" || fail "the tenmoku-server smoke step lacks $word"
done
printf '%s\n' "$server" | awk '/Build and pack/ && !b { b = NR } /Smoke test/ && !s { s = NR } /actions\/upload-artifact@/ && !u { u = NR }
	END { exit !(b && s && u && b < s && s < u) }' || fail "tenmoku-server does not build, smoke-test, then upload"
upload=$(step tenmoku-server "Upload the archive")
printf '%s\n' "$upload" | grep -q -x '          name: tenmoku-server-${{ needs.version.outputs.version }}-${{ matrix.asset }}' &&
	printf '%s\n' "$upload" | grep -q -x '          if-no-files-found: error' ||
	fail "tenmoku-server's artifact is not tenmoku-server-<v>-<asset>, or allows no files"
ok "tenmoku-server builds linux-x86_64 and linux-aarch64 (musl) and macos-arm64 on every run, checks --version is the commit's build, then uploads"

sums=$(job tenmoku-server-sums)
printf '%s\n' "$sums" | grep -q -x '    needs: \[version, tenmoku-server, linux\]' || fail "tenmoku-server-sums does not need the archives and the signer"
printf '%s\n' "$sums" | grep -q 'if:' && fail "a tenmoku-server-sums step is conditional"
printf '%s\n' "$sums" | grep -q -x '          pattern: tenmoku-server-\*' || fail "tenmoku-server-sums does not download the archives"
printf '%s\n' "$sums" | grep -q -x '          name: sign_update_feed-linux-x86_64' || fail "tenmoku-server-sums does not download the feed signer"
step linux "Upload the feed signer" | grep -q -x '          path: target/release/examples/sign_update_feed' ||
	fail "the linux x86_64 leg does not upload the feed signer it built"
sums_step=$(step tenmoku-server-sums "Write and sign the tenmoku-server SHA256SUMS")
for word in "$(gated TENMOKU_UPDATE_PRIVATE_KEY)" 'TENMOKU_UPDATE_PUBLIC_KEY: ${{ vars.TENMOKU_UPDATE_PUBLIC_KEY }}' \
	'scripts/build-tenmoku-server.sh --sums --signer "$signer" "$@" --version "$VERSION" --out dist' \
	'if [ "$GITHUB_EVENT_NAME" = push ] && [ "$GITHUB_REF_TYPE" = tag ]; then' 'set -- --require-signature' \
	'sha256sum -c "tenmoku-server-$VERSION-SHA256SUMS"'; do
	printf '%s\n' "$sums_step" | grep -q -F -- "$word" || fail "the sums step lacks $word"
done
# Published only as one Tenmoku-* artifact (publish's download pattern), archives and sums together.
printf '%s\n' "$sums" | grep -q -x '          name: Tenmoku-${{ needs.version.outputs.version }}-tenmoku-server' ||
	fail "the archives and sums are not uploaded as a Tenmoku-* artifact for publish"
[ "$(grep -c -x '          pattern: Tenmoku-\*' "$wf")" -eq 2 ] || fail "publish and preview-feed do not both download Tenmoku-* only"
ok "tenmoku-server-sums writes and signs SHA256SUMS with the feed key and signer, and hands publish all five files at once"

# build-tenmoku-server.sh on fixtures: a Mach-O arm64 binary for macOS, and ELF headers (only file(1)
# reads them) for Linux, static and dynamic.
le() { # le BYTES VALUE: VALUE little-endian
	n=$1 v=$2
	while [ "$n" -gt 0 ]; do
		# shellcheck disable=SC2059 # the octal escape is the format
		printf "\\$(printf %03o $((v & 255)))"
		v=$((v >> 8)) n=$((n - 1))
	done
}
# elf MACHINE PTYPE...: a 64-bit ELF executable header with one program header per PTYPE
# (1 PT_LOAD, 2 PT_DYNAMIC, 3 PT_INTERP).
elf() {
	machine=$1
	shift
	printf '\177ELF\002\001\001'
	le 9 0
	le 2 2; le 2 "$machine"; le 4 1; le 8 4194304; le 8 64; le 8 0; le 4 0; le 2 64; le 2 56; le 2 $#; le 2 64; le 2 0; le 2 0
	for p; do le 4 "$p"; le 4 5; le 8 0; le 8 4194304; le 8 4194304; le 8 120; le 8 120; le 8 4096; done
}
srv="$t/server"
mkdir -p "$srv/bin"
printf 'int main(void) { return 0; }\n' | cc -arch arm64 -x c - -o "$srv/bin/macos-arm64" || fail "cc could not build the macOS fixture"
elf 62 1 >"$srv/bin/linux-x86_64"
elf 183 1 >"$srv/bin/linux-aarch64"
elf 62 1 2 3 >"$srv/bin/dynamic-x86_64"
elf 183 1 2 >"$srv/bin/dynamic-aarch64"
elf 62 1 3 >"$srv/bin/interp-x86_64"
chmod 755 "$srv"/bin/*
build_server() { # build_server TARGET BINARY: packs into $srv/dist, log in $srv/log
	"$here/build-tenmoku-server.sh" --target "$1" --binary "$srv/bin/$2" --version 1.2.3 --out "$srv/dist" >"$srv/log" 2>&1
}
targets="x86_64-unknown-linux-musl:linux-x86_64 aarch64-unknown-linux-musl:linux-aarch64 aarch64-apple-darwin:macos-arm64"
for row in $targets; do
	target=${row%%:*} asset=${row#*:}
	build_server "$target" "$asset" || { cat "$srv/log"; fail "build-tenmoku-server.sh --target $target refused its fixture"; }
	archive="$srv/dist/tenmoku-server-1.2.3-$asset.tar.gz"
	[ "$(tail -n 1 "$srv/log")" = "$archive" ] || fail "build-tenmoku-server.sh did not print $archive: $(cat "$srv/log")"
	tar -tzf "$archive" | grep -v '^Licenses/' >"$srv/list" || true
	[ "$(cat "$srv/list")" = tenmoku-server ] || fail "$asset's archive does not hold tenmoku-server at its root, alone: $(cat "$srv/list")"
	tar -tvzf "$archive" tenmoku-server | grep -q '^-rwxr-xr-x' || fail "$asset's tenmoku-server is not mode 755"
	for f in LICENSE NOTICE Apache-2.0.txt MIT.txt THIRD_PARTY.md; do
		tar -tzf "$archive" | grep -q -x "Licenses/$f" || fail "$asset's archive lacks Licenses/$f"
	done
	mkdir -p "$srv/x/$asset"
	tar -xzf "$archive" -C "$srv/x/$asset"
	cmp -s "$srv/x/$asset/tenmoku-server" "$srv/bin/$asset" || fail "$asset's archive does not hold the binary it was given"
done
[ -z "$(find "$srv/dist" -name '*.sha256')" ] || fail "build-tenmoku-server.sh wrote a per-archive .sha256"
ok "build-tenmoku-server.sh packs tenmoku-server-1.2.3-{linux-x86_64,linux-aarch64,macos-arm64}.tar.gz, tenmoku-server at the root"
# refused_server TARGET BINARY WHY: the pack fails, naming WHY, and leaves no archive.
refused_server() {
	rm -rf "$srv/dist"
	if build_server "$1" "$2"; then
		fail "build-tenmoku-server.sh packed $2 for $1"
	fi
	grep -q -F -- "$3" "$srv/log" || fail "packing $2 for $1 did not say '$3': $(cat "$srv/log")"
	[ -z "$(find "$srv/dist" -name '*.tar.gz' 2>/dev/null)" ] || fail "packing $2 for $1 left an archive"
}
refused_server x86_64-unknown-linux-musl dynamic-x86_64 "is not statically linked"
refused_server aarch64-unknown-linux-musl dynamic-aarch64 "is not statically linked"
refused_server x86_64-unknown-linux-musl interp-x86_64 "is not statically linked"
refused_server x86_64-unknown-linux-musl linux-aarch64 "is not a x86_64-unknown-linux-musl binary"
refused_server aarch64-unknown-linux-musl macos-arm64 "is not a aarch64-unknown-linux-musl binary"
refused_server aarch64-apple-darwin linux-aarch64 "is not a aarch64-apple-darwin binary"
refused_server x86_64-unknown-linux-gnu linux-x86_64 "no release asset for target x86_64-unknown-linux-gnu"
ok "build-tenmoku-server.sh refuses a dynamically linked Linux binary, another target's binary and a target with no asset"

# --sums over the three archives, with a fake signer that logs its argv and stdin.
rm -rf "$srv/dist"
for row in $targets; do
	build_server "${row%%:*}" "${row#*:}" || { cat "$srv/log"; fail "could not pack ${row#*:} for the sums"; }
done
printf '%s\n' '#!/bin/sh' 'echo "$*" >"$SIGNER_ARGS"' 'cat >"$SIGNER_STDIN"' \
	'echo "sig over $(wc -l <"$2" | tr -d " ") lines" >"$2.sig"' 'echo "${SIGNER_PUBLIC:-AbCd=}"' >"$srv/signer"
chmod 755 "$srv/signer"
sums_run() { # sums_run [ARG...]: --sums in $srv/dist, log in $srv/log
	SIGNER_ARGS="$srv/signer.args" SIGNER_STDIN="$srv/signer.stdin" "$here/build-tenmoku-server.sh" --sums --version 1.2.3 \
		--out "$srv/dist" "$@" >"$srv/log" 2>&1
}
sumsfile="$srv/dist/tenmoku-server-1.2.3-SHA256SUMS"
TENMOKU_UPDATE_PRIVATE_KEY=secretseed TENMOKU_UPDATE_PUBLIC_KEY=AbCd= sums_run --signer "$srv/signer" ||
	{ cat "$srv/log"; fail "--sums with a key failed"; }
[ "$(tail -n 1 "$srv/log")" = "$sumsfile" ] || fail "--sums did not print the sums file: $(cat "$srv/log")"
[ "$(awk '{ print $2 }' "$sumsfile" | tr '\n' ' ')" = "tenmoku-server-1.2.3-linux-x86_64.tar.gz tenmoku-server-1.2.3-linux-aarch64.tar.gz tenmoku-server-1.2.3-macos-arm64.tar.gz " ] ||
	fail "the sums file does not list the three archives: $(cat "$sumsfile")"
(cd "$srv/dist" && shasum -a 256 -c tenmoku-server-1.2.3-SHA256SUMS >/dev/null) || fail "the sums file does not check"
[ "$(cat "$sumsfile.sig")" = "sig over 3 lines" ] || fail "the signer did not sign the sums file: $(cat "$sumsfile.sig" 2>&1)"
[ "$(cat "$srv/signer.args")" = "sign $sumsfile" ] || fail "the signer's argv: $(cat "$srv/signer.args")"
[ "$(cat "$srv/signer.stdin")" = secretseed ] || fail "the signer did not get the key on stdin"
grep -q secretseed "$srv/log" && fail "build-tenmoku-server.sh printed the private key"
[ "$(cd "$srv/dist" && printf '%s\n' * | LC_ALL=C sort | tr '\n' ' ')" = "tenmoku-server-1.2.3-SHA256SUMS tenmoku-server-1.2.3-SHA256SUMS.sig tenmoku-server-1.2.3-linux-aarch64.tar.gz tenmoku-server-1.2.3-linux-x86_64.tar.gz tenmoku-server-1.2.3-macos-arm64.tar.gz " ] ||
	fail "the server's five files are not: $(cd "$srv/dist" && printf '%s ' *)"
ok "--sums writes tenmoku-server-1.2.3-SHA256SUMS over the three archives and signs it into .sig, the key on stdin only"
if (TENMOKU_UPDATE_PRIVATE_KEY=secretseed TENMOKU_UPDATE_PUBLIC_KEY=AbCd= SIGNER_PUBLIC=Other= sums_run --signer "$srv/signer"); then
	fail "--sums kept a signature whose public half is not TENMOKU_UPDATE_PUBLIC_KEY"
fi
[ ! -e "$sumsfile.sig" ] || fail "a signature by another key was left"
if TENMOKU_UPDATE_PRIVATE_KEY=secretseed TENMOKU_UPDATE_PUBLIC_KEY='' sums_run --signer "$srv/signer"; then
	fail "--sums signed with no public key to check against"
fi
if TENMOKU_UPDATE_PRIVATE_KEY=secretseed TENMOKU_UPDATE_PUBLIC_KEY=AbCd= sums_run; then
	fail "--sums with a key and no --signer passed"
fi
TENMOKU_UPDATE_PRIVATE_KEY='' sums_run --signer "$srv/signer" || { cat "$srv/log"; fail "--sums with no key failed"; }
grep -q 'tenmoku-server-1.2.3-SHA256SUMS is left unsigned' "$srv/log" || fail "no unsigned line: $(cat "$srv/log")"
[ -f "$sumsfile" ] && [ ! -e "$sumsfile.sig" ] || fail "--sums with no key left a .sig or no sums"
mv "$srv/dist/tenmoku-server-1.2.3-linux-aarch64.tar.gz" "$srv/aside.tar.gz"
if TENMOKU_UPDATE_PRIVATE_KEY='' sums_run; then
	fail "--sums passed with an archive missing"
fi
grep -q 'no tenmoku-server-1.2.3-linux-aarch64.tar.gz in' "$srv/log" || fail "a missing archive is not named: $(cat "$srv/log")"
[ ! -e "$sumsfile" ] || fail "--sums left a sums file without every archive"
ok "--sums refuses another key's signature, a key with no public half or signer, and a missing archive; no key leaves it unsigned"
mv "$srv/aside.tar.gz" "$srv/dist/tenmoku-server-1.2.3-linux-aarch64.tar.gz"

# A failure hashing any archive, first, middle or last, leaves no sums file and no signature.
mkdir -p "$srv/failhash"
printf '%s\n' '#!/bin/sh' 'case "$1" in *"$FAIL_HASH"*) exit 1 ;; esac' 'exec shasum -a 256 "$@"' >"$srv/failhash/sha256sum"
chmod 755 "$srv/failhash/sha256sum"
for asset in linux-x86_64 linux-aarch64 macos-arm64; do
	# A subshell: sh keeps a function call's prefix assignments after it returns.
	if (FAIL_HASH=$asset PATH="$srv/failhash:$PATH" TENMOKU_UPDATE_PRIVATE_KEY=secretseed TENMOKU_UPDATE_PUBLIC_KEY=AbCd= \
		sums_run --signer "$srv/signer"); then
		fail "--sums passed when hashing the $asset archive failed"
	fi
	grep -q "hashing tenmoku-server-1.2.3-$asset.tar.gz failed" "$srv/log" || fail "a failed hash of $asset is not named: $(cat "$srv/log")"
	[ ! -e "$sumsfile" ] && [ ! -e "$sumsfile.sig" ] || fail "a failed hash of $asset left a sums file or a signature"
done
ok "--sums fails on a failed hash of the first, middle or last archive, leaving no sums and no signature"

# --require-signature: no key fails and writes nothing; a key signs as before.
if TENMOKU_UPDATE_PRIVATE_KEY='' sums_run --signer "$srv/signer" --require-signature; then
	fail "--sums --require-signature passed with no key"
fi
grep -q 'no TENMOKU_UPDATE_PRIVATE_KEY, and --require-signature' "$srv/log" || fail "no reason given: $(cat "$srv/log")"
[ ! -e "$sumsfile" ] && [ ! -e "$sumsfile.sig" ] || fail "--require-signature with no key left a sums file or a signature"
TENMOKU_UPDATE_PRIVATE_KEY=secretseed TENMOKU_UPDATE_PUBLIC_KEY=AbCd= sums_run --signer "$srv/signer" --require-signature ||
	{ cat "$srv/log"; fail "--sums --require-signature with a key failed"; }
[ -s "$sumsfile.sig" ] || fail "--require-signature with a key wrote no signature"
ok "--sums --require-signature refuses to leave the sums unsigned"

# The workflow's own sums step: a tag push, stable or preview, fails without the key (and so
# publishes nothing, as publish needs this job); a manual run warns and goes on unsigned.
step_body "Write and sign the tenmoku-server SHA256SUMS" >"$t/sums-step.sh"
[ -s "$t/sums-step.sh" ] || fail "could not extract the sums step"
sums_step() { # sums_step VERSION EVENT REF_TYPE KEY: the step in $srv/step, log in $srv/log
	rm -rf "$srv/step"
	mkdir -p "$srv/step/dist" "$srv/step/runner/signer"
	ln -s "$here" "$srv/step/scripts"
	for a in linux-x86_64 linux-aarch64 macos-arm64; do
		cp "$srv/dist/tenmoku-server-1.2.3-$a.tar.gz" "$srv/step/dist/tenmoku-server-$1-$a.tar.gz"
	done
	cp "$srv/signer" "$srv/step/runner/signer/sign_update_feed"
	chmod 644 "$srv/step/runner/signer/sign_update_feed"
	(cd "$srv/step" && VERSION=$1 GITHUB_EVENT_NAME=$2 GITHUB_REF_TYPE=$3 RUNNER_TEMP="$srv/step/runner" \
		TENMOKU_UPDATE_PRIVATE_KEY=$4 TENMOKU_UPDATE_PUBLIC_KEY=AbCd= \
		SIGNER_ARGS="$srv/signer.args" SIGNER_STDIN="$srv/signer.stdin" bash -e "$t/sums-step.sh") >"$srv/log" 2>&1
}
for v in 1.2.3 1.2.3-preview.1; do
	if sums_step "$v" push tag ''; then
		fail "the sums step passed for the tag v$v with no signing key"
	fi
	grep -q 'no TENMOKU_UPDATE_PRIVATE_KEY, and --require-signature' "$srv/log" || fail "v$v: no reason given: $(cat "$srv/log")"
	[ ! -e "$srv/step/dist/tenmoku-server-$v-SHA256SUMS" ] || fail "v$v: an unsigned sums file was left"
	sums_step "$v" push tag secretseed || { cat "$srv/log"; fail "the sums step failed for the tag v$v with a key"; }
	[ -s "$srv/step/dist/tenmoku-server-$v-SHA256SUMS.sig" ] || fail "v$v: the sums step wrote no signature"
done
sums_step 1.2.3 workflow_dispatch tag '' || { cat "$srv/log"; fail "a manual run with no key failed"; }
grep -q '::warning::tenmoku-server-1.2.3-SHA256SUMS is unsigned' "$srv/log" || fail "a manual unsigned run did not warn: $(cat "$srv/log")"
[ ! -e "$srv/step/dist/tenmoku-server-1.2.3-SHA256SUMS.sig" ] || fail "a manual run with no key left a signature"
ok "the sums step fails a stable or preview tag push with no signing key and signs it with one; a manual run warns and stays unsigned"

# publish's stale-signature guard covers the sums: a rerun with no new .sig over a signed one is
# refused; with one it replaces it.
tag=v1.2.3 FAKE_VIEW_RC=0 FAKE_ASSETS='tenmoku-server-1.2.3-SHA256SUMS
tenmoku-server-1.2.3-SHA256SUMS.sig'
if publish none tenmoku-server-1.2.3-SHA256SUMS; then
	fail "a rerun with no sums signature over a release that has one was not refused"
fi
grep -q 'has tenmoku-server-1.2.3-SHA256SUMS.sig and this run made none' "$t/publish.log" || fail "no reason given: $(cat "$t/publish.log")"
[ ! -s "$t/gh.log" ] || fail "the refused rerun still changed the release: $(cat "$t/gh.log")"
publish none tenmoku-server-1.2.3-SHA256SUMS tenmoku-server-1.2.3-SHA256SUMS.sig || { cat "$t/publish.log"; fail "a signed sums rerun failed"; }
grep -q '^release upload v1.2.3 .*dist/tenmoku-server-1.2.3-SHA256SUMS.sig .*--clobber' "$t/gh.log" || fail "the signed sums rerun: $(cat "$t/gh.log")"
FAKE_ASSETS=''
ok "a rerun with no SHA256SUMS.sig over a signed one is refused; a signed one replaces it"

# No app bundle, installer or Velopack package holds tenmoku-server: the app jobs never build,
# fetch or name it, the packaging scripts never name it, and what they pack has none.
for j in macos-arm64 windows linux-x86_64; do
	job "$j" | grep -n 'tenmoku-server\|download-artifact' && fail "$j names tenmoku-server or downloads an artifact (above): no app package may hold the server"
done
grep -n -e '--workspace' -e 'cargo build --release --locked$' -e 'cargo build --release$' "$wf" && fail "a build above is not of one package"
for f in bundle-macos.sh sign-notarize-macos.sh package-linux.sh package-windows.ps1 velopack-pack.sh velopack-pack.ps1; do
	grep -n 'tenmoku-server' "$here/$f" && fail "$f names tenmoku-server (above): no app package may hold the server"
done
[ -z "$(find "$app" -iname '*tenmoku-server*')" ] || fail "the fixture Tenmoku.app holds tenmoku-server"
grep -q 'tenmoku-server' "$t/linux.list" && fail "the Linux app archive holds tenmoku-server"
grep -q 'tenmoku-server' "$t/vpk.log" && fail "the AppImage pack names tenmoku-server"
ok "no app job, packaging script, bundle, archive or AppImage pack holds tenmoku-server"
echo ok
