//! CSS expansions: each one's declarations, and its tabstops as the
//! editor's snippet parser reads them.

use fe_editor::snippet::{Snippet, StopId};
use fe_emmet::{Error, Options, Syntax, expand, is_known};

fn css(abbreviation: &str) -> String {
    expand(abbreviation, &Options::new(Syntax::Css))
        .unwrap_or_else(|e| panic!("{abbreviation}: {e}"))
        .snippet
}

/// The text of `abbreviation`'s expansion, tabstops resolved to their
/// placeholders.
fn text(abbreviation: &str) -> String {
    Snippet::parse(&css(abbreviation)).text().to_string()
}

#[test]
fn numbers_take_units() {
    assert_eq!(text("m10"), "margin: 10px;");
    assert_eq!(text("p:10"), "padding: 10px;");
    assert_eq!(text("w100p"), "width: 100%;");
    assert_eq!(text("m1e"), "margin: 1em;");
    assert_eq!(text("m1.5r"), "margin: 1.5rem;");
    assert_eq!(text("m-10"), "margin: -10px;");
    assert_eq!(text("m0"), "margin: 0;");
}

#[test]
fn unitless_properties_stay_unitless() {
    assert_eq!(text("lh1.5"), "line-height: 1.5;");
    assert_eq!(text("z10"), "z-index: 10;");
    assert_eq!(text("fw600"), "font-weight: 600;");
}

#[test]
fn several_values_join_with_a_dash() {
    assert_eq!(text("m10-20"), "margin: 10px 20px;");
    assert_eq!(text("m10--5"), "margin: 10px -5px;");
}

#[test]
fn colours_expand() {
    assert_eq!(text("bgc#fff"), "background-color: #fff;");
    assert_eq!(text("c#f"), "color: #fff;");
    assert_eq!(text("c#f0"), "color: #f0f0f0;");
    assert_eq!(text("c#abc"), "color: #abc;");
}

#[test]
fn keywords_expand() {
    assert_eq!(text("df"), "display: flex;");
    assert_eq!(text("d:f"), "display: flex;");
    assert_eq!(text("pos:a"), "position: absolute;");
    assert_eq!(text("fw:b"), "font-weight: bold;");
}

#[test]
fn an_empty_value_is_a_stop() {
    let snippet = css("m");
    assert_eq!(snippet, "margin: $1;$0");
    let parsed = Snippet::parse(&snippet);
    assert_eq!(parsed.text(), "margin: ;");
    let stops = parsed.tabstops();
    assert_eq!(stops.len(), 2);
    assert_eq!(stops[0].id, StopId::Number(1));
    assert_eq!(stops[0].ranges[0], 8..8);
    assert_eq!(stops[1].id, StopId::Number(0));
    assert_eq!(stops[1].ranges[0], 9..9);
}

#[test]
fn a_table_key_gives_its_default() {
    assert_eq!(css("bgc"), "background-color: ${1:#fff};$0");
    assert_eq!(text("bgc"), "background-color: #fff;");
}

#[test]
fn a_property_is_found_by_its_characters() {
    // `bgi` is a key too; these are not.
    assert_eq!(text("bgi"), "background-image: url();");
    assert_eq!(text("bdrad"), "border-radius: ;");
    assert_eq!(text("mgn10"), "margin: 10px;");
}

#[test]
fn important_and_joined_abbreviations() {
    assert_eq!(text("m10!"), "margin: 10px !important;");
    assert_eq!(text("m10+p5"), "margin: 10px;\npadding: 5px;");
}

#[test]
fn joined_abbreviations_number_their_stops_in_order() {
    let snippet = css("m+p+bgi");
    let parsed = Snippet::parse(&snippet);
    let ids: Vec<_> = parsed.tabstops().iter().map(|s| s.id.clone()).collect();
    assert_eq!(
        ids,
        [StopId::Number(1), StopId::Number(2), StopId::Number(0)],
        "{snippet}"
    );
}

#[test]
fn is_known_in_css() {
    assert!(is_known("df", Syntax::Css));
    assert!(is_known("bgc", Syntax::Css));
    assert!(!is_known("zzz", Syntax::Css));
}

#[test]
fn malformed_abbreviations_are_errors_not_panics() {
    for abbreviation in [
        "m10-", "#", ":::", "", "+", "m10+", "m#", "m10#fff", "m1.2.3", "é",
    ] {
        let result = expand(abbreviation, &Options::new(Syntax::Css));
        assert!(
            matches!(result, Err(Error::Invalid { .. })),
            "{abbreviation}: {result:?}"
        );
    }
}

#[test]
fn a_huge_abbreviation_is_too_large() {
    let many = "m10+".repeat(5_000);
    assert_eq!(
        expand(&many, &Options::new(Syntax::Css)),
        Err(Error::TooLarge)
    );
    let long = format!("m{}", "10-".repeat(200_000));
    assert_eq!(
        expand(&long, &Options::new(Syntax::Css)),
        Err(Error::TooLarge)
    );
}

#[test]
fn wrap_is_markup_only() {
    assert_eq!(
        fe_emmet::wrap("m10", &["a"], &Options::new(Syntax::Css)),
        Err(Error::Unsupported)
    );
}
