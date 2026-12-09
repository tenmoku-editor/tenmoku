// SPDX-License-Identifier: Apache-2.0

//! `GitHub::pull_request`: a recorded pull request with its review threads
//! over two pages, one thread's comments over two pages.

mod support;

use fe_forge::{
    ForgeError, MAX_THREAD_PAGES, PULL_REQUEST, PullRequest, PullState, RepoId, ReviewComment,
    ReviewThread, Side, Subject, THREAD_COMMENTS,
};
use serde_json::{Value, json};
use support::{FakeTransport, block_on, fixture_json, github};

const PAGE_ONE_END: &str = "Y3Vyc29yOnYyOpK0MjAyNi0wNy0yOFQwNTo0MjoxMVrOlEvNZg==";
const COMMENTS_PAGE_ONE_END: &str = "Y3Vyc29yOnYyOpK0MjAyNi0wOC0wMlQwNDoyODoxNlrO3Gf__Q==";

/// Pull request 13982 of cli/cli, read as GitHub answers it: the first page
/// of threads, the second page of the one thread with more comments, the
/// second page of threads.
fn read() -> (PullRequest, std::sync::Arc<FakeTransport>) {
    let transport = FakeTransport::new();
    transport
        .ok("pull_page1.json")
        .ok("thread_comments_page2.json")
        .ok("pull_page2.json");
    let pull =
        block_on(github(&transport).pull_request(&RepoId::new("cli", "cli"), 13982)).unwrap();
    assert_eq!(transport.unanswered(), 0);
    (pull, transport)
}

fn thread<'a>(pull: &'a PullRequest, id: &str) -> &'a ReviewThread {
    pull.threads
        .iter()
        .find(|thread| thread.id == id)
        .unwrap_or_else(|| panic!("no thread {id}"))
}

#[test]
fn the_pull_request_parses() {
    let (pull, _) = read();
    assert_eq!(pull.number, 13982);
    assert_eq!(
        pull.title,
        "Add --latest-pre-release and --pin flags to gh extension upgrade"
    );
    assert_eq!(pull.author, "offbyone");
    assert_eq!(pull.state, PullState::Open);
    assert!(!pull.draft);
    assert_eq!(pull.base_ref, "trunk");
    assert_eq!(pull.base_oid, "e83adbc0642994fae7c39a9a012eb34b8c81f4f1");
    assert_eq!(
        pull.head_ref,
        "o1/add-latest-pre-release-and-pin-flags-to-gh-extension-upgrade/nysoxynolqlo"
    );
    assert_eq!(pull.head_oid, "a560bea91b8cd58b3c0d78e5db98c7fdc8e5036b");
    assert!(pull.cross_repository);
    assert_eq!(pull.head_owner.as_deref(), Some("offbyone"));
    assert_eq!(pull.url, "https://github.com/cli/cli/pull/13982");
    assert!(
        pull.body.starts_with(
            "Add some gh extension upgrade support for prereleases:\r\n- `--latest-pre-release`"
        ),
        "{:?}",
        pull.body
    );
    assert!(
        pull.body
            .ends_with("Fixes https://github.com/cli/cli/issues/13968")
    );
}

#[test]
fn threads_on_both_pages_are_read_in_order() {
    let (pull, transport) = read();
    let ids: Vec<&str> = pull
        .threads
        .iter()
        .map(|thread| thread.id.as_str())
        .collect();
    assert_eq!(
        ids,
        [
            "PRRT_kwDODKw3uc6UGuUx",
            "PRRT_kwDODKw3uc6UGuVW",
            "PRRT_kwDODKw3uc6US81G",
            "PRRT_kwDODKw3uc6US81i",
            "PRRT_kwDODKw3uc6_OtU2",
            "PRRT_kwDOKbIFZc6_5Ga9",
            "PRRT_kwDODKw3uc7BOKXX",
        ]
    );

    let requests = transport.requests();
    assert_eq!(requests.len(), 3);
    assert_eq!(requests[0].query(), PULL_REQUEST);
    assert_eq!(requests[0].variable("owner"), "cli");
    assert_eq!(requests[0].variable("name"), "cli");
    assert_eq!(requests[0].variable("number"), 13982);
    assert_eq!(requests[0].variable("cursor"), &Value::Null);
    assert_eq!(requests[2].query(), PULL_REQUEST);
    assert_eq!(requests[2].variable("number"), 13982);
    assert_eq!(requests[2].variable("cursor"), PAGE_ONE_END);
    assert!(PULL_REQUEST.contains("reviewThreads(first: 100, after: $cursor)"));
    assert!(PULL_REQUEST.contains("comments(first: 100)"));
}

