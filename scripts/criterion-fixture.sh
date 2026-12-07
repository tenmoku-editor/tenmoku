# Criterion result fixtures for the bench scripts' tests
# (test-bench-compare.sh, test-bench-budgets.sh): source it.

# criterion_case <criterion-dir> <full_id> <per-iteration ns>...: the case's
# new/benchmark.json and new/sample.json under the dir, its directory named
# as criterion names it, its samples 10 iterations each at those times.
criterion_case() {
  dir="$1/$(echo "$2" | tr ' /' __)/new"
  id=$2
  shift 2
  mkdir -p "$dir"
  printf '{"full_id":"%s","directory_name":"x"}\n' "$id" >"$dir/benchmark.json"
  printf '%s\n' "$@" | jq -s -c '{sampling_mode: "Linear", iters: map(10), times: map(. * 10)}' \
    >"$dir/sample.json"
}
