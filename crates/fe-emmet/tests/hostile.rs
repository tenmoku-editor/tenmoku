//! Hostile abbreviations are errors, quickly, never panics or hangs.

use std::time::{Duration, Instant};

use fe_emmet::{Error, Options, Syntax, expand, extract, wrap};

/// How long `quickly` allows. Quadratic work on the shortest input it takes,
/// 512 KiB, is (2^19)^2 = 2.7e11 steps: over 4 minutes at 1 ns a step. Linear
/// work takes under a second alone, so load can't reach the budget either.
const BUDGET: Duration = Duration::from_secs(10);

/// `run` on `input`, checked not to take quadratic time. Shorter inputs aren't
/// timed: no budget that holds under load would catch quadratic work on them,
/// and nextest's `slow-timeout` stops a hang.
fn quickly<T>(input: &str, run: impl FnOnce(&str) -> T) -> T {
    assert!(input.len() >= 1 << 19, "too short to time: {}", input.len());
    let start = Instant::now();
    let result = run(input);
    let took = start.elapsed();
    assert!(took < BUDGET, "{:.40}: took {took:?}", input);
    result
}

/// `abbreviation` expanded, checked to fail.
fn fails(abbreviation: &str) -> Error {
    expand(abbreviation, &Options::new(Syntax::Html))
        .expect_err(&abbreviation.chars().take(40).collect::<String>())
}

#[test]
fn a_huge_repeat_is_too_large() {
    assert_eq!(fails("div*100000"), Error::TooLarge);
    assert_eq!(fails("div*99999999999999999999999"), Error::TooLarge);
}

#[test]
fn nested_repeats_are_too_large() {
    assert_eq!(fails("(a*100)*100"), Error::TooLarge);
    assert_eq!(fails("ul>li*1000"), Error::TooLarge);
    assert_eq!(fails("!*200"), Error::TooLarge);
}

#[test]
fn deep_nesting_is_too_large() {
    assert_eq!(quickly(&"(".repeat(1 << 20), fails), Error::TooLarge);
    assert_eq!(quickly(&"div>".repeat(1 << 18), fails), Error::TooLarge);
}

#[test]
fn a_mebibyte_of_operators_is_invalid() {
    assert!(matches!(
        quickly(&">".repeat(1 << 20), fails),
        Error::Invalid { at: 0, .. }
    ));
    assert!(matches!(
        quickly(&"+".repeat(1 << 20), fails),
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
            matches!(fails(abbreviation), Error::Invalid { .. }),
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
            matches!(fails(abbreviation), Error::Invalid { .. }),
            "{abbreviation:?}"
        );
    }
}

#[test]
fn repeats_of_nothing_are_bounded() {
    // Wrapping no lines, `li*` makes nothing, however often it's repeated.
    let result = wrap("((li*)*1000)*1000", &[], &Options::new(Syntax::Html));
    assert_eq!(result, Err(Error::TooLarge));
}

#[test]
fn many_repeats_of_nothing_are_bounded() {
    // 131,072 `li*` siblings making nothing, in groups repeated a million
    // times: each visit costs a step.
    let siblings = vec!["li*"; 1 << 17].join("+");
    let result = quickly(&format!("(({siblings})*1000)*1000"), |abbreviation| {
        wrap(abbreviation, &[], &Options::new(Syntax::Html))
    });
    assert_eq!(result, Err(Error::TooLarge));
}

#[test]
fn numbering_past_usize_is_too_large() {
    assert_eq!(fails("li.i$@999999999999999999999999*1"), Error::TooLarge);
    assert_eq!(fails("li.i$@999999999999999999999999*2"), Error::TooLarge);
    assert_eq!(fails("li.i$@-999999999999999999999999*2"), Error::TooLarge);
    assert_eq!(
        quickly(&format!("p{{{}}}*2", "$".repeat(1 << 20)), fails),
        Error::TooLarge
    );
}

#[test]
fn too_much_text_is_too_large() {
    assert_eq!(
        fails(&format!("p{{{}}}*1000", "x".repeat(1000))),
        Error::TooLarge
    );
    assert_eq!(fails("lorem99999999999999999999"), Error::TooLarge);
    assert_eq!(fails("p*900>lorem300"), Error::TooLarge);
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
        let _ = quickly(&row, |row| extract(row, Syntax::Html));
    }
}
