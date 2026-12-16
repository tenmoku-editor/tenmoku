# T703: Reading mode

`editor.toggle_reading_mode` (palette and View menu, no default key) puts one
editor into reading mode: it becomes read-only, its doc comments are rendered
as Markdown in place, and its leading licence header and first import run are
folded. The code is in `crates/fe-workbench/src/reading_mode.rs`, and the
module docs describe the behaviour. This note records the choices the spec
left open.

## Finding doc comments by tree node, not by highlight capture

The spec says to find doc comments with the `comment.documentation` capture
"where the grammar has it". None of the supported grammars has it on the base
layer:

- In Rust it comes from the `rustdoc` injected layer
  (`queries/rust-injections.scm`). That layer is only present once the
  injected language has loaded (`Syntax::take_missing_languages`), so a
  freshly opened file can have no captures at all.
- JavaScript and TypeScript have no such capture.

`analyse` therefore walks the editor's own tree (`Syntax::tree`, current for
the buffer's version). For Rust it takes the comment nodes the rustdoc
injection takes, by rustdoc's markers: `///` but not `////`, `//!`, `/**` but
not `/***` or `/**/`, and `/*!`. A run of `///` lines on consecutive rows is
one comment, and so is a run of `//!` lines, but a line comment after code on
its row only ever starts a run: a run's fold then hides only rows that hold
nothing but the comment. For Python, a docstring is a
string statement that comes first in a module, class or function body,
skipping comments. For JS and TS, a docstring is a `/** */` comment. A
docstring is a constant `str` as Python has it: parenthesised, or several
literals side by side, but not a formatted or byte string, with its escapes
read. Any language not in `LANGUAGES` gets nothing rendered or folded, never a guess.

## In place

Each comment's rows fold behind their first row (`fold_all_exact`). A
`Reserve` block above that row holds the rendered Markdown, drawn by the pane
the way it draws a peek (`reading_mode::layer` beside `peek::layer`). Block
ids have the tag `read` in their high half, so peek's own block and other host
blocks stay put.

A fold can't hide its first row, nor a single row. So, as `diff_fold` does for
a text's first row, the rendered comment is drawn over it: the block takes the
comment's rows less that row's (`fit`), and an opaque cover takes the row. The
source shows again when a caret moves onto the row (a click on the comment
does that), when the user opens its fold, and on leaving; a caret that hasn't
moved since reading began doesn't count. The block is a row taller while the
source shows, so the comment stays put. Where a comment
shares its first or last row with code, the fold leaves that row and the cover
takes just the comment's bytes on it (`part_bounds`); a caret in those bytes
shows them.

The layer measures each block it shows at the text's width,
on every frame, and refits its rows when the size changes. That covers width
and font changes with no separate hook. A block is capped at `MAX_ROWS`; past
that a `… more` button shows the whole block. The text is drawn with
`markdown_preview::style`, now `pub(crate)`, and with
`fe_markdown_view::document_element`, which draws a ```mermaid fence as plain
code (its diagrams are `MarkdownView`-only). Links resolve the way the
preview's do, a `#heading` scrolling to the comment's heading, or to the first
such in another comment, which in a large file may not be rendered until the
view goes to its row; the shared `#L12` reveal is `markdown_preview::line_reveal`.

## Folds the user had, and folds the user opened

Reading mode records the folds it made as anchors, and the user's folds as it
began. On a rebuild or on leaving, any current fold that isn't one of reading
mode's belongs to the user, and is restored after reading mode's own folds come
out (`unfold_all` followed by `restore_folds`, which moves no caret). Nested user folds survive this.
Leaving also closes again any of the user's folds from before that they opened
while reading, and a rebuild never folds over one of those. If one of reading mode's
folds disappears while the buffer is unchanged, the user opened it. Its first
row is remembered and is not folded again. A fold the editor refused to make
is never recorded, so it can't later be mistaken for one the user opened.

## Rebuilds

Each new buffer version starts one `DELAY` wait (the preview's 300 ms).
Notifications that don't change the version don't restart the wait. If the
parse hasn't caught up with the text, the build retries every `DELAY`, up to
`PARSE_TRIES` times. A file of `LARGE_BYTES` (1 MiB) or more, or with more
than `LARGE_DOCS` (2,000) doc comments, renders only the comments in view: one
with a row the last frame laid out (a fold's hidden rows aren't, so a comment in
the user's fold isn't), or, once rendered, with its block on screen, so a
rendered comment's taller block can't push it out of view and back in. After
each frame the comments rendered are checked against those in view, more or
fewer, and rebuilt from the analysis already made for that buffer version, at
most `RECONCILE_BUILDS` times for one view top, height and number of user folds,
however the view was scrolled or resized: the pane's layer looks at each frame, since
`set_scroll_top` emits no `Scrolled`. That hold ends as soon as anyone else
scrolls: a scroll position other than the last frame's or reading mode's own
(`scroll_seen`), or a `Scrolled` event. The view stays on its buffer row as the
blocks and folds above it change (`scroll_to_buffer_line`). A build that runs
out of tries is made when the editor next says its parse is ready, or after
the next edit.

A file over its language's parse limit has no syntax tree. Reading mode still
turns on and makes it read-only, but nothing renders or folds, and the status
bar's item says why (`Reading: too long to render doc comments`). Reading the
window fe-syntax parses around the view instead was tried and dropped: parsed
without the text above it, a window that starts inside a string or block
comment misreads code as documentation, and a comment or import run longer
than the window can't be found whole. Follow-up T921.

## Read-only and the keys

Entering reading mode calls `set_read_only(true)`, and leaving it puts back
the earlier state. The first key that would type, with vim off, puts a note on
the status bar for a few seconds: "press <key> to edit", using the key bound to
the command, or "run Toggle Reading Mode" when nothing is bound. The pane
watches for this key with a capture listener, because a refused edit emits
nothing from fe-gpui. With vim on printable keys are motions, so the note shows
when vim first answers a refused edit with `E21`, which the editor's
notification brings.
`Reading` shows on the status bar while the bar's active item is an editor in
reading mode. The workbench follows its bar for this, so the item comes and
goes as tabs change.

## Where it doesn't apply

The command shows a toast and does nothing in these places:

- a Markdown editor (`is_markdown`);
- an editor that is the workbench's active editor but not the pane's own tab,
  which is a diff's side;
- an invocation whose context has `peek`;
- a hex viewer, an image viewer, or the viewer of a file too large to edit,
  each with its own message. The command's context is
  `editor || ImageViewer || HexViewer`, so it can run there to say so; the
  large file's viewer sets `editor` itself.

## Splits

A split copies the editor's read-only flag (`EditorView::split`). The copy
doesn't read, so `Workbench::split` (pane splits and vim's `:split`) hands it
back the read-only state the editor had before reading
(`reading_mode::split_off`).
