// SPDX-License-Identifier: Apache-2.0

//! What every request is, and that `NetTransport` reaches GitHub's API host
//! and nothing else.

mod support;

use std::net::TcpListener;

use fe_forge::{
    GITHUB_API_CAPABILITY, GRAPHQL_URL, NetTransport, PullFilter, RepoId, SEARCH_PULLS, Transport,
};
use fe_net::NetError;
use http::{HeaderMap, Method};
use kiln_command::{Capability, Grants};
use support::{FakeTransport, TOKEN, block_on, github};

#[test]
fn every_request_is_a_post_to_graphql_with_the_token_and_the_app() {
    let transport = FakeTransport::new();
    transport
        .ok("search_page1.json")
        .ok("search_page2.json")
        .ok("pull_page1.json")
        .ok("thread_comments_page2.json")
        .ok("pull_page2.json");
    let github = github(&transport);
    let repo = RepoId::new("cli", "cli");
    block_on(github.pulls(&repo, PullFilter::All)).unwrap();
    block_on(github.pull_request(&repo, 13982)).unwrap();

    let requests = transport.requests();
    assert_eq!(requests.len(), 5);
    let agent = format!("Tenmoku/{}", env!("CARGO_PKG_VERSION"));
    for request in &requests {
        // The transport's one call is a POST.
        assert_eq!(request.url, "https://api.github.com/graphql");
        assert_eq!(request.url, GRAPHQL_URL);
        assert_eq!(
            request.header("authorization"),
            Some(format!("bearer {TOKEN}").as_str())
        );
        assert_eq!(request.header("user-agent"), Some(agent.as_str()));
        assert_eq!(request.header("content-type"), Some("application/json"));
        assert_eq!(request.headers.len(), 3, "{:?}", request.headers);
        // The body is a GraphQL request: the document and its variables only.
        let body = request.body.as_object().unwrap();
        assert_eq!(
            body.keys().collect::<Vec<_>>(),
            ["query", "variables"],
            "{body:?}"
        );
        // The token goes in the header only.
        assert!(!request.body.to_string().contains(TOKEN));
    }
    assert_eq!(requests[0].query(), SEARCH_PULLS);
}

#[test]
fn net_transport_is_granted_github_s_api_only() {
    let expected: Grants =
        std::iter::once(Capability::parse("net:api.github.com").unwrap()).collect();
    assert_eq!(GITHUB_API_CAPABILITY, "net:api.github.com");
    assert_eq!(NetTransport::grants(), expected);
    assert!(
        format!("{:?}", NetTransport::new().client()).contains("api.github.com"),
        "{:?}",
        NetTransport::new().client()
    );
}

#[test]
fn net_transport_refuses_another_host_before_connecting() {
    let transport = NetTransport::new();
    let post = |url: &str| block_on(transport.post(url, Vec::new(), Vec::new())).unwrap_err();

    assert_eq!(
        post("https://example.com/graphql"),
        NetError::HostNotAllowed("example.com".to_owned()).to_string()
    );
    assert_eq!(
        post("https://api.github.com.evil.test/graphql"),
        NetError::HostNotAllowed("api.github.com.evil.test".to_owned()).to_string()
    );
    assert_eq!(
        post("https://github.com/graphql"),
        NetError::HostNotAllowed("github.com".to_owned()).to_string()
    );
    // The client itself says why: the host is outside its grants.
    let refused = block_on(transport.client().request(
        Method::POST,
        "https://example.com/graphql",
        HeaderMap::new(),
        Vec::new(),
    ))
    .unwrap_err();
    assert_eq!(refused, NetError::HostNotAllowed("example.com".to_owned()));

    // A server it may not reach is never connected to.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}/graphql", listener.local_addr().unwrap());
    assert_eq!(
        post(&url),
        NetError::HostNotAllowed("127.0.0.1".to_owned()).to_string()
    );
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock,
        "nothing connected"
    );
}

#[test]
fn net_transport_keeps_a_bad_header_value_out_of_its_error() {
    let transport = NetTransport::new();
    let secret = format!("bearer {TOKEN}\n");
    let error = block_on(transport.post(
        GRAPHQL_URL,
        vec![("authorization".to_owned(), secret)],
        Vec::new(),
    ))
    .unwrap_err();
    assert!(!error.contains(TOKEN), "{error}");
    assert!(error.contains("authorization"), "{error}");
}
