# Fuzzing the grammars and fe-buffer: first runs

Status: **run**. No memory errors or aborts. One **hang**: a TSX incremental
reparse that never finishes and keeps allocating, which in the editor would
pin a core and exhaust memory. Six grammars' incremental reparses disagree
with a fresh parse. All are upstream bugs in tree-sitter or its grammars
and get their own bugfix cards; none is fixed here. Run 2026-10-03. Source
card T12. The native-scanner runs of 2026-11-28 (T2174) are under "Native
scanners" at the end: no memory errors there either, and tree-sitter 0.27.2
fixes the TSX hang (finding 3).

## Setup

- cargo-fuzz 0.13.2, rustc 1.99.0-nightly (2026-07-16), Apple clang 21.0.0,
  M-series Mac with 14 cores.
- `-s address` for the Rust code. `CFLAGS="-fsanitize=address,fuzzer-no-link
  -mllvm -asan-guard-against-version-mismatch=0"` for the grammars' C code and
  tree-sitter's runtime, so ASan and libFuzzer's coverage reach them too.
  Without these flags, syntax_edits sees only the Rust (see fuzz/README.md).
  With them it reached 25–28k coverage edges, against about 2k for
  buffer_edits.
- The grammar versions match the root `Cargo.lock`: tree-sitter 0.27.0,
  tree-sitter-bash 0.25.1, tree-sitter-md 0.5.3, tree-sitter-typescript
  0.23.2, tree-sitter-java 0.23.5, tree-sitter-python 0.25.0,
  tree-sitter-cpp 0.23.4 and the others. Every finding below was reproduced
  against exactly these versions.
- YAML is the vendored `vendor/tree-sitter-yaml` the editor ships. The root
  workspace's `[patch.crates-io]` doesn't reach `fuzz/`, so `fuzz/Cargo.toml`
  repeats it. Runs before 13f6e28 used registry 0.7.2, without the
  vendored scanner fix.
- syntax_edits builds fe-syntax with its `no-query-budget` feature, so
  highlight queries always run to completion, as in fe-syntax's own tests.

## Runs

| Harness | Target | Options | Time | Executions | Coverage (edges / features) | Crashes |
|---|---|---|---|---|---|---|
| final | buffer_edits | default | 601 s | 1,710,874 | 1,993 / 13,234 | 0 |
| first | syntax_edits | default (inputs ≤ 38 bytes) | 601 s | 1,667,645 | 24,581 / 105,147 | 0 |
| first | syntax_edits | `-len_control=0 -max_len=4096` | ~110 s | 274,742 | 25,188 / 111,339 | 1 (stopped) |
| first | syntax_edits | same, plus `-fork=4 -ignore_crashes=1` | 607 s | 1,563,491 | 28,495 / 138,268 | 53 |
| final | syntax_edits | same as above | 604 s | 699,036 | 29,526 / 147,978 | 16, plus 1 out-of-memory |
| final, vendored YAML | syntax_edits | same as above | 614 s | 755,653 | 30,516 / 157,584 | 13, plus 1 out-of-memory |
| final, all 22 languages | syntax_edits | same as above | 605 s | 253,365 | 33,669 / 168,498 | 8 |
| final, all 27 languages | syntax_edits | same as above | 620 s | 378,752 | 40,030 / 199,471 | 8 in its log, 11 artifacts |

The final run was at commit f2ec93a, the vendored-YAML run at 13f6e28, and
the 22-language run at aaa0333, after rebasing onto main's six new grammars
(Ruby, Lua, PHP, C#, Scala, XML, from T19). The 27-language run was at
f1fe5fd, after rebasing again onto T20's five (Swift, Kotlin, SQL,
Dockerfile, Make). The vendored-YAML run found nothing in YAML, and neither
later run found anything in the eleven new grammars.
The 22-language run's rate is lower because the gate's fast stages ran
alongside it. The f2ec93a final run's rate is lower than the first
harness's because highlight queries now run unbudgeted, and inputs reach
4 KB. buffer_edits hasn't changed since its run. None of the runs hit an
ASan report or an abort.

**The first syntax_edits harness had a flawed highlight comparison.**
Outside fe-syntax's own tests, `Syntax::highlights` stops after 2 ms
(`QUERY_BUDGET`). A host query that runs out of time is still cached as
complete, so from outside fe-syntax a cut-short result can't be told from a
whole one. Under load, which included my own triage replays during the fork
run, truncated highlights made 43 of the fork run's 53 crashes. Only 10
reproduced alone: 1 Bash and 9 Markdown. A stopgap that compared 256-byte
chunks with retries was wrong too. It could pass on two equally truncated
results, and its run of chunk queries evicted the incremental injection
layers before they were compared (`Layers` keeps those near the 8 most
recent ranges).

The final harness enables fe-syntax's `no-query-budget` feature, which only
fuzz/ uses, and compares one whole-file highlight per side. It also rechecks
`failed()` after highlighting, since highlighting can panic. Replaying all
53 crash inputs three times with 14 running at once gave the 3 Bash and 27
Markdown failures, every time, and nothing else.

