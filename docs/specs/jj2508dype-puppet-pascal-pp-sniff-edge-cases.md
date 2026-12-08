---
task_uid: "01m96fmk0j0r1156jj2508dype"
task: "T2380"
rev: 2
type: "bugfix"
complexity: "m"
criteria:
  - id: "C1"
    text: "Regression test pp_file_sniff edge_cases_pick_the_written_language (crates/fe-syntax/tests/pp_file_sniff.rs) covers every row of the Report table, fails at base and passes with the fix."
    required: true
    manual: false
  - id: "C2"
    text: "Every existing pp_file_sniff test passes, and the Pascal brace comment after code expects PASCAL again."
    required: true
    manual: false
  - id: "C3"
    text: "pp_file_sniff.rs and m_file_missing_grammar.rs share one fe-syntax test support module for the lock, the manifest-directory lookup and the stand-in registration; neither keeps a private copy."
    required: true
    manual: false
---

# Puppet/Pascal .pp sniff edge cases: comment contents, Pascal char codes and backslashes, brace blocks and chained collectors pick the wrong language or unsure; share the copied fe-syntax test helpers (T2282 F1 F3 F6 F7 F8 F9)

## Report

Follow-up on T2282 (Puppet grammar; approved over open findings by a person on 12-06). Its `.pp`
content sniff (crates/fe-syntax/src/sniff.rs) picks the wrong language, or answers unsure, on these
inputs. Each line is a whole `.pp` file and the language it should get:

| Input | Should be | Is now |
|---|---|---|
| `{ header } include foo` | Puppet | Pascal (F1) |
| `File {\n owner => 'root',\n}\n` | Puppet | unsure (F1) |
| `WriteLn('C:\'); x := 1;` | Pascal | unsure (F3) |
| `WriteLn('C:\');\nend.` | Pascal | unsure (F3) |
| `(* don't *)\ninclude foo\n` | Puppet | Pascal (F6) |
| `/* (* */\nbegin\n` | Pascal | unsure (F6) |
| `(* # *)` followed by Pascal code | Pascal | unsure (F6) |
| `WriteLn(#13); x := 1;` and `WriteLn(#$0D); x := 1;` | Pascal | unsure (F7) |
| `File['/tmp/x'] -> Service <\| \|>` (and the `<<\| \|>>` exported form) | Puppet | unsure (F8) |

T2282 also restored a Pascal brace comment after code to UNSURE in its tests (F1); restore PASCAL.

## Fix

The reviewer's diagnosis (T2282 r3): two independent lexers each read the other's comment
contents, so `'`, `{`, `#` and `\` inside one reading's comment or string change the other's state.
Classify each character once with a single tokenizer, so text already recognized as a comment or
string never opens a string or comment, nor gives evidence, in the other reading. Recognize
collectors anywhere in a code expression, not only as the first token. Keep Pascal `#13`/`#$0D`
character codes and Pascal's non-escaping backslash from masking the Pascal code after them.

Anything still ambiguous after that may answer unsure: list it under `## Known limits` with an
example rather than adding another heuristic.

F9 (low): crates/fe-syntax/tests/pp_file_sniff.rs:194 copies the lock, the manifest-directory
lookup and the JSON stand-in registration from crates/fe-syntax/tests/m_file_missing_grammar.rs:22,27,43.
Move them to one fe-syntax test support module, with the withdrawn language names as a parameter,
and use it from both files.

## Implementation notes

