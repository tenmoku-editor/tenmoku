// SPDX-License-Identifier: Apache-2.0

//! The clipboard history: order, merges, what's skipped, eviction and pins.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::clipboard_history::{ClipboardHistory, Limits, Origin, OriginKind};

fn at(seconds: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(seconds)
}

fn copy() -> Origin {
    Origin::new(OriginKind::Copy)
}

/// The texts, top to bottom.
fn texts(history: &ClipboardHistory) -> Vec<&str> {
    history.entries().map(|entry| &*entry.text).collect()
}

fn limits(max_entries: usize, max_entry_bytes: usize, max_total_bytes: usize) -> Limits {
    Limits {
        max_entries,
        max_entry_bytes,
        max_total_bytes,
    }
}

/// Records each text, a second apart.
fn recorded(limits: Limits, items: &[&str]) -> ClipboardHistory {
    let mut history = ClipboardHistory::new(limits);
    for (ix, text) in items.iter().enumerate() {
        assert!(
            history.record(text, copy(), at(ix as u64)).is_some(),
            "{text}"
        );
    }
    history
}

#[test]
fn the_default_limits() {
    assert_eq!(Limits::default(), limits(100, 512 * 1024, 16 * 1024 * 1024));
}

#[test]
fn newest_first_with_pins_on_top() {
    let mut history = recorded(Limits::default(), &["a", "b", "c", "d"]);
    assert_eq!(texts(&history), ["d", "c", "b", "a"]);

    let id = |history: &ClipboardHistory, text: &str| {
        (history.entries())
            .find(|entry| &*entry.text == text)
            .unwrap()
            .id
    };
    let (a, c) = (id(&history, "a"), id(&history, "c"));
    assert!(history.set_pinned(a, true));
    assert!(history.set_pinned(c, true));
    // The newest pin first, then the rest newest first.
    assert_eq!(texts(&history), ["c", "a", "d", "b"]);
    assert!(history.get(c).unwrap().pinned);
    assert!(!history.get(id(&history, "d")).unwrap().pinned);

    // A new text goes to the top of the unpinned.
    history.record("e", copy(), at(10));
    assert_eq!(texts(&history), ["c", "a", "e", "d", "b"]);

    // Unpinned, an entry rejoins the rest where its last record puts it.
    assert!(history.set_pinned(c, false));
    assert_eq!(texts(&history), ["a", "e", "d", "c", "b"]);
    assert!(!history.get(c).unwrap().pinned);

    // No such entry.
    assert!(!history.set_pinned(999, true));
    assert!(!history.set_pinned(999, false));
}

#[test]
fn ids_are_distinct_and_stable() {
    let mut history = ClipboardHistory::new(Limits::default());
    let a = history.record("a", copy(), at(0)).unwrap();
    let b = history.record("b", copy(), at(1)).unwrap();
    assert_ne!(a, b);
    assert_eq!(&*history.get(a).unwrap().text, "a");
    assert_eq!(history.record("a", copy(), at(2)), Some(a));
    assert_eq!(history.get(999), None);
}

#[test]
fn a_text_equal_to_the_newest_merges_into_it() {
    let mut history = ClipboardHistory::new(Limits::default());
    let first = history.record("line\n", copy(), at(1)).unwrap();
    // vim's "+yy: the clipboard write and the register, one entry.
    let yank = Origin {
        kind: OriginKind::Yank,
        register: Some('+'),
        linewise: true,
        sensitive: false,
    };
    assert_eq!(history.record("line\n", yank, at(2)), Some(first));
    assert_eq!(history.len(), 1);
    let entry = history.get(first).unwrap();
    assert_eq!(entry.origin, yank);
    assert_eq!(entry.at, at(2));
    assert_eq!(history.total_bytes(), 5);
}

#[test]
fn an_older_duplicate_moves_up() {
    let mut history = recorded(Limits::default(), &["a", "b", "c"]);
    let a = history.entries().last().unwrap().id;
    let cut = Origin::new(OriginKind::Cut);
    assert_eq!(history.record("a", cut, at(9)), Some(a));
    assert_eq!(texts(&history), ["a", "c", "b"]);
    let entry = history.get(a).unwrap();
    assert_eq!((entry.origin, entry.at), (cut, at(9)));
    assert_eq!(history.total_bytes(), 3);

    // A pinned text merges into its pin, which stays where it is.
    let b = history.entries().last().unwrap().id;
    assert!(history.set_pinned(b, true));
    assert_eq!(history.record("b", copy(), at(10)), Some(b));
    assert_eq!(texts(&history), ["b", "a", "c"]);
    assert!(history.get(b).unwrap().pinned);
    assert_eq!(history.get(b).unwrap().at, at(10));
}

