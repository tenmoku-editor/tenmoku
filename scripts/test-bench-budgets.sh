#!/bin/sh
# Fixture test for bench-budgets.sh: a case whose fastest sample, over all
# rounds, is over its fastest_ms budget fails and is named, as is a keystroke
# case over its p99_ms, or run with no current percentiles.json; cases under
# budget pass, and a budget whose case wasn't run is listed but passes. Every
# budget in a layout TOML allows is read, or the check stops naming the line.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
t=$(mktemp -d)
trap 'rm -rf "$t"' EXIT

# shellcheck source=criterion-fixture.sh
. "$here/criterion-fixture.sh"
# case_ <round> <full_id> <per-iteration ns>...: a criterion case dir whose
# samples ran 10 iterations each at those times.
case_() {
  root="$t/criterion/$1"
  shift
  criterion_case "$root" "$@"
}
# percentiles <round> <full_id> <p50 ns> <p99 ns>: what the keystroke bench
# writes beside a case's sample.json, naming its run by that file's times.
percentiles() {
  dir="$t/criterion/$1/$(echo "$2" | tr ' /' __)/new"
  printf '{"full_id":"%s","samples":600,"p50_ns":%s,"p99_ns":%s,"sample_times":%s}\n' \
    "$2" "$3" "$4" "$(jq -c .times "$dir/sample.json")" >"$dir/percentiles.json"
}

cat >"$t/budgets.toml" <<'EOF'
# Not a bench budget.
[perf."startup.warm.file_shown_ms"]
max = 240
row = "PERF.md § Startup"

[bench."finder/query 1 chars"]
bench = "fe-project/finder"
fastest_ms = 2.4
row = "PERF.md § Finder"

[bench."search 10k files/common literal, capped"]
bench = "fe-project/search"
fastest_ms = 13   # a comment
row = "PERF.md § Project search"

[bench."keystroke/type/small"]
bench = "fe-gpui/keystroke"
p50_ms = 0.4
p99_ms = 0.56
row = "PERF.md § Typing latency"

[bench."tree/open 100k-file root"]
bench = "fe-project/tree"
fastest_ms = 0.23
row = "PERF.md § Project tree"
EOF

# Under budget: 2.0 ms at best over two rounds (one slow), 12 ms, and the
# keystroke's percentiles. The tree case isn't run.
case_ r1 "finder/query 1 chars" 2100000 2500000
case_ r2 "finder/query 1 chars" 2000000 9000000
case_ r1 "search 10k files/common literal, capped" 12000000
case_ r1 "keystroke/type/small" 350000
percentiles r1 "keystroke/type/small" 340000 470000
# A criterion "base" dir from a previous run: not a result, ignored.
mkdir -p "$t/criterion/r1/finder_query_1_chars/base"
echo '{"iters":[1],"times":[100000000]}' >"$t/criterion/r1/finder_query_1_chars/base/sample.json"

fail() { echo "FAIL: $1"; cat "$t/out"; exit 1; }
check() { "$here/bench-budgets.sh" "$@" >"$t/out" 2>&1; }

check "$t/criterion" "$t/budgets.toml" || fail "cases under budget failed"
grep -q '^ok .*2\.000 ms .*finder/query 1 chars fastest_ms$' "$t/out" ||
  fail "the finder case isn't its fastest sample, ok"
grep -q '^ok .*keystroke/type/small p99_ms$' "$t/out" || fail "the keystroke p99 isn't ok"
grep -q '^missing .*tree/open 100k-file root fastest_ms$' "$t/out" ||
  fail "a case that wasn't run isn't listed as missing"
grep -q 'startup' "$t/out" && fail "a [perf] budget was checked"

# Over: the search case's fastest sample, and the keystroke p99 in a second
# round, which is lower than the first round's but still over.
case_ r2 "search 10k files/common literal, capped" 14000000
rm -rf "$t/criterion/r1/search_10k_files_common_literal,_capped"
percentiles r1 "keystroke/type/small" 340000 700000
case_ r2 "keystroke/type/small" 340000
percentiles r2 "keystroke/type/small" 330000 600000
if check "$t/criterion" "$t/budgets.toml"; then fail "cases over budget passed"; fi
grep -q '^OVER .*14\.000 ms .*common literal, capped fastest_ms$' "$t/out" ||
  fail "the search case isn't marked over"
grep -q '^OVER .*0\.600 ms .*keystroke/type/small p99_ms$' "$t/out" ||
  fail "the keystroke p99 isn't marked over at its lowest round"
grep -q '^ok .*keystroke/type/small p50_ms$' "$t/out" || fail "the keystroke p50 isn't ok"
[ "$(grep -c '^OVER' "$t/out")" -eq 2 ] || fail "a case other than the two is marked over"
grep -q '^2 over budget or unread:$' "$t/out" || fail "the count isn't printed"
grep -q '^  search 10k files/common literal, capped fastest_ms$' "$t/out" ||
  fail "the search case isn't named at the end"
