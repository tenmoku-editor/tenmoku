# v1 `.undo` fixture

`main.rs.undo` is a v1 undo record (magic `feundo\0\n`, VERSION 1) written by
the base build, commit 21bfc8694 (main before T852 added the `.undotree`
sidecar), so `tests/undo_tree_store.rs` can check that this build reads what
0.4.0-preview.1 writes, and writes the same bytes for the same history.

It was made by a throwaway integration test in `crates/fe-buffer/tests/`, run
at that commit with `cargo test -p fe-buffer --test make_v1_fixture`, then
deleted:

```rust
let now = Arc::new(AtomicU64::new(0));
let mut buffer = Buffer::new("fn main() {}\n");
let clock = now.clone();
buffer.set_clock(move || clock.load(Ordering::Relaxed)); // a fixed clock
now.store(1_767_225_600_000, Ordering::Relaxed);
buffer.edit([(11..11, "\n    let a = 1;\n")], Origin::User);
now.store(1_767_225_601_000, Ordering::Relaxed);
buffer.start_transaction(Origin::User);
buffer.edit([(29..29, "    ")], Origin::User);
buffer.edit([(33..33, "b")], Origin::User);
buffer.edit([(34..34, "é;\n")], Origin::User);
buffer.end_transaction();
now.store(1_767_225_602_000, Ordering::Relaxed);
buffer.edit([(3..7, "start"), (24..25, "2")], Origin::User);
now.store(1_767_225_603_000, Ordering::Relaxed);
buffer.edit([(0..2, "")], Origin::User);
buffer.undo(user).unwrap();
buffer.undo(user).unwrap();
let record = buffer.export_undo().unwrap();
let dir = tempfile::tempdir().unwrap();
let store = UndoStore::new(dir.path());
let path = Path::new("/fixture/undo_v1/main.rs"); // a fixed path
store.write(path, &record).unwrap();
std::fs::copy(store.file_of(path).unwrap(), "tests/fixtures/undo_v1/main.rs.undo").unwrap();
```

The record has four entries, the last two undone. Its text is
`"fn main() {\n    let a = 1;\n}\n    bé;\n"`. On that build, `u` until
there's nothing to undo gave

1. `"fn main() {\n    let a = 1;\n}\n"`
2. `"fn main() {}\n"`

and `<C-r>` until there's nothing to redo then gave

1. `"fn main() {\n    let a = 1;\n}\n"`
2. `"fn main() {\n    let a = 1;\n}\n    bé;\n"`
3. `"fn start() {\n    let a = 2;\n}\n    bé;\n"`
4. `" start() {\n    let a = 2;\n}\n    bé;\n"`

The record is keyed by the path's bytes, so the tests that read it run on
Unix only, where `/fixture/undo_v1/main.rs` is already absolute.
