// SPDX-License-Identifier: Apache-2.0

//! What each refusal or bad reply comes to, and that no error shows the token.

mod support;

use std::time::{SystemTime, UNIX_EPOCH};

use fe_forge::{ForgeError, PullFilter, RepoId};
use support::{FakeTransport, TOKEN, block_on, fixture, github};

fn repo() -> RepoId {
    RepoId::new("cli", "cli")
}

/// Both reads' error for `reply`, checked to be the same, and to show no
/// token.
fn error_of(status: u16, headers: &[(&str, &str)], body: Vec<u8>) -> ForgeError {
    let transport = FakeTransport::new();
    transport
        .reply(status, headers, body.clone())
        .reply(status, headers, body);
    let github = github(&transport);
    let listed = block_on(github.pulls(&repo(), PullFilter::All)).unwrap_err();
    let read = block_on(github.pull_request(&repo(), 1)).unwrap_err();
    assert_eq!(listed, read);
    assert_no_token(&listed);
    assert_no_token(&github);
    listed
}

fn assert_no_token(shown: &(impl std::fmt::Debug + ?Sized)) {
    let debug = format!("{shown:?}");
    assert!(!debug.contains(TOKEN), "{debug}");
}

fn assert_error_hides_token(error: &ForgeError) {
    assert_no_token(error);
    let display = error.to_string();
    assert!(!display.contains(TOKEN), "{display}");
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
        .try_into()
        .unwrap()
}

#[test]
fn unauthorized() {
    let error = error_of(401, &[], fixture("error_bad_credentials.json"));
    assert_eq!(error, ForgeError::Unauthorized);
    assert_error_hides_token(&error);
}

#[test]
fn rate_limited_with_its_reset() {
    for status in [403, 429] {
        let error = error_of(
            status,
            &[
                ("X-RateLimit-Limit", "5000"),
                ("X-RateLimit-Remaining", "0"),
                ("X-RateLimit-Reset", "1796780000"),
            ],
            fixture("error_rate_limit.json"),
        );
        assert_eq!(
            error,
            ForgeError::RateLimited {
                reset: Some(1_796_780_000)
            },
            "{status}"
        );
        assert_error_hides_token(&error);
    }
}

#[test]
fn a_secondary_rate_limit_resets_after_retry_after() {
    let before = now();
    let error = error_of(
        403,
        &[("retry-after", "60")],
        br#"{"message":"You have exceeded a secondary rate limit."}"#.to_vec(),
    );
    let ForgeError::RateLimited { reset: Some(reset) } = error else {
        panic!("{error:?}");
    };
    assert!((before + 60..=now() + 60).contains(&reset), "{reset}");

    // A 429 is a limit with or without a time.
    assert_eq!(
        error_of(429, &[], Vec::new()),
        ForgeError::RateLimited { reset: None }
    );
}

#[test]
fn a_403_that_is_not_a_limit_is_the_api_refusing() {
    let error = error_of(
        403,
        &[("x-ratelimit-remaining", "4999")],
        br#"{"message":"Resource protected by organization SAML enforcement."}"#.to_vec(),
    );
    assert_eq!(
        error,
        ForgeError::Api("Resource protected by organization SAML enforcement.".to_owned())
    );
}

#[test]
fn not_found() {
    assert_eq!(error_of(404, &[], Vec::new()), ForgeError::NotFound);
    // No error, only no pull request.
    let transport = FakeTransport::new();
    transport.reply(
        200,
        &[],
        br#"{"data":{"repository":{"pullRequest":null}}}"#.to_vec(),
    );
    let error = block_on(github(&transport).pull_request(&repo(), 999_999)).unwrap_err();
    assert_eq!(error, ForgeError::NotFound);
    assert_error_hides_token(&error);
}

#[test]
fn graphql_errors_are_api_errors() {
    let error = error_of(200, &[], fixture("error_undefined_field.json"));
    assert_eq!(
        error,
        ForgeError::Api("Field 'nope' doesn't exist on type 'PullRequest'".to_owned())
    );
    assert!(error.to_string().contains("Field 'nope' doesn't exist"));
    assert_error_hides_token(&error);

    // Any kind of GraphQL error on a 200 is the first one's message, a
    // NOT_FOUND or a RATE_LIMITED one too, whatever the headers say.
    let error = error_of(200, &[], fixture("error_repository_not_found.json"));
    assert_eq!(
        error,
        ForgeError::Api(
            "Could not resolve to a Repository with the name 'cli/no-such-repo-zz'.".to_owned()
        )
    );
    let error = error_of(
        200,
        &[
            ("x-ratelimit-remaining", "0"),
            ("x-ratelimit-reset", "1796780000"),
        ],
        fixture("error_graphql_rate_limited.json"),
    );
    assert_eq!(
        error,
        ForgeError::Api("API rate limit already exceeded for user ID 1.".to_owned())
    );
    let error = error_of(
        200,
        &[],
        br#"{"data":null,"errors":[{"type":"FORBIDDEN","message":"first"},{"type":"RATE_LIMITED","message":"second"},{"type":"NOT_FOUND","message":"third"}]}"#.to_vec(),
    );
    assert_eq!(error, ForgeError::Api("first".to_owned()));

    // Another status says what the reply says, or else the status.
    let error = error_of(502, &[], b"<html>Bad gateway</html>".to_vec());
    assert!(
        matches!(&error, ForgeError::Api(text) if text.contains("502")),
        "{error:?}"
    );
}

