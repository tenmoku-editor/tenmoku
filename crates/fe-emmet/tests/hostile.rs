//! Hostile abbreviations are errors, quickly, never panics or hangs.

use std::time::{Duration, Instant};

use fe_emmet::{Error, Options, Syntax, expand, extract, wrap};

/// `abbreviation` expanded, checked to fail within 50 ms.
fn fails_fast(abbreviation: &str) -> Error {
    let start = Instant::now();
    let result = expand(abbreviation, &Options::new(Syntax::Html));
    let took = start.elapsed();
    let shown: String = abbreviation.chars().take(40).collect();
    assert!(took < Duration::from_millis(50), "{shown}: took {took:?}");
    result.expect_err(&shown)
}

#[test]
fn a_huge_repeat_is_too_large() {
    assert_eq!(fails_fast("div*100000"), Error::TooLarge);
    assert_eq!(fails_fast("div*99999999999999999999999"), Error::TooLarge);
}

#[test]
fn nested_repeats_are_too_large() {
    assert_eq!(fails_fast("(a*100)*100"), Error::TooLarge);
    assert_eq!(fails_fast("ul>li*1000"), Error::TooLarge);
    assert_eq!(fails_fast("!*200"), Error::TooLarge);
}

#[test]
fn deep_nesting_is_too_large() {
    assert_eq!(fails_fast(&"(".repeat(10_000)), Error::TooLarge);
    assert_eq!(fails_fast(&"div>".repeat(100)), Error::TooLarge);
}

#[test]
fn a_mebibyte_of_operators_is_invalid() {
    assert!(matches!(
        fails_fast(&">".repeat(1 << 20)),
        Error::Invalid { at: 0, .. }
    ));
    assert!(matches!(
        fails_fast(&"+".repeat(1 << 20)),
        Error::Invalid { .. }
    ));
}

#[test]
fn unbalanced_brackets_are_invalid() {
    for abbreviation in [
        "div[a=1",
        "div{text",
        "(div",
        "(div>p",
        "a[title=\"x]",
        "p{${1:x}",
        "div)",
    ] {
        assert!(
            matches!(fails_fast(abbreviation), Error::Invalid { .. }),
            "{abbreviation}"
        );
    }
}

#[test]
fn dangling_operators_and_empty_groups_are_invalid() {
    for abbreviation in [
        "",
        "div>",
        "div+",
        "div^",
        "(div>)",
        "()",
        "(()*1000)*1000",
        "(((()*1000)*1000)*1000)*1000",
    ] {
        assert!(
            matches!(fails_fast(abbreviation), Error::Invalid { .. }),
            "{abbreviation:?}"
        );
    }
}

#[test]
fn repeats_of_nothing_are_bounded() {
    // Wrapping no lines, `li*` makes nothing, however often it's repeated.
    let start = Instant::now();
    let result = wrap("((li*)*1000)*1000", &[], &Options::new(Syntax::Html));
    assert!(
        start.elapsed() < Duration::from_millis(50),
        "{:?}",
        start.elapsed()
    );
    assert_eq!(result, Err(Error::TooLarge));
}

#[test]
fn many_repeats_of_nothing_are_bounded() {
    // 10,000 `li*` siblings making nothing, in groups repeated a million
    // times: each visit costs a step.
    let siblings = vec!["li*"; 10_000].join("+");
    let start = Instant::now();
    let result = wrap(
        &format!("(({siblings})*1000)*1000"),
        &[],
        &Options::new(Syntax::Html),
    );
    assert!(
        start.elapsed() < Duration::from_millis(50),
        "{:?}",
        start.elapsed()
    );
    assert_eq!(result, Err(Error::TooLarge));
}

#[test]
fn numbering_past_usize_is_too_large() {
    assert_eq!(
        fails_fast("li.i$@999999999999999999999999*1"),
        Error::TooLarge
    );
    assert_eq!(
        fails_fast("li.i$@999999999999999999999999*2"),
        Error::TooLarge
    );
    assert_eq!(
        fails_fast("li.i$@-999999999999999999999999*2"),
        Error::TooLarge
    );
    assert_eq!(
        fails_fast(&format!("p{{{}}}*2", "$".repeat(300_000))),
        Error::TooLarge
    );
}

#[test]
fn too_much_text_is_too_large() {
    assert_eq!(
        fails_fast(&format!("p{{{}}}*1000", "x".repeat(1000))),
        Error::TooLarge
    );
    assert_eq!(fails_fast("lorem99999999999999999999"), Error::TooLarge);
    assert_eq!(fails_fast("p*900>lorem300"), Error::TooLarge);
}

#[test]
fn the_caps_themselves_expand() {
    let options = Options::new(Syntax::Html);
    let max = usize::MAX;
    let forward = expand(&format!("i.n$@{max}*1"), &options).unwrap().snippet;
    assert!(forward.contains(&format!("class=\"n{max}\"")), "{forward}");
    let reverse = expand(&format!("i.n$@-{max}*1"), &options).unwrap().snippet;
    assert!(reverse.contains(&format!("class=\"n{max}\"")), "{reverse}");
    assert!(expand("li*1000", &options).is_ok());
    assert!(expand(&format!("{}div", "div>".repeat(63)), &options).is_ok());
}

#[test]
fn extracting_from_a_hostile_row_is_quick() {
    for row in [
        ">".repeat(1 << 20),
        "a>".repeat(1 << 19),
        "]".repeat(1 << 20),
        "<a>".repeat(1 << 18),
    ] {
        let start = Instant::now();
        let _ = extract(&row, Syntax::Html);
        assert!(
            start.elapsed() < Duration::from_millis(500),
            "{:?}",
            start.elapsed()
        );
    }
}
