//! GitHub played by a fake transport, for the tests of what reads through
//! fe-forge (the Pull Requests panel, a pull request's tab): queued replies,
//! fe-forge's recorded ones (`crates/fe-forge/tests/fixtures/github/`) or a
//! test's own, and the token from a `TokenSource` of the test's own, so
//! nothing reaches the network or the developer's keychain.

use std::{
    collections::VecDeque,
    path::Path,
    sync::{Arc, Mutex},
};

use fe_forge::{Reply, Transport};
use futures::future::BoxFuture;
use gpui::VisualTestContext;
use kiln::core::secrets::MemoryStore;
use serde_json::Value;

use crate::{github_auth::TokenSource, pull_requests_panel::ForgeTransport};

/// The token the tests' source gives.
pub(crate) const TOKEN: &str = "ghp_test0123456789";

/// One of fe-forge's recorded replies.
pub(crate) fn fixture(name: &str) -> Vec<u8> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../fe-forge/tests/fixtures/github");
    std::fs::read(dir.join(name)).unwrap()
}

/// GitHub, as far as the app can tell: queued replies, given in order,
/// and each request's body and `authorization` header, recorded.
#[derive(Default)]
pub(crate) struct FakeGitHub {
    replies: Mutex<VecDeque<Reply>>,
    sent: Mutex<Vec<(Value, Option<String>)>>,
}

impl FakeGitHub {
    /// Queues a 200 with fixture `name`.
    pub(crate) fn ok(&self, name: &str) -> &Self {
        self.reply(200, &[], fixture(name))
    }

    pub(crate) fn reply(&self, status: u16, headers: &[(&str, &str)], body: Vec<u8>) -> &Self {
        let headers = (headers.iter())
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect();
        let reply = Reply {
            status,
            headers,
            body,
        };
        self.replies.lock().unwrap().push_back(reply);
        self
    }

    /// Each request's body, in order.
    pub(crate) fn bodies(&self) -> Vec<Value> {
        (self.sent.lock().unwrap().iter())
            .map(|(body, _)| body.clone())
            .collect()
    }

    /// The search each request sent, in order.
    pub(crate) fn searches(&self) -> Vec<String> {
        (self.bodies().iter())
            .map(|body| body["variables"]["query"].as_str().unwrap().to_owned())
            .collect()
    }

    /// The `authorization` header each request sent.
    pub(crate) fn authorizations(&self) -> Vec<Option<String>> {
        (self.sent.lock().unwrap().iter())
            .map(|(_, authorization)| authorization.clone())
            .collect()
    }
}

impl Transport for FakeGitHub {
    fn post(
        &self,
        _: &str,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    ) -> BoxFuture<'static, Result<Reply, String>> {
        let authorization = (headers.iter())
            .find(|(name, _)| name.eq_ignore_ascii_case("authorization"))
            .map(|(_, value)| value.clone());
        let body = serde_json::from_slice(&body).unwrap();
        self.sent.lock().unwrap().push((body, authorization));
        let reply = self.replies.lock().unwrap().pop_front();
        Box::pin(async move { reply.ok_or_else(|| "no reply queued".to_owned()) })
    }
}

/// The tests' token source: `GH_TOKEN` set to [`TOKEN`] if `signed_in`,
/// else nothing anywhere.
pub(crate) fn source(signed_in: bool) -> TokenSource {
    let env = match signed_in {
        true => vec![("GH_TOKEN".to_owned(), TOKEN.to_owned())],
        false => Vec::new(),
    };
    TokenSource {
        env,
        store: Arc::new(MemoryStore::new()),
        gh: None,
    }
}

/// Has the window read the token from `source` and GitHub be `github`.
pub(crate) fn serve(source: TokenSource, github: &Arc<FakeGitHub>, cx: &mut VisualTestContext) {
    let transport = ForgeTransport(github.clone());
    cx.update(|window, cx| {
        cx.set_global(source);
        cx.set_global(transport);
        window.activate_window();
    });
}
