---
task_uid: "01m9cdg460swyfcw0fe5s5fkp5"
task: "T880"
rev: 1
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-structural test reindented_block_has_no_novel_tokens passes: a Rust fn body re-indented by four spaces has no novel tokens on either side and every atom matched"
    required: true
    manual: false
  - id: "C2"
    text: "fe-structural tests reformatted_arguments_have_no_novel_tokens and added_argument_is_the_only_novel_token pass: f(a, b, c) split one argument per row has no novel tokens; f(a, b) vs f(a, x, b) has exactly x and its comma novel on the right"
    required: true
    manual: false
  - id: "C3"
    text: "fe-structural tests wrapped_in_if_is_novel_at_the_wrapper and changed_comment_is_one_atom pass"
    required: true
    manual: false
  - id: "C4"
    text: "fe-structural test too_large_and_no_parse_fall_back passes: over max_bytes is Fallback::TooLarge, an out_of_time that returns true is OutOfTime, a mostly-ERROR text is TooManyErrors"
    required: true
    manual: false
  - id: "C5"
    text: "cargo nextest run -p fe-structural passes with the existing pattern, match, rewrite and scan tests unchanged; fe-structural still has no GPUI dependency (no_gpui stage)"
    required: true
    manual: false
---

# Syntax diff model I in fe-structural: lower both sides' trees to delimiter lists and atoms and match identical subtrees, so a re-indented or reformatted block has no novel tokens (Mac T2423)

# fe-structural diff I: syntax lowering and the unchanged pre-pass

Part 1 of the syntax-aware diff (user request 2026-12-09, design:
design-structural-diff.md). A headless `fe_structural::diff` module that parses
both sides, lowers each tree to delimiter lists and atoms, and matches identical
subtrees across the sides, so a re-indented, re-wrapped or reformatted block has
**no novel tokens** and an edited one has novel tokens only in the subtrees that
changed. What the pre-pass leaves unmatched is reported novel wholesale here;
sd-02 refines those regions with a graph search. Nothing calls it yet, so it lands
alone with no visible change.

## What to build

New module `crates/fe-structural/src/diff/` (`mod.rs`, `syntax.rs`,
`unchanged.rs`), re-exported from `lib.rs`:

```rust
pub struct Limits { pub max_bytes: usize, pub max_vertices: usize, pub max_error_share: f32 }
impl Default for Limits { /* 256 * 1024, 1_000_000, 0.2 */ }
pub enum Fallback { NoLanguage, TooLarge, ParseFailed, TooManyErrors, GraphLimit, OutOfTime }
pub struct SyntaxDiff {
    pub novel: [Vec<Range<usize>>; 2],               // sorted, disjoint, never whitespace
    pub matched: Vec<(Range<usize>, Range<usize>)>,  // matched atoms, sorted by left
}
pub fn syntax_diff(language: &fe_syntax::Language, left: &str, right: &str,
                   limits: &Limits, out_of_time: impl FnMut() -> bool)
    -> Result<SyntaxDiff, Fallback>;
```

- **Parse** each side with `fe_syntax::parse_str` (`crates/fe-syntax/src/parse_str.rs:16`),
  passing `out_of_time` through; `None` is `ParseFailed` (or `OutOfTime` when the
  closure said so). Either side over `max_bytes` is `TooLarge`, before parsing.
- **Lower** (`syntax.rs`) into an arena (`Vec<Node>`, indices, no `Rc`): a node
  with children is `List { open: Option<Range>, children, close: Option<Range> }`,
  its first/last children taken as delimiters when they are anonymous tokens in
  `(` `[` `{` `<` and their closers; a leaf, or a node whose kind ends in
  `comment`, `string`, `string_literal`, `char_literal`, `raw_string_literal`,
  `heredoc_body` (plus a small per-language override table, `ATOM_KINDS`), is an
  `Atom { bytes, kind: Normal | Comment | String | Error }`. `ERROR`/`MISSING`
  nodes are `Error` atoms of their text; if their bytes exceed `max_error_share`
  of a side, `TooManyErrors`. Each node carries a structural hash: kind, atom text
  and children's hashes, never positions or whitespace.
- **Pre-pass** (`unchanged.rs`): at the top level and recursively inside lists
  whose delimiters match, strip the common prefix and suffix of children by hash,
  then LCS the rest by hash with imara-diff **Myers** (`InternedInput` over hashes;
  Myers, not Histogram, because of the quadratic Histogram case on interleaved
  changes). Equal-hash pairs are matched whole (every atom in them goes to
  `matched`); a pair of lists with matching delimiters but different hashes in a
  replaced run is recursed into; everything left is novel (all its atoms and
  delimiters).
- `crates/fe-structural/Cargo.toml`: add `imara-diff.workspace = true`; the
  description becomes "Structural (syntax-tree) search and diff. Must not depend
  on GPUI."

The algorithm follows difftastic's design (MIT, Wilfred Hughes). Code adapted
from it keeps its header (`// Adapted from Wilfred/difftastic@<sha>, src/...; MIT`)
and gets a `THIRD_PARTY.md` row, per CLEAN_ROOM.md "Copying permissive code".
None adapted: no row.

## Files

