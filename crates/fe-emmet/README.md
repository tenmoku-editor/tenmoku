# fe-emmet

Emmet abbreviations (`ul>li.item*3`, `div#main.wrap`, `p{text}`, `lorem`, `!`)
expanded to text in the LSP snippet grammar, for the editor's snippet engine
(`fe_editor::snippet`) to insert and walk with Tab. Headless: it must not
depend on GPUI (`scripts/check-no-gpui.sh`).

No maintained crate covers it (crates.io, 2026-12-08: `vix-emmet` 3.2.0 has no
groups, void tags, CSS, JSX or tabstops; `glyf-core` 0.5.0 is HTML and JSX
only; `codemmet-core` is a different language; `emmet` 0.0.0 is empty), so
the grammar is written here, from the behaviour of Emmet's reference
implementation (`@emmetio/abbreviation` and Emmet's markup formatter, MIT).

## What's here

- `src/lib.rs`: the API, `extract`, `expand`, `wrap`, `is_known`, and the
  bounds on hostile input.
- `src/parse.rs`: an abbreviation parsed into elements and groups.
- `src/markup.rs`: unrolling, snippets, implicit tags, and the HTML layout.
- `src/extract.rs`: the abbreviation before the caret.
- `src/lorem.rs`: lorem ipsum from a fixed seed.
- `src/data.rs`: the data below, loaded once, and Emmet's default lists.
- `src/css.rs`: CSS abbreviations (`m10-20`, `bgc#fff`, `d:f`, joined by
  `+`): property lookup, values, `!important`, tabstop numbering.
- `data/html.json`, `data/css.json`, `data/lorem.txt`: Emmet's data (below).

`wrap` is markup only: `Error::Unsupported` for `Syntax::Css`.

## Emmet's data

Copied from [emmetio/emmet](https://github.com/emmetio/emmet) at commit
`9f0944960ec3f14c994dfbe23a925e55858c7f43` (MIT License, Copyright (c) 2020
Sergey Chikuyonok; see `NOTICE` and `THIRD_PARTY.md`):

- `data/html.json` is `src/snippets/html.json`, unchanged. JSON has no
  comments, so this README names its source.
- `data/css.json` is `src/snippets/css.json`, unchanged: a key is a
  property (`m`, `bgc`), with a default value or `|`-separated keywords
  (`d:f` is `display: flex`) after a `:`.
- `data/lorem.txt` is `src/markup/lorem/latin.json` as text: a header comment
  naming the source, the `common` words on the first line, then `words`.

To update, copy the three files from a newer commit, redo `lorem.txt`'s
conversion, change the commit here, in `lorem.txt`'s header, in
`src/data.rs`'s header, in `THIRD_PARTY.md` and in `NOTICE`, and run
`cargo test -p fe-emmet`.