### Every crash, minimized

Every artifact from the fork runs was replayed alone with the final harness.
Of the first fork run's 53, the 10 that reproduce are counted below; the
other 43 were budget truncation. The four final runs' 50 artifacts all
reproduce. Each was minimized with libFuzzer (`-minimize_crash=1`,
3,000 runs), checking that the language and kind of failure held. `tmin`
couldn't shrink the two TSX hangs, so I minimized those with a greedy
character-deletion search, using tree-sitter alone, and hand-encoded them as
fuzz inputs.

To pin each cause down rather than infer it from the symptom, each
minimized input was replayed with tree-sitter alone: the same edits, one
covering `InputEdit` per batch, comparing incremental and fresh parses. All
61 reproduce without fastedit. For Markdown, the replay layers the inline
grammar as fe-syntax does: one layer per `inline` node, over its bytes
minus its named children. Every Markdown case differs that way. 9 contain
NUL or control characters that change the block structure, so they don't
differ when the whole text is parsed as one inline layer. All 61 replay as
listed with the final harness, after each rebase too.

| Regression | Source artifact | Bytes | Reproduces with tree-sitter and |
|---|---|---|---|
| `bash-heredoc-374eec01` | final run, `crash-374eec01…` | 44 → 21 | bash grammar |
| `bash-heredoc-8d746dea` | fork run 1, `crash-8d746dea…` | 64 → 19 | bash grammar |
| `markdown-inline-1e9685c3` | final run, `crash-1e9685c3…` | 202 → 29 | inline grammar, whole text |
| `markdown-inline-22fb92b5` | final run, `crash-22fb92b5…` | 106 → 25 | inline grammar, whole text |
| `markdown-inline-38651f2b` | final run, `crash-38651f2b…` | 206 → 19 | inline grammar, layered ranges only |
| `markdown-inline-46c6a7b2` | final run, `crash-46c6a7b2…` | 141 → 41 | inline grammar, whole text |
| `markdown-inline-5e60dea1` | final run, `crash-5e60dea1…` | 510 → 28 | inline grammar, whole text |
| `markdown-inline-6785c9e3` | final run, `crash-6785c9e3…` | 114 → 85 | inline grammar, whole text |
| `markdown-inline-7dd0cecd` | final run, `crash-7dd0cecd…` | 325 → 34 | inline grammar, whole text |
| `markdown-inline-abde4377` | final run, `crash-abde4377…` | 150 → 26 | inline grammar, whole text |
| `markdown-inline-b90400cd` | final run, `crash-b90400cd…` | 269 → 31 | inline grammar, whole text |
| `markdown-inline-da150089` | final run, `crash-da150089…` | 189 → 30 | inline grammar, layered ranges only |
| `markdown-inline-db6a7920` | final run, `crash-db6a7920…` | 271 → 27 | inline grammar, whole text |
| `markdown-inline-e23f24a5` | final run, `crash-e23f24a5…` | 69 → 21 | inline grammar, whole text |
| `markdown-inline-e2a78be6` | final run, `crash-e2a78be6…` | 127 → 22 | inline grammar, whole text |
| `markdown-inline-1bcf6d3d` | fork run 1, `crash-1bcf6d3d…` | 277 → 33 | inline grammar, whole text |
| `markdown-inline-389dcaa7` | fork run 1, `crash-389dcaa7…` | 131 → 28 | inline grammar, layered ranges only |
| `markdown-inline-4838e049` | fork run 1, `crash-4838e049…` | 156 → 35 | inline grammar, whole text |
| `markdown-inline-strikethrough-incremental` | fork run 1, `crash-4ad4ccc3…` | 44 → 21 | inline grammar, whole text |
| `markdown-inline-53d5ff20` | fork run 1, `crash-53d5ff20…` | 78 → 30 | inline grammar, layered ranges only |
| `markdown-inline-6ac4a4ed` | fork run 1, `crash-6ac4a4ed…` | 160 → 57 | inline grammar, whole text |
| `markdown-inline-ab5bca43` | fork run 1, `crash-ab5bca43…` | 122 → 37 | inline grammar, layered ranges only |
| `markdown-inline-c3ff7a22` | fork run 1, `crash-c3ff7a22…` | 232 → 18 | inline grammar, whole text |
| `markdown-inline-da4aecdb` | fork run 1, `crash-da4aecdb…` | 408 → 41 | inline grammar, whole text |
| `bash-heredoc-0a96463b` | YAML-patched run, `crash-0a96463b…` | 121 → 67 | bash grammar |
| `bash-heredoc-a2a6852d` | YAML-patched run, `crash-a2a6852d…` | 215 → 19 | bash grammar |
| `bash-heredoc-d2f53688` | YAML-patched run, `crash-d2f53688…` | 592 → 32 | bash grammar |
| `cpp-error-recovery-87a5be26` | YAML-patched run, `crash-87a5be26…` | 2303 → 272 | cpp grammar |
| `markdown-inline-504b6c6f` | YAML-patched run, `crash-504b6c6f…` | 282 → 32 | inline grammar, whole text |
| `markdown-inline-69859c09` | YAML-patched run, `crash-69859c09…` | 507 → 31 | inline grammar, whole text |
| `markdown-inline-6aab62f9` | YAML-patched run, `crash-6aab62f9…` | 1068 → 27 | inline grammar, layered ranges only |
| `markdown-inline-76221bfd` | YAML-patched run, `crash-76221bfd…` | 269 → 41 | inline grammar, whole text |
| `markdown-inline-7fc273cb` | YAML-patched run, `crash-7fc273cb…` | 76 → 26 | inline grammar, whole text |
| `markdown-inline-a0275e11` | YAML-patched run, `crash-a0275e11…` | 1076 → 21 | inline grammar, whole text |
| `markdown-inline-b688980c` | YAML-patched run, `crash-b688980c…` | 263 → 20 | inline grammar, whole text |
| `markdown-inline-d3002708` | YAML-patched run, `crash-d3002708…` | 1389 → 32 | inline grammar, whole text |
| `markdown-inline-e08d239f` | YAML-patched run, `crash-e08d239f…` | 338 → 19 | inline grammar, whole text |
| `bash-heredoc-in-test-incremental` | long run, `crash-7227baf7…` | 19 (tmin) | bash grammar |
| `tsx-incremental-parse-hang` | final run, `oom-601f219c…` | 370 → 36 (hand-encoded) | typescript (TSX) grammar, hangs |
| `tsx-incremental-parse-hang-from-empty` | YAML-patched run, `oom-4eeeb7f5…` | 46 (hand-encoded) | typescript (TSX) grammar, hangs |
| `java-error-recovery-incremental` | final run, `crash-414ffe13…` | 450 → 27 | java grammar |
| `python-error-recovery-incremental` | final run, `crash-8b15e3d9…` | 1043 → 145 | python grammar |
| `javascript-comment-placement-919dc7ea` | 22-language run, `crash-919dc7ea…` | 581 → 33 | javascript grammar |
| `markdown-inline-03e6892d` | 22-language run, `crash-03e6892d…` | 244 → 29 | inline grammar, whole text |
| `markdown-inline-1c420011` | 22-language run, `crash-1c420011…` | 1262 → 35 | inline grammar, whole text |
| `markdown-inline-2095a7aa` | 22-language run, `crash-2095a7aa…` | 67 → 48 | inline grammar, layered ranges only |
| `markdown-inline-34a63a1a` | 22-language run, `crash-34a63a1a…` | 1626 → 21 | inline grammar, whole text |
| `markdown-inline-3ff9fc65` | 22-language run, `crash-3ff9fc65…` | 508 → 21 | inline grammar, whole text |
| `markdown-inline-6f131f43` | 22-language run, `crash-6f131f43…` | 273 → 28 | inline grammar, whole text |
| `markdown-inline-87e85f34` | 22-language run, `crash-87e85f34…` | 217 → 45 | inline grammar, layered ranges only |
| `markdown-inline-0a229ec1` | 27-language run, `crash-0a229ec1…` | 1517 → 43 | inline grammar, layered ranges only |
| `markdown-inline-172e910f` | 27-language run, `crash-172e910f…` | 1083 → 25 | inline grammar, whole text |
| `markdown-inline-1e1068b7` | 27-language run, `crash-1e1068b7…` | 234 → 21 | inline grammar, whole text |
| `markdown-inline-4da0a191` | 27-language run, `crash-4da0a191…` | 1257 → 48 | inline grammar, whole text |
| `markdown-inline-81dff7f0` | 27-language run, `crash-81dff7f0…` | 87 → 31 | inline grammar, whole text |
| `markdown-inline-87af5e0e` | 27-language run, `crash-87af5e0e…` | 416 → 31 | inline grammar, whole text |
| `markdown-inline-894ec676` | 27-language run, `crash-894ec676…` | 627 → 43 | inline grammar, whole text |
| `markdown-inline-b6b9fb30` | 27-language run, `crash-b6b9fb30…` | 79 → 26 | inline grammar, whole text |
| `markdown-inline-ce56179d` | 27-language run, `crash-ce56179d…` | 1993 → 38 | inline grammar, whole text |
| `markdown-inline-da067df9` | 27-language run, `crash-da067df9…` | 542 → 32 | inline grammar, whole text |
| `markdown-inline-e3c400e8` | 27-language run, `crash-e3c400e8…` | 508 → 34 | inline grammar, whole text |

