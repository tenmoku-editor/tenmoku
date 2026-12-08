#!/bin/sh
# Fixture test for scripts/check-release-version.sh: a temp tree with a copy of the script, a
# Cargo.toml and release notes. Runs with sh on Linux or macOS; prints one line per check and
# exits non-zero on the first failure.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
t=$(mktemp -d)
trap 'rm -rf "$t"' EXIT

fail() {
	echo "FAIL: $*"
	exit 1
}
ok() { echo "ok: $*"; }

mkdir -p "$t/scripts" "$t/release-notes"
cp "$here/check-release-version.sh" "$here/release-version.sh" "$t/scripts/"
check="$t/scripts/check-release-version.sh"

# setup VERSION: Cargo.toml at VERSION, notes for it.
setup() {
	cat >"$t/Cargo.toml" <<EOF
[workspace]
members = []

[workspace.package]
version = "$1"
edition = "2024"
EOF
	rm -f "$t"/release-notes/*.md
	printf '## Fixed\n\n- A thing\n' >"$t/release-notes/$1.md"
}
accepts() {
	sh "$check" "$1" >"$t/log" 2>&1 || { cat "$t/log"; fail "$1 was refused"; }
}
refuses() {
	if sh "$check" "$1" >"$t/log" 2>&1; then
		fail "$1 was accepted"
	fi
}

setup 0.3.0-preview.2
accepts v0.3.0-preview.2
ok "v0.3.0-preview.2 is Cargo's 0.3.0-preview.2 with notes: accepted"
rm "$t/release-notes/0.3.0-preview.2.md"
refuses v0.3.0-preview.2
grep -q 'release-notes/0.3.0-preview.2.md is missing' "$t/log" || fail "no missing-notes message: $(cat "$t/log")"
ok "a preview tag still needs release-notes/<version>.md"
setup 0.3.0-preview.2
refuses v0.3.0-preview.3
refuses v0.3.0
refuses v0.3.0-preview.1
ok "a tag whose version is not Cargo's is refused"

for bad in 0.3.0-preview 0.3.0-preview.01 0.3.0-rc.1 0.3.0-preview. 0.3.0-preview.1.2 0.3.0-preview.x; do
	setup "$bad"
	refuses "v$bad"
done
ok "v0.3.0-preview, v0.3.0-preview.01, v0.3.0-rc.1 and other malformed tags are refused, even when Cargo.toml has them"
for bad in 1-preview.2 0.3-preview.2 0.3.0.4-preview.2 00.3.0-preview.2; do
	setup "$bad"
	refuses "v$bad"
	grep -q 'X\.Y\.Z-preview\.N' "$t/log" || fail "v$bad: the message does not name X.Y.Z-preview.N: $(cat "$t/log")"
	if sh "$check" --notes "$bad" >"$t/log" 2>&1; then
		fail "--notes $bad was accepted"
	fi
	grep -q 'X\.Y\.Z-preview\.N' "$t/log" || fail "--notes $bad: $(cat "$t/log")"
done
ok "a base that is not three numbers without leading zeros is refused, as a tag and by --notes"
for good in 0.4.0-preview.4 0.4.0 10.0.1-preview.12; do
	setup "$good"
	accepts "v$good"
done
ok "v0.4.0-preview.4, v0.4.0 and v10.0.1-preview.12 are accepted"
setup 0.3.0-preview.2
refuses 0.3.0-preview.2
ok "a tag without its v is refused"

setup 0.3.0
accepts v0.3.0
refuses v0.3.0-preview.1
ok "a stable tag is still accepted"
setup 0.3.0-preview.10
accepts v0.3.0-preview.10
ok "a two-digit preview number is accepted"

echo ok
