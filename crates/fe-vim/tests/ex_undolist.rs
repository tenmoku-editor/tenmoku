//! `:undolist` as the host receives it: a `HostCommand::Pick` whose rows are
//! nvim's list of the undo tree's leaves, and whose choice goes to that
//! change as `:undo {N}` does.
//!
//! The nvim probe each test follows (nvim 0.12.6, `--clean --headless`, the
//! text set with `undolevels` at -1, keys through `nvim_feedkeys(keys, 'xt')`
//! and `execute('undolist')`), on "abc\ndef": `x u jx x`, `:w`, `u u`,
//! `ggiQ<Esc>` lists
//!
//! ```text
//! number changes  when               saved
//!      1       1  0 seconds ago
//!      3       2  0 seconds ago        1
//!      4       1  0 seconds ago
//! ```
//!
//! and `:undo 3` then leaves "abc\nf". Before any change it says "Nothing
//! to undo"; `:undolist!` is E477, `:2undolist` E481 and `:undolist x`
//! E488, and `:undol` lists the same.

use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

use fe_vim::{HeadlessVim, HostCommand, Pick};

const TEXT: &str = "abc\ndef";

/// 2026-12-08 02:48:09 UTC, in milliseconds.
const NOW: u64 = 1_796_698_089_000;

/// A vim whose buffer and `:undolist` read `now`.
fn clocked(now: &Arc<AtomicU64>) -> HeadlessVim {
    let mut vim = HeadlessVim::new(TEXT, (0, 0));
    let clock = now.clone();
    vim.model_mut()
        .buffer_mut()
        .set_clock(move || clock.load(Ordering::Relaxed));
    let clock = now.clone();
    vim.state_mut()
        .set_clock(move || clock.load(Ordering::Relaxed), |_| 0);
    vim
}

/// The probe's tree: leaves 1, 3 (saved) and 4.
fn three_leaves(now: &Arc<AtomicU64>) -> HeadlessVim {
    let mut vim = clocked(now);
    vim.feed("xujxx").unwrap();
    vim.model_mut().buffer_mut().did_save();
    vim.feed("uuggiQ<Esc>").unwrap();
    assert_eq!(vim.text(), "Qabc\ndef");
    vim
}

fn picked(vim: &mut HeadlessVim, line: &str) -> Pick {
    vim.feed(&format!(":{line}<CR>")).unwrap();
    assert!(!vim.state().failed(), ":{line}");
    match vim.state_mut().take_host_command() {
        Some(HostCommand::Pick(pick)) => pick,
        other => panic!(":{line}: {other:?}"),
    }
}

fn cells(pick: &Pick) -> Vec<Vec<&str>> {
    pick.rows
        .iter()
        .map(|row| row.cells.iter().map(String::as_str).collect())
        .collect()
}

#[test]
fn undolist_rows_are_the_leaves() {
    let now = Arc::new(AtomicU64::new(NOW));
    let mut vim = three_leaves(&now);
    let pick = picked(&mut vim, "undolist");
    assert_eq!(pick.header, "number changes  when               saved");
    assert_eq!(
        cells(&pick),
        [
            ["1", "1", "0 seconds ago", ""],
            ["3", "2", "0 seconds ago", "1"],
            ["4", "1", "0 seconds ago", ""],
        ]
    );
    // Listing goes nowhere.
    assert_eq!(vim.text(), "Qabc\ndef");

    // As time passes, the ages and then the times they were made.
    for (later, when) in [
        (1, "1 second ago"),
        (99, "99 seconds ago"),
        (100, "02:48:09"),
        (43_200, "2026/12/08 02:48:09"),
    ] {
        now.store(NOW + later * 1000, Ordering::Relaxed);
        let pick = picked(&mut vim, "undolist");
        assert_eq!(pick.rows[2].cells[2], when, "{later} s on");
    }
}

#[test]
fn undolist_choosing_a_row_goes_there() {
    let now = Arc::new(AtomicU64::new(NOW));
    let mut vim = three_leaves(&now);
    let pick = picked(&mut vim, "undolist");
    let invocation = pick.rows[1]
        .then
        .invocation()
        .context(fe_vim::context(vim.state()));
    vim.dispatch(&invocation).unwrap();
    assert_eq!(vim.text(), "abc\nf");
    // Where `:undo 3` goes, caret and all, and on from there the same.
    let mut twin = three_leaves(&now);
    twin.feed(":undo 3<CR>").unwrap();
    assert_eq!((vim.text(), vim.cursor()), (twin.text(), twin.cursor()));
    for keys in ["u", "g-", "g+", "<C-r>"] {
        vim.feed(keys).unwrap();
        twin.feed(keys).unwrap();
        assert_eq!(
            (vim.text(), vim.cursor()),
            (twin.text(), twin.cursor()),
            "then {keys}"
        );
    }
}

#[test]
fn undolist_with_no_changes() {
    let now = Arc::new(AtomicU64::new(NOW));
    let mut vim = clocked(&now);
    vim.feed(":undolist<CR>").unwrap();
    assert_eq!(vim.state().message(), Some("Nothing to undo"));
    assert!(vim.state_mut().take_host_command().is_none());
    assert!(!vim.state().failed());
}

#[test]
fn undolist_abbreviation() {
    let now = Arc::new(AtomicU64::new(NOW));
    let mut vim = three_leaves(&now);
    let whole = cells(&picked(&mut vim, "undolist")).concat().join(" ");
    for line in ["undol", "undoli", "undolis", "undolist \" a comment"] {
        let pick = picked(&mut vim, line);
        assert_eq!(cells(&pick).concat().join(" "), whole, ":{line}");
    }
    // `:undo` is `:undo` (one change back), not the list.
    vim.feed(":undo<CR>").unwrap();
    assert!(vim.state_mut().take_host_command().is_none());
    assert_eq!(vim.text(), TEXT);
    // nvim's errors for what it takes none of.
    for (line, error) in [
        ("undolist!", "E477: No ! allowed"),
        ("2undolist", "E481: No range allowed"),
        ("undolist x", "E488: Trailing characters: x"),
    ] {
        let mut vim = three_leaves(&now);
        let _ = vim.feed(&format!(":{line}<CR>"));
        assert!(vim.state().failed(), ":{line}");
        assert_eq!(vim.state().message(), Some(error), ":{line}");
        assert!(vim.state_mut().take_host_command().is_none(), ":{line}");
    }
}
