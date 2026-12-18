---
task_uid: "01ma3sq63pfb7w1zxekfxvgd5y"
task: "T937"
rev: 1
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "GRAMMAR_LANGUAGES=asm scripts/build-grammar-wasm.sh passes, running fe-syntax wasm_parity every_extension_highlights_its_sample for asm against the regenerated golden"
    required: true
    manual: false
  - id: "C2"
    text: "the golden shows rax, %rbx, EAX, r0, x29, w1 and a0 with the register capture; _start, memcpy, printf and .L1 as operands with label; .text, .globl, .byte, .ascii and section with keyword; mov, jmp and addi with function.builtin"
    required: true
    manual: false
  - id: "C3"
    text: "fe-config test grammar_colour_distinction every_grammar_golden_tells_its_roles_apart passes unchanged"
    required: true
    manual: false
---

# Assembly highlighting: registers recognised by name and coloured, other operands as symbol references, directives apart from instructions (Mac T2573)

## Problem

USER report 12-18 (screenshots of extensions/grammars/asm/test/sample.asm in Yohen): assembly is barely
highlighted beyond instructions and labels.

1. **Registers draw in the text colour.** `(reg) @variable.builtin`, and Yohen and Hakuji give
   `variable.builtin` the text colour, so `rax`, `eax`, `r0`, `x29`, `%rbx` look like plain text.
2. **Every bare word operand is a "register".** tree-sitter-asm parses any word operand as `(reg)`:
   `_start` in `.globl _start` and `jmp _start`, `memcpy` in `bl memcpy`, `.L1` in `jne .L1` all get the
   register capture (see test/sample.asm.golden line 2:8-14). Symbol references and registers can't be
   told apart.
3. **Directives look like instructions.** `.text`, `.globl`, `.byte`, `.ascii`, `section` are `(meta
   kind:)` captured `@function.builtin`, the same yellow as `mov` and `jmp`. Assembler directives and CPU
   instructions should differ.

## Change (extensions/grammars/asm/highlights.scm only, plus its sample and golden)

- **Registers by name.** Capture `(reg)` as a register only when its text is a register, with `#match?`
  (fe-syntax supports it; angular's query uses it):
  - AT&T: any `%`-prefixed word is a register.
  - x86/x86-64: the 8/16/32/64-bit GPRs (`al`..`r15b`, `ax`..`r15w`, `eax`..`r15d`, `rax`..`r15`, `rip`,
    `eip`), segment, `xmm`/`ymm`/`zmm` 0-31, `k0`-`k7`, `st0`-`st7`, `cr`/`dr` regs.
  - ARM: `r0`-`r15`, `sp`, `lr`, `pc`, `fp`, `ip`, `cpsr`, `s`/`d`/`q` regs.
  - AArch64: `x0`-`x30`, `w0`-`w30`, `xzr`, `wzr`, `sp`, `v`/`b`/`h`/`s`/`d`/`q` 0-31.
  - RISC-V: `x0`-`x31`, `zero`, `ra`, `sp`, `gp`, `tp`, `t0`-`t6`, `s0`-`s11`, `a0`-`a7`, `fp`, `f0`-`f31`.
  - Case-insensitive (MASM writes `EAX`).
- **Registers get a colour.** Use a capture from fe-syntax's vocabulary that is NOT the text colour and
  differs from instructions (`function.builtin`), labels, numbers and keywords in Yohen, Hakuji, Tenmoku
  Dark and Tenmoku Light (read their `[syntax]` tables; `type.builtin`, `constant.builtin` and
  `variable.member` are candidates). Say which and why in the header comment. No theme edits.
- **Symbol references.** A `(reg)` that isn't a register is a symbol: capture it `@label`, so `_start`,
  `memcpy` and `.L1` take their definitions' colour.
- **Directives.** `(meta kind:)` becomes `@keyword` (assembler keywords, like `const` and `ptr`); keep
  `(instruction kind:)` as `@function.builtin`.
- Extend the header comment's list of changes from upstream.
- Add a few lines to test/sample.asm covering MASM upper case (`MOV EAX, 1`), RISC-V (`addi a0, a0, 1`,
  `call printf`), and AArch64 `w` registers, then regenerate the golden.

Precedent: 428c91967-style grammar files; regenerate goldens the way the asm card (git log --
extensions/grammars/asm) did.

## Implementation notes

- Registers are `@type.builtin`; the reasons are in highlights.scm's header. No theme edits.
- `.L1` in `jne .L1` is no `(reg)` (the grammar's `reg` is lowercase and dotless) but a bare `(ident)`, so `(ident)` is `@label` too, and `(ident)`s shaped like `v0.4s` are registers.
- `section` parses as `(instruction kind:)`, not `(meta)`; it, `segment`, `global` and `extern` are matched by name as `@keyword`.
- Reused: the existing sample/golden and the wasm_parity and grammar_colour_distinction tests.
