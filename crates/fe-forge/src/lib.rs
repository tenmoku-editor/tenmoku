// SPDX-License-Identifier: Apache-2.0

//! A forge's pull requests and their review threads, read-only for now:
//! [`GitHub`] lists a repository's open pull requests and reads one with its
//! review threads from GitHub's GraphQL API, through fe-net
//! ([`NetTransport`]). The model ([`PullRequest`], [`ReviewThread`] …) is
//! the forge's, not GitHub's, so GitLab's merge requests can sit beside it.
//!
//! The token is a [`kiln_core::secrets::Secret`]: it goes into the
//! `authorization` header and nowhere else, so no error, log line or `Debug`
//! carries it.
//!
//! This crate must never depend on GPUI.

mod github;
pub mod l10n;
mod model;
mod transport;

pub use github::{
    GRAPHQL_URL, GitHub, MAX_LIST_PAGES, MAX_THREAD_PAGES, PULL_REQUEST, SEARCH_PULLS,
    THREAD_COMMENTS, search_query, user_agent,
};
pub use model::{
    ForgeError, PullFilter, PullRequest, PullRequestSummary, PullState, RepoId, ReviewComment,
    ReviewDecision, ReviewThread, Side, Subject,
};
pub use transport::{
    GITHUB_API_CAPABILITY, IDLE_TIMEOUT, MAX_REPLY_BYTES, NetTransport, Reply, Transport,
};
