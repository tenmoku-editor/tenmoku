# The release version rule, sourced (not run) by check-release-version.sh, bundle-macos.sh and
# draft-release-notes.sh.

# is_version V: V is X.Y.Z or X.Y.Z-preview.N, each of X, Y, Z and N a number without a leading
# zero.
is_version() {
	base=${1%%-preview.*}
	case "$base" in
	*[!0-9.]* | *.*.*.*) return 1 ;;
	*.*.*) ;;
	*) return 1 ;;
	esac
	rest=${base#*.}
	for part in "${base%%.*}" "${rest%%.*}" "${rest#*.}"; do
		case "$part" in
		"" | 0?*) return 1 ;;
		esac
	done
	[ "$base" != "$1" ] || return 0
	n=${1#*-preview.}
	case "$n" in
	"" | *[!0-9]* | 0?*) return 1 ;;
	esac
}