#[test]
fn sensitive_whitespace_and_oversize_text_is_skipped() {
    let mut history = ClipboardHistory::new(limits(100, 8, 1024));
    let secret = Origin {
        sensitive: true,
        ..copy()
    };
    assert_eq!(history.record("sk-ant-x", secret, at(0)), None);
    assert_eq!(history.record("", copy(), at(0)), None);
    assert_eq!(history.record(" \t\n \u{3000}", copy(), at(0)), None);
    assert_eq!(history.record("123456789", copy(), at(0)), None);
    assert!(history.is_empty());
    assert_eq!(history.total_bytes(), 0);

    // Exactly the entry limit is kept, and so is text around whitespace.
    assert!(history.record("12345678", copy(), at(0)).is_some());
    assert!(history.record(" x ", copy(), at(0)).is_some());
    assert_eq!(texts(&history), [" x ", "12345678"]);

    // A sensitive copy of a recorded text doesn't touch its entry.
    assert_eq!(history.record("12345678", secret, at(5)), None);
    assert_eq!(texts(&history), [" x ", "12345678"]);
}

#[test]
fn count_eviction_keeps_pins() {
    let mut history = recorded(limits(3, 100, 1000), &["a", "b", "c"]);
    let a = history.entries().last().unwrap().id;
    assert!(history.set_pinned(a, true));
    history.record("d", copy(), at(3));
    history.record("e", copy(), at(4));
    // Pins don't count: three unpinned beside the pin.
    assert_eq!(texts(&history), ["a", "e", "d", "c"]);
    history.record("f", copy(), at(5));
    assert_eq!(texts(&history), ["a", "f", "e", "d"]);
    assert_eq!(history.total_bytes(), 4);

    // Unpinning past the count evicts the oldest unpinned: the old pin.
    assert!(history.set_pinned(a, false));
    assert_eq!(texts(&history), ["f", "e", "d"]);
    assert_eq!(history.get(a), None);
}

#[test]
fn a_pin_recorded_again_rejoins_the_rest_as_the_newest() {
    let mut history = recorded(limits(3, 100, 1000), &["a", "b", "c"]);
    let a = history.entries().last().unwrap().id;
    assert!(history.set_pinned(a, true));
    history.record("d", copy(), at(3));
    assert_eq!(texts(&history), ["a", "d", "c", "b"]);

    // Recording the pinned text again leaves the pin where it is...
    assert_eq!(history.record("a", copy(), at(4)), Some(a));
    assert_eq!(texts(&history), ["a", "d", "c", "b"]);
    // ...but unpinned, it's the newest, and the oldest goes for the count.
    assert!(history.set_pinned(a, false));
    assert_eq!(texts(&history), ["a", "d", "c"]);
    assert!(history.get(a).is_some());
}

#[test]
fn the_byte_cap_evicts_the_oldest() {
    let mut history = recorded(limits(100, 100, 10), &["aaa", "bbb", "ccc"]);
    assert_eq!(history.total_bytes(), 9);
    history.record("dd", copy(), at(3));
    assert_eq!(texts(&history), ["dd", "ccc", "bbb"]);
    assert_eq!(history.total_bytes(), 8);

    // Pins count toward the cap: a pin and one more is all that fits.
    let ccc = history.entries().nth(1).unwrap().id;
    assert!(history.set_pinned(ccc, true));
    history.record("eeeeee", copy(), at(4));
    assert_eq!(texts(&history), ["ccc", "eeeeee"]);
    assert_eq!(history.total_bytes(), 9);

    // A count limit of 0 keeps nothing unpinned.
    history.set_limits(limits(0, 100, 10));
    assert_eq!(history.record("d", copy(), at(11)), None);
    assert_eq!(texts(&history), ["ccc"]);
}

