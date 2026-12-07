# A criterion case's fastest sample, for bench-compare.sh and
# bench-budgets.sh: `include "criterion-fastest";` with `jq -L scripts`.
#
# fastest($benchmark; $sample): from a case's new/benchmark.json and
# new/sample.json, {id: its full_id, ns: its fastest sample's per-iteration
# nanoseconds}. A file lacking its fields, or samples that don't pair up, is
# an error: read as missing, the case would pass.
def fastest($benchmark; $sample):
  ($benchmark.full_id | if type == "string" then . else error("no full_id") end) as $id
  | ($sample
      | if (.times | type) == "array" and (.iters | type) == "array"
          and (.times | length) > 0 and (.times | length) == (.iters | length)
          and all(.times[], .iters[]; type == "number") and all(.iters[]; . > 0)
        then . else error("no samples") end)
  | {id: $id, ns: ([.times, .iters] | transpose | map(.[0] / .[1]) | min)};