Bash, Markdown and Java/Python/C++ regressions each share a cause within each
grammar as far as the evidence goes: the same grammar, the same symptom, and
each reproducing without fastedit. Proving that two inputs hit the same line
of a scanner would need a debugger session per input, which I didn't do.

## Findings

### 1. tree-sitter-bash: a heredoc start inside `[` at end of file

`fuzz/regressions/syntax_edits/bash-heredoc-in-test-incremental`

This reproduces with tree-sitter and tree-sitter-bash alone, without
fastedit or a sanitizer. Not a memory error.

Draft upstream issue (tree-sitter/tree-sitter-bash):

> **Incremental reparse differs from a fresh parse for `[ ab<<EOF` at end of input**
>
> tree-sitter 0.27.0, tree-sitter-bash 0.25.1 (also 0.25.0). Parse `[ ab<<EOF` (no
> trailing newline), then insert `c` at byte 3 (`InputEdit` start 3, old
> end 3, new end 4) and reparse with the old tree:
>
> ```
> before:      (program (ERROR (binary_expression left: (word) right: (word))))
> incremental: (program (test_command (binary_expression left: (word) right: (word)) (MISSING "]")))
> fresh:       (program (ERROR (binary_expression left: (word) right: (word))))
> ```
>
> Any insertion inside either word does it (`[ a<<J` + `x` at 2 or 3). With a
> trailing newline, or with `[[`, `<` or `< J`, both parses agree. The
> heredoc-start state seems to survive into the reused subtree.

