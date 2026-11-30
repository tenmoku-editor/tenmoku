#!/bin/sh
# Runs a command against a throwaway sshd on 127.0.0.1, for the real-ssh end-to-end test
# (crates/fe-remote-client/tests/real_sshd.rs; docs/decisions/j8wvgszah0-remote-development.md
# § 1 and § 4). Nothing of the user's ~/.ssh is read or written, and no root is needed.
#
#   scripts/ci-sshd.sh cargo nextest run -p fe-remote-client -E 'binary(real_sshd)'
#
# Everything it makes lives in one temporary directory, removed on exit along with the sshd:
#
#   - an ed25519 host key and an ed25519 user key, both generated here;
#   - authorized_keys holding that user key, and a known_hosts entry for the host key, so the
#     client verifies the host strictly and a key of the user's is never offered;
#   - sshd listening on a free loopback port, as this user;
#   - an `ssh` wrapper that adds `-F <the generated config>`. The client passes a fixed option
#     list (D § 1) and cannot be told about a port or an identity, and real ssh reads its config
#     from the passwd home rather than $HOME, so a wrapper early on PATH is the only seam. The
#     ssh and sshd that run are the system's.
#
# What it exports for the command it runs:
#
#   TENMOKU_SSHD_E2E         the destination: an alias in the generated ssh config
#   TENMOKU_SSHD_E2E_SSH     the directory holding the ssh wrapper, to put first on PATH
#   TENMOKU_SSHD_E2E_CACHE   a writable directory for the host-side caches: each test makes its
#                            own XDG_CACHE_HOME under it, so tests install independently
#   TENMOKU_SSHD_E2E_SERVER  a tenmoku-server built from this checkout; built here if unset
#
# A tenmoku-server from another checkout is refused by the handshake's strict build match
# (D § 2.5), so the server must come from this tree.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/.." && pwd)

die() {
	echo "ci-sshd: $*" >&2
	exit 1
}

[ $# -gt 0 ] || die "give the command to run (see the comments at the top)"

for tool in ssh ssh-keygen python3; do
	command -v "$tool" >/dev/null 2>&1 || die "$tool isn't installed"
done
sshd=${TENMOKU_SSHD_E2E_SSHD:-}
if [ -z "$sshd" ]; then
	for candidate in /usr/sbin/sshd /usr/local/sbin/sshd "$(command -v sshd 2>/dev/null || true)"; do
		[ -x "$candidate" ] && sshd=$candidate && break
	done
fi
[ -n "$sshd" ] || die "no sshd found; set TENMOKU_SSHD_E2E_SSHD to its path"

server=${TENMOKU_SSHD_E2E_SERVER:-}
if [ -z "$server" ]; then
	# The handshake's strict build match means the server must be this checkout's, so building
	# it here is the safe default. --locked, as every build in CI is.
	(cd "$root" && cargo build --locked -p tenmoku-server --bin tenmoku-server) ||
		die "building tenmoku-server failed"
	server=${CARGO_TARGET_DIR:-$root/target}/debug/tenmoku-server
fi
[ -f "$server" ] && [ -x "$server" ] || die "no executable tenmoku-server at $server"

dir=$(mktemp -d)
sshd_pid=""
cleanup() {
	status=$?
	[ -z "$sshd_pid" ] || kill "$sshd_pid" 2>/dev/null || true
	[ -z "$sshd_pid" ] || wait "$sshd_pid" 2>/dev/null || true
	# A server the test installed leaves a daemon holding its session for the grace
	# (tenmoku_server::GRACE, 10 minutes), long after this run. Its binary is under this
	# temp directory, so the pattern can match nothing else on the machine.
	if command -v pkill >/dev/null 2>&1; then
		pkill -f "$dir/cache/" 2>/dev/null || true
	fi
	rm -rf "$dir"
	exit $status
}
trap cleanup EXIT HUP INT TERM

mkdir -p "$dir/bin" "$dir/cache"
ssh-keygen -q -t ed25519 -f "$dir/host_key" -N '' -C tenmoku-e2e-host
ssh-keygen -q -t ed25519 -f "$dir/user_key" -N '' -C tenmoku-e2e-user
cp "$dir/user_key.pub" "$dir/authorized_keys"
chmod 600 "$dir/authorized_keys"

# A port the kernel has just given out, so two runs on one machine don't collide. There is a
# window between the probe and sshd's bind; a taken port fails the run rather than hanging.
port=$(python3 -I -c 'import socket
s = socket.socket()
s.bind(("127.0.0.1", 0))
print(s.getsockname()[1])
s.close()')

cat >"$dir/sshd_config" <<CONFIG
Port $port
ListenAddress 127.0.0.1
HostKey $dir/host_key
AuthorizedKeysFile $dir/authorized_keys
PidFile $dir/sshd.pid
# The keys and their directory are the temp dir's, not a home sshd would vouch for.
StrictModes no
UsePAM no
PasswordAuthentication no
KbdInteractiveAuthentication no
PermitUserEnvironment no
# The install goes under the cache the client passes, never the real ~/.cache (D § 4).
AcceptEnv XDG_CACHE_HOME
LogLevel VERBOSE
CONFIG

printf '[127.0.0.1]:%s %s' "$port" "$(cat "$dir/host_key.pub")" >"$dir/known_hosts"

cat >"$dir/ssh_config" <<CONFIG
Host tenmoku-e2e
	HostName 127.0.0.1
	Port $port
	User $(id -un)
	IdentityFile $dir/user_key
	IdentitiesOnly yes
	UserKnownHostsFile $dir/known_hosts
	StrictHostKeyChecking yes
	# Forwarded from the ssh the test runs, so each test installs under its own cache.
	SendEnv XDG_CACHE_HOME
CONFIG

printf '#!/bin/sh\nexec %s -F %s "$@"\n' "$(command -v ssh)" "$dir/ssh_config" >"$dir/bin/ssh"
chmod 755 "$dir/bin/ssh"

"$sshd" -f "$dir/sshd_config" -D -e >"$dir/sshd.log" 2>&1 &
sshd_pid=$!
# Up to 10 s for the listener, polled: a daemon that never binds must fail the run with its log
# rather than let the first connect time out.
waited=0
until grep -q 'Server listening' "$dir/sshd.log" 2>/dev/null; do
	kill -0 "$sshd_pid" 2>/dev/null || die "sshd exited: $(cat "$dir/sshd.log")"
	waited=$((waited + 1))
	[ "$waited" -lt 100 ] || die "sshd didn't listen on 127.0.0.1:$port: $(cat "$dir/sshd.log")"
	sleep 0.1
done

echo "ci-sshd: sshd on 127.0.0.1:$port, server $server"
TENMOKU_SSHD_E2E=tenmoku-e2e \
	TENMOKU_SSHD_E2E_SSH="$dir/bin" \
	TENMOKU_SSHD_E2E_CACHE="$dir/cache" \
	TENMOKU_SSHD_E2E_SERVER="$server" \
	"$@"