- The two lexers (`PuppetLexer`, `PascalLexer`) and the `PascalOverlay` in
  crates/fe-syntax/src/sniff.rs are replaced by one tokenizer, `PpLexer`.
  Each character is code, a string or a comment for both languages, and the
  tokenizer notes the weak (comment) signals as it reads. Its rules:
  - A `#` after code on its line starts Pascal character codes when it's a
    run of `#` then digits or `#$` then hex digits, followed by `)`, `;`,
    `,`, `+`, `]`, `'` or the line's end. Any other `#` is a comment to the
    line's end. Only a `#` then whitespace, `@`, `=`, `-` or the line's end
    is a weak Puppet signal (review r1 F3).
  - A `{` (not `{$`) opens a Puppet block when the code before it on its
    line ends with one of: a name other than a Pascal block word (`begin`,
    `end`, `then`, `do`, `of`, `repeat`, `try`, `finally`, `except`, `var`,
    `const`, `type`), a string or regex, `)`, `]`, `:`, `=`, `>` or `|`.
    Anywhere else it opens a Pascal comment. That comment is a weak Pascal
    signal once closed, except after `(`, `,` or `[`, where it could be a
    Puppet hash.
  - The whole text read uses Puppet's `\` escapes, unless they leave a `'`
    string open at the end while Pascal's literal `\` doesn't. A Puppet
    string that runs on to a later line closes, so it keeps the escapes
    (review r1 F2). An earlier version decided this line by line.
- Collectors are found anywhere in a line's code, so strings and comments
  are excluded (`has_collector`).
- Review r1 F1: both backward word scans use `trim_end_matches`, so a
  multibyte space before `File {` or `File <|` no longer cuts a character.
- Review r1 regressions are in the PUPPET, PASCAL and UNSURE tables, so
  they run across the registration matrix:
  - escaped quotes in multi-line strings (both ways);
  - numbered and hex-looking `#` comments;
  - a `#13` at a line's start;
  - U+2003 indentation.
- In `pp_file_sniff.rs`, `"WriteLn('hi'); { note\ninclude foo\n}\n"` moved
  from UNSURE back to PASCAL. `"WriteLn({ <| } 'x');\n"` stays UNSURE: a
  `{` after `(` gives no evidence. Its comment now says why.
- The regression test `edge_cases_pick_the_written_language` checks every
  Report row with neither grammar loaded, with each one alone, with both
  loaded in either order, and through `sniff_refuses`.
- New shared module: crates/fe-syntax/tests/support/mod.rs, with `lock`,
  `manifest_dir`, `grammar_file` (reads a grammar's sample) and
  `registered(withdrawn, languages)`. Both pp_file_sniff.rs and
  m_file_missing_grammar.rs use it.
- Follow-up: three more test files outside this card's scope still keep
  their own copies of the lock and the stand-in registration. They could
  move to the same module:
  - crates/fe-syntax/tests/m_file_sniff.rs:111,118
  - crates/fe-syntax/tests/m_file_sniff_lexing.rs:79,84
  - crates/fe-syntax/tests/file_mappings.rs:17,28
- `cargo test -p fe-syntax --lib` fails
  `runtime::tests::only_registered_grammars_are_counted` at base as well. It
  races a global grammar count against other lib tests registering in the
  same process, and it passes alone and under nextest.

## Known limits

Still ambiguous after the single tokenizer. These are also listed on
`language_name_for_pp_file`:

- A `{` after `(`, `,` or `[` is a comment that gives no evidence either
  way, so a Puppet hash there hides its body.
  `create_resources('file', {\n  '/tmp/x' => {},\n})\n` is unsure.
- A `{` after a name that isn't a Pascal block word opens a Puppet block, so
  a Pascal comment in that position is read as code.
  `end else {\ninclude foo\n}\n` is Puppet.
- A `{` at the start of a line is a Pascal comment, so a Puppet class whose
  `{` is on the next line is Pascal: `class foo\n{\n  include bar\n}\n`.
- A `#` then a digit with nothing before it on its line is a comment for
  both languages. A line of Pascal character codes there gives no evidence:
  `#13 x := 1\n` is unsure.
- After code, a `#` then a digit followed by `)`, `;`, `,`, `+`, `]`, `'` or
  the line's end is Pascal code. So `foo() #1, x := 1\n` is Pascal.