#[test]
fn a_threads_second_comments_page_is_read_by_its_id() {
    let (pull, transport) = read();
    let request = &transport.requests()[1];
    assert_eq!(request.query(), THREAD_COMMENTS);
    assert_eq!(request.variable("id"), "PRRT_kwDODKw3uc6US81G");
    assert_eq!(request.variable("cursor"), COMMENTS_PAGE_ONE_END);

    let comments = &thread(&pull, "PRRT_kwDODKw3uc6US81G").comments;
    let authors: Vec<&str> = comments.iter().map(|c| c.author.as_str()).collect();
    assert_eq!(authors, ["BagToad", "offbyone", "offbyone"]);
    assert_eq!(
        comments[2],
        ReviewComment {
            id: "PRRC_kwDODKw3uc7c3yJy".to_owned(),
            author: "offbyone".to_owned(),
            body: "I've pushed an update with a skipped test that expresses this; feedback is welcome."
                .to_owned(),
            // 2026-08-03T15:58:40Z
            created_at: 1_785_772_720,
            url: "https://github.com/cli/cli/pull/13982#discussion_r3705610866".to_owned(),
        }
    );
    // 2026-07-28T05:42:11Z
    assert_eq!(comments[0].created_at, 1_785_217_331);
}

#[test]
fn an_outdated_thread_without_a_line_is_kept() {
    let (pull, _) = read();
    let outdated = thread(&pull, "PRRT_kwDODKw3uc6UGuVW");
    assert_eq!(outdated.path, "pkg/cmd/extension/http.go");
    assert!(outdated.outdated);
    assert_eq!(outdated.line, None);
    assert_eq!(outdated.start_line, None);
    assert_eq!(outdated.original_line, Some(160));
    assert_eq!(outdated.side, Side::Right);
    assert_eq!(outdated.subject, Subject::Line);
    assert_eq!(outdated.comments.len(), 1);
    assert_eq!(outdated.comments[0].author, "copilot-pull-request-reviewer");

    // Outdated, but its lines still in the diff.
    let moved = thread(&pull, "PRRT_kwDODKw3uc6UGuUx");
    assert!(moved.outdated);
    assert_eq!((moved.start_line, moved.line), (Some(33), Some(34)));
}

#[test]
fn a_thread_on_several_lines_has_its_start() {
    let (pull, _) = read();
    let lines = thread(&pull, "PRRT_kwDODKw3uc6US81i");
    assert_eq!(lines.start_line, Some(162));
    assert_eq!(lines.line, Some(183));
    assert_eq!(lines.original_line, Some(167));
    assert!(!lines.outdated);
    assert!(!lines.resolved);
}

#[test]
fn a_left_side_thread() {
    let (pull, _) = read();
    let left = thread(&pull, "PRRT_kwDODKw3uc6_OtU2");
    assert_eq!(left.side, Side::Left);
    assert_eq!(left.path, "skills/gh/SKILL.md");
    assert_eq!(left.line, Some(343));
    assert_eq!(left.comments.len(), 2);
}

