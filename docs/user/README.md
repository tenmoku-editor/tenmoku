# Tenmoku user guide

The sources of the user documentation, an [mdBook](https://rust-lang.github.io/mdBook/).
It is published at <https://tenmoku.dev/docs>.

## Preview

```sh
mdbook serve docs/user --open
```

## Structure check

`scripts/check-user-docs.sh` needs no mdBook. It checks that every `SUMMARY.md`
entry has a file and every file is listed, that relative links resolve, that
each page has an H1, and that each page has a status line (generated `reference/` pages are exempt).

A `#fragment` on a relative link (or a bare `#fragment`, for the same page) must name a heading anchor mdBook (0.5) generates for that page: lowercase, punctuation dropped, spaces to `-`, repeated headings numbered `-1`, `-2`. Fragments are compared literally (no percent-encoding), and an empty one (`#`, `page.md#`) fails.

### Supported heading subset

The checker never guesses an anchor. A fragment that targets a page with anything outside this subset fails with "unsupported heading for the fragment check", even if it names a different heading. Pages that no fragment points at are not restricted.

Headings are `#` to `######` at the start of a line, made of:

- ASCII letters and digits, and spaces;
- the accented and other letters of Latin-1 and Latin Extended-A (not `İ`), modern Greek (not capital `Σ`) and Cyrillic U+0400 to U+045F;
- the punctuation `. , : ; ! ? ' " ( ) / + = * # % $ @ ^ | ~ >`, a single `-`, and `– — ‘ ’ “ ” …`;
- `_` inside a word;
- inline code spans, delimited by single backticks, with no space just inside them. The backticks are removed and the contents are read as text, then anchored as above (`` `remote.ports` `` gives `remoteports`, `` `editor.tab_size` `` gives `editortab_size`). Inside a span `_` and `--` are literal; any other ASCII punctuation is literal and dropped too (`` `debug.adapters.<name>` `` gives `debugadaptersname`), and non-ASCII characters must still be in this list.

So these are unsupported: entities (`&amp;`), backslash escapes, unbalanced or repeated backticks, links, `{#id}`, HTML, `--`, `_emphasis_`, other letters and symbols, an empty heading or anchor, and numbered duplicates that collide. Also unsupported anywhere in the page: a heading in a block quote or list or an indented one, a setext (underlined) heading, a line starting with `<`, a definition list, a fence that is indented or inside a quote or list, and CR line endings or a byte order mark.

The checker reads only inline links with the destination on one line, not wrapped in `<...>`; reference-style definitions, `<...>` destinations and unclosed links and destinations containing `(` fail it, as do SUMMARY list lines other than `- [Title](path)`, and fenced code is skipped (indented code blocks are not recognised).  Every relative link in SUMMARY.md, not only chapter entries, must resolve.

## Stub convention

A page that is not written yet is a stub: an H1, a `> Status: stub` line, and
one paragraph saying what the page will cover. Change the status line (for
example to `> Status: draft`) when real content lands; keep a `> Status:` line
on every page.

## Generated pages

Pages under `src/reference/` are generated. Do not edit them by hand; the
placeholders there keep a stub status line until the generator replaces them.

## Why mdBook

mdBook over a plain Markdown tree or a site generator, because it is one static
binary with no Node, builds the SUMMARY into a navigable book with search, the
sources stay plain Markdown that renders on GitHub, and CI installs it in
seconds.
