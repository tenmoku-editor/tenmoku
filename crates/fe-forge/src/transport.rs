// SPDX-License-Identifier: Apache-2.0

//! The seam to HTTP: one `POST`, its reply read whole. [`NetTransport`] sends
//! it through fe-net; tests send it to recorded replies.

use std::time::Duration;

use futures::StreamExt as _;
use futures::future::BoxFuture;
use http::header::{HeaderName, HeaderValue};
use http::{HeaderMap, Method};
use kiln_command::{Capability, Grants};
use kiln_l10n::tr;

/// Sends a request and reads its reply.
pub trait Transport: Send + Sync {
    /// `POST`s `body` to `url` with `headers`, resolving once the reply's
    /// body has been read. The error is why it couldn't be sent or read, as
    /// text to show; it must never hold a header's value.
    fn post(
        &self,
        url: &str,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    ) -> BoxFuture<'static, Result<Reply, String>>;
}

/// An HTTP reply, read whole.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reply {
    pub status: u16,
    /// Names as sent; [`Reply::header`] compares them without case.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Reply {
    /// The first value of the header `name`, any case.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(header, _)| header.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

/// The one host [`NetTransport`] reaches.
pub const GITHUB_API_CAPABILITY: &str = "net:api.github.com";
/// The most of a reply [`NetTransport`] reads: one page of results.
pub const MAX_REPLY_BYTES: usize = 1 << 20;
/// How long [`NetTransport`] waits for the server's next bytes.
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(30);

/// [`Transport`] over [`fe_net::Client`], granted `net:api.github.com` and
/// nothing else, so any other host is refused before a connection.
#[derive(Clone, Debug)]
pub struct NetTransport {
    client: fe_net::Client,
}

impl NetTransport {
    pub fn new() -> NetTransport {
        NetTransport {
            client: fe_net::Client::new(&Self::grants()).with_idle_timeout(IDLE_TIMEOUT),
        }
    }

    /// What its client is granted: `net:api.github.com` alone.
    pub fn grants() -> Grants {
        // The capability is a constant; were it refused, no host would be
        // granted, which fails closed.
        Capability::parse(GITHUB_API_CAPABILITY)
            .into_iter()
            .collect()
    }

    /// The client requests go through.
    pub fn client(&self) -> &fe_net::Client {
        &self.client
    }
}

impl Default for NetTransport {
    fn default() -> NetTransport {
        NetTransport::new()
    }
}

impl Transport for NetTransport {
    fn post(
        &self,
        url: &str,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    ) -> BoxFuture<'static, Result<Reply, String>> {
        let sent = header_map(headers)
            .map(|headers| self.client.request(Method::POST, url, headers, body));
        Box::pin(async move {
            let response = sent?.await.map_err(|error| error.to_string())?;
            let status = response.status.as_u16();
            let headers = response
                .headers
                .iter()
                .filter_map(|(name, value)| {
                    Some((name.as_str().to_owned(), value.to_str().ok()?.to_owned()))
                })
                .collect();
            let mut chunks = response.body;
            let mut body = Vec::new();
            while let Some(chunk) = chunks.next().await {
                body.extend(chunk.map_err(|error| error.to_string())?);
                if body.len() > MAX_REPLY_BYTES {
                    return Err(
                        tr!("forge-reply-too-large", max_bytes = MAX_REPLY_BYTES).to_string()
                    );
                }
            }
            Ok(Reply {
                status,
                headers,
                body,
            })
        })
    }
}

/// `headers` as fe-net takes them. A bad value isn't put in the error: it
/// may be the token.
fn header_map(headers: Vec<(String, String)>) -> Result<HeaderMap, String> {
    let mut map = HeaderMap::with_capacity(headers.len());
    for (name, value) in headers {
        let name = HeaderName::try_from(name.as_str())
            .map_err(|_| tr!("forge-header-name", name = format!("{name:?}")).to_string())?;
        let value = HeaderValue::try_from(value)
            .map_err(|_| tr!("forge-header-value", name = name.to_string()).to_string())?;
        map.append(name, value);
    }
    Ok(map)
}