#[test]
fn a_file_level_thread() {
    let (pull, _) = read();
    let file = thread(&pull, "PRRT_kwDOKbIFZc6_5Ga9");
    assert_eq!(file.subject, Subject::File);
    assert_eq!(file.path, "crates/uv-pypi-types/src/entry_points.rs");
    assert_eq!(file.start_line, None);
    assert_eq!(file.comments.len(), 3);
    assert_eq!(file.comments[2].body, "SG, I'll refactor.");
}

#[test]
fn a_resolved_thread() {
    let (pull, _) = read();
    let resolved = thread(&pull, "PRRT_kwDODKw3uc7BOKXX");
    assert!(resolved.resolved);
    assert!(!resolved.outdated);
    assert_eq!(resolved.line, Some(166));
    assert_eq!(resolved.original_line, Some(155));
    let unresolved = pull
        .threads
        .iter()
        .filter(|thread| !thread.resolved)
        .count();
    assert_eq!(unresolved, 6);
}

#[test]
fn a_pull_request_without_threads_reads_one_page() {
    let mut page = fixture_json("pull_page2.json");
    page["data"]["repository"]["pullRequest"]["reviewThreads"] =
        json!({ "pageInfo": { "hasNextPage": false, "endCursor": null }, "nodes": [] });
    let transport = FakeTransport::new();
    transport.reply(200, &[], page.to_string().into_bytes());
    let pull =
        block_on(github(&transport).pull_request(&RepoId::new("cli", "cli"), 13982)).unwrap();
    assert!(pull.threads.is_empty());
    assert_eq!(transport.requests().len(), 1);
}

#[test]
fn an_unknown_side_is_malformed() {
    let mut page = fixture_json("pull_page2.json");
    page["data"]["repository"]["pullRequest"]["reviewThreads"]["nodes"][0]["diffSide"] =
        json!("MIDDLE");
    let transport = FakeTransport::new();
    transport.reply(200, &[], page.to_string().into_bytes());
    let error =
        block_on(github(&transport).pull_request(&RepoId::new("cli", "cli"), 13982)).unwrap_err();
    assert!(
        matches!(&error, ForgeError::Malformed(detail) if detail.contains("MIDDLE")),
        "{error:?}"
    );
}

/// A pull request whose one thread has `pages` pages of comments, the last
/// one saying there are more when `more_after_last`.
fn comment_pages(pages: usize, more_after_last: bool) -> std::sync::Arc<FakeTransport> {
    let mut pull = fixture_json("pull_page1.json");
    let threads = &mut pull["data"]["repository"]["pullRequest"]["reviewThreads"];
    threads["pageInfo"]["hasNextPage"] = json!(false);
    let more = threads["nodes"][2].clone();
    threads["nodes"] = json!([more]);
    let transport = FakeTransport::new();
    transport.reply(200, &[], pull.to_string().into_bytes());
    for page in 2..=pages {
        let mut reply = fixture_json("thread_comments_page2.json");
        let info = &mut reply["data"]["node"]["comments"]["pageInfo"];
        info["hasNextPage"] = json!(page < pages || more_after_last);
        info["endCursor"] = json!(format!("comments-{page}"));
        transport.reply(200, &[], reply.to_string().into_bytes());
    }
    transport
}

#[test]
fn comments_are_read_up_to_the_ceiling() {
    let repo = RepoId::new("cli", "cli");
    let transport = comment_pages(MAX_THREAD_PAGES, false);
    let pull = block_on(github(&transport).pull_request(&repo, 13982)).unwrap();
    assert_eq!(pull.threads[0].comments.len(), 2 + (MAX_THREAD_PAGES - 1));
    assert_eq!(transport.requests().len(), MAX_THREAD_PAGES);
    assert_eq!(transport.unanswered(), 0);

    let transport = comment_pages(MAX_THREAD_PAGES, true);
    let error = block_on(github(&transport).pull_request(&repo, 13982)).unwrap_err();
    assert!(matches!(error, ForgeError::Malformed(_)), "{error:?}");
    assert_eq!(transport.requests().len(), MAX_THREAD_PAGES);
}
