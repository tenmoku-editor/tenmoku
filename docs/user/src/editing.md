# Editing

> Status: stub

Everyday editing: tabs and splits, search and replace, multiple cursors, and navigation.

## Bookmarks

A bookmark marks a line of a file in the project folder so you can come back
to it. **Bookmarks: Toggle Bookmark** (Cmd-Alt-K on macOS, Ctrl-Alt-K
elsewhere) adds one on the cursor's line, or removes the one there; a
bookmark glyph shows in the gutter. **Bookmarks: Add Named Bookmark…** gives
the line's bookmark a name. Bookmarks stay on their text as you edit above
them, and are saved with the project, so they're there next time.

- **Bookmarks: Next Bookmark** (Cmd-Alt-L, Ctrl-Alt-L elsewhere) and
  **Bookmarks: Previous Bookmark** (Cmd-Alt-J, Ctrl-Alt-J elsewhere) move the
  cursor to the next or previous bookmark after the cursor's line, going
  through the files in path order and then by line, and wrapping round at
  the end. A file that isn't open opens; a file that's been deleted is
  skipped.
- **Bookmarks: Go to Bookmark…** lists every bookmark: its name, or its
  line's text, then the file and line. Type to filter by name, file or text.
  Moving to a bookmark in the file you're in scrolls there; Enter opens the
  file at the line, and Escape puts the view back.
- **Bookmarks: Show Bookmarks** opens the Bookmarks view in the Explorer,
  where you can rename and remove them. **Bookmarks: Clear Bookmarks in
  File** and **Bookmarks: Clear All Bookmarks** remove them in bulk.

Bookmarks aren't vim's marks, and leave `m`, `'` and `:marks` alone. They
have no letters, can have names, are saved with the project, show in the
gutter, and work with vim mode off too.

## Clipboard history

Tenmoku keeps a history of the text you put on the clipboard: what you copy
or cut in an editor or a text field, and, in vim mode, every yank, delete and
change, with the register it went to (`"0`, `"a`, `"1`, `"-`, `"+` and the
rest; `"_` writes nothing, so nothing is recorded). Copying text that's already
in the history moves it to the top instead of adding it again. Masked fields,
such as passwords, are never recorded.

The history is kept in memory only and is gone when Tenmoku quits. It holds
the newest 100 texts of up to 512 KiB each by default: set
[`clipboard.history_max_entries` and `clipboard.history_max_entry_kb`](reference/settings.md#clipboard)
to change that, or `clipboard.history = false` to turn it off, which also
empties it. These are in your own settings file only; a project's file can't
set them.

### Paste from History

**Clipboard: Paste from History…** (Cmd-Alt-V on macOS, Ctrl-Alt-V
elsewhere) opens a list of the history: pinned entries first, then the
newest first. Each row shows the text's first line, where it came from
(Copy, Cut, `Yank "a`, `Delete "1`, Terminal), its size and how long ago it
was copied. Type to filter the list by the entries' text; the selected
entry's first 20 lines show under the list.

| Key | In the list |
| --- | --- |
| Enter | Paste the entry at every cursor of the editor you opened the list from, as Cmd-V would: one line per cursor when the counts match, and formatted if `editor.format_on_paste` is on. In vim's normal mode it puts the entry as `p` does (below the line if it was copied whole lines), so `p` and `.` repeat it. |
| Shift-Enter | Paste the entry as plain text: not formatted, and in vim mode without touching any register. |
| Alt-P | Pin or unpin the entry. Pinned entries stay at the top and are never dropped to make room. |
| Cmd-Backspace (Ctrl-Backspace elsewhere) | Remove the entry from the history. |

Opened from the terminal or a panel, with no editor to paste into, Enter
and Shift-Enter put the entry on the clipboard instead, moving it to the top
of the history.

**Clipboard: Clear History** empties the history. If any entries are
pinned it asks first: **Clear All** removes them too, **Keep Pinned** keeps
them.

## Emmet

Emmet writes markup and CSS from short abbreviations. Type one, then press
Tab, or run **Emmet: Expand Abbreviation** from the command palette: the
abbreviation before the cursor becomes what it stands for, with the cursor at
the first place to fill in. Tab moves to the next place, as in a snippet, and
one undo puts the abbreviation back.

The completion menu offers the expansion too, as **Emmet Abbreviation**, with
what it expands to beside it, whether or not a language server runs. An
abbreviation with an operator (`ul>li*3`, `div.wrap`), or a CSS one with a
value (`m10`), comes first; a single word such as `div` comes after the
server's suggestions. Accept it as any other, and Tab moves through its places.
Set `emmet.completions = false` to leave it out of the menu.

Tab expands only where there is an abbreviation to expand, in the languages
Emmet works in. Otherwise it does what it always does: it moves to a
snippet's next place, accepts a suggestion or the completion menu's item,
indents the selected lines or every cursor's line, or inserts an indent. In
[vim mode](vim-mode.md) it expands in insert mode only. Set
`emmet.tab = false` to keep Tab from expanding; the command still does.

| Typed | Expands to |
| --- | --- |
| `ul>li.item*3` | a `<ul>` with three `<li class="item">`, the cursor in the first |
| `div#main.wrap` | `<div id="main" class="wrap"></div>` |
| `m10` (in a CSS rule) | `margin: 10px;` |
| `label[for=a]` (in JSX) | `<label htmlFor="a"></label>` |

What an abbreviation expands to depends on where the cursor is:

- HTML in an HTML file, and in the text of a template (Vue, Svelte, Astro,
  ERB, EJS, Blade, PHP, Twig, Handlebars).
- CSS in a stylesheet (CSS, SCSS, Less) and inside a `<style>` element,
  only where a declaration starts inside a rule: not in a selector or a
  value.
- JSX in a JavaScript or TSX file, only in an element's children:
  `className` and `htmlFor` for `class` and `for`, and empty elements closed
  with `/>`.
- Nothing inside a template's code (`{{ }}`, `<% %>`), a string, a comment
  or a tag, nor in code outside JSX.

A single word expands only if Emmet knows it, as an HTML element (`div`), a
snippet (`a:link`, `!`), `lorem` text or a CSS property (`bgc`); anything
else, like `hello`, is left as it is, and the command says there's no
abbreviation to expand. With more than one cursor or text selected nothing
expands.

### Wrap with Abbreviation

**Emmet: Wrap with Abbreviation…** wraps the selected text, or with nothing
selected the cursor's line, in an abbreviation you type in a prompt. The
prompt's status line previews the result's first line as you type (`p` shows
`<p>…</p>`) or says why the abbreviation doesn't parse. Enter wraps, in one
undo step, and does nothing while the abbreviation is invalid; Escape leaves
the text alone.

The text goes inside the innermost element (`div.box`). With a repeated
element (`ul>li*`) each selected line becomes one element's content, and `$`
numbers them. It works in HTML and JSX (`className` there), not in CSS, and
not with more than one cursor or in a read-only editor; the command says so.

Set `emmet.enabled = false` to turn Emmet off, or `emmet.languages` to
choose the languages it works in; a language you add there is treated as
HTML. See [the `emmet` settings](reference/settings.md#emmet).
