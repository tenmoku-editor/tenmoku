; From nvim-treesitter at 692b051b09935653befdb8f7ba8afdb640adf17b,
; https://github.com/nvim-treesitter/nvim-treesitter, path runtime/queries/pascal/injections.scm, license Apache-2.0 (LICENSE-APACHE).
; Changes: keeps only the asmBody pattern (inline assembler is asm), adding
; injection.include-children because asmBody is made only of child nodes;
; drops the comment -> comment pattern, which has no first-party grammar here.

((asmBody) @injection.content
  (#set! injection.language "asm")
  (#set! injection.include-children))
