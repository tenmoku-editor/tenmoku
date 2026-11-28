---
task_uid: "01m8fmyrmeehytpxtez6j12azb"
task: "T420"
rev: 2
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "The review sapy13 F5 examples (a % MATLAB comment with a ; before a /*, and a C comment ending */; before a statement) pick matlab and objc respectively, and C modulo before a C comment (int r = a % b; /* …) still picks objc; tested in crates/fe-syntax/tests/m_file_sniff_lexing.rs"
    required: true
    manual: false
  - id: "C2"
    text: "A single quote inside a double-quoted C string (printf(\"it's %d\", x);) opens no MATLAB char array, and the file still picks objc; MATLAB '' and \"\" escapes keep their current picks; tested in crates/fe-syntax/tests/m_file_sniff_lexing.rs"
    required: true
    manual: false
  - id: "C3"
    text: "A C character literal inside fprintf's first argument, the stream expression (fprintf(c == '%' ? stdout : stderr, \"%c\", c); and fprintf(streams['%'], \"%d\", n);), is not read as a MATLAB format, and the file picks objc; a single-quoted format that is the whole first argument (fprintf('%d\\\\n', 3)) still picks matlab (T2136 review cj28h4 F11); tested in crates/fe-syntax/tests/m_file_sniff_lexing.rs"
    required: true
    manual: false
  - id: "C4"
    text: "A C escaped-apostrophe character literal ('\\'') in a later fprintf argument is not read as a MATLAB doubled quote, so fprintf(stderr, \"%c\", '\\''); // 100% and the /* 100% */ form pick objc (T2136 review bgkncv F12); tested in crates/fe-syntax/tests/m_file_sniff_lexing.rs"
    required: true
    manual: false
  - id: "C5"
    text: "MATLAB's command form of clear with options (clear -regexp ^tmp;\\nx = 1;\\n, and clear -except a b) counts as a MATLAB marker, while clear used as a call or an assignment target (clear(x), clear = 3) still does not, and such a file picks matlab when both grammars are registered (T2136 review 46ae03 F13); tested in crates/fe-syntax/tests/m_file_sniff_lexing.rs"
    required: true
    manual: false
  - id: "C6"
    text: "cargo nextest run -p fe-syntax passes (the whole crate), including m_file_sniff and wasm_parity"
    required: true
    manual: false
---

# Follow-ups from review of T2136: the .m sniff tells a MATLAB % comment from C modulo by context, and ignores single quotes inside C strings (F5 remainder, F7) (Mac T2176)

# Follow-ups from review of T2136: lexing in the .m sniff

T2136's sniff (crates/fe-syntax/src/sniff.rs) picks objc or matlab for a .m file line by line. Review sapy13 (round 3, codex) left two medium findings that T2136 records as known limits; this card fixes them.

- **F5 remainder:** a `%` is either a MATLAB comment or C's modulo. Today a `;` between the `%` and a `/*` decides which, so `x = 1 % a; /* b` followed by `clc` still opens a fictitious C comment and picks objc, and a valid C comment ending in `*/;` can expose its text as MATLAB markers. Tell the two apart from lexical context (what precedes the `%`: an operand and a C-looking statement, versus a MATLAB statement or line start) rather than a semicolon rule.
- **F7:** the single-quote scan ignores enclosing double-quoted strings, so a C stream format such as `printf("it's %d", x);` is read as an open MATLAB char array. Recognise single-quoted strings only outside double-quoted strings and comments.

Each finding gets fixtures in a new test file, crates/fe-syntax/tests/m_file_sniff_lexing.rs: the exact examples from review sapy13 (see `rgt review show T2136`) plus the C counterparts that must keep their current pick.

## Implementation notes

- A `%` before any MATLAB marker is C modulo only after an operand (identifier, number, `)`, `]`, a quote) in a C-looking statement (`is_c_statement`: a C type or keyword first, `Type name =`, `Type name[`, `Type *name`). Anything else is a MATLAB comment. Known limit: `x = a % b; /* c` with no declaration reads as a MATLAB comment.
- fprintf's first argument is a stream: a single-quoted string there is a format only when it is the whole argument. `'\''` later in the call is a character literal.
- `clear -option` is a MATLAB command marker.
- Deferred: the test file repeats `m_file_sniff.rs`'s lock, registration and assert helpers (about 30 lines); sharing them means moving both files onto a common support module, which is outside this card's scope.
- A type-named word followed by `(`, `{`, `.` or `=` is a MATLAB variable, not a C declaration (`id(1) = 1`). After `'\''` in an fprintf argument, it is a C character literal when the argument ends there or no later `'` could close a MATLAB string.
