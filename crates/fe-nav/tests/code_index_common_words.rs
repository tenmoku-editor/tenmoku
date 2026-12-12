//! `CodeIndex::search` on a project big enough for common words: a word in
//! most chunks adds to the chunks the others find and finds none of its
//! own, and the name boost decides as it always has.

mod common;

use std::{fmt::Write as _, path::Path};

use common::{built, found, project, write};
use fe_nav::{CodeHit, CodeIndex, SearchOptions};

/// The files of [`many_chunks`], each with this many one-line functions.
const FILES: [&str; 3] = ["alpha", "beta", "gamma"];
const FUNCTIONS: usize = 1_500;

/// 4,500 one-line functions that all say `fn` and `value`, two in each
/// file also saying `rare_marker`, 1 to 6 times.
fn many_chunks(root: &Path) {
    for (file_ix, file) in FILES.iter().enumerate() {
        let mut text = String::new();
        for ix in 0..FUNCTIONS {
            let markers = match ix {
                100 => file_ix + 1,
                900 => file_ix + 4,
                _ => 0,
            };
            let marker = " rare_marker;".repeat(markers);
            writeln!(text, "fn {file}_{ix:04}() {{ value;{marker} }}").unwrap();
        }
        write(root, &format!("src/{file}.rs"), text);
    }
}

#[test]
fn a_word_in_most_chunks_adds_no_hits_of_its_own() {
    let (_dir, root) = project();
    many_chunks(&root);
    let index = built(&root);
    assert!(index.stats().chunks >= 4_500, "{:?}", index.stats());

    let options = SearchOptions::default();
    let alone = found(&index, "rare_marker", &options);
    assert_eq!(alone.len(), 6, "{alone:?}");
    // `fn` is in every chunk: it no longer fills the list with chunks that
    // only say `fn`.
    assert_eq!(found(&index, "rare_marker fn", &options), alone);

    let hits = index.search("rare_marker fn", &options);
    for hit in &hits {
        assert_eq!(
            hit.matched,
            ["rare_marker", "rare", "marker", "fn"],
            "{hit:?}"
        );
    }
}

#[test]
fn a_question_of_only_common_words_still_finds_chunks() {
    let (_dir, root) = project();
    many_chunks(&root);
    let index = built(&root);

    let options = SearchOptions {
        limit: 5,
        per_file: 2,
        ..SearchOptions::default()
    };
    for question in ["fn value", "fn value zzqx_nowhere"] {
        let hits = found(&index, question, &options);
        assert_eq!(hits.len(), 5, "{question:?}: {hits:?}");
        for file in FILES {
            let rel = format!("src/{file}.rs");
            let from = hits.iter().filter(|(path, _)| *path == rel).count();
            assert!(from <= 2, "{question:?}: {hits:?}");
        }
    }
}

/// Pairs of chunks whose BM25 scores for `retryRequest` are equal by
/// construction (the same weighted frequencies of its words, the same
/// weighted lengths, the same path), so only the boost tells them apart.
fn name_pairs(root: &Path) {
    // Under `retryRequest` (retryrequest, retry, request): the first holds
    // every key and the second only retry and request; the third's whole
    // name is a key, and the fourth holds retry and request and has
    // retryrequest as often, in its body. The last folds `retries` to
    // retry, a word with a letter its name doesn't have. No comments:
    // they'd be docs.
    write(
        root,
        "names/boost.rs",
        "fn retry_request() { value }\n\
         fn request_retry() { value }\n\
         fn RetryRequest() { pad; pad; pad; pad }\n\
         fn RequestRetry() { retryrequest; retryrequest; retryrequest; retryrequest }\n\
         fn retries_queue() { value }\n",
    );
}

fn score(hits: &[CodeHit<'_>], name: &str) -> f32 {
    hits.iter()
        .find(|hit| hit.name == Some(name))
        .unwrap_or_else(|| panic!("{name} in {hits:#?}"))
        .score
}

#[test]
fn the_name_boost_is_unchanged() {
    let (_dir, root) = project();
    name_pairs(&root);
    many_chunks(&root);
    let index: CodeIndex = built(&root);
    let options = SearchOptions {
        per_file: 10,
        ..SearchOptions::default()
    };

    // `retryRequest` boosts `retry_request` (its words hold every key) and
    // `RetryRequest` (both rules); `request_retry` and `RequestRetry` hold
    // only some keys.
    let hits = index.search("retryRequest", &options);
    assert_eq!(
        score(&hits, "retry_request"),
        score(&hits, "request_retry") * 1.5
    );
    assert_eq!(
        score(&hits, "RetryRequest"),
        score(&hits, "RequestRetry") * 1.5
    );
    assert_eq!(hits[0].name, Some("RetryRequest"), "{hits:#?}");

    // A word no chunk has adds nothing to the scores, but it's a key: only
    // a whole name that is a key is boosted now.
    let hits = index.search("retryRequest zzqx", &options);
    assert_eq!(
        score(&hits, "retry_request"),
        score(&hits, "request_retry") * 1.5
    );
    assert_eq!(
        score(&hits, "RetryRequest"),
        score(&hits, "RequestRetry") * 1.5
    );
    let hits = index.search("retry request zzqx", &options);
    assert_eq!(score(&hits, "retry_request"), score(&hits, "request_retry"));
    // Without it, every key is one of their words.
    let hits = index.search("retry request", &options);
    let plain = index.search("retry request zzqx", &options);
    assert_eq!(
        score(&hits, "retry_request"),
        score(&plain, "retry_request") * 1.5
    );
    assert_eq!(
        score(&hits, "request_retry"),
        score(&plain, "request_retry") * 1.5
    );

    // A word folded to one ending in y names a chunk whose name has none.
    let hits = index.search("retry queue", &options);
    let plain = index.search("retry queue zzqx", &options);
    assert_eq!(
        score(&hits, "retries_queue"),
        score(&plain, "retries_queue") * 1.5
    );

    // The boost is decided for the chunks that could be kept: with a limit
    // of 1, the boosted one still comes first.
    let one = SearchOptions {
        limit: 1,
        ..options
    };
    assert_eq!(
        found(&index, "retryRequest", &one),
        [common::hit("names/boost.rs", "RetryRequest")]
    );
}
