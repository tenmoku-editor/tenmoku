// SPDX-License-Identifier: Apache-2.0

//! The literal lint (kiln-l10n): no hard-coded user-facing text in this
//! crate's non-test source outside `l10n-allow.toml`.

use fe_forge::ForgeError;

#[test]
fn ui_text_is_in_the_catalogue() {
    kiln_l10n::lint::literals(env!("CARGO_MANIFEST_DIR"))
        .allow_list("l10n-allow.toml")
        .check();
}

#[test]
fn keys_used_here_exist() {
    kiln_l10n::lint::keys(env!("CARGO_MANIFEST_DIR"), &fe_forge::l10n::RESOURCES).check();
}

#[test]
fn errors_read_in_english() {
    assert_eq!(
        ForgeError::Unauthorized.to_string(),
        "the token wasn't accepted: it may have expired or been revoked"
    );
    assert_eq!(
        ForgeError::RateLimited { reset: Some(1) }.to_string(),
        "too many requests: the rate limit was reached, try again later"
    );
    assert_eq!(
        ForgeError::NotFound.to_string(),
        "the repository or pull request wasn't found, or the token can't see it"
    );
    for (error, start, detail) in [
        (
            ForgeError::Api("Bad credentials".to_owned()),
            "the server refused the request: ",
            "Bad credentials",
        ),
        (
            ForgeError::Malformed("expected value".to_owned()),
            "the server's reply couldn't be read: ",
            "expected value",
        ),
        (
            ForgeError::Net("timed out".to_owned()),
            "the server couldn't be reached: ",
            "timed out",
        ),
    ] {
        let text = error.to_string();
        assert!(text.starts_with(start), "{text}");
        assert!(text.contains(detail), "{text}");
    }
}
