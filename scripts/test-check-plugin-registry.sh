#!/usr/bin/env bash
# Fixture test for scripts/check-plugin-registry.sh: a temporary git repository
# with one plugin, checked with --dry-run, so no cargo build (python3 3.11 or
# later). Prints one line per check and exits non-zero on the first failure.
#
#   scripts/test-check-plugin-registry.sh
set -euo pipefail
export LC_ALL=C

here=$(cd "$(dirname "$0")" && pwd)
check=$here/check-plugin-registry.sh
t=$(mktemp -d)
trap 'rm -rf "$t"' EXIT
# The fixture repository's commits take nothing from the caller's git setup, and
# the caller's base must not reach the check.
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
export GIT_AUTHOR_NAME=test GIT_AUTHOR_EMAIL=test@example.invalid
export GIT_COMMITTER_NAME=test GIT_COMMITTER_EMAIL=test@example.invalid
unset REGATTA_BASE_SHA GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE

fail() {
  echo "FAIL: $*"
  [ -f "$t/log" ] && sed 's/^/  | /' "$t/log"
  exit 1
}
ok() { echo "ok: $*"; }

repo=$t/repo
demo=extensions/plugins/demo

# A plugin directory $1 with the id $2, at the version 1.2.0.
make_plugin() {
  mkdir -p "$1/src" "$1/tests"
  cat >"$1/extension.toml" <<TOML
id = "$2"
name = "Demo"
version = "1.2.0"
license = "MIT"

[engine]
tenmoku = "1.3"

[contributes.plugin]
wasm = "demo.wasm"
capabilities = ["commands"]
TOML
  printf 'listed = true\n' >"$1/registry.toml"
  printf '\0asm\1\0\0\0' >"$1/demo.wasm"
  echo "MIT text" >"$1/LICENSE"
  echo "# Demo" >"$1/README.md"
  echo "// demo" >"$1/src/lib.rs"
  echo "// test" >"$1/tests/demo.rs"
  echo "/target" >"$1/.gitignore"
  echo "cargo build" >"$1/build.zsh"
}

commit() {
  git add -A
  git commit -q --allow-empty -m "$1"
}

mkdir -p "$repo"
cd "$repo"
git init -q -b main
make_plugin "$demo" acme.demo
commit base
base=$(git rev-parse HEAD)

# Starts a case: a branch off the base, with a clean tree.
start() {
  git checkout -q -f -B work "$base"
  git clean -qfdx
}
# Runs the check on the committed case, with the arguments.
run() { "$check" --dry-run "$@" >"$t/log" 2>&1; }
passes() {
  commit "$1"
  run --base "$base" || fail "$1 was refused"
  ok "$1 passes"
}
set_version() {
  sed -i.bak "s/^version = .*/version = \"$1\"/" "$demo/extension.toml"
  rm "$demo/extension.toml.bak"
}
# $1 is the case; the log must hold each of the rest.
refused() {
  local what=$1 want
  shift
  commit "$what"
  run --base "$base" && fail "$what passed"
  for want in "$@"; do
    grep -qF -- "$want" "$t/log" || fail "$what: the refusal doesn't say \"$want\""
  done
  ok "$what fails"
}

start
passes "an unchanged plugin"

start
echo "// changed" >>"$demo/src/lib.rs"
refused "a src change without a version raise" \
  "plugin demo (acme.demo): $demo/src/lib.rs changed" "version 1.2.0 isn't higher (the base's is 1.2.0)"

start
set_version 1.1.9
refused "a lowered version" "plugin demo (acme.demo)" "version 1.1.9 isn't higher (the base's is 1.2.0)"

# A new plugin, so only the build check can refuse it.
start
make_plugin extensions/plugins/other acme.other
sed -i.bak '/^license =/d' extensions/plugins/other/extension.toml
rm extensions/plugins/other/extension.toml.bak
refused "a manifest the build script refuses" \
  "plugin other: its extension.toml has no license" "plugin other: its build or manifest check failed"

start
echo "// changed" >>"$demo/src/lib.rs"
set_version 1.10.0
passes "a raised version"

start
echo "// changed" >>"$demo/tests/demo.rs"
echo "// new" >"$demo/tests/new.rs"
passes "a tests-only change"

start
printf '\0asm\1\0\0\0rebuilt' >"$demo/demo.wasm"
passes "a checked-in-module-only change"

start
echo "# more" >>"$demo/registry.toml"
echo "/dist" >>"$demo/.gitignore"
echo "cargo build --offline" >"$demo/build.zsh"
passes "a change to registry.toml, .gitignore and build.*"

start
mkdir -p "$demo/src/tests"
echo "// not the plugin's tests/" >"$demo/src/tests/it.rs"
refused "a change to a nested tests directory" "$demo/src/tests/it.rs changed"

start
rm "$demo/README.md"
echo "# Demo" >"$demo/README"
refused "a renamed published file" "$demo/README changed"

start
make_plugin extensions/plugins/other acme.other
passes "a new plugin"

start
echo "// changed" >>"$demo/src/lib.rs"
commit "no base"
git branch -q -m main trunk
run || fail "a repository with no base was refused"
git branch -q -m trunk main
grep -q "no base commit" "$t/log" || fail "the skipped version check isn't reported"
ok "no base passes, saying so"

# The base's other sources: REGATTA_BASE_SHA, then the merge-base with main.
start
echo "// changed" >>"$demo/src/lib.rs"
commit "an unraised change"
run && fail "the merge-base with main wasn't used"
grep -q "changed since ${base:0:12}" "$t/log" || fail "the merge-base isn't the base"
REGATTA_BASE_SHA=$(git rev-parse HEAD) run || fail "REGATTA_BASE_SHA didn't come before the merge-base"
REGATTA_BASE_SHA=$(git rev-parse HEAD) run --base "$base" && fail "--base didn't come before REGATTA_BASE_SHA"
ok "the base is --base, else REGATTA_BASE_SHA, else the merge-base with main"

# Semver precedence: a case is the base's version, HEAD's, and whether it passes.
while read -r was now want; do
  start
  set_version "$was"
  commit "at $was"
  from=$(git rev-parse HEAD)
  echo "// changed" >>"$demo/src/lib.rs"
  set_version "$now"
  commit "to $now"
  if run --base "$from"; then got=pass; else got=fail; fi
  [ "$got" = "$want" ] || fail "$was to $now: $got, expected $want"
done <<'EOF'
1.9.0 1.10.0 pass
1.2.0 2.0.0 pass
1.2.0 1.2.1-preview.1 pass
1.2.1-preview.1 1.2.1 pass
1.2.1-preview.2 1.2.1-preview.10 pass
1.2.1-alpha 1.2.1-alpha.1 pass
1.2.1-9 1.2.1-alpha pass
1.2.0 1.2.0-preview.1 fail
1.2.1-preview.10 1.2.1-preview.2 fail
1.2.0 1.2.0+build fail
1.2.0 1.3 fail
1.2 1.2.1 pass
1.2.0 1.2.1-0 pass
1.2.0 1.2.1-0a pass
1.2.1-alpha 1.2.1-alpha.0 pass
1.2.0 1.2.1+001 pass
1.2.0 1.2.1-01 fail
1.2.1-alpha.1 1.2.1-alpha.02 fail
1.2.0 1.2.1-00 fail
1.2.0 01.3.0 fail
EOF
ok "versions compare by semver precedence"
echo "all passed"
