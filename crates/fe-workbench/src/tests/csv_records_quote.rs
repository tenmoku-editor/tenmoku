//! `csv_records::quote`, the inverse of `unquote`: a value written as a
//! field reads back as itself, quoted only when it needs to be or was.

use crate::csv_records::{quote, records, unquote};

/// `value` written as the first of two fields of a line, split on
/// `separator`, then read back.
fn round_trip(value: &str, separator: u8, quoted: bool) -> String {
    let sep = char::from(separator);
    let line = format!("{}{sep}next\n", quote(value, separator, quoted));
    let read = records(&line, separator);
    assert_eq!(read.len(), 1, "{line:?} is one record");
    let fields = &read[0].fields;
    assert_eq!(fields.len(), 2, "{line:?} has two fields");
    assert_eq!(&line[fields[1].clone()], "next", "{line:?}");
    unquote(&line[fields[0].clone()]).into_owned()
}

#[test]
fn quote_round_trips_through_records() {
    let values = [
        "plain",
        "",
        "a,b",
        "say \"hi\"",
        "\"",
        "a\tb",
        "two\nlines",
        "cr\rlf\r\n",
        "\"already quoted\"",
        " spaced ",
        "Zoë",
    ];
    for separator in *b",\t" {
        for value in values {
            for quoted in [false, true] {
                assert_eq!(
                    round_trip(value, separator, quoted),
                    value,
                    "{value:?} split on {separator}, quoted before: {quoted}"
                );
            }
        }
    }

    // Plain values are written as they are, unless the field was quoted.
    for value in ["plain", "", " spaced ", "Zoë", "a;b"] {
        assert_eq!(quote(value, b',', false), value);
        assert_eq!(quote(value, b'\t', false), value);
    }
    assert_eq!(quote("plain", b',', true), "\"plain\"");
    assert_eq!(quote("", b',', true), "\"\"");

    // What needs quoting, by separator.
    assert_eq!(quote("a,b", b',', false), "\"a,b\"");
    assert_eq!(quote("a,b", b'\t', false), "a,b");
    assert_eq!(quote("a\tb", b'\t', false), "\"a\tb\"");
    assert_eq!(quote("a\tb", b',', false), "a\tb");
    assert_eq!(quote("say \"hi\"", b',', false), "\"say \"\"hi\"\"\"");
    assert_eq!(quote("say \"hi\"", b'\t', false), "\"say \"\"hi\"\"\"");
    assert_eq!(quote("a\nb", b',', false), "\"a\nb\"");
    assert_eq!(quote("a\rb", b'\t', false), "\"a\rb\"");
}
