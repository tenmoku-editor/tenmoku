//! The csv and tsv record reader: exact field byte ranges and rows.
// A record of one field is an array of one range, which is what is meant.
#![allow(clippy::single_range_in_vec_init)]

use std::ops::Range;

use crate::csv_records::{Record, display_width, records, unquote};

fn record<const N: usize>(fields: [Range<usize>; N], rows: Range<u32>) -> Record {
    Record {
        fields: fields.to_vec(),
        rows,
    }
}

fn values(text: &str, record: &Record) -> Vec<String> {
    record
        .fields
        .iter()
        .map(|field| unquote(&text[field.clone()]).into_owned())
        .collect()
}

#[test]
fn quoted_fields_with_doubled_quotes() {
    let text = "\"a\",\"say \"\"hi\"\"\",\"\",\"\"\"\"\n";
    let read = records(text, b',');
    assert_eq!(read, [record([0..3, 4..16, 17..19, 20..24], 0..1)]);
    assert_eq!(values(text, &read[0]), ["a", "say \"hi\"", "", "\""]);
}

#[test]
fn an_embedded_separator_and_newline_make_one_record_over_two_rows() {
    let text = "x,\"a,b\nc\",y\nz\n";
    let read = records(text, b',');
    assert_eq!(
        read,
        [record([0..1, 2..9, 10..11], 0..2), record([12..13], 2..3)]
    );
    assert_eq!(values(text, &read[0]), ["x", "a,b\nc", "y"]);
}

#[test]
fn crlf_ends_a_line_and_stays_inside_quotes() {
    let text = "a,b\r\n\"c\r\nd\",\"e\"\r\nf,\r\n";
    let read = records(text, b',');
    assert_eq!(
        read,
        [
            record([0..1, 2..3], 0..1),
            record([5..11, 12..15], 1..3),
            record([17..18, 19..19], 3..4),
        ]
    );
    assert_eq!(values(text, &read[1]), ["c\r\nd", "e"]);
}

#[test]
fn ragged_rows_and_empty_lines() {
    let read = records("a,b,c\nd\n\ne,f\n", b',');
    assert_eq!(
        read,
        [
            record([0..1, 2..3, 4..5], 0..1),
            record([6..7], 1..2),
            record([8..8], 2..3),
            record([9..10, 11..12], 3..4),
        ]
    );
}

#[test]
fn an_empty_file_has_no_records() {
    assert_eq!(records("", b','), []);
    assert_eq!(records("", b'\t'), []);
}

#[test]
fn no_final_newline() {
    assert_eq!(
        records("a,b\nc,d", b','),
        [record([0..1, 2..3], 0..1), record([4..5, 6..7], 1..2)]
    );
    assert_eq!(records("a,", b','), [record([0..1, 2..2], 0..1)]);
    assert_eq!(records("\"a\"", b','), [record([0..3], 0..1)]);
    // A CR with no LF after it is data.
    assert_eq!(records("a\r", b','), [record([0..2], 0..1)]);
}

#[test]
fn tab_separators() {
    let text = "a,b\t\"c\td\"\t\n\te\n";
    let read = records(text, b'\t');
    assert_eq!(
        read,
        [
            record([0..3, 4..9, 10..10], 0..1),
            record([11..11, 12..13], 1..2),
        ]
    );
    assert_eq!(values(text, &read[0]), ["a,b", "c\td", ""]);
}

#[test]
fn an_unterminated_quote_runs_to_the_end() {
    let text = "a,\"b,c\nd\"\"\n";
    let read = records(text, b',');
    assert_eq!(read, [record([0..1, 2..11], 0..3)]);
    assert_eq!(values(text, &read[0]), ["a", "b,c\nd\"\n"]);
    assert_eq!(records("\"", b','), [record([0..1], 0..1)]);
    assert_eq!(unquote("\""), "");
}

#[test]
fn stray_quotes_stay_in_their_field() {
    let text = "a\"b,\"c\"d,e\n";
    let read = records(text, b',');
    assert_eq!(read, [record([0..3, 4..8, 9..10], 0..1)]);
    assert_eq!(values(text, &read[0]), ["a\"b", "cd", "e"]);
}

#[test]
fn display_width_counts_wide_characters_twice() {
    assert_eq!(display_width(""), 0);
    assert_eq!(display_width("abc"), 3);
    assert_eq!(display_width("日本a"), 5);
    assert_eq!(display_width("e\u{301}"), 1);
    assert_eq!(display_width("\"ab\r\ncdef\""), 5);
}
