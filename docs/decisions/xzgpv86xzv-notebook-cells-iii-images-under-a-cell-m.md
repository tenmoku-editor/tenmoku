# Notebook cells III: images under a cell (T699, Mac T1981)

Code: `crates/fe-workbench/src/notebook_images.rs` (its module doc is the
reference), `notebook.rs` (output model and block layout),
`notebook_kernel.py` / `notebook_kernel.rs` (the `image` message).

- **One ordered piece list per cell.** A cell's output is lines plus images,
  each image remembering how many lines came before it. `CellState::layout`
  turns that into pieces (runs of one tint, images) and a block is one piece,
  so text before and after an image keeps emission order. Past the 30-row
  text cap, images stay and come after the `… N more lines` row.
- **Rows come from a measurement, not from fe-gpui.** `EditorView::line_height`
  is private, so the layer measures a placed image block (bounds height over
  rows, and its width) and tells the hub (`Calibration`); the hub places the
  blocks again when it changed. The first frame uses 20 px and 800 px, the
  next is right. fe-gpui is untouched.
- **IHDR first, then GPUI's decoder.** The header is read in the host with no
  decoder: over 8192 a side, or not a PNG, shows `Image could not be shown`
  and is never decoded. fe-gpui's `MAX_BYTES`/`MAX_PIXELS` are `pub(crate)`,
  so they aren't reused: 8192 squared is under its 100 million pixels, and the
  byte cap is 8 MiB (`notebook_kernel::MAX_IMAGE`, one constant for the
  kernel's cap and the host's).
- **The decoded picture is a drop guard.** `Picture` counts itself in a
  thread-local (`live()`, what the tests assert) and hands its pixels to a
  retire list the layer drains into `window.drop_image` at the next draw.
- **Restart lets the pixels go.** C3 says the live count is zero after a
  restart, while nb2 keeps outputs after one. Both hold: the output stays, an
  image block becomes the text row `Image cleared by the kernel restart`.
- **A click copies.** There is no image tab for bytes, and nothing is written
  to disk, so a press on a drawn image puts the PNG on the clipboard.
- **base64 in the reader thread.** The kernel's `b64` is decoded while the
  line is parsed, off the main thread; an invalid one ends the kernel like any
  bad message. `fe-workbench` gains `base64` (already in the workspace).
- **matplotlib** is never imported by the kernel. `MPLBACKEND=agg` is set at
  start unless the environment names a file backend; the namespace's
  `__import__` notices pyplot and makes `plt.show()` send the figures; the end
  of a cell sends the rest and closes them. C5 ran with a venv inside the
  worktree (`PATH=<venv>/bin`), 3.11.2.
