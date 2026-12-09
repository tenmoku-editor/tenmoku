//! `terms`: code and questions cut into the same search words.

use fe_nav::terms::{fold, query_words, words};

fn words_of(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    words(text, &mut out);
    out
}

#[test]
fn split_identifiers_into_words() {
    assert_eq!(
        words_of("retryRequest"),
        ["retryrequest", "retry", "request"]
    );
    assert_eq!(
        words_of("retry_request"),
        ["retry_request", "retry", "request"]
    );
    assert_eq!(
        words_of("RetryRequest"),
        ["retryrequest", "retry", "request"]
    );
    // A run of capitals ends before the capital that starts the next word;
    // the lone digit is a single character.
    assert_eq!(words_of("HTTPServer2"), ["httpserver2", "http", "server"]);
    assert_eq!(words_of("utf16_len"), ["utf16_len", "utf", "16", "len"]);
    // Parts are folded, the whole identifier isn't.
    assert_eq!(
        words_of("retry_requests"),
        ["retry_requests", "retry", "request"]
    );
    // Cut at anything not alphanumeric or `_`; single characters and long
    // numbers dropped; repeats kept.
    assert_eq!(
        words_of("fn f(x: u32) -> u32 { 123456 + 2024 }"),
        ["fn", "u32", "32", "u32", "32", "2024"]
    );
    assert_eq!(words_of("__init__"), ["init"]);
    assert_eq!(words_of("Größe"), ["größe"]);
}

#[test]
fn fold_plurals_and_endings() {
    for word in ["retries", "retried", "retrying", "retry"] {
        assert_eq!(fold(word), "retry", "{word}");
    }
    assert_eq!(fold("requests"), "request");
    assert_eq!(fold("status"), "status");
    assert_eq!(fold("class"), "class");
    assert_eq!(fold("apis"), "apis");
    assert_eq!(fold("mapped"), "map");
    assert_eq!(fold("running"), "run");
    assert_eq!(fold("called"), "call");
    assert_eq!(fold("added"), "add");
    assert_eq!(fold("classes"), "class");
    assert_eq!(fold("boxes"), "box");
    for word in ["string", "strings"] {
        assert_eq!(fold(word), "str", "{word}");
    }
    // Too short to fold.
    for word in ["thing", "is", "the", "use", "bed"] {
        assert_eq!(fold(word), word);
    }
}

#[test]
fn questions_drop_stop_words() {
    assert_eq!(
        query_words("where do we retry LSP requests?"),
        ["retry", "lsp", "request"]
    );
    assert_eq!(query_words("where"), ["where"]);
    assert_eq!(query_words("Where is the where?"), ["where", "is", "the"]);
    // Deduplicated, in order. An identifier's stop-word parts are dropped,
    // the identifier itself kept.
    assert_eq!(
        query_words("show me retries of retry_request and find_me"),
        ["retry", "retry_request", "request", "find_me"]
    );
    assert_eq!(
        query_words("how does findRetryForTheRequest work"),
        ["findretryfortherequest", "retry", "request", "work"]
    );
    // A question meets the code it asks about.
    let mut code = Vec::new();
    words(
        "/// Retries a request the server cancelled.\nfn retry_request(&self) {}",
        &mut code,
    );
    for word in query_words("where do we retry LSP requests?") {
        if word != "lsp" {
            assert!(code.contains(&word), "{word} in {code:?}");
        }
    }
}
