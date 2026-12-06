//! A plugin's kept log is held to a byte budget beside its line count: the oldest lines go first.

use crate::plugin_log::{MAX_BYTES, MAX_LINES, PluginLogs, tab_rebuilds};

#[test]
fn two_thousand_lines_of_16_kib_keep_at_most_a_mebibyte() {
    let logs = PluginLogs::default();
    for number in 0..2000 {
        logs.push(
            "noisy",
            log::Level::Info,
            format!("{number:04}{}", "x".repeat((16 << 10) - 4)),
        );
    }
    let kept = logs.lines("noisy");
    let bytes: usize = kept.iter().map(|line| line.message.len()).sum();
    assert!(bytes <= MAX_BYTES, "{bytes}");
    assert_eq!(kept.len(), MAX_BYTES / (16 << 10));
    assert!(kept.len() < MAX_LINES);
    assert!(kept.last().unwrap().message.starts_with("1999"));
    assert!(kept[0].message.starts_with("1936"));
}

#[test]
fn a_line_over_the_budget_is_cut_to_it() {
    let logs = PluginLogs::default();
    logs.push("big", log::Level::Info, "é".repeat(MAX_BYTES));
    let kept = logs.lines("big");
    assert_eq!(kept.len(), 1);
    assert!(kept[0].message.len() <= MAX_BYTES);
    assert!(kept[0].message.capacity() <= MAX_BYTES);
}

/// A tab below the line limit that crosses the byte budget shows the kept lines again, and one
/// that doesn't just adds the new ones.
#[test]
fn a_following_tab_matches_the_kept_lines_across_the_byte_budget() {
    let logs = PluginLogs::default();
    let line = "x".repeat(16 << 10);
    for _ in 0..64 {
        logs.push("tab", log::Level::Info, line.clone());
    }
    let (seen, kept, first) = (64, logs.lines("tab").len() as u64, 0);
    assert_eq!(kept, 64);
    assert!(!tab_rebuilds(kept, seen, seen, first));
    logs.push("tab", log::Level::Info, line);
    let newest = 65;
    let retained_first = newest - logs.lines("tab").len() as u64;
    assert_eq!(retained_first, 1);
    assert!(tab_rebuilds(kept, seen, newest, retained_first));
}
