# T714: Structural replace (structural search SS9)

With Structural on, the Search panel's replace field is a rewrite template
(`fe_structural::Rewrite`), and every Replace goes through the text replace's
machinery (`search_replace.rs`) with a `StructuralReplacer`.

## Decisions

- **Flagged matches are counted per call, not in a shared counter.** A file
  can be matched more than once in one replace (read closed, then in an editor
  that opened meanwhile; in two windows' buffers), which a shared counter would
  add up, and the outcome names files. `MakeEdits::checked` returns the edits
  with the number left out; `Outcome::flag` keeps the most any of a file's
  texts had. `edits` is unchanged.
- **A text that can't be rewritten is a skipped file.** The replacer gives
  each text the scan's 2 s deadline. A parse that fails or runs out of it, or
  a single match that isn't there any more, is an error from `checked`, named
  like any other skipped file. In an open file, none of its buffers is edited
  then.
- **One match is found again by place and content**: its line, its column,
  and a hash of its whole text (line endings normalised). Byte ranges can't be
  used: the scan's are of the file's bytes, with any BOM and CRLF, the buffer's
  of its text. A scan's row holds only a match's first line, so a longer
  match's text is read again as its preview is, and the row has no Replace if
  that isn't the scan's any more. A match that moved is refused rather than
  guessed at; the search runs again after. It is also parsed with its edit
  alone, as `Pattern::edits` flags none when the file's edits together parse.
- **Previews are the scan's.** An edit of the template runs the scan again
  after the pattern's debounce, with the rewrite; hiding the field runs it
  without. An empty template shows no added rows, but for flagged matches. The
  rewrite row is never selected: the keys skip it and a click is its match's.
- **Replace needs finished results of the pattern and the template as they
  are.** It's disabled while either has changed (the debounce included) or the
  scan runs, and for a template that doesn't compile. `:Replace`, and Replace
  All with the field hidden, run the scan with the template, then ask.
- **Flagged is what the scan found, not a verdict.** Replace All leaves flagged
  matches out of its counts but matches their files again all the same; with
  every match flagged it scans again before it says there's nothing to
  replace. A flagged match's own Replace isn't disabled: it checks and says.
- **Dismissed files stay out** of the rescans a template's edits make, as
  typing a replacement brings none back in the text search.
- **Preserve Case** is hidden: a rewrite has no case to keep.
- **No new command.** A match's Replace is its row's button; on a match row
  `search.replace_in_file` still replaces in the file, as its title says.
- **CRLF files can be scanned.** `fe_syntax::parse_str` refused `\r` in debug
  builds (a `Text` holds none), so a scan panicked on any CRLF file. It now
  parses a copy with each `\r` a space; normalising would shift the ranges.
- **A dirty file no glob can name** (T713 F7, F8) no longer has its matches
  on disk counted first. The scan's own match limit is lifted while there is
  one, its files' matches are dropped as they come, the limit is kept by the
  sink, and the scan is stopped once it's reached.

## Limits

- A closed file's replacement can't be undone from the UI, as a text
  replacement's can't.
- A file over fe-structural's `CHECK_LIMIT` (1 MiB) has no syntax check, so
  none of its matches is flagged.
- An open file's rewrite is worked out on the main thread, up to the deadline.