grep -q '^  keystroke/type/small p99_ms$' "$t/out" || fail "the keystroke case isn't named at the end"

# A keystroke case run in any round without the percentiles.json of that
# run beside its sample.json fails named, whatever the other rounds hold:
# none, or one from a run before (its sample_times another run's, though
# its mtime is the same as the sample.json's). Its percentile budgets would
# otherwise read as missing, or as the other round's, and pass.
cp -Rp "$t/criterion" "$t/before-unread"
small="$t/criterion/r1/keystroke_type_small/new"
rm -rf "$t/criterion/r2/keystroke_type_small"
percentiles r1 "keystroke/type/small" 340000 470000
cp -Rp "$t/criterion" "$t/one-round"
# stale <round>: the case's percentiles, then another run's sample.json.
stale() {
  percentiles "$1" "keystroke/type/small" 340000 470000
  case_ "$1" "keystroke/type/small" 360000
  dir="$t/criterion/$1/keystroke_type_small/new"
  touch -r "$dir/sample.json" "$dir/percentiles.json"
}
for kind in none stale valid-and-none valid-and-stale; do
  rm -rf "$t/criterion"
  cp -Rp "$t/one-round" "$t/criterion"
  case $kind in
    none) rm "$small/percentiles.json" ;;
    stale) stale r1 ;;
    valid-and-none) case_ r2 "keystroke/type/small" 340000 ;;
    valid-and-stale)
      case_ r2 "keystroke/type/small" 340000
      stale r2
      ;;
  esac
  if check "$t/criterion" "$t/budgets.toml"; then fail "a case with $kind percentiles passed"; fi
  grep -q '^UNREAD .*keystroke/type/small p99_ms$' "$t/out" ||
    fail "the case with $kind percentiles isn't marked unread"
  grep -q '^  keystroke/type/small p50_ms (a round without its percentiles.json)$' "$t/out" ||
    fail "the case with $kind percentiles isn't named at the end"
done
# Two rounds, each with its own run's percentiles, are read (the search
# case is still over from above).
rm -rf "$t/criterion"
cp -Rp "$t/one-round" "$t/criterion"
case_ r2 "keystroke/type/small" 340000
percentiles r2 "keystroke/type/small" 330000 460000
check "$t/criterion" "$t/budgets.toml" || true
grep -q '^UNREAD' "$t/out" && fail "two rounds with their percentiles are unread"
grep -q '^ok .*0\.460 ms .*keystroke/type/small p99_ms$' "$t/out" ||
  fail "two rounds' p99 isn't the lower"
rm -rf "$t/criterion"
mv "$t/before-unread" "$t/criterion"

# A broken result beside valid ones fails rather than reading as missing:
# a sample.json that isn't JSON, one with no samples, one with no
# benchmark.json, a percentiles.json without its p99, one naming another
# case, and one with no sample.json beside it (its run wrote none, as with
# criterion's --discard-baseline: the bench removes both before a case).
cp -Rp "$t/criterion" "$t/good"
broken() {
  rm -rf "$t/criterion"
  cp -Rp "$t/good" "$t/criterion"
  case_ r3 "tree/open 100k-file root" 200000
  dir="$t/criterion/r3/tree_open_100k-file_root/new"
  case $1 in
    not-json) echo '{"iters": [10], "times":' >"$dir/sample.json" ;;
    no-samples) echo '{"iters": [], "times": []}' >"$dir/sample.json" ;;
    no-id) rm "$dir/benchmark.json" ;;
    no-p99) printf '{"full_id":"keystroke/type/small","p50_ns":1,"sample_times":[1]}\n' \
      >"$t/criterion/r1/keystroke_type_small/new/percentiles.json" ;;
    empty) : >"$t/criterion/r1/keystroke_type_small/new/percentiles.json" ;;
    other-case) printf '{"full_id":"keystroke/type/10k-rust","p50_ns":1,"p99_ns":2,"sample_times":[3500000]}\n' \
      >"$t/criterion/r1/keystroke_type_small/new/percentiles.json" ;;
    no-sample) rm "$t/criterion/r1/keystroke_type_small/new/sample.json" ;;
  esac
  set +e
  check "$t/criterion" "$t/budgets.toml"
  status=$?
  set -e
  [ "$status" -eq 2 ] || fail "a broken result ($1) exited $status, not 2"
  grep -q 'bad result' "$t/out" || fail "a broken result ($1) isn't named"
}
for kind in not-json no-samples no-id no-p99 empty other-case no-sample; do broken "$kind"; done
rm -rf "$t/criterion"
cp -Rp "$t/good" "$t/criterion"

# A dir find can't read beside valid results fails too (root reads it
# anyway, so not checked as root).
if [ "$(id -u)" -ne 0 ]; then
  case_ r4 "tree/open 100k-file root" 200000
  chmod 000 "$t/criterion/r4"
  set +e
  check "$t/criterion" "$t/budgets.toml"
  status=$?
  set -e
  chmod 755 "$t/criterion/r4"
  [ "$status" -eq 2 ] || fail "an unreadable dir exited $status, not 2"
  grep -q "couldn't read all of" "$t/out" || fail "an unreadable dir isn't said"
  rm -rf "$t/criterion/r4"
