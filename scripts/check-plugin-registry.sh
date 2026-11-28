#!/usr/bin/env bash
# The gate's plugins stage: catches, before it merges, a first-party plugin
# change that would block the registry publish or reach no user
# (docs/release/plugin-registry.md, "Releasing a new version").
#
#   scripts/check-plugin-registry.sh [--base <rev>] [--dry-run]
#
# It checks the repository it's run in.
#
# 1. Build: runs scripts/build-plugin-registry.sh on extensions/plugins against
#    a stub index, so every listed plugin passes the publish's manifest checks
#    and wasm32-wasip2 build (the working tree's files). The rustup target is
#    added if it's missing. --dry-run is passed on: no cargo, no rustup.
# 2. Version: a listed plugin (its directory holds a registry.toml) whose
#    published files differ between the base and HEAD must have a higher
#    extension.toml version, by semver precedence. Not published, so not
#    counted: tests/**, registry.toml, .gitignore, build.* and the checked-in
#    module the manifest's `wasm` names. A plugin with no extension.toml at the
#    base is new and passes. The base is --base, else REGATTA_BASE_SHA, else
#    `git merge-base HEAD main`, as in scripts/ci-test-affected.sh; with none,
#    this part is skipped.
#
# Both parts run, and it exits non-zero if either fails. Self-test:
# scripts/test-check-plugin-registry.sh.
set -euo pipefail
export LC_ALL=C

say() { echo "check-plugin-registry: $*" >&2; }
die() {
  say "$*"
  exit 1
}

usage="usage: $0 [--base <rev>] [--dry-run]"
base=
dry_run=
while [ $# -gt 0 ]; do
  case $1 in
  --base)
    [ $# -ge 2 ] && [ -n "$2" ] || die "$1 needs a value ($usage)"
    base=$2
    shift 2
    ;;
  --dry-run)
    dry_run=1
    shift
    ;;
  *) die "unknown argument $1 ($usage)" ;;
  esac
done

here=$(cd "$(dirname "$0")" && pwd)
root=$(git rev-parse --show-toplevel 2>/dev/null) || die "not in a git repository"
# rustup reads rust-toolchain.toml from here.
cd "$root"
command -v python3 >/dev/null || die "python3 is required"
plugins_dir=extensions/plugins
t=$(mktemp -d)
trap 'rm -rf "$t"' EXIT
failed=

# The version check, first: it takes no build.
base=${base:-${REGATTA_BASE_SHA:-}}
if [ -z "$base" ]; then
  base=$(git merge-base HEAD main 2>/dev/null) || base=
fi
if [ -z "$base" ] || ! base_sha=$(git rev-parse --verify --quiet "$base^{commit}"); then
  say "no base commit (--base, REGATTA_BASE_SHA or the merge-base with main: '$base'): skipping the version check"
else
  python3 -I - "$base_sha" "$plugins_dir" <<'PY' || failed=1
import re, subprocess, sys, tomllib

base, plugins_dir = sys.argv[1], sys.argv[2]
# A number has no leading zero, in the core or as a prerelease identifier; build
# metadata may have one.
NUMBER = r"(?:0|[1-9][0-9]*)"
PRE = rf"(?:{NUMBER}|[0-9]*[A-Za-z-][0-9A-Za-z-]*)"
SEMVER = re.compile(
    rf"({NUMBER})\.({NUMBER})\.({NUMBER})"
    rf"(?:-({PRE}(?:\.{PRE})*))?"
    r"(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?"
)


def say(message):
    print(f"check-plugin-registry: {message}", file=sys.stderr)


def git(*args):
    return subprocess.run(
        ["git", "-c", "core.quotePath=false", *args], check=True, capture_output=True
    ).stdout


def paths(*args):
    return [p.decode(errors="replace") for p in git(*args).split(b"\0") if p]


def manifest(rev, path):
    return tomllib.loads(git("show", f"{rev}:{path}").decode())


