#!/bin/sh
# Fails on a `uses:` in the workflows that sign or publish (release.yml, grammars.yml) that is not
# an action pinned to a full 40-hex commit SHA: a tag can be moved by the action's owner, into a
# job whose output is then signed. Usage: check-workflows.sh [WORKFLOW...]
set -eu
if [ $# -eq 0 ]; then
	root=$(cd "$(dirname "$0")/.." && pwd)
	set -- "$root/.github/workflows/release.yml" "$root/.github/workflows/grammars.yml"
fi
status=0
for wf in "$@"; do
	[ -r "$wf" ] || { echo "check-workflows: cannot read $wf" >&2; exit 1; }
	# Every line naming `uses`, in block or flow style, quoted or not, must be the one pinned
	# form; comment lines aside.
	awk -v wf="$wf" '
		/^[ \t]*#/ { next }
		/(^|[ \t{,"\047])uses["\047]?[ \t]*:/ {
			line = $0
			if (sub(/^[ \t]*(-[ \t]+)?uses:[ \t]+[A-Za-z0-9_.-]+\/[A-Za-z0-9_.\/-]+@/, "", line)) {
				sub(/([ \t]+#.*)?[ \t\r]*$/, "", line)
				if (length(line) == 40 && line !~ /[^0-9a-f]/) next
			}
			printf "check-workflows: %s:%d: not pinned to a 40-hex commit SHA: %s\n", wf, NR, $0
			bad = 1
		}
		END { exit bad }
	' "$wf" >&2 || status=1
done
exit "$status"