- `crates/fe-structural/Cargo.toml`, `Cargo.lock`
- `crates/fe-structural/src/lib.rs`
- `crates/fe-structural/src/diff/mod.rs`, `syntax.rs`, `unchanged.rs` (new)
- `crates/fe-structural/tests/diff_unchanged.rs` (new)
- `THIRD_PARTY.md` (only if code is adapted)

## Precedent

T708 (861b4bbfb): the crate's first module, `pattern.rs` lowering a tree for a
language, with `tests/pattern_rust.rs` and `tests/pattern_langs.rs`. T712
(691c7fa6d): `parse_str` with a deadline from fe-structural.

## Reuse

- `fe_syntax::parse_str` and `fe_syntax::language_by_name` (`crates/fe-syntax/src/language.rs:344`);
  don't build a parser here.
- `imara_diff::{InternedInput, Diff, Algorithm::Myers}` for the hash LCS, as
  `crates/fe-editor/src/row_changes.rs` uses it for rows.
- The structural search's own tree walk in `crates/fe-structural/src/pattern.rs`
  and `matcher.rs`: if a kind/anonymous-token helper there fits the lowering,
  share it (move it to a `tree.rs` both use) rather than writing a second one.

## Tests (`crates/fe-structural/tests/diff_unchanged.rs`)

Rust, Python and JavaScript (fe-syntax default features), small texts:

- `reindented_block_has_no_novel_tokens`: a Rust fn body re-indented by four
  spaces: `novel` empty on both sides and every atom matched. (Python, where
  indentation is syntax, is covered by the wrap test below.)
- `reformatted_arguments_have_no_novel_tokens`: `f(a, b, c)` vs the same call
  split one argument per row.
- `added_argument_is_the_only_novel_token`: `f(a, b)` vs `f(a, x, b)`: right novel
  is exactly `x` and its `,`; left novel empty; `a` and `b` matched.
- `wrapped_in_if_is_novel_at_the_wrapper`: a block wrapped in `if ok { ... }`: the
  right's `if`, `ok`, `{`, `}` are novel; every original statement's atoms matched.
- `changed_comment_is_one_atom`: a comment edited mid-sentence is one novel atom
  per side.
- `too_large_and_no_parse_fall_back`: `max_bytes` 10 on a longer text is
  `TooLarge`; an `out_of_time` returning true is `OutOfTime`; a text that is mostly
  `ERROR` nodes is `TooManyErrors`.

`cargo nextest run -p fe-structural` passes with the existing tests unchanged.

## Implementation notes

- Reused: `fe_syntax::parse_str` and `language_by_name`; imara-diff's
  `InternedInput` (filled with `update_before`/`update_after` over `u64` hashes)
  and `Diff::compute(Algorithm::Myers, …)`, as `fe-editor/src/row_changes.rs`.
- No helper in `pattern.rs`/`matcher.rs` fit the lowering (they compare against
  a compiled `PatternNode`, not classify kinds or brackets), so `tree.rs` wasn't
  created and neither file changed.
- No difftastic code was adapted (design only), so no `THIRD_PARTY.md` row.
- Beyond the spec's pairing rule: in a replaced run that isn't lists paired one
  to one (same kind and delimiters), the side with more atoms (both when even)
  is *opened up* — each list replaced by its delimiters and children — and the
  run diffed again. That is what lines up `if ok { a(); b(); }` with `a(); b();`
  (the wrap test); under pairing alone the whole block would be novel. Opening
  up can end in atom-level matches of stray punctuation in a rewritten region;
  sd-02's graph search is where that gets refined.
- The work is a stack of sequence pairs, not recursion, and the lowering walks
  with a `TreeCursor`, so deep trees can't overflow the stack. `out_of_time` is
  asked per sequence pair as well as during the parse; it's sticky.
- `max_vertices` is checked as each side is lowered (`GraphLimit`).
  `NoLanguage` is never returned by `syntax_diff` (it's given a language); it's
  for the caller.
- Comment atoms hash their exact text but for one thing: each later line of
  a block comment loses the leading whitespace of the comment's first line
  (review F1), so a comment moved whole to a new indent still matches, and
  any other whitespace edit (indented code or trailing spaces in Markdown doc
  comments) is novel. Strings hash their exact text.
- Review round 1: F2 — lowering asks `out_of_time` every 1024 nodes and the
  pre-pass asks once more after its last pair; one Myers LCS isn't
  interrupted (imara-diff has no hook), but covers one list's children or an
  opened run. F3 — `max_vertices` is checked after every node, lists finished
  while unwinding and the root included. F4 — `pub mod diff`, items also
  re-exported at the root.
- Review round 2: F1 — a comment's later lines lose the first line's indent
  only when every one of them is empty or starts with it, and the hash records
  which mode and which lines were empty, so the normalized form is injective
  but for a whole-comment move (tests in `syntax.rs`). F2 — the pre-pass asks
  the clock every 4096 units of work (items hashed, atoms listed, anchors
  placed), after each Myers call, around the final sorts and at the end. A
  Myers LCS runs on at most `MAX_LCS_ITEMS` (2048) items a side, so at most
  ~16M steps; a longer sequence is cut first at items unique on both sides
  (longest increasing run, `n log n`, patience-style) and the stretches
  between anchors diffed again.
