# Notebook cells II: headers, runs and outputs in the editor (T698, Mac T1980)

The code is `crates/fe-workbench/src/notebook.rs`; its module doc is the
reference. These are the calls the spec left to the worker.

- **One app-wide hub, fed by the panes.** The notebook state is an entity in
  a `Global` (`Hub`): the editors it follows, each buffer's cells
  (`Doc`) and each file's kernel (`Engine`). `Pane::render` calls
  `notebook::sync`, as it calls `peek::sync`, which hands the hub editors it
  hasn't seen and the pane's `editor.notebook_cells` (the pane holds the
  editor settings, so a reload reaches it with no workbench_root.rs line); a
  pass where nothing changed costs a lookup per tab. The hub observes each
  editor, so it hears edits, a language set and a Save As itself.
- **Cells by buffer, the kernel by file.** Anchors and parses belong to a
  buffer, so a document's cells, outputs and headers are kept by its buffer:
  a split shares them, and a file open in two windows, a buffer in each, has
  a document in each, its rows its own (Clear All Outputs clears the file's
  in all of them; Clear Cell Output the one cell). The kernel, its queue and its runs
  are kept by the file's path, so every document of the file runs in one
  kernel; a run records the document and cell it belongs to. A Save As takes
  the document's runs back from the old file's kernel; a kernel goes when no
  document of its file is left.
- **A cell is its marker's anchor.** Each cell keeps an anchor (right bias)
  at its marker line's start. After a parse, a known cell is the one whose
  anchor still sits at a marker row's start; when two do (a deletion lets an
  earlier anchor come to rest on a later marker), the later one keeps it.
  Headers resolve the anchors every frame, and blocks are placed again on
  every version change, so both follow an edit before the parse that comes
  `DELAY` (the Markdown preview's 300 ms) after the text holds still. The
  debounce re-arms only for a new version: an editor notifies on every caret
  blink, which would otherwise put the parse off for good.
- **Stale is a comparison.** A run keeps the code it ran; a header says
  Stale when the cell's code (trailing blank rows trimmed, as it's run)
  differs, or the kernel restarted since. Typing a character and deleting
  it again isn't stale.