Five more Bash regressions (`bash-heredoc-*`) came from later runs. Four
are the same `[ …<<` shape. `bash-heredoc-d2f53688` shows that the `[` isn't
needed: in `.A\u{FFFD}\u{1}\u{FFFD}\u{b}<<\u{FFFD}\u{7}$`, deleting a
trailing U+FFFD gives `(program (ERROR (command …)) (command …))`
incrementally but `(program (command …) (ERROR (heredoc_start)))` fresh.
So the common factor is an unterminated heredoc start at end of input;
the upstream issue should include both.

Impact on fastedit: a half-typed `[ x<<EOF` at the end of a shell file can
highlight differently from a fresh open until a later edit reparses that
part. Highlighting is wrong only cosmetically, and nothing crashes.

Proposed card (bugfix, `fe-syntax`): "Bash: incremental reparse disagrees
with a fresh parse for `[ ab<<EOF` at end of file". File the upstream issue.
Then either pin a grammar release with the fix, or add the minimized input
as an fe-syntax test, `#[ignore]`d until upstream fixes it. Recovering
locally, say by reparsing from scratch whenever the tree has an error near
the edit, would cost every keystroke in a broken file, so it isn't
proposed.

### 2. tree-sitter-md (inline): strikethrough lost on incremental reparse

`fuzz/regressions/syntax_edits/markdown-inline-strikethrough-incremental`

Markdown's block tree matches. The difference is in the injected
`markdown_inline` layer, which fe-syntax keeps and edits between
highlights. It reproduces with the inline grammar alone, so fe-syntax's
layer handling isn't at fault. All 9 Markdown crash inputs fail the same way
(highlights differ, trees equal); every Markdown input was minimized (see the mapping table), and one was
analysed in depth for the upstream draft.

Draft upstream issue (tree-sitter-grammars/tree-sitter-markdown):

> **Inline grammar: incremental reparse drops a strikethrough a fresh parse finds**
>
> tree-sitter 0.27.0, tree-sitter-md 0.5.3, `INLINE_LANGUAGE`. Parse
> `<~<1/1~1`, replace the last byte with `/` (`InputEdit` 7..8 → 7..8), and
> reparse with the old tree:
>
> ```
> before:      (inline (strikethrough (emphasis_delimiter) (emphasis_delimiter)))
> incremental: (inline)
> fresh:       (inline (strikethrough (emphasis_delimiter) (emphasis_delimiter)))
> ```
>
> The opposite also happens: from `<~<<~1`, editing either end so a fresh
> parse finds the strikethrough, the incremental parse still has none.
> Without the leading `<` (`~a~1`, `x~a~1`) both parses agree.

Impact on fastedit: strikethrough highlighting near a `<` can go stale
after an edit, until something forces a fresh parse of that layer.

Proposed card (bugfix, `fe-syntax`): "Markdown inline: incremental reparse
drops strikethrough after `<`". File upstream. Inline layers are small, so a
cheap local fix may exist: parse injected inline layers from scratch rather
than incrementally. Measure that before choosing it.

### 3. tree-sitter (TSX): an incremental reparse that never finishes

`fuzz/regressions/syntax_edits/tsx-incremental-parse-hang` and
`tsx-incremental-parse-hang-from-empty`

The second run found it again from a different starting point: an empty
document, with `(\0[/(\0[/]]]]]]\u{FFFD}#` inserted. The incremental parse
doesn't finish. Neither does a fresh parse of the result: T47 parsed it with
`Parser::parse(text, None)` and no edits, and it was still running after 60 s
in debug and release builds. (An earlier version of this record said a fresh
parse took 11 ms; that doesn't reproduce.) Only the initial text of the other
input, `` x)3,`x ``, parses fresh, in 128 µs.

The first is a 36-byte input, hand-encoded: language `tsx`, text `` x)3,`x ``,
and one batch inserting `x""[[)}` at 0. `cargo fuzz tmin` couldn't shrink
the 370-byte original much, and once it drifted to a different crash. The
original input hit libFuzzer's 2 GB RSS limit. Replayed, it was still in
`ts_parser_parse` at 62 s with 1.15 GB resident. It reproduces in a release
build with tree-sitter and tree-sitter-typescript alone, with no sanitizer.
A run without a limit reached 4.6 GB before I killed it.

