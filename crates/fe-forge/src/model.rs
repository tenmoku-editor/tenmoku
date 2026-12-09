// SPDX-License-Identifier: Apache-2.0

//! What a forge says about a repository's pull requests, whichever forge it
//! is: GitHub now ([`crate::GitHub`]), GitLab's merge requests later.

use kiln_l10n::tr;

/// A repository on a forge, as `owner/name`. Plain strings: fe-forge doesn't
/// read remote URLs, the caller does.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RepoId {
    pub owner: String,
    pub name: String,
}

impl RepoId {
    pub fn new(owner: impl Into<String>, name: impl Into<String>) -> RepoId {
        RepoId {
            owner: owner.into(),
            name: name.into(),
        }
    }
}

/// Which open pull requests to list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PullFilter {
    /// Those the token's user opened.
    Mine,
    /// Those the token's user is asked to review.
    ReviewRequested,
    /// Every open one.
    All,
}

/// What reviewers have decided about a pull request, where the repository
/// asks for reviews.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReviewDecision {
    Approved,
    ChangesRequested,
    ReviewRequired,
}

/// A pull request as a list shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullRequestSummary {
    pub number: u64,
    pub title: String,
    /// The author's login; `ghost` for a deleted account, as GitHub shows it.
    pub author: String,
    pub draft: bool,
    pub head_ref: String,
    pub base_ref: String,
    /// The head branch is in another repository (a fork).
    pub cross_repository: bool,
    /// Seconds since the Unix epoch.
    pub updated_at: i64,
    pub url: String,
    /// `None` where the repository doesn't ask for reviews.
    pub review_decision: Option<ReviewDecision>,
}

/// Whether a pull request is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PullState {
    Open,
    Closed,
    Merged,
}

/// A pull request with its review threads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullRequest {
    pub number: u64,
    pub title: String,
    /// Markdown, as written.
    pub body: String,
    pub author: String,
    pub state: PullState,
    pub draft: bool,
    pub base_ref: String,
    /// The commit the base branch is at.
    pub base_oid: String,
    pub head_ref: String,
    /// The commit the head branch is at.
    pub head_oid: String,
    /// The head branch is in another repository (a fork).
    pub cross_repository: bool,
    /// The owner of the head branch's repository; `None` once it's deleted.
    pub head_owner: Option<String>,
    pub url: String,
    /// Every thread, in the forge's order, outdated and resolved ones
    /// included.
    pub threads: Vec<ReviewThread>,
}

/// Which side of a diff a comment is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Side {
    /// The base: a deleted or unchanged line, numbered as before the change.
    Left,
    /// The head: an added or unchanged line, numbered as after the change.
    Right,
}

/// What a thread is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Subject {
    /// A line, or the lines from `start_line` to `line`.
    Line,
    /// The whole file. GitHub still gives such a thread a `line` (1); it
    /// means nothing.
    File,
}

/// A conversation on a pull request's diff. Lines are 1-based, as the forge
/// gives them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewThread {
    /// The forge's id for it, for replying or resolving later.
    pub id: String,
    pub path: String,
    pub side: Side,
    /// The line in the current diff; `None` when the thread is outdated and
    /// its line is gone.
    pub line: Option<u32>,
    /// The first line of a thread on several lines; `None` on one line
    /// (GitHub may also give `line` itself).
    pub start_line: Option<u32>,
    /// The line in the diff the thread was started on.
    pub original_line: Option<u32>,
    /// The code under it changed since.
    pub outdated: bool,
    pub resolved: bool,
    pub subject: Subject,
    /// Oldest first.
    pub comments: Vec<ReviewComment>,
}

/// One comment in a review thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewComment {
    pub id: String,
    pub author: String,
    /// Markdown, as written.
    pub body: String,
    /// Seconds since the Unix epoch.
    pub created_at: i64,
    pub url: String,
}

/// Why a forge request failed. No variant carries the token.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ForgeError {
    /// The token was refused: missing, expired or revoked.
    Unauthorized,
    /// Too many requests. `reset` is when the limit lifts, in seconds since
    /// the Unix epoch, when the forge says.
    RateLimited { reset: Option<i64> },
    /// No such repository or pull request, or the token can't see it.
    NotFound,
    /// The forge refused the request; its message.
    Api(String),
    /// The reply isn't what was asked for.
    Malformed(String),
    /// The request couldn't be sent, or its reply stopped.
    Net(String),
}

/// In the active locale.
impl std::fmt::Display for ForgeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let text = match self {
            ForgeError::Unauthorized => tr!("forge-unauthorized"),
            ForgeError::RateLimited { .. } => tr!("forge-rate-limited"),
            ForgeError::NotFound => tr!("forge-not-found"),
            ForgeError::Api(message) => tr!("forge-api", message = message),
            ForgeError::Malformed(detail) => tr!("forge-malformed", detail = detail),
            ForgeError::Net(detail) => tr!("forge-net", detail = detail),
        };
        f.write_str(&text)
    }
}

impl std::error::Error for ForgeError {}
