# shellcheck shell=sh
# The update feed's private key and signature, for scripts/velopack-pack.sh and
# scripts/build-tenmoku-server.sh. Source it after defining die MESSAGE.
#
# The key is TENMOKU_UPDATE_PRIVATE_KEY (base64) or TENMOKU_UPDATE_PRIVATE_KEY_FILE (a file
# holding it); its public half is TENMOKU_UPDATE_PUBLIC_KEY. Call take_private_key before
# running anything else, then private_key_source, then sign_feed.

# Moves both key variables out of the environment into private_key and private_key_file, so
# only the signer ever sees the key.
take_private_key() {
	private_key=${TENMOKU_UPDATE_PRIVATE_KEY:-}
	private_key_file=${TENMOKU_UPDATE_PRIVATE_KEY_FILE:-}
	unset TENMOKU_UPDATE_PRIVATE_KEY TENMOKU_UPDATE_PRIVATE_KEY_FILE
}

# Sets key_from to the variable take_private_key found the key in, or to nothing without one.
# Dies when both were set or the key file can't be read.
private_key_source() {
	if [ -n "$private_key" ] && [ -n "$private_key_file" ]; then
		die "set TENMOKU_UPDATE_PRIVATE_KEY or TENMOKU_UPDATE_PRIVATE_KEY_FILE, not both"
	elif [ -n "$private_key" ]; then
		key_from="TENMOKU_UPDATE_PRIVATE_KEY"
	elif [ -n "$private_key_file" ]; then
		key_from="TENMOKU_UPDATE_PRIVATE_KEY_FILE"
		[ -r "$private_key_file" ] || die "cannot read TENMOKU_UPDATE_PRIVATE_KEY_FILE: $private_key_file"
	else
		key_from=""
	fi
}

# sign_feed SIGNER FILE: has SIGNER (sign_update_feed) write FILE.sig, the key on its stdin
# only, and checks the public half it reports is TENMOKU_UPDATE_PUBLIC_KEY. On any failure it
# leaves no FILE.sig and dies.
sign_feed() {
	rm -f "$2.sig"
	if [ "$key_from" = TENMOKU_UPDATE_PRIVATE_KEY ]; then
		# printf is a builtin: the key reaches the signer's stdin and no argv.
		signed=$(printf '%s' "$private_key" | "$1" sign "$2") || { rm -f "$2.sig"; die "signing $2 failed"; }
	else
		signed=$("$1" sign "$2" <"$private_key_file") || { rm -f "$2.sig"; die "signing $2 failed"; }
	fi
	if [ "$signed" != "$TENMOKU_UPDATE_PUBLIC_KEY" ]; then
		rm -f "$2.sig"
		die "the private key's public half is not TENMOKU_UPDATE_PUBLIC_KEY; no signature written"
	fi
	[ -s "$2.sig" ] || { rm -f "$2.sig"; die "the signer wrote no $2.sig"; }
}