- **Host blocks go before lens rows on the same row** (fe-gpui
  `element.rs`). An output belongs after its cell's last row, so it is a
  block above the next cell's marker row, where that cell's header is too.
  The block map ordered lens rows first, which drew the output between the
  next cell's header and its marker. Now a host's block comes first, so a
  lens sits on its own row: what a host places after the row before (a
  diff's filler, a peek) stays with that row.
- **Clicks on output rows: a query, not an event.** fe-gpui gains
  `EditorView::host_line_at(position)`, the text block and line the last
  frame drew there; the pane, which draws the editor, asks it in a capture
  listener and, on a traceback row naming this file's line, moves the caret
  and stops the press. No new event enum variant, so no consumer of
  `EditorViewEvent` changes; a press anywhere else is the editor's as before.
- **Segments for tints.** A host block has one tint, so a cell's output is
  a run of blocks, one per run of lines of one tint (stdout and results on
  the plain band, stderr warning, errors error), however many: ids
  `0x6e62 << 48`, the cell's key, then 24 bits for the block's place (a
  run's output is at most a megabyte, so it has fewer runs). The cap is 30
  rows across them: past 30 lines, 29 and a last `… N more lines`.
- **The queue is the hub's; the kernel has one cell at a time.** A run is
  written to the kernel only once the one before is done (its `Done` or
  `Failed` heard), so nothing the host decides on hearing an event can race
  the kernel's own dispatch. Each command's runs are a batch: a cell that
  ends in an exception cancels the rest of its batch before any of it runs
  (Run Below, Run All, as Jupyter's and VS Code's run-all), and no other
  batch's. Interrupt sends `SIGINT` without flushing; the
  `KeyboardInterrupt` stops its batch the same way. Running a cell again
  takes its waiting run back, so a cell queued twice (even before the
  kernel is up) runs once; a run the kernel already has goes on, and keeps
  its batch (as does one whose cell was deleted), so its failure still stops
  the rest. The cost is a main-thread round trip between cells.
- **A dying kernel is replaced only once its death is heard.** A kernel
  stops counting as alive when it starts ending, before it says `Died`
  (that waits for its output to close, up to two seconds). A run asked for
  meanwhile waits, marked as asked after the death, and the next kernel's
  start is put off (`File::next`) until `Died` comes: then the dead
  kernel's running cell and the runs given it fail, its toast shows, and
  the waiting runs go to the new kernel, whose they then are: should it
  die too, they fail with it.
- **An output's provenance moves at its run's first event.** A run given
  doesn't change what the shown output was made by: the header says
  Queued (and Stale, if it was) until the run starts, when the old output
  goes and the new run's code becomes the output's. A run cancelled, or
  failed before it started, leaves the output, its Stale and its last
  state as they were (a run that never started says Failed only when the
  kernel died or wouldn't start).
- **Restart doesn't start a kernel.** Restart Kernel stops the kernel (its
  shutdown, which waits up to the grace period, on a background thread),
  marks outputs stale, and the next run starts a new one, as the spec says.
- **Where a kernel runs.** A file's cells run if its own folder is
  trusted by `kiln_shell::trust` (its nearest decided ancestor's decision),
  which is also what its header shows: a folder under a trusted root can be
  untrusted itself (Trust, and nothing runs), and one under an untrusted
  root trusted (it runs). The kernel runs in the workbench's root when the
  file is under it and the root is trusted, else in the file's folder.
  Checked on the main thread for the toast, then again by
  `TrustedFolder::check` off it. A kernel keeps the two folders it was
  started for, as named and as resolved (a file reached through a link has
  a real folder decided apart from the link's), and runs only while all of
  them are trusted: on every trust change,
  and before it's handed each cell, a kernel whose folder or file's folder
  is no longer trusted is stopped, its waiting runs cancelled and its
  running one failed; the next run starts another where it may run then. The
  header's Trust item runs `notebook.trust_folder` for its own file, which
  asks the question a folder opened for the first time is asked
  (`trust::prompt`) about the file's folder, and records the answer for
  that folder, never the root in its place (Trust This Folder trusts the
  root). The refusal toast has no button: it would act on whichever editor
  is active when it's clicked, and the file's header, which offers Trust,
  is right there.
- **Python environment.** The kernel's interpreter is nb1's
  `notebook_kernel::interpreter`, given the window's
  `lsp.python_environment`: `Pane::reload_settings` keeps the window's
  effective value on the pane (a project file's included: a kernel only
  ever runs in a trusted folder, where that layer applies; a split's pane
  copies it), the command reads the active pane's, and until a reload the
  app's (`kiln::GlobalSettings`) stand in.
- **Status and strings.** The status item (`notebook.kernel`, right side,
  just left of the language server's) is set on every workbench window's
  status bar for its active editor, as `plugin_paint.rs` finds the windows,
  whenever a kernel's state or a pane's active editor changes; deferred,
  since a command runs inside its workbench's update. The notebook's strings, the toasts' and the
  status item's included, are in `lens.ftl` under `workbench-lens-notebook-`,
  as the scope had it.
- **Keys.** `shift-enter` (Run Cell and Advance) and `ctrl-enter` (Run
  Cell) in `editor && notebook`, on every platform, after the editor's own
  bindings: at equal context depth the later entry wins, so in a gated
  editor `ctrl-enter` no longer inserts a line below (off macOS), in vim's
  normal mode and insert mode alike. Every other editor keeps it. macOS's
  `cmd-enter` (Insert Line Below, and Accept All in a proposal) is left
  alone.
- **Accessibility.** Header items are lens rows, which have lens targets
  (`fe-gpui` `view/lens_targets.rs`). Output rows are host text block rows,
  which the editor's AccessKit text node doesn't read: it is one text node
  of the buffer's display rows, keyed by buffer offsets. So, as a lens row's
  plain text is, each line in view of a host's text block
  (`HostBlockKind::Lines`) is a Label node with its text, over the row it's
  drawn on, in the same layer and in reading order with the lens items
  (`host_blocks::line_targets`, ids `EditorView::host_line_id`). That reaches
  a diff view's inline deletions too.
