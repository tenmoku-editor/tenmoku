//! `:undol[ist]` (`:help :undolist`): the leaves of the undo tree of the
//! typing origin, as a [`Pick`] for the host to show, with nvim's columns
//! (`number changes  when  saved`) and order, by change number: one row per
//! change no other was made after, on every branch fe-buffer keeps. `number`
//! is its change number, `changes` how many changes lead to it from before
//! the first, `when` the time it was made, and `saved` the number of the
//! newest file write of its state, if any (the count `:earlier {N}f` and
//! `:later {N}f` go by). As nvim prints it, `when` is "N seconds ago" under
//! 100 seconds, then the local time as `HH:MM:SS` under 12 hours and as
//! `YYYY/MM/DD HH:MM:SS` after, in the local time the host gives
//! (`VimState::set_utc_offset`, which fe-gpui's editor sets from
//! `kiln_platform::local_time`; fe-vim reads no time zone itself, so UTC
//! without one, and `VimState::set_clock` fakes the clock in tests). Choosing a row goes to that change as `:undo {N}` does. With no
//! change at all, nvim's "Nothing to undo" and no list. It takes no range,
//! no `!` and no argument; `:undo` is not it (`:undol` at least).

use fe_buffer::UndoTree;
use fe_command::{Actor, Dispatched, Effect};
use fe_editor::commands::origin;
use kiln_l10n::tr;

use super::super::{Address, ExError, Handled, HostCommand, Pick, PickRow, PickThen, uncommented};
use super::{Check, Entry};
use crate::VimTarget;

pub(super) const COMMAND: Entry = Entry {
    name: "undolist",
    min: 5,
    edits: false,
    parse,
    run,
};

fn parse(after: &str, _check: &mut Check<'_>) -> Result<String, ExError> {
    if after.starts_with('!') {
        return Err(ExError::NoBang);
    }
    match uncommented(after).trim_matches([' ', '\t']) {
        "" => Ok(String::new()),
        trailing => Err(ExError::Trailing(trailing.to_string())),
    }
}

fn run(
    target: &mut VimTarget<'_>,
    actor: &Actor,
    _lines: Option<(i64, i64)>,
    range: &[Address],
    _args: &str,
) -> Result<Handled, ExError> {
    if !range.is_empty() {
        return Err(ExError::NoRange);
    }
    let tree = target.model.buffer().undo_tree(&origin(actor));
    if tree.nodes.is_empty() {
        target.state.message = Some(tr!("vim-undolist-nothing").to_string());
        return Ok(Ok(Dispatched::new(Effect::Notify)));
    }
    let clock = &target.state.clock;
    let now = (clock.now)();
    let rows = leaves(&tree)
        .map(|seq| {
            let node = tree.node(seq).expect("a leaf is a node");
            let when = when(now, node.at_unix_ms, (clock.utc_offset)(node.at_unix_ms));
            let saved = (node.saves.last()).map_or_else(String::new, u64::to_string);
            PickRow {
                cells: vec![
                    seq.to_string(),
                    tree.path(seq).len().to_string(),
                    when,
                    saved,
                ],
                then: PickThen::Undo(seq),
            }
        })
        .collect();
    target.state.host_command = Some(HostCommand::Pick(Pick {
        title: tr!("vim-undolist-title").to_string(),
        header: tr!("vim-undolist-header").to_string(),
        rows,
    }));
    Ok(Ok(Dispatched::new(Effect::Notify)))
}

/// The change numbers of `tree`'s leaves, in order.
fn leaves(tree: &UndoTree) -> impl Iterator<Item = u64> + '_ {
    (tree.nodes.iter())
        .filter(|node| tree.children(node.seq).next().is_none())
        .map(|node| node.seq)
}

/// When a change made at `at` (milliseconds since the Unix epoch) was, as
/// `:undolist` says it at `now`, with the local time `offset` seconds east
/// of UTC then.
fn when(now: u64, at: u64, offset: i32) -> String {
    let (now, at) = (now / 1000, at / 1000);
    let age = now.saturating_sub(at);
    if age < 100 {
        return tr!("vim-undolist-seconds-ago", seconds = age).to_string();
    }
    let local = i64::try_from(at).unwrap_or(i64::MAX) + i64::from(offset);
    let (days, second) = (local.div_euclid(86_400), local.rem_euclid(86_400));
    let time = format!(
        "{:02}:{:02}:{:02}",
        second / 3600,
        second / 60 % 60,
        second % 60
    );
    if age < 12 * 3600 {
        return time;
    }
    let (year, month, day) = civil(days);
    // strftime's `%Y/%m/%d %H:%M:%S`, as nvim prints it in every language.
    format!("{:04}/{:02}/{:02} {}", year, month, day, time)
}

/// The proleptic Gregorian date `days` after 1970-01-01.
fn civil(days: i64) -> (i64, i64, i64) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let of_era = days.rem_euclid(146_097);
    let year_of_era = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * of_year + 2) / 153;
    let day = of_year - (153 * shifted + 2) / 5 + 1;
    let month = if shifted < 10 {
        shifted + 3
    } else {
        shifted - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::{civil, when};

    #[test]
    fn dates_are_gregorian() {
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(-1), (1969, 12, 31));
        assert_eq!(civil(11_016), (2000, 2, 29));
        assert_eq!(civil(20_795), (2026, 12, 8));
    }

    #[test]
    fn when_reads_as_nvim_prints_it() {
        // 2026-12-08 02:48:09 UTC.
        let now = 1_796_698_089_000;
        let ago = |seconds: u64| now - seconds * 1000;
        assert_eq!(when(now, ago(0), 0), "0 seconds ago");
        assert_eq!(when(now, ago(1), 0), "1 second ago");
        assert_eq!(when(now, ago(99), 0), "99 seconds ago");
        assert_eq!(when(now, ago(100), 0), "02:46:29");
        assert_eq!(when(now, ago(43_199), 0), "14:48:10");
        assert_eq!(when(now, ago(43_200), 0), "2026/12/07 14:48:09");
        assert_eq!(when(now, ago(86_400), 3600), "2026/12/07 03:48:09");
        // A clock that went back reads as just now.
        assert_eq!(when(ago(5), now, 0), "0 seconds ago");
    }
}
