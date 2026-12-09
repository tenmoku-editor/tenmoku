; From tree-sitter-ssh-config at 0c35b243392268f48fd096607da192d76c843398,
; https://github.com/tree-sitter-grammars/tree-sitter-ssh-config, path
; queries/highlights.scm, license MIT (LICENSE). Changes: the wildcards "*"
; and "?" are @string.special rather than @character.special; "Host" and
; "Match" are @keyword, as the other directives are, rather than @module,
; which wore the colour of the host patterns after them (T2118).
; Order kept: the later pattern wins here, as in upstream's nvim-style query.

; Literals

(string) @string

(pattern) @string.regexp

(token) @string.special.symbol

[
  (number)
  (bytes)
  (time)
] @number

[
  (kex)
  (mac)
  (cipher)
  (key_sig)
] @string.special

[
  ; generic
  "yes" "no"
  "ask" "auto"
  "none" "any"
  ; CanonicalizeHostname
  "always"
  ; ChannelTimeout
  "global"
  "agent-connection"
  "direct-tcpip"
  "direct-streamlocal@openssh.com"
  "forwarded-tcpip"
  "forwarded-streamlocal@openssh.com"
  "session"
  "tun-connection"
  "x11-connection"
  ; ControlMaster
  "autoask"
  ; FingerprintHash
  "md5" "sha256"
  ; PubkeyAuthentication
  "unbound" "host-bound"
  ; RequestTTY
  "force"
  ; SessionType
  "subsystem" "default"
  ; ObscureKeystrokeTiming
  "interval"
  ; StrictHostKeyChecking
  "accept-new" "off"
  ; Tunnel
  "point-to-point" "ethernet"
  ; WarnWeakCrypto
  "no-pq-kex"
  (ipqos)
  (verbosity)
  (facility)
  (authentication)
] @constant.builtin

(uri) @markup.link.url

; Keywords

[ "Host" "Match" ] @keyword

(parameter keyword: _ @keyword)

(host_declaration argument: _ @tag)

(match_declaration
  (condition criteria: _ @variable.parameter))

"all" @variable.parameter

; Misc

[
  "SSH_AUTH_SOCK"
  (variable)
] @constant

(comment) @comment

; Punctuation

[ "${" "}" ] @punctuation.special

[ "\"" "," ":" "@" ] @punctuation.delimiter

[ "=" "!" "+" "-" "^" ] @operator

[ "*" "?" ] @string.special
