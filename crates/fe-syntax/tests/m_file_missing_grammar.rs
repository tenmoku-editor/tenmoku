//! A `.m` file whose start surely says Objective-C or MATLAB, when only the
//! other of the two is loaded, has no language: it's drawn plain, and offered
//! the grammar it says, rather than highlighted as the wrong one. Content
//! that could be either still goes to `objc` when it's loaded, else to the
//! path's language, and a modeline, `files.associations`, a compound
//! extension's owner and a third claimant registered first still win. The
//! JSON fixture stands in for both grammars; the text is each grammar's own
//! sample, read at run time.

mod support;

use std::path::Path;

use fe_syntax::{detect_language, detect_language_associated};
use support::lock;

/// Neither language's markers.
const UNSURE: &[&str] = &["", "x = 1;\ny = 2;\n", "foo(bar);\n", "end\n"];

/// `extensions/grammars/<language>/test/sample.m`.
fn sample(language: &str) -> String {
    support::grammar_file(&format!("{language}/test/sample.m"))
}

/// Registers stand-ins for `languages`, each with its extensions, in order,
/// after withdrawing any registered by an earlier test.
fn registered(languages: &[(&str, &[&str])]) {
    support::registered(&["objc", "matlab", "mercury"], languages);
}

fn detect(path: &str, text: &str) -> Option<&'static str> {
    detect_language(Some(Path::new(path)), text, "")
}

#[test]
fn a_matlab_m_file_is_plain_while_only_objc_is_registered() {
    let _lock = lock();
    let matlab = sample("matlab");
    registered(&[("objc", &["m"])]);
    for path in ["a.m", "src/Foo.M"] {
        assert_eq!(detect(path, &matlab), None, "{path}");
    }
    // The first few hundred bytes, as an editor passes them.
    assert_eq!(
        detect("a.m", &matlab[..matlab.floor_char_boundary(512)]),
        None
    );
    assert_eq!(detect("a.m", "function y = f(x)\n"), None);
}

#[test]
fn objc_content_is_plain_while_only_matlab_is_loaded() {
    let _lock = lock();
    let objc = sample("objc");
    registered(&[("matlab", &["m"])]);
    for path in ["a.m", "src/Foo.M"] {
        assert_eq!(detect(path, &objc), None, "{path}");
    }
    assert_eq!(detect("a.m", "#import \"Foo.h\"\n"), None);
}

/// Once the path's language is passed over, the shebang, first-line and
/// content steps don't pick one either.
#[test]
fn no_later_step_gives_a_plain_m_file_a_language() {
    let _lock = lock();
    let later = [
        "#!/bin/sh\n% MATLAB\nclc\n",
        "#!/usr/bin/env python\nfunction y = f(x)\n",
        "<?xml version=\"1.0\"?>\n% MATLAB\n",
        "<!DOCTYPE html>\n% MATLAB\n",
        "{\"a\": 1}\n% MATLAB\n",
        "[1, 2]\n% MATLAB\n",
    ];
    for languages in [&[("objc", &["m"][..])][..], &[]] {
        registered(languages);
        for text in later {
            assert_eq!(detect("a.m", text), None, "{languages:?} {text:?}");
        }
    }
}

#[test]
fn unsure_content_goes_to_objc_else_the_paths_language() {
    let _lock = lock();
    registered(&[("objc", &["m"])]);
    for text in UNSURE {
        assert_eq!(detect("a.m", text), Some("objc"), "{text:?}");
    }
    assert_eq!(detect("a.m", &sample("objc")), Some("objc"));
    registered(&[("matlab", &["m"])]);
    for text in UNSURE {
        assert_eq!(detect("a.m", text), Some("matlab"), "{text:?}");
    }
    assert_eq!(detect("a.m", &sample("matlab")), Some("matlab"));
}

#[test]
fn with_both_loaded_each_sample_gets_its_own_language() {
    let _lock = lock();
    for order in [["objc", "matlab"], ["matlab", "objc"]] {
        registered(&[(order[0], &["m"]), (order[1], &["m"])]);
        assert_eq!(detect("a.m", &sample("objc")), Some("objc"), "{order:?}");
        assert_eq!(
            detect("a.m", &sample("matlab")),
            Some("matlab"),
            "{order:?}"
        );
        for text in UNSURE {
            assert_eq!(detect("a.m", text), Some("objc"), "{order:?} {text:?}");
        }
    }
}

#[test]
fn a_modeline_or_an_association_still_wins() {
    let _lock = lock();
    let matlab = sample("matlab");
    let objc = sample("objc");
    let path = Some(Path::new("a.m"));
    registered(&[("objc", &["m"])]);
    assert_eq!(
        detect_language(path, &matlab, "% vim: set ft=objc:\n"),
        Some("objc")
    );
    assert_eq!(
        detect_language_associated(path, Some("objc"), &matlab, ""),
        Some("objc")
    );
    registered(&[("matlab", &["m"])]);
    assert_eq!(
        detect_language(path, &objc, "// vim: set ft=matlab:\n"),
        Some("matlab")
    );
    assert_eq!(
        detect_language_associated(path, Some("matlab"), &objc, ""),
        Some("matlab")
    );
}

#[test]
fn a_compound_extensions_owner_keeps_its_files() {
    let _lock = lock();
    registered(&[("objc", &["m"]), ("matlab", &["special.m"])]);
    assert_eq!(detect("a.special.m", &sample("objc")), Some("matlab"));
    registered(&[("objc", &["special.m"]), ("matlab", &["m"])]);
    assert_eq!(detect("a.special.m", &sample("matlab")), Some("objc"));
    // Its owner keeps it even when it's the one the content doesn't say.
    registered(&[("objc", &["m", "special.m"])]);
    assert_eq!(detect("a.special.m", &sample("matlab")), Some("objc"));
}

#[test]
fn a_third_claimant_registered_first_keeps_the_file() {
    let _lock = lock();
    registered(&[("mercury", &["m"]), ("objc", &["m"])]);
    assert_eq!(detect("a.m", &sample("matlab")), Some("mercury"));
    assert_eq!(detect("a.m", &sample("objc")), Some("mercury"));
    registered(&[("mercury", &["m"]), ("matlab", &["m"])]);
    assert_eq!(detect("a.m", &sample("objc")), Some("mercury"));
    assert_eq!(detect("a.m", UNSURE[1]), Some("mercury"));
}

/// Other extensions the two claim aren't sniffed.
#[test]
fn other_extensions_keep_their_language() {
    let _lock = lock();
    registered(&[("objc", &["m", "mm"])]);
    assert_eq!(detect("a.mm", &sample("matlab")), Some("objc"));
    registered(&[("matlab", &["m", "mat"])]);
    assert_eq!(detect("a.mat", &sample("objc")), Some("matlab"));
}