Draft upstream issue (tree-sitter/tree-sitter, cc tree-sitter-typescript):

> **Incremental reparse never terminates (memory grows without bound) for a 13-byte TSX edit, and a fresh parse of the result**
>
> tree-sitter 0.27.0, tree-sitter-typescript 0.23.2, `LANGUAGE_TSX`. Parse
> `` x)3,`x ``. Then insert `x""[[)}` at byte 0 (`InputEdit` start 0, old
> end 0, new end 7), and reparse `` x""[[)}x)3,`x `` with the old tree. The
> parse doesn't return. With a progress callback it's still going after 30
> s, and without one its RSS passes 4 GB. A fresh parse of the same text
> (`Parser::parse(text, None)`, no old tree) doesn't return either: it was
> still running after 60 s in debug and release builds. So this isn't an
> incremental-only bug. The initial text `` x)3,`x `` alone parses in 128 µs.
> The same happens with `é` or U+FFFD in place of `x`. Without the leading
> `x` in the insertion, both parses agree at once.

Impact on fastedit: **high**. `fe-gpui/src/view.rs` runs
`ParseJob::run()` on a background thread with no time limit. A TSX
buffer edited into this state pins a core and allocates until the editor
is killed. The foreground `parse_within` path has a budget, so the UI keeps
running until memory runs out.

Proposed cards:

- Bugfix, `fe-syntax` and `fe-gpui`: "Bound background parses so a
  runaway reparse can't hang or exhaust memory". Give `ParseJob::run` a
  cancellation or time cap (tree-sitter's progress callback). On overrun,
  retry once from scratch and then fall back to plain text, as `failed()`
  does. Use the regression input as the test.
- Upstream: file the issue above, then pin or patch once it's fixed.

### 4. tree-sitter error recovery: Java, Python and C++ on garbage input

`fuzz/regressions/syntax_edits/java-error-recovery-incremental`,
`fuzz/regressions/syntax_edits/python-error-recovery-incremental`

Also `cpp-error-recovery-87a5be26`: five edits through U+FFFD and dashes,
after which the incremental and fresh trees nest an ERROR region's
`update_expression`/`unary_expression` chain in a different order. All three
reproduce with tree-sitter alone (tree-sitter-java 0.23.5,
tree-sitter-python 0.25.0, tree-sitter-cpp 0.23.4). Java: start from empty, insert
`@\u{FFFD}g\u{FFFD}g==`, then delete the `@`. The incremental tree has
`name: (identifier)` inside the ERROR node, while the fresh one has a bare
`(identifier)`. Python: three edits over control characters and U+FFFD
leave a differently shaped ERROR region. Only text that is already invalid
is affected, and only inside ERROR nodes. This looks like tree-sitter's core
error recovery reusing subtrees, not either grammar.

Draft upstream issue (tree-sitter/tree-sitter):

> **Incremental reparse labels a field inside an ERROR node that a fresh parse doesn't**
>
> tree-sitter 0.27.0, tree-sitter-java 0.23.5. Parse an empty string, insert
> `@\u{FFFD}g\u{FFFD}g==` and reparse, then delete the leading `@` and
> reparse incrementally. Result: `(program (ERROR (UNEXPECTED 65533)
> (type_identifier) (ERROR (UNEXPECTED 65533)) name: (identifier)))`. A
> fresh parse gives the same tree without the `name:` field. A Python case
> shows the same kind of difference in an ERROR region.

Impact on fastedit: low. Highlighting differs only inside text that's
already a syntax error. Proposed card: none of our own. Add this to the
upstream issue list, and have the fuzz README treat ERROR-only tree
differences as known if they keep recurring.

### 5. tree-sitter (JavaScript): a trailing comment moves on incremental reparse

`fuzz/regressions/syntax_edits/javascript-comment-placement-919dc7ea`

Unlike finding 4, this is on text without errors. tree-sitter 0.27.0 with
tree-sitter-javascript 0.25.0: parse `{\n\n\n\n/\u{1}/,A///\u{1}`, delete
the leading `{\n\n` and reparse incrementally:

```
incremental: (program (expression_statement (sequence_expression (regex …) (identifier))) (comment))
fresh:       (program (expression_statement (sequence_expression (regex …) (identifier)) (comment)))
```

The `//` comment, an extra, ends up outside the statement incrementally and
inside it fresh. Impact on fastedit: low. The comment is highlighted the
same in either place, and only a tree-shape consumer (folding, structural
selection) would see the difference. Proposed card: none of our own. Add it
to the tree-sitter issue alongside finding 4, since reused subtrees and
extras placement are core behaviour.

## Not done

- buffer_edits found nothing. A refused undo or redo never changed the
  text, and with a single origin nothing was refused.
- Fuzzing stays by hand, as the card says. An on-demand CI job like `soak`
  remains an open question for a person to decide.

## Native scanners

Run 2026-11-28, card T2174. `fuzz_targets/native_scanners.rs` runs hostile
text through the eight built-in grammars with a C external scanner that
stay native (`docs/decisions/mmtvcy52fr-native-grammars-as-wasm.md`): css,
javascript, just, lua, rust, toml, typescript and tsx. Each input gets a
fresh parse, up to 8 edits each with an incremental reparse, a walk of the
whole tree and a highlight of the whole text. The highlight compiles only
injected languages from the same eight, so no other grammar's scanner runs.
Nothing is compared, so the only failures are sanitizer reports, aborts,
panics, timeouts and running out of memory.

Result: no memory errors, aborts, panics or out-of-memory in any grammar.
typescript and tsx had 10 timeouts between them over both rounds of runs,
all from one tree-sitter error-recovery loop. It has the same cause as finding 3 and is fixed in
tree-sitter 0.27.2 (finding 7). The gate test's fixed shapes, not the
fuzzer, found a quadratic case in just (finding 6).

### Setup

- The same M-series Mac with 14 cores. The runs went one at a time, each for
  30 minutes with `-fork=4`: 4.0 hours of wall time, 16 worker-hours.
- cargo-fuzz 0.13.2, rustc 1.99.0-nightly (2026-07-07), Apple clang 21.0.0.
- The versions in the root `Cargo.lock`: tree-sitter 0.27.0 (vendored; its
  patch touches only Wasm grammars), tree-sitter-css 0.25.0,
  tree-sitter-javascript 0.25.0, tree-sitter-lua 0.5.0, tree-sitter-rust
  0.24.2, tree-sitter-toml-ng 0.7.0, tree-sitter-typescript 0.23.2 (both
  typescript and tsx), and the vendored tree-sitter-just at upstream
  `5685543`.
- `CFLAGS` as in "Setup" above, plus
  `RUSTFLAGS="-Cllvm-args=-asan-globals=0"`. Without it the macOS link
  fails ("initializer pointer has no target" in the fe-text, fe-buffer and
  fe-syntax rlibs): ASan pads `inventory`'s `__mod_init_func` entries, which
  the linker requires to be bare pointers. The flag drops redzones around
  Rust globals only. Heap and stack checks stay, and the C code is still
  fully instrumented through `CFLAGS`. The other targets use the same
  crates, and fuzz/README.md sets the flag for all of them.
- `NATIVE_SCANNER=<language>`, one run per grammar from
  `fuzz/seeds/native_scanners/<language>/`: the grammar's golden sample and
  2–4 hand-written edge cases (deep template and string nesting, delimiter
  counts at 255, 256 and 257 for the scanners that keep a `uint8_t` count,
  unterminated tokens, line endings). Options:
  `-timeout=10 -rss_limit_mb=2048 -len_control=0 -max_len=4096 -fork=4
  -ignore_crashes=1`.
- Round 1, harness at 92338f188, all eight grammars. The commits after it,
  up to 26fc57253 where the later runs started, change only docs. This
  harness compiled every injected language its highlight asked for, so six
  of these runs also ran grammars outside the set: rustdoc's Markdown
  scanners from Rust doc comments, bash and python from just recipes, c
  from lua, regex from javascript, and through JavaScript's injections
  query, which typescript and tsx share, any language a tagged template or
  comment names. css and toml have no injections query, so their runs
  are unaffected.
- Round 2, harness at fd328b749 (after review round 1), redoing those six.
  The highlight compiles only the eight, and each input asserts that no
  other language is loaded. Same options, each run under `nice -n 10`. The
  Mac was busy with other lanes' gates (load average 40–130), so these
  runs made fewer executions than round 1.

### Runs

| Harness | Target | Options | Time | Executions | Coverage (edges / features) | Crashes |
|---|---|---|---|---|---|---|
| 92338f188 | native_scanners, just | as above | 1,815 s | 1,238,922 | 17,471 / 76,888 | 0 |
| 92338f188 | native_scanners, css | as above | 1,826 s | 1,162,096 | 9,894 / 46,051 | 0 |
| 92338f188 | native_scanners, javascript | as above | 1,804 s | 619,390 | 12,488 / 57,946 | 0 |
| 92338f188 | native_scanners, lua | as above | 1,801 s | 689,262 | 10,330 / 45,581 | 0 |
| 92338f188 | native_scanners, rust | as above | 1,820 s | 536,242 | 14,185 / 67,118 | 0 |
| 92338f188 | native_scanners, toml | as above | 1,819 s | 1,244,734 | 5,831 / 29,764 | 0 |
| 92338f188 | native_scanners, typescript | as above | 1,811 s | 585,175 | 14,472 / 65,032 | 3 in its log, 4 timeout artifacts |
| 92338f188 | native_scanners, tsx | as above | 1,816 s | 543,962 | 12,930 / 58,228 | 1 in its log, 4 timeout artifacts |
| fd328b749 | native_scanners, just | as above, `nice -n 10` | 1,806 s | 968,711 | 11,093 / 39,170 | 0 |
| fd328b749 | native_scanners, javascript | as above, `nice -n 10` | 1,822 s | 373,753 | 11,642 / 48,995 | 0 |
| fd328b749 | native_scanners, lua | as above, `nice -n 10` | 1,804 s | 239,311 | 8,410 / 34,482 | 0 |
| fd328b749 | native_scanners, rust | as above, `nice -n 10` | 1,828 s | 255,734 | 11,696 / 51,017 | 0 |
| fd328b749 | native_scanners, typescript | as above, `nice -n 10` | 1,810 s | 242,668 | 11,356 / 47,286 | 0 |
| fd328b749 | native_scanners, tsx | as above, `nice -n 10` | 1,836 s | 156,965 | 12,693 / 54,929 | 1 in its log, 2 timeout artifacts |

The round 2 rows replace round 1's for those six grammars. Their coverage
is lower mostly because the other grammars' code no longer counts: just
loses bash and python, lua loses c, rust loses rustdoc. Coverage counts the
Rust code too (fe-buffer, fe-syntax, the harness), so it compares between
grammars only roughly.

### Every timeout, minimized

Replayed alone with the fuzz binary, each of round 1's 8 timeout artifacts ran
for 24–95 s and ended with no sanitizer report. No single parse hung. Each
input's parses ran to fe-syntax's caps in `ParseJob::run`: 5 s from scratch,
or 2 s incremental and then 5 s from scratch. An input makes up to nine
parses, so the total passes `-timeout=10`. `cargo fuzz tmin` can't shrink an
input like that: every smaller one with fewer parses stays under the
timeout. Instead:

1. A plain release build of fe-syntax (no sanitizer) replayed each input's
   steps, with each parse stopped at a cap, and saved the text at the first
   parse that hit it. Parsing that text from scratch stalls too, for all 8.
2. A delta-debugging search shrank each text, first by lines and then by
   bytes, keeping it while a fresh parse still ran past 300 ms. Each
   result kept below still ran past a 20–30 s cap.
3. Each full and minimized text was replayed with tree-sitter alone, from
   crates.io with no fastedit patch and no sanitizer. On 0.27.0 all 16
   stall. On 0.27.2 all 16 parse in 1.4 ms or less.

The four typescript inputs all shrink to the same shape, `[`, one more
character, 20 newlines and `}`, so one is kept. The two tsx artifacts
`0f803633…` and `86520177…` shrink to the same text.

Round 2's tsx run had one timeout in its log and left two artifacts,
`timeout-08d654c0…` and `timeout-86a35b84…`. Each stalls at an
incremental reparse, the third and the eighth step. They went through the
same three steps: both texts, full and minimized, stall on stock 0.27.0 and
parse in 1.6 ms or less on 0.27.2, and in 1.7 ms or less on 0.27.0 with
only the hunk from finding 7.

| Regression | Source artifact | Bytes | Text |
|---|---|---|---|
| `typescript-29f06efe…` | `timeout-76256e57…`, also `43cf955a…`, `5e59e6fe…`, `6ce925df…` | 2,080 → 23 | `[t`, 20 newlines, `}` |
| `tsx-7b8f2d12…` | `timeout-0f803633…`, also `86520177…` | 2,757 → 17 | `<>{M[m>},[t)s])w;` |
| `tsx-6b06a6a8…` | `timeout-3f2e3306…` | 1,386 → 30 | `(y=<c<<a b={<d>>e</c>}e M''n'o` |
| `tsx-896eadc4…` | `timeout-ec3112b7…` | 3,759 → 29 | ``return(<n c=<><';x 1}/>;`` newline ``${`}`` |
| `tsx-1064e225…` | round 2, `timeout-08d654c0…` | 976 → 12 | `<[u>t:N~T',` and a newline |
| `tsx-c5acc2c0…` | round 2, `timeout-86a35b84…` | 494 → 20 | `<s h="""={g=(]=('l';` |

`hostile_inputs_end_in_every_native_scanner` replays each one as the
target runs an input, walk and highlight included. Until tree-sitter takes
the fix, each runs to the 5 s cap and ends as plain text, which the test
allows: a parse must end within 10 s, with a tree or giving up.

### 6. tree-sitter-just: unclosed interpolations on one line are quadratic

The gate test's nesting shape found it, not the fuzzer. A recipe line
`\techo ` followed by n copies of `{{(` and then n copies of `)}}`, parsed
fresh in a release build:

| n | Bytes | Parse |
|---|---|---|
| 1,000 | 6 KB | 25 ms |
| 2,000 | 12 KB | 94 ms |
| 4,000 | 24 KB | 358 ms |
| 8,000 | 48 KB | 1.44 s |
| 10,000 | 60 KB | 2.24 s |

Each doubling costs four times as much, on stock tree-sitter 0.27.0 and
0.27.2 alike. With a line continuation (`\` and a newline) after each `{{(`
it's linear: 15 ms for 64 KB. The cause, from reading the scanner rather
than stepping through it: in its `TEXT` branch (`src/scanner.c:290–307`),
each `{{` makes the scanner read ahead to the next `}}` or the end of the
line, so every `{{` on a long line rereads the rest of that line. In a
debug build the 10,000-deep shape took over 7 s, so the gate test nests
`(` inside one `{{` instead, which is linear.

Impact on fastedit: low. It needs tens of KB on one line. Even at 60 KB it
stays under the 5 s cap in release, and past the cap the file shows as
plain text.

Draft upstream issue (casey/tree-sitter-just):

> **Parse time is quadratic in the number of `{{` on one line**
>
> tree-sitter 0.27.0 (also 0.27.2), tree-sitter-just at 5685543. Take a
> recipe `a:` whose body line is `\techo ` followed by n copies of `{{(` and
> then n copies of `)}}`. A fresh parse in a release build takes 25 ms at
> n = 1,000, 94 ms at 2,000, 358 ms at 4,000 and 1.44 s at 8,000 (48 KB):
> four times as long for each doubling. With `\` and a newline after each
> `{{(` it's linear (15 ms for 64 KB). The external scanner's `TEXT` branch
> reads ahead from each `{{` to the next `}}` or the end of the line
> (`src/scanner.c` around line 297), so each `{{` on a long line rescans the
> rest of it.

Proposed card: none of our own. File the issue upstream, and re-pin the
vendored grammar once it's fixed.

### 7. tree-sitter error recovery: typescript and tsx loop forever (finding 3's cause, fixed upstream)

`fuzz/regressions/native_scanners/typescript-29f06efe…` and the five
`tsx-…` files

`[t`, 20 newlines and `}` (23 bytes) never finishes parsing as typescript or
tsx. With 19 newlines it parses in 0.1 ms. Spaces in place of the newlines,
or `]` or `)` in place of `}`, parse at once, and so does javascript. The
loop allocates as it goes: about 34 MB/s for typescript and 17 MB/s for tsx
in a release build, so 90–170 MB by the time fe-syntax's 5 s cap stops
it. A release-build parse of the full typescript text was still going at
60 s.

tree-sitter fixed this in
[`a6c9edf`](https://github.com/tree-sitter/tree-sitter/commit/a6c9edf5387f833263c0a2c818a6cdf966fb1c3e)
(PR [#5998](https://github.com/tree-sitter/tree-sitter/pull/5998), "check
shifted stack versions during error recovery"), released in 0.27.2 on
2026-11-07. During error recovery, removing a stack version shifts the
next one into its slot, and the reduce loop skipped it, which "can allow
the parser to continually re-enter error recovery without advancing the
input". Stock 0.27.0 with only that three-line hunk applied parses all 16
texts in 1.2 ms or less. Finding 3's two TSX inputs have the same cause:
`` x""[[)}x)3,`x `` and `(\0[/(\0[/]]]]]]\u{FFFD}#` stall on 0.27.0 and parse
in 2.2 ms and 0.3 ms on 0.27.2, and in 0.8 ms and 0.1 ms with only the hunk.

Impact on fastedit: medium. Since finding 3, `ParseJob::run` caps each
parse. A TS or TSX buffer whose text reaches one of these shapes, which
takes only an unclosed `[`, a run of blank lines and a `}`, costs 5–7 s of
one core and up to about 170 MB. The buffer then shows as plain text
for good, since `needs_parse()` is false once `failed()` is set.

Upstream issue: none to draft, since it's fixed upstream.

Proposed card (bugfix, `vendor/tree-sitter`): "Take tree-sitter 0.27.2's
error-recovery fix". Rebase the vendored crate onto 0.27.2, whose patch
touches only Wasm grammars. That also brings the other 0.27.1 and 0.27.2
fixes, among them the external scanner's column tracking and the query
cursor's progress callback. If a rebase is too big for now, cherry-pick the
`ts_parser__reduce` hunk as a marked `fastedit patch`. Either way, the six
native_scanners regressions and finding 3's two then parse in milliseconds,
and the gate test goes back to about 1.5 s (see below).

### Gate test

`crates/fe-syntax/tests/native_scanner_inputs.rs`:

- `hostile_inputs_end_in_every_native_scanner` runs in the gate. Per
  grammar, on its own thread: 300 fixed-seed mutations of the seeds, and
  three shapes, 10,000-deep nesting closed and left open and a 1 MiB line.
  Each case gets up to 8 edits. Each regression replays alongside, on a
  thread of its own, with the target's walk and highlight. No thread is
  joined: the test waits up to 60 s for them all and then fails, naming
  whatever is still running, so a scanner stuck in C can't hold it up
  (`a_stuck_job_fails_at_the_limit` checks that). It also asserts that no
  grammar outside the eight was loaded. It took 5.14 s in the `ci` nextest
  profile on this Mac. The regressions set that time: each runs to the 5 s
  cap until tree-sitter takes the fix. Before they were added it took
  1.46–1.51 s.
- `native_scanner_inputs_long` is `#[ignore]`d: `NATIVE_SCANNER_CASES`
  mutated cases (default 100,000), spread over the eight grammars.
