//! `:ea[rlier]` and `:lat[er]` (`:help :earlier`, `:help :later`): back
//! (or forward) through the undo tree by changes, by time or by file write,
//! over every branch fe-buffer keeps, as nvim goes (`:help
//! undo-branches`). `g-` and `g+` are `:earlier` and `:later` with a count
//! (see `g_operators.rs`). The rules below are fitted to nvim 0.12, probed
//! with `nvim --clean --headless`; `history::plan` picks the goal and
//! `history::travel` goes there.
//!
//! - `:earlier {N}` and `:later {N}` (`N` 1 when left out) go to the state
//!   whose change number is the current state's less (or more) `N`, on
//!   whatever branch: after `x`, `u`, `x`, `:earlier` is back to the first
//!   `x`'s text. Below 0 is the state before the first change; above the
//!   last change made, that change.
//! - `{N}s`, `{N}m`, `{N}h` and `{N}d` count whole seconds, from the second
//!   the current state counts from: the second the change last undone or
//!   redone was made in, or, after a new change, the second after the one
//!   it was made in. Going back, the change made nearest to that second
//!   less `N` of those at or below the current change number is the one to
//!   go back before (undone, it's what `<C-r>` makes again); going forward,
//!   of those above it, the one nearest that second plus `N` is the one to
//!   go to. Two changes made in the same second: back the older, forward
//!   the newer; two equally near otherwise, the first from the root down,
//!   each state's newest child first. A time at or before 1970 is the
//!   state before the first change.
//! - `{N}f` counts file writes. Each state holds its newest write (nvim
//!   keeps one a state). The write steps count from is the newest write,
//!   unless an undo or redo since went over a saved state: redoing to it
//!   counts from its write, undoing it from the write before. Back, `N`
//!   writes before that one, the changes since a write, if the current
//!   state isn't a saved one, counting as one; at or before the first,
//!   the state before the first change. Forward, `N` after it; past the
//!   newest write, the newest change made. A write some state holds is
//!   where it goes, whichever branch and whichever way; otherwise the
//!   nearest write that way, as for time (back, before its change).
//!   `0f` is the write counted from. So `:earlier 1f` with changes since
//!   the last write reverts them, and a write made on a branch since
//!   abandoned is gone to as any other. A write while the text was no state
//!   of the tree (see `fe_buffer::UndoNode::with`) is on no state.
//!
//! fe-buffer times changes in milliseconds; nvim in seconds, which these
//! count by. The second and the write counted from are those fe-vim's own
//! undo, redo and walks left; after a step taken outside vim (the editor's
//! Undo), the second is the one just after the current change's, or the
//! one the change redo would make again was made in, if any, and the
//! write is the newest. Going past the oldest or newest state stops there
//! and doesn't fail, as in nvim (which says "Already at oldest change"). A
//! walk another origin's edit would clobber fails before changing
//! anything, which stops a `|` chain. Any other argument is `E475: Invalid
//! argument`; neither takes a range or a `!`. Neither starts a transaction
//! of its own, and `.` doesn't repeat them.

use fe_command::Actor;

use super::super::{Address, ExError, Handled, uncommented};
use super::{Check, Entry};
use crate::{
    VimTarget,
    history::{self, Measure},
};

pub(super) const EARLIER: Entry = Entry {
    name: "earlier",
    min: 2,
    edits: true,
    parse,
    run: run_earlier,
};

pub(super) const LATER: Entry = Entry {
    name: "later",
    min: 3,
    edits: true,
    parse,
    run: run_later,
};

/// How far `:earlier` or `:later` goes.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Step {
    Changes(u64),
    Millis(u64),
    Writes(u64),
}

/// `arg`, trimmed, read as a [`Step`]: digits and at most one unit after
/// them, nothing between.
fn read(arg: &str) -> Option<Step> {
    if arg.is_empty() {
        return Some(Step::Changes(1));
    }
    let digits = arg.len() - arg.trim_start_matches(|ch: char| ch.is_ascii_digit()).len();
    if digits == 0 {
        return None;
    }
    let count = arg[..digits].parse::<u64>().unwrap_or(u64::MAX);
    let unit: u64 = match &arg[digits..] {
        "" => return Some(Step::Changes(count)),
        "f" => return Some(Step::Writes(count)),
        "s" => 1_000,
        "m" => 60_000,
        "h" => 3_600_000,
        "d" => 86_400_000,
        _ => return None,
    };
    Some(Step::Millis(count.saturating_mul(unit)))
}

/// The argument, trimmed and checked.
fn parse(after: &str, _check: &mut Check<'_>) -> Result<String, ExError> {
    if after.starts_with('!') {
        return Err(ExError::NoBang);
    }
    let arg = uncommented(after).trim_matches([' ', '\t']);
    match read(arg) {
        Some(_) => Ok(arg.to_string()),
        None => Err(ExError::InvalidArgument(arg.to_string())),
    }
}

fn run_earlier(
    target: &mut VimTarget<'_>,
    actor: &Actor,
    _lines: Option<(i64, i64)>,
    range: &[Address],
    args: &str,
) -> Result<Handled, ExError> {
    travel(target, actor, range, args, false)
}

fn run_later(
    target: &mut VimTarget<'_>,
    actor: &Actor,
    _lines: Option<(i64, i64)>,
    range: &[Address],
    args: &str,
) -> Result<Handled, ExError> {
    travel(target, actor, range, args, true)
}

fn travel(
    target: &mut VimTarget<'_>,
    actor: &Actor,
    range: &[Address],
    args: &str,
    later: bool,
) -> Result<Handled, ExError> {
    if !range.is_empty() {
        return Err(ExError::NoRange);
    }
    let step = read(args).ok_or_else(|| ExError::InvalidArgument(args.to_string()))?;
    let (count, measure) = match step {
        Step::Changes(count) => (count, Measure::Changes),
        Step::Millis(millis) => (millis / 1000, Measure::Seconds),
        Step::Writes(count) => (count, Measure::Writes),
    };
    let count = i64::try_from(count).unwrap_or(i64::MAX);
    let step = if later { count } else { -count };
    Ok(history::travel(target, actor, step, measure))
}

#[cfg(test)]
mod tests {
    use super::{Step, read};

    #[test]
    fn arguments_read_as_nvim_reads_them() {
        assert_eq!(read(""), Some(Step::Changes(1)));
        assert_eq!(read("0"), Some(Step::Changes(0)));
        assert_eq!(read("12"), Some(Step::Changes(12)));
        assert_eq!(read("10s"), Some(Step::Millis(10_000)));
        assert_eq!(read("2m"), Some(Step::Millis(120_000)));
        assert_eq!(read("1h"), Some(Step::Millis(3_600_000)));
        assert_eq!(read("1d"), Some(Step::Millis(86_400_000)));
        assert_eq!(read("3f"), Some(Step::Writes(3)));
        assert_eq!(read("99999999999999999999d"), Some(Step::Millis(u64::MAX)));
        for bad in ["s", "f", "x", "1x", "1 s", "1sf", "-1", "+1", "1.5s"] {
            assert_eq!(read(bad), None, "{bad}");
        }
    }
}
