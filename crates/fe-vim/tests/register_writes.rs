//! Each register write a yank, delete or change stores is queued for the
//! host ([`Registers::take_writes`]), with the register it went to: what
//! the app records in its clipboard history.

use fe_vim::{HeadlessVim, Register, RegisterWrite, Registers, WRITES_MAX, Write};

/// The queued writes' names, kinds and texts, drained.
fn taken(vim: &mut HeadlessVim) -> Vec<(Option<char>, Write, String)> {
    vim.registers_mut()
        .take_writes()
        .into_iter()
        .map(|RegisterWrite { name, kind, value }| (name, kind, value.text))
        .collect()
}

const LINES: Write = Write::Delete {
    small: false,
    numbered: true,
};

const SMALL: Write = Write::Delete {
    small: true,
    numbered: false,
};

#[test]
fn yanks_and_deletes_queue_the_register_they_wrote() {
    let mut vim = HeadlessVim::new("one two\nthree\nfour\nfive", (0, 0));
    vim.feed("yy").unwrap();
    vim.feed("\"ayw").unwrap();
    vim.feed("dd").unwrap();
    vim.feed("dd").unwrap();
    vim.feed("\"_dd").unwrap();
    vim.feed("x").unwrap();
    assert_eq!(
        taken(&mut vim),
        [
            (Some('0'), Write::Yank, "one two\n".to_owned()),
            (Some('a'), Write::Yank, "one ".to_owned()),
            (Some('1'), LINES, "one two\n".to_owned()),
            (Some('1'), LINES, "three\n".to_owned()),
            (Some('-'), SMALL, "f".to_owned()),
        ]
    );
    // The second `dd` shifted the first's text to `2`.
    let registers = vim.registers();
    assert_eq!(registers.get('1').map(|r| r.text.as_str()), Some("three\n"));
    assert_eq!(registers.get('2').map(|r| r.text.as_str()), Some("one two\n"));
}

#[test]
fn linewise_writes_say_so() {
    let mut vim = HeadlessVim::new("one\ntwo", (0, 0));
    vim.feed("\"bdd").unwrap();
    let writes = vim.registers_mut().take_writes();
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0].name, Some('b'));
    assert_eq!(writes[0].value, Register::new("one\n", true));
}

#[test]
fn a_named_quote_is_zero_and_an_uppercase_name_its_lowercase() {
    let mut vim = HeadlessVim::new("one two", (0, 0));
    vim.feed("\"\"yw").unwrap();
    vim.feed("\"ayw").unwrap();
    vim.feed("w\"Ayw").unwrap();
    let names: Vec<_> = taken(&mut vim).into_iter().map(|w| (w.0, w.2)).collect();
    assert_eq!(
        names,
        [
            (Some('0'), "one ".to_owned()),
            (Some('a'), "one ".to_owned()),
            // The part appended.
            (Some('a'), "two".to_owned()),
        ]
    );
    assert_eq!(
        vim.registers().get('a').map(|r| r.text.as_str()),
        Some("one two")
    );
}

#[test]
fn take_writes_drains_the_queue() {
    let mut vim = HeadlessVim::new("one", (0, 0));
    vim.feed("yy").unwrap();
    assert_eq!(vim.registers_mut().take_writes().len(), 1);
    assert_eq!(vim.registers_mut().take_writes(), []);
    // Moving and putting write nothing.
    vim.feed("p$").unwrap();
    assert_eq!(vim.registers_mut().take_writes(), []);
}

#[test]
fn the_queue_keeps_the_newest_writes_only() {
    let mut vim = HeadlessVim::new("a b c", (0, 0));
    for _ in 0..WRITES_MAX + 6 {
        vim.feed("yl").unwrap();
    }
    vim.feed("\"zyw").unwrap();
    let writes = vim.registers_mut().take_writes();
    assert_eq!(writes.len(), WRITES_MAX);
    assert_eq!(writes.last().unwrap().name, Some('z'));
}

#[test]
fn the_queue_is_left_out_of_equality() {
    let mut vim = HeadlessVim::new("one", (0, 0));
    vim.feed("yy").unwrap();
    let mut drained: Registers = vim.registers().clone();
    drained.take_writes();
    assert_eq!(&drained, vim.registers());
}