def precedence(version):
    """A sort key by semver precedence (build metadata ignored), or None."""
    m = SEMVER.fullmatch(version) if isinstance(version, str) else None
    if not m:
        return None
    core = tuple(int(n) for n in m.group(1, 2, 3))
    if m.group(4) is None:
        return core, 1, ()
    # Numeric identifiers compare as numbers, and below the others.
    pre = tuple((0, int(i), "") if i.isdigit() else (1, 0, i) for i in m.group(4).split("."))
    return core, 0, pre


at_base = set(paths("ls-tree", "-r", "-z", "--name-only", base, "--", plugins_dir))
at_head = paths("ls-tree", "-r", "-z", "--name-only", "HEAD", "--", plugins_dir)
listed = sorted(
    p.split("/")[-2] for p in at_head
    if p.endswith("/registry.toml") and p.count("/") == plugins_dir.count("/") + 2
)
failed = False
for name in listed:
    d = f"{plugins_dir}/{name}"
    path = f"{d}/extension.toml"
    # A new plugin has no version to raise; one with no manifest at HEAD fails
    # the build check.
    if path not in at_base or path not in at_head:
        continue
    changed = paths("diff", "--name-only", "--no-renames", "-z", base, "HEAD", "--", d)
    if not changed:
        continue
    try:
        new = manifest("HEAD", path)
        plugin = new.get("contributes", {}).get("plugin", {})
        wasm = plugin.get("wasm") if isinstance(plugin, dict) else None
        unpublished = {"registry.toml", ".gitignore", wasm}
        published = [
            f for f in changed
            if (rel := f[len(d) + 1:]) not in unpublished
            and not rel.startswith("tests/")
            and not ("/" not in rel and rel.startswith("build."))
        ]
    except (UnicodeDecodeError, tomllib.TOMLDecodeError) as error:
        say(f"plugin {name}: can't read {path}: {error}")
        failed = True
        continue
    if not published:
        continue
    try:
        was = manifest(base, path).get("version")
    except (UnicodeDecodeError, tomllib.TOMLDecodeError):
        was = None
    pid, version = new.get("id", "no id"), new.get("version")
    new_key, old_key = precedence(version), precedence(was)
    # A base version that isn't semver is mended by any version that is.
    if new_key is not None and (old_key is None or new_key > old_key):
        continue
    why = "isn't a semver version" if new_key is None else "isn't higher"
    say(f"plugin {name} ({pid}): {published[0]} changed since {base[:12]}, but its version "
        f"{version} {why} (the base's is {was}): raise version in {path}")
    failed = True
sys.exit(1 if failed else 0)
PY
fi

# The build check: the publish's own build and manifest checks.
if [ -z "$dry_run" ] && command -v rustup >/dev/null; then
  installed=$(rustup target list --installed) || die "rustup target list failed"
  grep -qx wasm32-wasip2 <<<"$installed" || rustup target add wasm32-wasip2 ||
    die "couldn't add the wasm32-wasip2 target"
fi
mkdir "$t/out"
printf '{\n  "schema": 1,\n  "serial": 0,\n  "url_template": "u/{tag}/{file}",\n  "packs": {},\n  "languages": {}\n}\n' >"$t/out/index.json"
if ! "$here/build-plugin-registry.sh" --plugins-dir "$plugins_dir" --out "$t/out" \
  ${dry_run:+--dry-run} >"$t/built"; then
  failed=1
  # The script builds the listed directories in this order and prints one
  # `plugin <id> ...` line for each that passes, so the next one is the failure.
  # A cargo failure's own message doesn't say which plugin it was.
  passed=$(grep -c '^plugin ' "$t/built" || true)
  listed=()
  for d in "$plugins_dir"/*/ "$plugins_dir"/.[!.]*/; do
    [ -f "${d}registry.toml" ] && listed+=("$(basename "$d")")
  done
  culprit=$(printf '%s\n' ${listed[@]+"${listed[@]}"} | sort | sed -n "$((passed + 1))p")
  if [ -n "$culprit" ]; then
    say "plugin $culprit: its build or manifest check failed (above)"
  else
    say "the plugin registry build failed (above)"
  fi
fi
cat "$t/built"

[ -z "$failed" ] || exit 1
say "ok"