#[test]
fn the_byte_cap_is_strict() {
    let mut history = recorded(limits(100, 100, 10), &["aaaaaaaa"]);
    let pin = history.entries().next().unwrap().id;
    assert!(history.set_pinned(pin, true));

    // No room beside the pins: the text isn't kept, the newest included.
    assert_eq!(history.record("bbb", copy(), at(9)), None);
    assert_eq!(texts(&history), ["aaaaaaaa"]);
    assert_eq!(history.total_bytes(), 8);

    // Exactly the room left fits, and a newer text takes the older's place.
    assert!(history.record("cc", copy(), at(10)).is_some());
    assert_eq!(history.total_bytes(), 10);
    assert!(history.record("d", copy(), at(11)).is_some());
    assert_eq!(texts(&history), ["aaaaaaaa", "d"]);
    assert_eq!(history.total_bytes(), 9);

    // A cap lowered below the pins drops every unpinned entry and keeps
    // the pins; nothing more is kept until there's room again.
    history.set_limits(limits(100, 100, 5));
    assert_eq!(texts(&history), ["aaaaaaaa"]);
    assert_eq!(history.total_bytes(), 8);
    assert_eq!(history.record("e", copy(), at(12)), None);
    history.set_limits(limits(100, 100, 9));
    assert!(history.record("e", copy(), at(13)).is_some());
    assert_eq!(texts(&history), ["aaaaaaaa", "e"]);
}

#[test]
fn pins_may_fill_the_byte_cap() {
    let mut history = recorded(limits(100, 100, 10), &["aaaaaa", "bbbb"]);
    let (b, a) = {
        let mut ids = history.entries().map(|entry| entry.id);
        (ids.next().unwrap(), ids.next().unwrap())
    };
    assert!(history.set_pinned(a, true));
    // Six pinned bytes and four more make ten: the cap, not past it.
    assert!(history.set_pinned(b, true));
    assert_eq!(texts(&history), ["bbbb", "aaaaaa"]);
    // Pinning a pin again is fine; an unknown entry isn't.
    assert!(history.set_pinned(a, true));
    assert!(!history.set_pinned(999, true));

    // With the pins at the cap, nothing unpinned fits.
    assert_eq!(history.record("c", copy(), at(5)), None);
    assert!(history.set_pinned(b, false));
    assert_eq!(texts(&history), ["aaaaaa", "bbbb"]);
    assert!(history.record("c", copy(), at(6)).is_some());
    assert_eq!(texts(&history), ["aaaaaa", "c"]);
}

#[test]
fn remove() {
    let mut history = recorded(Limits::default(), &["a", "bb", "ccc"]);
    let ids: Vec<u64> = history.entries().map(|entry| entry.id).collect();
    assert!(history.set_pinned(ids[2], true));
    assert!(history.remove(ids[1]));
    assert_eq!(texts(&history), ["a", "ccc"]);
    assert!(history.remove(ids[2]));
    assert_eq!(texts(&history), ["ccc"]);
    assert_eq!(history.total_bytes(), 3);
    assert!(!history.remove(ids[1]));
    assert!(history.remove(ids[0]));
    assert!(history.is_empty());
    assert_eq!(history.total_bytes(), 0);
}

#[test]
fn clear_with_and_without_pins() {
    let mut history = recorded(Limits::default(), &["a", "bb", "ccc"]);
    let bb = history.entries().nth(1).unwrap().id;
    assert!(history.set_pinned(bb, true));
    history.clear(true);
    assert_eq!(texts(&history), ["bb"]);
    assert_eq!(history.total_bytes(), 2);
    history.record("d", copy(), at(9));
    history.clear(false);
    assert!(history.is_empty());
    assert_eq!(history.total_bytes(), 0);

    // Pinning works again from empty.
    let id = history.record("e", copy(), at(10)).unwrap();
    assert!(history.set_pinned(id, true));
}

#[test]
fn set_limits_evicts_at_once() {
    let mut history = recorded(Limits::default(), &["a", "bb", "ccc", "dddd", "eeeee"]);
    let a = history.entries().last().unwrap().id;
    assert!(history.set_pinned(a, true));

    history.set_limits(limits(3, 100, 100));
    assert_eq!(history.limits(), limits(3, 100, 100));
    assert_eq!(texts(&history), ["a", "eeeee", "dddd", "ccc"]);

    history.set_limits(limits(3, 100, 10));
    assert_eq!(texts(&history), ["a", "eeeee", "dddd"]);
    assert_eq!(history.total_bytes(), 10);

    // Unpinned entries over the new entry size go too; pins stay.
    history.set_limits(limits(3, 4, 100));
    assert_eq!(texts(&history), ["a", "dddd"]);
    history.set_limits(limits(0, 0, 0));
    assert_eq!(texts(&history), ["a"]);
    assert_eq!(history.total_bytes(), 1);
}
