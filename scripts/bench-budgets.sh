#!/bin/sh
# Checks criterion results against perf-budgets.toml's [bench] budgets.
#
#   scripts/bench-budgets.sh [criterion-dir [budgets-file]]
#
# The criterion dir defaults to target/criterion and the budgets to
# perf-budgets.toml, both at the top of the repository. Every
# <case>/new/sample.json under the dir counts (several rounds' trees
# included), the case named by the full_id in the benchmark.json beside it;
# its time is its fastest sample (sample time over iterations), as
# bench-compare.sh takes it. A `fastest_ms` budget bounds that. `p50_ms` and
# `p99_ms` bound the percentiles.json the keystroke bench writes beside a
# case's sample.json, the lowest across rounds. The bench removes both before
# a case runs and writes percentiles.json only beside a sample.json its run
# wrote, so one with no sample.json beside it is an error; and its
# sample_times are its run's sample.json times, so one that doesn't match
# the sample.json beside it is from another run, and not read.
#
# Prints each budget beside its measured value and exits 1 naming every one
# over, and every percentile budget whose case ran, in any round, with no
# matching percentiles.json beside its sample.json; 2 on bad arguments, no budgets, no results or
# a result that can't be read. A budget whose case wasn't run is listed as
# missing and doesn't fail. Needs jq.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
root=$(dirname "$here")
usage() { echo "usage: $0 [criterion-dir [budgets-file]]" >&2; exit 2; }
[ $# -le 2 ] || usage
results=${1:-$root/target/criterion}
budgets=${2:-$root/perf-budgets.toml}
[ -d "$results" ] || { echo "$0: no such dir: $results" >&2; exit 2; }
[ -f "$budgets" ] || { echo "$0: no such file: $budgets" >&2; exit 2; }

t=$(mktemp -d)
trap 'rm -rf "$t"' EXIT

# The [bench] budgets as rows of id, stat, budget in ms. perf_budgets.rs
# parses the file as TOML and its tests check it; this reads the layout the
# file keeps, one field to a line in [bench."<id>"] tables (indented or not,
# keys bare or quoted), and stops (exit 2) naming any other line, so a
# budget is never skipped unread: an inline or dotted-key table, a
# multi-line value, a number such as 1e3 or 1_000, a field it doesn't know.
awk -v sq="'" '
  function stop(why) {
    printf "bench-budgets.sh: %s:%d: %s: %s\n", FILENAME, FNR, why, $0 >"/dev/stderr"
    exit 2
  }
  function unread() { stop("not read here (keep one field to a line, as perf-budgets.toml does)") }
  # A dotted key path at the front of s, into P[1..NP]; returns the rest of
  # s, or a newline (no line holds one) if s starts with none.
  function path(s) {
    NP = 0
    for (;;) {
      if (match(s, /^[A-Za-z0-9_-]+/)) P[++NP] = substr(s, 1, RLENGTH)
      else if (match(s, /^"[^"\\]*"/) || match(s, "^" sq "[^" sq "]*" sq))
        P[++NP] = substr(s, 2, RLENGTH - 2)
      else return "\n"
      s = substr(s, RLENGTH + 1); sub(/^[ \t]+/, "", s)
      if (s !~ /^\./) return s
      s = substr(s, 2); sub(/^[ \t]+/, "", s)
    }
  }
  {
    line = $0; sub(/\r$/, "", line); sub(/^[ \t]+/, "", line)
    if (line == "" || line ~ /^#/) next
    if (line ~ /^\[/) {
      if (line ~ /^\[\[/) unread()
      s = substr(line, 2); sub(/^[ \t]+/, "", s)
      if (path(s) !~ /^\][ \t]*(#.*)?$/) unread()
      intable = 1
      inbench = P[1] == "bench"
      if (inbench && NP != 2) unread()
      id = P[2]
      next
    }
    rest = path(line)
    if (!intable || rest !~ /^=/) unread()
    value = substr(rest, 2); sub(/^[ \t]+/, "", value)
    if (match(value, /^-?[0-9]+(\.[0-9]+)?/) || match(value, /^"([^"\\]|\\.)*"/) ||
        match(value, "^" sq "[^" sq "]*" sq) || match(value, /^(true|false)/)) {
      v = substr(value, 1, RLENGTH)
      if (substr(value, RLENGTH + 1) !~ /^[ \t]*(#.*)?$/) unread()
    } else unread()
    if (!inbench) next
    if (NP != 1) unread()
    if (P[1] ~ /^(fastest_ms|p50_ms|p99_ms)$/) {
      if (v !~ /^[0-9]/) stop("not a number at or over 0")
      printf "%s\t%s\t%s\n", id, P[1], v
    } else if (P[1] != "bench" && P[1] != "row") stop("no such field")
  }' "$budgets" >"$t/budgets" || exit 2
[ -s "$t/budgets" ] || { echo "$0: no [bench] budgets in $budgets" >&2; exit 2; }

# One {"id", "stat", "ns"} per result: fastest_ms per sample.json
# (criterion-fastest.jq, as bench-compare.sh takes it), and p50_ms and p99_ms
# from the percentiles.json beside it if it's of the same case and run, else
# a {"id", "stat": "unread"} that fails the case's percentile budgets
# whatever other rounds hold. A result that can't be read, lacks a field or
# names another case stops the check (exit 2): taken as missing, its budget
# would pass. So does a percentiles.json with no sample.json beside it: the
# keystroke bench removes both before a case runs, so its run wrote no
# sample.json (criterion's --discard-baseline, or a failed write).
fastest_jq='include "criterion-fastest"; fastest($b[0]; $s[0]) | {id, stat: "fastest_ms", ns}'
percentiles_jq='
  $b[0].full_id as $id
  | $p[0]
  | if .full_id != $id or (.p50_ns | type) != "number" or (.p99_ns | type) != "number"
      or (.sample_times | type) != "array"
      then error("not this case, or no p50_ns, p99_ns or sample_times")
    elif .sample_times != $s[0].times then {id: $id, stat: "unread"}
    else {id: $id, stat: "p50_ms", ns: .p50_ns}, {id: $id, stat: "p99_ms", ns: .p99_ns}
    end'
export here fastest_jq percentiles_jq
# find's own failure (a dir it can't read) stops the check too: the cases
# under it would read as missing.
find "$results" -path '*/new/sample.json' -print0 >"$t/samples" &&
  find "$results" -path '*/new/percentiles.json' -print0 >"$t/percentiles" || {
  echo "$0: couldn't read all of $results" >&2
  exit 2
}
xargs -0 sh -c '
  for p; do
    [ -e "${p%/percentiles.json}/sample.json" ] ||
      { echo "bench-budgets.sh: bad result: $p has no sample.json beside it" >&2; exit 1; }
  done' sh <"$t/percentiles" || exit 2
xargs -0 sh -c '
  for sample; do
    dir=${sample%/sample.json}
    jq -n -c -L "$here" --slurpfile b "$dir/benchmark.json" --slurpfile s "$sample" "$fastest_jq" ||
      { echo "bench-budgets.sh: bad result: $sample" >&2; exit 1; }
    p=$dir/percentiles.json
    if [ -e "$p" ]; then
      jq -n -c --slurpfile b "$dir/benchmark.json" --slurpfile s "$sample" \
        --slurpfile p "$p" "$percentiles_jq" ||
        { echo "bench-budgets.sh: bad result: $p" >&2; exit 1; }
    else
      jq -n -c --slurpfile b "$dir/benchmark.json" '"'"'{id: $b[0].full_id, stat: "unread"}'"'"' ||
        exit 1
    fi
  done' sh <"$t/samples" >"$t/results" || exit 2
[ -s "$t/results" ] || {
  echo "$0: no criterion results (*/new/sample.json) in $results" >&2
  exit 2
}

# Rows of status, measured ms, budget ms, id and stat, in the file's order. A
# percentile budget whose case ran, in any round, without matching
# percentiles is UNREAD, and fails.
jq -n -r --rawfile budgets "$t/budgets" --slurpfile results "$t/results" '
  ($results | map(select(.stat == "unread") | {key: .id, value: true}) | from_entries)
    as $unread
  | ($results | map(select(.stat != "unread")) | group_by([.id, .stat])
    | map({key: (.[0].id + "\t" + .[0].stat), value: (map(.ns) | min / 1e6)})
    | from_entries) as $measured
  | $budgets | split("\n")[] | select(. != "") | split("\t")
  | . as [$id, $stat, $budget]
  | ($budget | tonumber) as $max
  | $measured[$id + "\t" + $stat] as $ms
  | if $stat != "fastest_ms" and $unread[$id] then ["UNREAD", "", $max, $id, $stat]
    elif $ms == null then ["missing", "", $max, $id, $stat]
    elif $ms > $max then ["OVER", $ms, $max, $id, $stat]
    else ["ok", $ms, $max, $id, $stat]
    end
  | @tsv' >"$t/rows"

awk -F '\t' '
  function ms(value) { return value == "" ? "-" : sprintf("%.3f ms", value) }
  BEGIN { printf "%-7s %12s %12s  %s\n", "", "measured", "budget", "case" }
  {
    printf "%-7s %12s %12s  %s %s\n", $1, ms($2), ms($3), $4, $5
    if ($1 == "OVER") over[++n] = $4 " " $5
    if ($1 == "UNREAD") over[++n] = $4 " " $5 " (a round without its percentiles.json)"
  }
  END {
    if (n == 0) { print "\nevery measured case is within its budget"; exit 0 }
    printf "\n%d over budget or unread:\n", n
    for (i = 1; i <= n; i++) print "  " over[i]
    exit 1
  }' "$t/rows"
