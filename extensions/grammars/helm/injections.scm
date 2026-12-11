; From nvim-treesitter's runtime/queries/helm/injections.scm at
; 692b051b09935653befdb8f7ba8afdb640adf17b
; (https://github.com/nvim-treesitter/nvim-treesitter), Apache-2.0 licence
; (text in LICENSE-APACHE). Takes only its first pattern: the text between
; actions is YAML, combined. A block's body text is that block's own child,
; so each `if`, `range` or `with` body is its own YAML layer. Dropped: its
; `; inherits: gotmpl` line and the regex,
; fromYaml and fromJson string-argument injections, which need `#offset!`
; (not supported here) to leave out the string's quotes.

((text) @injection.content
 (#set! injection.language "yaml")
 (#set! injection.combined))
