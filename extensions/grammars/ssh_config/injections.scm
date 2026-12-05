; From tree-sitter-ssh-config at 0c35b243392268f48fd096607da192d76c843398,
; https://github.com/tree-sitter-grammars/tree-sitter-ssh-config, path
; queries/injections.scm, license MIT (LICENSE). Unchanged below this header.

((condition
  criteria: "exec"
  argument: (string) @injection.content)
  (#set! injection.language "bash"))

((parameter
  keyword:
    [
      "KnownHostsCommand"
      "LocalCommand"
      "RemoteCommand"
      "ProxyCommand"
    ]
  argument: (string) @injection.content)
  (#set! injection.language "bash"))