fi

if check "$t/empty" "$t/budgets.toml"; then fail "a missing dir was accepted"; fi
mkdir "$t/empty"
if check "$t/empty" "$t/budgets.toml"; then fail "no results were accepted"; fi
if check "$t/criterion" "$t/none.toml"; then fail "a missing budgets file was accepted"; fi
printf '[perf."x"]\nmax = 1\n' >"$t/perf-only.toml"
if check "$t/criterion" "$t/perf-only.toml"; then fail "a file with no bench budgets was accepted"; fi
if check a b c; then fail "three arguments were accepted"; fi

# Layouts TOML allows are read as the Rust parser reads them: indented
# tables and fields, spaces in a header, quoted keys, no spaces around =.
# The indented case over budget fails, named.
rm -rf "$t/criterion"
case_ r1 "finder/query 1 chars" 2000000
case_ r1 "search 10k files/common literal, capped" 14000000
case_ r1 "keystroke/type/small" 350000
percentiles r1 "keystroke/type/small" 340000 470000
tab=$(printf '\t')
cat >"$t/layout.toml" <<EOF
[bench."finder/query 1 chars"]
bench = "fe-project/finder"
fastest_ms = 2.4
row = "PERF.md § Finder"

  [bench."search 10k files/common literal, capped"]  # indented
  bench = "fe-project/search"
${tab}fastest_ms = 13
  row = "PERF.md § Project search"

[ bench . 'keystroke/type/small' ]
'bench' = "fe-gpui/keystroke"
"p50_ms" = 0.4
p99_ms=0.56
row = 'PERF.md § Typing latency'
EOF
if check "$t/criterion" "$t/layout.toml"; then fail "an indented case over budget passed"; fi
grep -q '^OVER .*14\.000 ms .*common literal, capped fastest_ms$' "$t/out" ||
  fail "the indented case isn't marked over"
grep -q '^  search 10k files/common literal, capped fastest_ms$' "$t/out" ||
  fail "the indented case isn't named at the end"
grep -q '^ok .*finder/query 1 chars fastest_ms$' "$t/out" || fail "the finder case isn't ok"
grep -q '^ok .*keystroke/type/small p50_ms$' "$t/out" || fail "the quoted p50 isn't read"
grep -q '^ok .*keystroke/type/small p99_ms$' "$t/out" || fail "the p99 with no spaces isn't read"

# Any other layout stops the check (exit 2) naming its line, rather than
# reading as no budget beside one that is read.
rejected() {
  {
    printf '[bench."finder/query 1 chars"]\nbench = "fe-project/finder"\n'
    printf 'fastest_ms = 2.4\nrow = "PERF.md § Finder"\n\n%s\n' "$2"
  } >"$t/rejected.toml"
  set +e
  check "$t/criterion" "$t/rejected.toml"
  status=$?
  set -e
  [ "$status" -eq 2 ] || fail "$1 exited $status, not 2"
  grep -q 'rejected\.toml:[0-9][0-9]*: ' "$t/out" || fail "$1 isn't named by its line"
}
search='"search 10k files/common literal, capped"'
rejected "an inline table" "[bench]
$search = { bench = \"fe-project/search\", fastest_ms = 13, row = \"PERF.md\" }"
rejected "a dotted key in [bench]" "[bench]
$search.fastest_ms = 13"
rejected "a dotted key at the top" "bench.$search.fastest_ms = 13"
rejected "a dotted field" "[bench.$search]
budget.fastest_ms = 13"
rejected "a subtable" "[bench.$search.more]
fastest_ms = 13"
rejected "an array of tables" "[[bench]]
fastest_ms = 13"
rejected "an exponent" "[bench.$search]
fastest_ms = 1.3e1"
rejected "underscores" "[bench.$search]
fastest_ms = 1_3"
rejected "a multi-line string" "[bench.$search]
row = \"\"\"
PERF.md
\"\"\"
fastest_ms = 13"
rejected "a field it doesn't know" "[bench.$search]
max = 13"
rejected "a negative budget" "[bench.$search]
fastest_ms = -13"

# The shipped budgets file: every bench budget is read.
"$here/bench-budgets.sh" "$t/criterion" >"$t/out" 2>&1 || true
shipped=$(grep -c -E '^\[bench\."' "$here/../perf-budgets.toml")
stats=$(grep -c -E '^(fastest_ms|p50_ms|p99_ms) *=' "$here/../perf-budgets.toml")
[ "$stats" -ge "$shipped" ] || fail "a shipped bench budget has no stat"
rows=$(grep -c -E '^(ok|OVER|missing) ' "$t/out")
[ "$rows" -eq "$stats" ] || fail "read $rows of the shipped file's $stats bench budgets"
echo ok
