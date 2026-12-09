---
task_uid: "01m9ce3bmg6wpkwfajws1swekv"
task: "T883"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-nav tests split_identifiers_into_words, fold_plurals_and_endings and questions_drop_stop_words pass: retryRequest, retry_request and RetryRequest give retry and request plus the whole identifier; retries, retried and retrying give retry; 'where do we retry LSP requests?' gives [retry, lsp, request]"
    required: true
    manual: false
  - id: "C2"
    text: "fe-nav tests rust_definitions_with_doc_comments, python_docstring_is_the_doc, long_function_is_windowed, header_and_markdown_sections, chunk_words_by_field and unsupported_and_binary_are_skipped pass"
    required: true
    manual: false
  - id: "C3"
    text: "extract and extract_chunks share one reader and parser (parse_file); cargo nextest run -p fe-nav passes with every existing test unchanged"
    required: true
    manual: false
---

# fe-nav: split each file into searchable chunks (a definition with its doc comment, long bodies windowed, a file header, markdown sections) and code or questions into search words (Mac T2435)

# fe-nav: split each file into searchable chunks of code, and code text into search words

Part 1 of 7 of Ask the Codebase (user request 2026-12-09: "type a
plain-language question and get ranked code locations, and give the agents
the same index"). This card adds two GPUI-free building blocks to fe-nav:
`extract_chunks`, which lists a file's chunks (one per definition, with its
doc comment, long bodies windowed, plus a file-header chunk and markdown
sections), and `terms`, which turns code or a question into search words.
Nothing calls them yet, so this lands alone with no visible change. Card 03
indexes the chunks with BM25.

## Why chunks and words

A question like "where do we retry LSP requests?" has to meet code like
`fn retry_request(&self, …)` in `crates/fe-lsp/…`, under a doc comment
"Retries a request the server cancelled". Keyword search can only do that
if both sides become the same words: `retry_request` → *retry*,
*request*; "requests" → *request*; "retries" and "retrying" → *retry*; and
"where", "do" and "we" are dropped. Search should land on a definition,
not a whole file, so the unit is a chunk: a definition with its doc comment.

## What to build

### `crates/fe-nav/src/terms.rs` (new), public as `fe_nav::terms`

- `pub fn words(text: &str, out: &mut Vec<String>)`: splits on anything that
  isn't alphanumeric or `_`. Then each identifier is split at `_`, at
  lower→upper case changes (`retryRequest`), at an upper→upper+lower change
  (`HTTPServer` → *http*, *server*), and at letter↔digit changes (`utf16`
  → *utf*, *16*). Each part is lowercased and then folded. The whole
  identifier is also emitted, lowercased (`retry_request` gives
  *retry_request*, *retry*, *request*), so an exact identifier query ranks
  highest. Single characters and pure numbers longer than 4 digits are
  dropped.
- `pub fn fold(word: &str) -> Cow<str>`: a small English suffix folder, not a
  full stemmer: `-ies` → `-y` (*retries* → *retry*), `-ied` → `-y`, `-ing`
  and `-ed` dropped when at least 3 letters remain and the result doesn't
  end in a doubled consonant (*retrying* → *retry*, *mapped* → *map*), `-es`
  after s/x/z/ch/sh dropped, and a final `-s` dropped except after `s`, `u`
  or `i` (*requests* → *request*, but *status*, *class* and *apis* stay).
  It is documented as deliberately small. Don't add a stemmer crate.
- `pub fn query_words(question: &str) -> Vec<String>`: `words`, minus a
  fixed stop list of question and filler words (*where*, *what*, *how*,
  *which*, *who*, *why*, *when*, *do*, *does*, *did*, *we*, *i*, *you*,
  *the*, *a*, *an*, *is*, *are*, *of*, *in*, *to*, *for*, *on*, *it*,
  *this*, *that*, *and*, *or*, *with*, *find*, *show*, *me*). Deduplicated,
  in order. A question made only of stop words keeps its words, so
  "where" alone still searches.
- The same `words` is used for code and for questions. Index and query must
  never disagree about a word.

### `crates/fe-nav/src/chunks.rs` (new)

