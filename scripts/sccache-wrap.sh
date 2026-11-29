#!/usr/bin/env bash
# RUSTC_WRAPPER set by ci-env.sh. sccache folds every CARGO_* variable in rustc's environment
# into its cache key, and rgt gives each lane and snapshot its own CARGO_TARGET_DIR, so with
# plain sccache nothing ever hits across them (measured: 0 Rust hits on a second build into a
# different target dir). Drop it for the compile; cargo has already resolved it by then.
# Runs under bash, not sh: dash (Linux /bin/sh) drops env vars whose names are not shell
# identifiers (CARGO_BIN_EXE_<bin-with-hyphen>), which rustc needs for env!().
unset CARGO_TARGET_DIR
# Under Regatta's pipeline marks, a missing server is started here without them, never by the
# client below. The server outlives the gate that starts it (SCCACHE_IDLE_TIMEOUT=0), and Regatta
# counts a live marked process as that run's leftover, which it cannot signal on macOS: the run
# would keep its host pipeline slot for as long as the server lives. Only the server loses the
# marks. Without marks, the client starts the server as usual.
if [ -n "${!REGATTA_PIPELINE_*}" ]; then
	# TCP only: a second start unlinks a live server's SCCACHE_SERVER_UDS socket, so concurrent
	# compiles could not start one safely.
	unset SCCACHE_SERVER_UDS
	listening() { (exec 3<>"/dev/tcp/127.0.0.1/${SCCACHE_SERVER_PORT:-4226}") 2>/dev/null; }
	if ! listening; then
		# Concurrent starts are safe: one binds the port, the others fail with "Address in use".
		# Not the caller's stdio: cargo reads the wrapper's output, and some probes feed rustc stdin.
		(
			unset "${!REGATTA_PIPELINE_@}"
			exec sccache --start-server </dev/null >/dev/null 2>&1
		)
		# Still none (a failed or very slow start): compile uncached, as the client would start a
		# marked server.
		listening || exec "$@"
	fi
fi
exec sccache "$@"
