#!/usr/bin/env bash
# Fixture test for the source forms of scripts/build-grammar-wasm.sh that
# fetch an archive: the npm tarball form, against a file:// registry. No
# network, no compiler.
#
#   scripts/test-build-grammar-wasm.sh
#
# Prints one line per check and exits non-zero on the first failure.
set -euo pipefail
export LC_ALL=C

here=$(cd "$(dirname "$0")" && pwd)
t=$(mktemp -d)
trap 'rm -rf "$t"' EXIT

fail() {
  echo "FAIL: $*"
  exit 1
}
ok() { echo "ok: $*"; }

# A package tarball, as npm makes them: one top-level package/.
mkdir -p "$t/pkg/package/vba/src"
echo '#define LANGUAGE_VERSION 15' >"$t/pkg/package/vba/src/parser.c"
mkdir -p "$t/registry/tree-sitter-fake/-"
tgz=$t/registry/tree-sitter-fake/-/tree-sitter-fake-1.0.0.tgz
tar -czf "$tgz" -C "$t/pkg" package
if command -v sha256sum >/dev/null 2>&1; then
  hash=$(sha256sum "$tgz" | cut -d ' ' -f 1)
else
  hash=$(shasum -a 256 "$tgz" | cut -d ' ' -f 1)
fi

# The script's functions, with its directories pointed at the fixture.
BUILD_GRAMMAR_WASM_FUNCTIONS_ONLY=1
# shellcheck source=build-grammar-wasm.sh
. "$here/build-grammar-wasm.sh"
unset BUILD_GRAMMAR_WASM_FUNCTIONS_ONLY
grammars=$t/grammars
fetched=$t/src
NPM_REGISTRY_URL=file://$t/registry
mkdir -p "$grammars/fake" "$fetched"

source=$grammars/fake/grammar-source.toml
write_source() {
  cat >"$source" <<TOML
registry = "npm"
package = "tree-sitter-fake"
version = "1.0.0"
sha256 = "$1"
src = "vba/src"
grammar = "vba"
TOML
}

write_source "$hash"
found=$(source_dir fake 2>"$t/err") || fail "source_dir: $(cat "$t/err")"
[ "$(sed -n 1p <<<"$found")" = "$fetched/npm/tree-sitter-fake-1.0.0/vba/src" ] ||
  fail "src is $(sed -n 1p <<<"$found")"
[ -f "$(sed -n 1p <<<"$found")/parser.c" ] || fail "no parser.c in the unpacked package"
[ "$(sed -n 2p <<<"$found")" = "npm tree-sitter-fake 1.0.0" ] || fail "from is $(sed -n 2p <<<"$found")"
ok "an npm package unpacks and names its source"

# A complete unpack is reused: the registry can go away.
rm -rf "$t/registry"
source_dir fake >/dev/null 2>&1 || fail "the unpacked package wasn't reused"
ok "an unpacked package is reused"

# A wrong hash is refused, and nothing is left behind.
rm -rf "$fetched/npm"
mkdir -p "$t/registry/tree-sitter-fake/-"
tar -czf "$tgz" -C "$t/pkg" package
write_source "$(printf '0%.0s' {1..64})"
if (source_dir fake) >"$t/out" 2>&1; then fail "a wrong SHA-256 was accepted"; fi
grep -q "doesn't have its SHA-256" "$t/out" || fail "wrong message: $(cat "$t/out")"
[ ! -e "$fetched/npm/tree-sitter-fake-1.0.0" ] || fail "a refused package was kept"
ok "a wrong SHA-256 is refused"

# An unknown registry is refused.
write_source "$hash"
sed 's/"npm"/"pypi"/' "$source" >"$source.new"
mv "$source.new" "$source"
if (source_dir fake) >"$t/out" 2>&1; then fail "registry pypi was accepted"; fi
grep -q 'isn.t "crates.io" or "npm"' "$t/out" || fail "wrong message: $(cat "$t/out")"
ok "an unknown registry is refused"