#[test]
fn bad_json_is_malformed() {
    for body in [
        b"{\"data\": {\"search\"".to_vec(),
        b"not json".to_vec(),
        Vec::new(),
        br#"{"data":null}"#.to_vec(),
        br#"{"data":{"search":{"nodes":[]}}}"#.to_vec(),
        br#"{"data":{"repository":{"pullRequest":{"number":"one"}}}}"#.to_vec(),
    ] {
        let transport = FakeTransport::new();
        transport.reply(200, &[], body.clone());
        let error = block_on(github(&transport).pulls(&repo(), PullFilter::All)).unwrap_err();
        assert!(
            matches!(error, ForgeError::Malformed(_)),
            "{:?}: {error:?}",
            String::from_utf8_lossy(&body)
        );
        assert_error_hides_token(&error);
    }
    let mut page = support::fixture_json("search_page1.json");
    page["data"]["search"]["nodes"][0]["updatedAt"] = "yesterday".into();
    let transport = FakeTransport::new();
    transport.reply(200, &[], page.to_string().into_bytes());
    let error = block_on(github(&transport).pulls(&repo(), PullFilter::All)).unwrap_err();
    assert!(
        matches!(&error, ForgeError::Malformed(text) if text.contains("yesterday")),
        "{error:?}"
    );
}

#[test]
fn a_transport_failure_is_net() {
    let transport = FakeTransport::new();
    transport.fail("couldn't connect: connection refused");
    let error = block_on(github(&transport).pulls(&repo(), PullFilter::All)).unwrap_err();
    assert_eq!(
        error,
        ForgeError::Net("couldn't connect: connection refused".to_owned())
    );
}

#[test]
fn no_error_shows_the_token_even_when_echoed() {
    let echoed = format!("bad header authorization: bearer {TOKEN}");
    let transport = FakeTransport::new();
    transport
        .fail(&echoed)
        .reply(
            500,
            &[],
            format!(r#"{{"message":"{echoed}"}}"#).into_bytes(),
        )
        .reply(
            200,
            &[],
            format!(r#"{{"errors":[{{"message":"{echoed}"}}]}}"#).into_bytes(),
        );
    let github = github(&transport);
    for _ in 0..3 {
        let error = block_on(github.pulls(&repo(), PullFilter::All)).unwrap_err();
        assert!(
            matches!(&error, ForgeError::Net(text) | ForgeError::Api(text) if text.contains("<redacted>")),
            "{error:?}"
        );
        assert_error_hides_token(&error);
    }
    assert_no_token(&github);
    let shown = format!("{github:?}");
    assert!(shown.contains("redacted"), "{shown}");
}

/// A change to a recorded pull request.
type Edit = fn(&mut serde_json::Value);

#[test]
fn a_token_echoed_in_a_field_is_not_shown() {
    // The list: a time that isn't one.
    let mut page = support::fixture_json("search_page1.json");
    page["data"]["search"]["nodes"][0]["updatedAt"] = TOKEN.into();
    let transport = FakeTransport::new();
    transport.reply(200, &[], page.to_string().into_bytes());
    let error = block_on(github(&transport).pulls(&repo(), PullFilter::All)).unwrap_err();
    assert!(matches!(error, ForgeError::Malformed(_)), "{error:?}");
    assert_error_hides_token(&error);
    // An unknown review decision.
    let mut page = support::fixture_json("search_page1.json");
    page["data"]["search"]["nodes"][1]["reviewDecision"] = TOKEN.into();
    let transport = FakeTransport::new();
    transport.reply(200, &[], page.to_string().into_bytes());
    let error = block_on(github(&transport).pulls(&repo(), PullFilter::All)).unwrap_err();
    assert!(matches!(error, ForgeError::Malformed(_)), "{error:?}");
    assert_error_hides_token(&error);

    // The pull request: its state, a thread's side or subject, a comment's
    // time, and a later page of comments.
    let edits: [(&str, Edit); 4] = [
        ("state", |pull| pull["state"] = TOKEN.into()),
        ("diffSide", |pull| {
            pull["reviewThreads"]["nodes"][0]["diffSide"] = TOKEN.into()
        }),
        ("subjectType", |pull| {
            pull["reviewThreads"]["nodes"][1]["subjectType"] = TOKEN.into()
        }),
        ("createdAt", |pull| {
            pull["reviewThreads"]["nodes"][0]["comments"]["nodes"][0]["createdAt"] = TOKEN.into()
        }),
    ];
    for (field, edit) in edits {
        let mut page = support::fixture_json("pull_page2.json");
        edit(&mut page["data"]["repository"]["pullRequest"]);
        let transport = FakeTransport::new();
        transport.reply(200, &[], page.to_string().into_bytes());
        let error = block_on(github(&transport).pull_request(&repo(), 13982)).unwrap_err();
        assert!(
            matches!(error, ForgeError::Malformed(_)),
            "{field}: {error:?}"
        );
        assert_error_hides_token(&error);
    }
    let mut comments = support::fixture_json("thread_comments_page2.json");
    comments["data"]["node"]["comments"]["nodes"][0]["createdAt"] = TOKEN.into();
    let transport = FakeTransport::new();
    transport
        .ok("pull_page1.json")
        .reply(200, &[], comments.to_string().into_bytes());
    let error = block_on(github(&transport).pull_request(&repo(), 13982)).unwrap_err();
    assert!(matches!(error, ForgeError::Malformed(_)), "{error:?}");
    assert_error_hides_token(&error);
}
