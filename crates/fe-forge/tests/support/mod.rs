// SPDX-License-Identifier: Apache-2.0

//! A [`Transport`] that answers with recorded replies, in order, and records
//! each request it's sent.
//!
//! The fixtures in `fixtures/github/` are GitHub's real GraphQL replies for
//! public repositories (cli/cli, astral-sh/uv, BurntSushi/ripgrep), trimmed to
//! a few nodes and spliced so one pull request's pages hold every kind of
//! thread; the rate-limit bodies are GitHub's documented ones. None was
//! recorded with, or holds, a token.

#![allow(dead_code)]

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use fe_forge::{GitHub, Reply, Transport};
use futures::future::BoxFuture;
use kiln_core::secrets::Secret;
use serde_json::Value;

/// The token the tests' [`GitHub`] holds; no error may show it.
pub(crate) const TOKEN: &str = "ghp_FAKE0123456789abcdefghijklmnopqrstu";

/// One request a [`FakeTransport`] was sent.
#[derive(Clone, Debug)]
pub(crate) struct Request {
    pub(crate) url: String,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) body: Value,
}

impl Request {
    /// The value of header `name`, any case.
    pub(crate) fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(header, _)| header.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    /// The GraphQL document sent.
    pub(crate) fn query(&self) -> &str {
        self.body["query"].as_str().unwrap()
    }

    /// The variable `name` sent with it.
    pub(crate) fn variable(&self, name: &str) -> &Value {
        &self.body["variables"][name]
    }
}

#[derive(Default)]
pub(crate) struct FakeTransport {
    replies: Mutex<VecDeque<Result<Reply, String>>>,
    requests: Mutex<Vec<Request>>,
}

impl FakeTransport {
    pub(crate) fn new() -> Arc<FakeTransport> {
        Arc::new(FakeTransport::default())
    }

    /// Queues a 200 with the fixture `name`'s body.
    pub(crate) fn ok(&self, name: &str) -> &FakeTransport {
        self.reply(200, &[], fixture(name))
    }

    /// Queues a reply.
    pub(crate) fn reply(
        &self,
        status: u16,
        headers: &[(&str, &str)],
        body: Vec<u8>,
    ) -> &FakeTransport {
        let headers = headers
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect();
        self.replies.lock().unwrap().push_back(Ok(Reply {
            status,
            headers,
            body,
        }));
        self
    }

    /// Queues a failure to send.
    pub(crate) fn fail(&self, error: &str) -> &FakeTransport {
        self.replies
            .lock()
            .unwrap()
            .push_back(Err(error.to_owned()));
        self
    }

    /// The requests sent so far.
    pub(crate) fn requests(&self) -> Vec<Request> {
        self.requests.lock().unwrap().clone()
    }

    /// The replies not yet asked for.
    pub(crate) fn unanswered(&self) -> usize {
        self.replies.lock().unwrap().len()
    }
}

impl Transport for FakeTransport {
    fn post(
        &self,
        url: &str,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    ) -> BoxFuture<'static, Result<Reply, String>> {
        self.requests.lock().unwrap().push(Request {
            url: url.to_owned(),
            headers,
            body: serde_json::from_slice(&body).unwrap(),
        });
        let reply = self
            .replies
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| Err("no reply recorded".to_owned()));
        Box::pin(async move { reply })
    }
}

/// The fixture `fixtures/github/<name>`.
pub(crate) fn fixture(name: &str) -> Vec<u8> {
    let path = format!(
        "{}/tests/fixtures/github/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read(&path).unwrap_or_else(|error| panic!("{path}: {error}"))
}

/// The fixture `name` as JSON, to change before it's queued.
pub(crate) fn fixture_json(name: &str) -> Value {
    serde_json::from_slice(&fixture(name)).unwrap()
}

/// A [`GitHub`] over `transport` holding [`TOKEN`].
pub(crate) fn github(transport: &Arc<FakeTransport>) -> GitHub {
    GitHub::new(transport.clone(), Secret::new(TOKEN))
}

pub(crate) fn block_on<T>(future: impl std::future::Future<Output = T>) -> T {
    futures::executor::block_on(future)
}
