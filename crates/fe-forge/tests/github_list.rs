// SPDX-License-Identifier: Apache-2.0

//! `GitHub::pulls`: the search each filter sends, paging, and the fields of a
//! recorded reply.

mod support;

use fe_forge::{
    ForgeError, MAX_LIST_PAGES, PullFilter, PullRequestSummary, RepoId, ReviewDecision,
    SEARCH_PULLS,
};
use serde_json::{Value, json};
use support::{FakeTransport, block_on, fixture_json, github};

fn cli() -> RepoId {
    RepoId::new("cli", "cli")
}

#[test]
fn each_filter_sends_its_search() {
    for (filter, query) in [
        (PullFilter::Mine, "repo:cli/cli is:pr is:open author:@me"),
        (
            PullFilter::ReviewRequested,
            "repo:cli/cli is:pr is:open review-requested:@me",
        ),
        (PullFilter::All, "repo:cli/cli is:pr is:open"),
    ] {
        let transport = FakeTransport::new();
        transport.ok("search_empty.json");
        let pulls = block_on(github(&transport).pulls(&cli(), filter)).unwrap();
        assert!(pulls.is_empty());
        let requests = transport.requests();
        assert_eq!(requests.len(), 1, "{filter:?}");
        assert_eq!(requests[0].query(), SEARCH_PULLS);
        assert_eq!(requests[0].variable("query"), query, "{filter:?}");
        assert_eq!(requests[0].variable("cursor"), &Value::Null);
    }
    assert!(SEARCH_PULLS.contains("search(type: ISSUE, first: 50, after: $cursor, query: $query)"));
}

#[test]
fn a_second_page_is_read_to_the_end() {
    let transport = FakeTransport::new();
    transport.ok("search_page1.json").ok("search_page2.json");
    let pulls = block_on(github(&transport).pulls(&cli(), PullFilter::All)).unwrap();

    let numbers: Vec<u64> = pulls.iter().map(|pull| pull.number).collect();
    assert_eq!(numbers, [15297, 15294, 15293, 15292, 15108, 13982, 3650]);
    let requests = transport.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[1].variable("cursor"), "Y3Vyc29yOjM=");
    assert_eq!(
        requests[1].variable("query"),
        "repo:cli/cli is:pr is:open",
        "the next page is of the same search"
    );
}

#[test]
fn fields_parse() {
    let transport = FakeTransport::new();
    transport.ok("search_page1.json").ok("search_page2.json");
    let pulls = block_on(github(&transport).pulls(&cli(), PullFilter::All)).unwrap();
    let pull = |number| pulls.iter().find(|pull| pull.number == number).unwrap();

    assert_eq!(
        pull(15297),
        &PullRequestSummary {
            number: 15297,
            title: "B5690EEEBB952194Add GitHub CLI installation to devcontainer".to_owned(),
            author: "mm2847515-sys".to_owned(),
            draft: true,
            head_ref: "patch-1".to_owned(),
            base_ref: "trunk".to_owned(),
            cross_repository: true,
            // 2026-12-08T23:28:43Z
            updated_at: 1_796_772_523,
            url: "https://github.com/cli/cli/pull/15297".to_owned(),
            review_decision: Some(ReviewDecision::ReviewRequired),
        }
    );
    let dependabot = pull(15294);
    assert!(!dependabot.draft);
    assert!(!dependabot.cross_repository);
    assert_eq!(
        dependabot.head_ref,
        "dependabot/go_modules/golang.org/x/crypto-0.60.0"
    );
    assert_eq!(pull(15108).review_decision, Some(ReviewDecision::Approved));
    // 2026-11-23T14:11:27Z
    assert_eq!(pull(15108).updated_at, 1_795_443_087);
    assert_eq!(
        pull(13982).review_decision,
        Some(ReviewDecision::ChangesRequested)
    );
    assert!(pull(13982).cross_repository);
    // A repository that asks for no reviews has no decision.
    assert_eq!(pull(3650).review_decision, None);
    assert_eq!(pull(3650).base_ref, "master");
}

#[test]
fn a_deleted_author_is_ghost_and_other_nodes_are_skipped() {
    let mut page = fixture_json("search_page1.json");
    page["data"]["search"]["nodes"][0]["author"] = Value::Null;
    page["data"]["search"]["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({}));
    page["data"]["search"]["pageInfo"]["hasNextPage"] = json!(false);
    let transport = FakeTransport::new();
    transport.reply(200, &[], page.to_string().into_bytes());
    let pulls = block_on(github(&transport).pulls(&cli(), PullFilter::All)).unwrap();
    assert_eq!(pulls.len(), 3);
    assert_eq!(pulls[0].author, "ghost");
}

#[test]
fn paging_stops_at_the_ceiling() {
    let transport = FakeTransport::new();
    for page in 0..MAX_LIST_PAGES + 2 {
        let mut reply = fixture_json("search_page1.json");
        reply["data"]["search"]["pageInfo"]["endCursor"] = json!(format!("cursor-{page}"));
        transport.reply(200, &[], reply.to_string().into_bytes());
    }
    let pulls = block_on(github(&transport).pulls(&cli(), PullFilter::All)).unwrap();
    assert_eq!(transport.requests().len(), MAX_LIST_PAGES);
    assert_eq!(pulls.len(), 3 * MAX_LIST_PAGES);
    assert_eq!(transport.unanswered(), 2);
}

#[test]
fn a_cursor_that_does_not_move_is_malformed() {
    let transport = FakeTransport::new();
    transport.ok("search_page1.json").ok("search_page1.json");
    let error = block_on(github(&transport).pulls(&cli(), PullFilter::All)).unwrap_err();
    assert!(matches!(error, ForgeError::Malformed(_)), "{error:?}");
    assert_eq!(transport.requests().len(), 2);
}

#[test]
fn a_name_that_could_widen_the_search_sends_nothing() {
    for repo in [
        RepoId::new("cli", "cli is:closed"),
        RepoId::new("cli", "cli repo:other/secret"),
        RepoId::new("", "cli"),
        RepoId::new("cli", ""),
        RepoId::new("cli\"", "cli"),
    ] {
        let transport = FakeTransport::new();
        let error = block_on(github(&transport).pulls(&repo, PullFilter::All)).unwrap_err();
        assert_eq!(error, ForgeError::NotFound, "{repo:?}");
        assert_eq!(transport.requests().len(), 0, "{repo:?}");
    }
    // Dots, dashes and underscores are a name's own.
    let transport = FakeTransport::new();
    transport.ok("search_empty.json");
    let repo = RepoId::new("my-org_1", "repo.name");
    block_on(github(&transport).pulls(&repo, PullFilter::Mine)).unwrap();
    assert_eq!(
        transport.requests()[0].variable("query"),
        "repo:my-org_1/repo.name is:pr is:open author:@me"
    );
}