```rust
pub struct FileChunks { pub rel: PathBuf, pub language: &'static str,
    pub len: u64, pub modified: Option<SystemTime>, pub chunks: Vec<Chunk> }
pub struct Chunk {
    pub kind: ChunkKind,              // Definition(OutlineKind) | Header | Section
    pub name: Option<String>,         // the definition's, or the heading's text
    pub container: Option<String>,
    pub range: Range<usize>,          // bytes of the loaded text, doc comment included
    pub rows: Range<u32>,             // 0-based, end exclusive
    pub doc: Option<Range<usize>>,    // the doc comment's bytes, if any
    pub words: ChunkWords,            // terms::words of each field, read once here
}
pub struct ChunkWords { pub name: Vec<String>, pub container: Vec<String>,
    pub doc: Vec<String>, pub body: Vec<String> /* the chunk's text minus its doc */ }
pub fn extract_chunks(root: &Path, rel: &Path) -> Result<FileChunks, Skipped>
```

Offsets are into the text as the editor loads it, exactly as
`fe_nav::Symbol`'s are (`extract.rs:40-47`).

- **Reading and parsing are shared, not copied.** Split `extract_with`
  (`crates/fe-nav/src/extract.rs:112`) into a private
  `parse_file(root, rel, languages, parse) -> Result<Parsed, Skipped>`
  (the open under the root, the metadata checks, the parse limit, `read`,
  and the parse) that both `extract` and `extract_chunks` call. `extract`'s
  behaviour and every existing fe-nav test stay unchanged.
- **Which files**: languages with a definitions query
  (`fe_syntax::symbols_supported`), plus languages with only an outline
  query (`outline_supported`), so markdown gets heading sections. Other
  files are `Skipped::Unsupported`, as today.
- **Definition chunks**: every outline item that `is_symbol`
  (`extract.rs:197`) and has no child that is itself a function, method or
  type. So a method is a chunk, while its `impl` or class is not, unless
  the class has no members found. The range runs from the start of the
  definition's doc comment to the item's end.
- **Doc comment**: the run of rows directly above the item's first row
  (blank rows end the run, attribute rows like `#[…]` or `@Decorator` are
  skipped over) whose trimmed text starts with the language's line-comment
  token, or which form a block comment ending there
  (`fe_syntax::comment_tokens`, `comment.rs:27`). For Python, a string
  literal as the body's first statement counts as the doc. Find it from the
  text and rows; no new tree-sitter query.
- **Long definitions**: a body over 80 rows is cut into windows of 60 rows
  that overlap by 10. Each window keeps the definition's name, container
  and doc, so a long function is found by a word near its end.
- **Header chunk**: the rows before the first definition (module docs,
  imports, constants), if any are non-blank, capped at 60 rows; `name` is
  `None`.
- **Markdown**: a `Section` chunk per heading, down to the next heading of
  the same or a higher level (the outline's range already is this), named
  by the heading's text, windowed like long definitions.
- A file has at most 2,000 chunks; past that, later ones are left out and
  `FileChunks` says it's truncated (a `truncated: bool` field, as
  `FileSymbols` has).

## Files

- `crates/fe-nav/src/terms.rs` (new)
- `crates/fe-nav/src/chunks.rs` (new)
- `crates/fe-nav/src/extract.rs` (`parse_file` taken out of `extract_with`)
- `crates/fe-nav/src/lib.rs` (modules, re-exports, crate docs)
- `crates/fe-nav/tests/terms.rs` (new)
- `crates/fe-nav/tests/chunks.rs` (new)

## Precedent

T103 "Add fe-nav: a GPUI-free index of the project's definitions, built in
parallel from fe-syntax symbols", and T287 (`extract`'s offsets into the
loaded text). Read `extract.rs` and `tests/extract.rs`; copy their
temp-dir-and-loaded-buffer checking style (`tests/extract.rs:28-45`).

## Reuse

- `extract_with`'s reading and parsing (`extract.rs:112-170`), through
  `parse_file`. Don't write a second reader.
- `fe_syntax::symbols` and `outline` (`crates/fe-syntax/src/outline.rs:468`,
  `:195`) for items, ranges, parents and markdown sections.
