//! fe-vim over the undo tree against recorded Neovim:
//! `tests/corpus/undo_tree.toml` and its expectations, which the ignored
//! recorder in `tests/oracle.rs` writes. `g-`, `g+`, `:earlier {N}`,
//! `:later {N}` and `:undo {N}` across branches, and `u` and `<C-r>` after
//! them; the buffer, caret, mode, registers and marks are nvim's (`a`-`z`
//! and the visual marks; the `*_extent_*` cases jump to `'[` and `']`).

#[allow(dead_code)]
use crate::support;

use support::{check, load};

#[test]
fn undo_tree_matches_neovim() {
    let recorded = load("undo_tree").unwrap();
    assert!(recorded.len() >= 20, "undo_tree: {} cases", recorded.len());
    // What the card asks the corpus to cover, by case name.
    for name in [
        "g_minus_crosses_to_the_abandoned_branch",
        "g_plus_back_to_the_newest",
        "counted_g_minus",
        "earlier_count_steps_like_g_minus",
        "later_count_steps_like_g_plus",
        "undo_n_jumps_to_a_change",
        "undo_zero_goes_to_the_original",
        "u_after_g_minus_walks_that_branch",
        "ctrl_r_after_undo_n_walks_that_branch",
        "g_minus_at_the_oldest_stays",
        "undo_n_unknown_fails",
        "marks_after_g_minus",
        // `'[` and `']`, which the recorder doesn't read, by jumping there.
        "rows_g_minus_extent_start",
        "rows_g_minus_extent_end",
        "rows_undo_n_extent_start",
        "rows_undo_n_extent_end",
        "rows_g_plus_extent_end",
        "rows_earlier_extent_end",
    ] {
        assert!(
            recorded.iter().any(|case| case.name == name),
            "undo_tree: no case {name}"
        );
    }
    // An unknown number is an error, so it must be the case's last key.
    let unknown = recorded
        .iter()
        .find(|case| case.name == "undo_n_unknown_fails")
        .unwrap();
    assert!(unknown.keys.ends_with(":undo 7<CR>"), "{}", unknown.keys);
    let failures: Vec<String> = recorded
        .iter()
        .filter_map(|case| check(case).err())
        .collect();
    assert!(
        failures.is_empty(),
        "undo_tree: {} of {} cases differ from nvim:\n{}",
        failures.len(),
        recorded.len(),
        failures.join("\n")
    );
}