- `fe_syntax::comment_tokens` for doc comments. `is_symbol` and
  `symbol_name` (`extract.rs:197`, `:203`) for what counts and how names
  read.

## Tests (new files)

- `crates/fe-nav/tests/terms.rs`:
  - `split_identifiers_into_words`: `retryRequest`, `retry_request`,
    `RetryRequest`, `HTTPServer2` and `utf16_len` give the documented
    words, the whole identifier included.
  - `fold_plurals_and_endings`: *retries*, *retried* and *retrying* give
    *retry*; *requests* gives *request*; *status*, *class*, *mapped* and
    *running* give *status*, *class*, *map* and *run*.
  - `questions_drop_stop_words`: "where do we retry LSP requests?" gives
    `["retry", "lsp", "request"]`, and "where" alone gives `["where"]`.
- `crates/fe-nav/tests/chunks.rs` (temp dirs, as `tests/extract.rs`):
  - `rust_definitions_with_doc_comments`: a file with a `///`-documented
    function, an `impl` with two methods, and a `#[derive]`d struct gives
    one chunk per method, function and struct. Each range starts at its doc
    comment (past the attribute for the struct), and the loaded text at
    `doc` is the comment.
  - `python_docstring_is_the_doc`: a function whose first statement is a
    string gets that string as `doc`.
  - `long_function_is_windowed`: a 200-row function gives overlapping
    60-row windows covering every row, each named for the function.
  - `header_and_markdown_sections`: a file's imports form a `Header` chunk.
    A markdown file with `#`, `##` and `##` headings gives three sections
    with the right names and rows.
  - `chunk_words_by_field`: the `retry_request` chunk's `words.name` holds
    *retry_request*, *retry* and *request*, and its doc's words are in
    `words.doc`, not `words.body`.
  - `unsupported_and_binary_are_skipped`: as `extract` skips them.
- `cargo nextest run -p fe-nav` passes with every existing test unchanged.

## Implementation notes

- Reused: `extract_with`'s reader and parser now live in `parse_file`
  (`extract.rs`), which `extract_with` (and so `extract`) and
  `extract_chunks` both call, with the language filter as a parameter
  (`symbols_supported` vs `outline_supported`). `outline_skipped` maps
  `NoOutline` for both. `is_symbol` and `symbol_name` name chunks;
  `fe_syntax::outline` gives items, parents and markdown sections;
  `fe_syntax::comment_tokens` finds doc comments.
- Chunks come from `outline` (not `symbols`), so struct fields and enum
  variants don't make chunks of their own. "Has no child that is a function,
  method or type" is checked over all descendants, so a `mod` holding an
  `impl` holding methods isn't a chunk either.
- `fold`: the spec says `-ing`/`-ed` drop only when the result "doesn't end in
  a doubled consonant", yet wants *mapped* → *map* and *running* → *run*. Read
  as: drop, then undouble a doubled final consonant other than l, s or z when
  3 letters remain (*called* → *call*, *added* → *add*). Rules apply in order
  (plural, then verb ending), so *strings* and *string* both give *str*. No
  final-`-e` rule: it would make "where" fold to *wher*, against the
  `query_words("where") == ["where"]` test, so *parse* and *parsing* don't meet.
- Doc comments must sit at the item's indentation, so a trailing comment at
  the end of the body above isn't taken as the next item's doc. Attributes
  and decorators (`#[…]`, `@name(…)`, C# `[…]`) are skipped whole, over
  several rows when their brackets do, between the item and its doc or
  between the doc's comments. An attribute between comments lies inside
  `doc`'s range, but its words go to `words.body` (review F3).
- The chunk cap is checked before each window is built (review F1).
- Python docstrings are found by scanning from the name to the header's
  colon outside brackets, strings and comments, then past blanks, comments
  and continuations; the first statement must be nothing but plain, `r` or
  `u` string literals (adjacent ones joined), escapes honoured (review F2).
- `query_words` filters each identifier part against the stop list, keeping
  the identifier whole: `find_me` gives only *find_me* (review F4).
- A Python docstring wins as `doc` over a comment above; the chunk's range
  still starts at that comment.
