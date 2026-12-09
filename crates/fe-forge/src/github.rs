// SPDX-License-Identifier: Apache-2.0

//! [`GitHub`]: pull requests and their review threads from GitHub's GraphQL
//! API. REST has no thread resolution or grouping, and the later mutations
//! (reply, resolve, submit a review) are GraphQL only. Every request is one
//! `POST` to [`GRAPHQL_URL`].

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use kiln_core::secrets::Secret;
use kiln_l10n::{tr, verbatim};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::model::{
    ForgeError, PullFilter, PullRequest, PullRequestSummary, PullState, RepoId, ReviewComment,
    ReviewDecision, ReviewThread, Side, Subject,
};
use crate::transport::{Reply, Transport};

/// Where every request goes.
pub const GRAPHQL_URL: &str = "https://api.github.com/graphql";

/// How many pages of 50 [`GitHub::pulls`] reads at most: 500 pull requests.
pub const MAX_LIST_PAGES: usize = 10;
/// How many pages of 100 threads, or of one thread's 100 comments,
/// [`GitHub::pull_request`] reads before it gives up.
pub const MAX_THREAD_PAGES: usize = 100;

/// Open pull requests matching a search, 50 a page.
pub const SEARCH_PULLS: &str = verbatim!(
    "\
query($query: String!, $cursor: String) {
  search(type: ISSUE, first: 50, after: $cursor, query: $query) {
    pageInfo { hasNextPage endCursor }
    nodes {
      ... on PullRequest {
        number
        title
        url
        isDraft
        updatedAt
        headRefName
        baseRefName
        isCrossRepository
        reviewDecision
        author { login }
      }
    }
  }
}"
);

/// A pull request and a page of 100 of its review threads, each with its
/// first 100 comments.
pub const PULL_REQUEST: &str = verbatim!(
    "\
query($owner: String!, $name: String!, $number: Int!, $cursor: String) {
  repository(owner: $owner, name: $name) {
    pullRequest(number: $number) {
      number
      title
      body
      url
      state
      isDraft
      author { login }
      baseRefName
      baseRefOid
      headRefName
      headRefOid
      isCrossRepository
      headRepositoryOwner { login }
      reviewThreads(first: 100, after: $cursor) {
        pageInfo { hasNextPage endCursor }
        nodes {
          id
          path
          diffSide
          line
          startLine
          originalLine
          isOutdated
          isResolved
          subjectType
          comments(first: 100) {
            pageInfo { hasNextPage endCursor }
            nodes { id body createdAt url author { login } }
          }
        }
      }
    }
  }
}"
);

/// A review thread's next 100 comments, by the thread's node id.
pub const THREAD_COMMENTS: &str = verbatim!(
    "\
query($id: ID!, $cursor: String) {
  node(id: $id) {
    ... on PullRequestReviewThread {
      comments(first: 100, after: $cursor) {
        pageInfo { hasNextPage endCursor }
        nodes { id body createdAt url author { login } }
      }
    }
  }
}"
);

/// GitHub's login for a deleted account.
const GHOST: &str = "ghost";

/// Reads a repository's pull requests from GitHub as the token's user.
pub struct GitHub {
    transport: Arc<dyn Transport>,
    token: Secret,
}

impl std::fmt::Debug for GitHub {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GitHub")
            .field("token", &self.token)
            .finish_non_exhaustive()
    }
}

impl GitHub {
    pub fn new(transport: Arc<dyn Transport>, token: Secret) -> GitHub {
        GitHub { transport, token }
    }

    /// `repo`'s open pull requests that `filter` picks, in the order search
    /// gives them, up to [`MAX_LIST_PAGES`] pages.
    pub async fn pulls(
        &self,
        repo: &RepoId,
        filter: PullFilter,
    ) -> Result<Vec<PullRequestSummary>, ForgeError> {
        let pulls = self.read_pulls(repo, filter).await;
        pulls.map_err(|error| self.redact(error))
    }

    /// Pull request `number` in `repo` with every review thread and every
    /// comment in them.
    pub async fn pull_request(
        &self,
        repo: &RepoId,
        number: u64,
    ) -> Result<PullRequest, ForgeError> {
        let pull = self.read_pull_request(repo, number).await;
        pull.map_err(|error| self.redact(error))
    }

    /// [`GitHub::pulls`], its errors not yet redacted.
    async fn read_pulls(
        &self,
        repo: &RepoId,
        filter: PullFilter,
    ) -> Result<Vec<PullRequestSummary>, ForgeError> {
        check_repo(repo)?;
        let query = search_query(repo, filter);
        let mut pulls = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..MAX_LIST_PAGES {
            let data: SearchData = self
                .query(SEARCH_PULLS, json!({ "query": query, "cursor": cursor }))
                .await?;
            for node in data.search.nodes {
                // Search may hold other kinds of node, which come as `{}`.
                if node.as_object().is_none_or(|fields| fields.is_empty()) {
                    continue;
                }
                let node: PullNode = from_value(node)?;
                pulls.push(node.summary()?);
            }
            match next_cursor(&data.search.page_info, cursor.as_deref())? {
                Some(next) => cursor = Some(next),
                None => break,
            }
        }
        Ok(pulls)
    }

    /// [`GitHub::pull_request`], its errors not yet redacted.
    async fn read_pull_request(
        &self,
        repo: &RepoId,
        number: u64,
    ) -> Result<PullRequest, ForgeError> {
        check_repo(repo)?;
        let mut pull: Option<PullRequest> = None;
        let mut threads = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..MAX_THREAD_PAGES {
            let data: RepositoryData = self
                .query(
                    PULL_REQUEST,
                    json!({
                        "owner": repo.owner,
                        "name": repo.name,
                        "number": number,
                        "cursor": cursor,
                    }),
                )
                .await?;
            let node = data
                .repository
                .and_then(|repository| repository.pull_request)
                .ok_or(ForgeError::NotFound)?;
            // Every page repeats the pull request; the first one's is kept.
            if pull.is_none() {
                pull = Some(node.fields.pull_request()?);
            }
            let page = node.review_threads;
            for thread in page.nodes.into_iter().flatten() {
                let mut comments = thread.comments;
                let mut thread = thread.fields.thread()?;
                self.read_comments(&thread.id, &mut comments).await?;
                thread.comments = comments
                    .nodes
                    .into_iter()
                    .flatten()
                    .map(CommentNode::comment)
                    .collect::<Result<_, _>>()?;
                threads.push(thread);
            }
            match next_cursor(&page.page_info, cursor.as_deref())? {
                Some(next) => cursor = Some(next),
                None => {
                    let mut pull = pull.ok_or(ForgeError::NotFound)?;
                    pull.threads = threads;
                    return Ok(pull);
                }
            }
        }
        Err(too_many_pages())
    }

    /// Adds the rest of thread `id`'s comments to `comments`, its first page.
    async fn read_comments(
        &self,
        id: &str,
        comments: &mut Connection<CommentNode>,
    ) -> Result<(), ForgeError> {
        let mut page_info = comments.page_info.clone();
        let mut cursor: Option<String> = None;
        let mut pages = 1;
        while let Some(next) = next_cursor(&page_info, cursor.as_deref())? {
            if pages == MAX_THREAD_PAGES {
                return Err(too_many_pages());
            }
            pages += 1;
            cursor = Some(next);
            let data: NodeData = self
                .query(THREAD_COMMENTS, json!({ "id": id, "cursor": cursor }))
                .await?;
            let page = data
                .node
                .and_then(|node| node.comments)
                .ok_or(ForgeError::NotFound)?;
            comments.nodes.extend(page.nodes);
            page_info = page.page_info;
        }
        Ok(())
    }

    /// Sends `query` with `variables` and reads its `data` as `T`.
    async fn query<T: DeserializeOwned>(
        &self,
        query: &str,
        variables: Value,
    ) -> Result<T, ForgeError> {
        let body = json!({ "query": query, "variables": variables });
        let reply = self
            .transport
            .post(GRAPHQL_URL, self.headers(), body.to_string().into_bytes())
            .await
            .map_err(ForgeError::Net)
            .and_then(|reply| data_of(&reply, now()));
        reply.and_then(|data| from_value(data))
    }

    fn headers(&self) -> Vec<(String, String)> {
        vec![
            (
                "authorization".to_owned(),
                [verbatim!("bearer "), self.token.expose()].concat(),
            ),
            ("user-agent".to_owned(), user_agent()),
            ("content-type".to_owned(), "application/json".to_owned()),
        ]
    }

    /// `error` with the token cut out of its text, should a server or a
    /// transport ever have echoed it: every error a public read returns goes
    /// through here, whether from the status, the transport or a value read
    /// from the reply.
    fn redact(&self, error: ForgeError) -> ForgeError {
        let token = self.token.expose();
        let cut = |text: String| {
            if token.is_empty() || !text.contains(token) {
                text
            } else {
                text.replace(token, "<redacted>")
            }
        };
        match error {
            ForgeError::Api(text) => ForgeError::Api(cut(text)),
            ForgeError::Malformed(text) => ForgeError::Malformed(cut(text)),
            ForgeError::Net(text) => ForgeError::Net(cut(text)),
            other => other,
        }
    }
}

/// `Tenmoku/<version>`, as every request names the app.
pub fn user_agent() -> String {
    [verbatim!("Tenmoku/"), env!("CARGO_PKG_VERSION")].concat()
}

/// The search for `repo`'s open pull requests `filter` picks.
pub fn search_query(repo: &RepoId, filter: PullFilter) -> String {
    let scope = match filter {
        PullFilter::Mine => verbatim!(" author:@me"),
        PullFilter::ReviewRequested => verbatim!(" review-requested:@me"),
        PullFilter::All => "",
    };
    format!("repo:{}/{} is:pr is:open{scope}", repo.owner, repo.name)
}

/// A name GitHub couldn't hold is [`ForgeError::NotFound`] before anything
/// is sent: an owner or name is letters, digits, `-`, `_` and `.`, so the
/// search can't be widened by a space or a qualifier in one.
fn check_repo(repo: &RepoId) -> Result<(), ForgeError> {
    let fits = |part: &str| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    if fits(&repo.owner) && fits(&repo.name) {
        Ok(())
    } else {
        Err(ForgeError::NotFound)
    }
}

/// The cursor of the page after one read at `previous`, or `None` at the
/// end. A server saying there's more without a new cursor would loop.
fn next_cursor(page: &PageInfo, previous: Option<&str>) -> Result<Option<String>, ForgeError> {
    if !page.has_next_page {
        return Ok(None);
    }
    match page.end_cursor.as_deref() {
        Some(cursor) if Some(cursor) != previous => Ok(Some(cursor.to_owned())),
        _ => Err(ForgeError::Malformed(tr!("forge-no-cursor").to_string())),
    }
}

/// More pages of threads, or of one thread's comments, than
/// [`MAX_THREAD_PAGES`].
fn too_many_pages() -> ForgeError {
    ForgeError::Malformed(tr!("forge-too-many-pages", pages = MAX_THREAD_PAGES).to_string())
}

/// Seconds since the Unix epoch.
fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX)
        })
}

/// `reply`'s `data`, or what its status or `errors` say went wrong. `now`
/// turns a `retry-after` into a time.
fn data_of(reply: &Reply, now: i64) -> Result<Value, ForgeError> {
    match reply.status {
        200..=299 => {}
        401 => return Err(ForgeError::Unauthorized),
        403 | 429 => {
            if let Some(limited) = rate_limited(reply, now) {
                return Err(limited);
            }
            return Err(ForgeError::Api(message_of(reply)));
        }
        404 => return Err(ForgeError::NotFound),
        _ => return Err(ForgeError::Api(message_of(reply))),
    }
    let envelope: Envelope = serde_json::from_slice(&reply.body)
        .map_err(|error| ForgeError::Malformed(error.to_string()))?;
    // Whatever its kind (`NOT_FOUND`, `RATE_LIMITED` …), a GraphQL error is
    // the first one's message.
    if let Some(error) = envelope.errors.first() {
        return Err(ForgeError::Api(error.message.clone()));
    }
    match envelope.data {
        Some(data) if !data.is_null() => Ok(data),
        _ => Err(ForgeError::Malformed(tr!("forge-no-data").to_string())),
    }
}

/// A 403 or 429 that's a rate limit: the primary one (`x-ratelimit-remaining:
/// 0`, lifting at `x-ratelimit-reset`) or a secondary one (`retry-after`
/// seconds). A 429 is one whatever its headers.
fn rate_limited(reply: &Reply, now: i64) -> Option<ForgeError> {
    if reply.header("x-ratelimit-remaining").map(str::trim) == Some("0") {
        return Some(ForgeError::RateLimited {
            reset: header_secs(reply, "x-ratelimit-reset"),
        });
    }
    let retry = header_secs(reply, "retry-after").map(|secs| now.saturating_add(secs));
    (retry.is_some() || reply.status == 429).then_some(ForgeError::RateLimited { reset: retry })
}

fn header_secs(reply: &Reply, name: &str) -> Option<i64> {
    reply.header(name)?.trim().parse().ok()
}

/// What a refusal says: its JSON `message`, its first GraphQL error's, or
/// else the status.
fn message_of(reply: &Reply) -> String {
    let body: Option<Value> = serde_json::from_slice(&reply.body).ok();
    let message = body.as_ref().and_then(|body| {
        body["message"]
            .as_str()
            .or_else(|| body["errors"][0]["message"].as_str())
    });
    match message {
        Some(message) => message.to_owned(),
        None => tr!("forge-status", status = reply.status).to_string(),
    }
}

fn from_value<T: DeserializeOwned>(value: Value) -> Result<T, ForgeError> {
    serde_json::from_value(value).map_err(|error| ForgeError::Malformed(error.to_string()))
}

/// An RFC 3339 time, as GitHub writes them (`2026-12-08T23:28:43Z`), in
/// seconds since the Unix epoch.
fn unix_secs(text: &str) -> Result<i64, ForgeError> {
    let malformed = || ForgeError::Malformed(tr!("forge-bad-time", time = text).to_string());
    let datetime: toml::value::Datetime = text.parse().map_err(|_| malformed())?;
    let (Some(date), Some(time), Some(offset)) = (datetime.date, datetime.time, datetime.offset)
    else {
        return Err(malformed());
    };
    let offset_minutes = match offset {
        toml::value::Offset::Z => 0,
        toml::value::Offset::Custom { minutes } => i64::from(minutes),
    };
    let days = days_from_civil(
        i64::from(date.year),
        u32::from(date.month),
        u32::from(date.day),
    );
    Ok(days * 86_400
        + i64::from(time.hour) * 3600
        + i64::from(time.minute) * 60
        + i64::from(time.second.unwrap_or_default())
        - offset_minutes * 60)
}

/// The days from 1970-01-01 to the proleptic Gregorian date given (Howard
/// Hinnant's `days_from_civil`).
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year.rem_euclid(400);
    let month = i64::from(month);
    let doy = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// A value GitHub sent that this doesn't know, as [`ForgeError::Malformed`].
fn unknown(field: &str, value: &str) -> ForgeError {
    ForgeError::Malformed(tr!("forge-unknown-value", field = field, value = value).to_string())
}

// The replies, as GitHub sends them.

#[derive(Deserialize)]
struct Envelope {
    data: Option<Value>,
    #[serde(default)]
    errors: Vec<GraphQlError>,
}

#[derive(Deserialize)]
struct GraphQlError {
    #[serde(default)]
    message: String,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PageInfo {
    has_next_page: bool,
    end_cursor: Option<String>,
}

/// A page of a connection; GitHub may put `null` among the nodes.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Connection<T> {
    page_info: PageInfo,
    nodes: Vec<Option<T>>,
}

#[derive(Deserialize)]
struct Actor {
    login: String,
}

fn login(actor: Option<Actor>) -> String {
    actor.map_or_else(|| GHOST.to_owned(), |actor| actor.login)
}

#[derive(Deserialize)]
struct SearchData {
    search: SearchPage,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SearchPage {
    page_info: PageInfo,
    nodes: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PullNode {
    number: u64,
    title: String,
    url: String,
    is_draft: bool,
    updated_at: String,
    head_ref_name: String,
    base_ref_name: String,
    is_cross_repository: bool,
    review_decision: Option<String>,
    author: Option<Actor>,
}

impl PullNode {
    fn summary(self) -> Result<PullRequestSummary, ForgeError> {
        let review_decision = match self.review_decision.as_deref() {
            None => None,
            Some("APPROVED") => Some(ReviewDecision::Approved),
            Some("CHANGES_REQUESTED") => Some(ReviewDecision::ChangesRequested),
            Some("REVIEW_REQUIRED") => Some(ReviewDecision::ReviewRequired),
            Some(other) => return Err(unknown("reviewDecision", other)),
        };
        Ok(PullRequestSummary {
            number: self.number,
            title: self.title,
            author: login(self.author),
            draft: self.is_draft,
            head_ref: self.head_ref_name,
            base_ref: self.base_ref_name,
            cross_repository: self.is_cross_repository,
            updated_at: unix_secs(&self.updated_at)?,
            url: self.url,
            review_decision,
        })
    }
}

#[derive(Deserialize)]
struct RepositoryData {
    repository: Option<RepositoryNode>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RepositoryNode {
    pull_request: Option<PullRequestNode>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PullRequestNode {
    #[serde(flatten)]
    fields: PullRequestFields,
    review_threads: Connection<ThreadNode>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PullRequestFields {
    number: u64,
    title: String,
    body: String,
    url: String,
    state: String,
    is_draft: bool,
    author: Option<Actor>,
    base_ref_name: String,
    base_ref_oid: String,
    head_ref_name: String,
    head_ref_oid: String,
    is_cross_repository: bool,
    head_repository_owner: Option<Actor>,
}

impl PullRequestFields {
    fn pull_request(self) -> Result<PullRequest, ForgeError> {
        let state = match self.state.as_str() {
            "OPEN" => PullState::Open,
            "CLOSED" => PullState::Closed,
            "MERGED" => PullState::Merged,
            other => return Err(unknown("state", other)),
        };
        Ok(PullRequest {
            number: self.number,
            title: self.title,
            body: self.body,
            author: login(self.author),
            state,
            draft: self.is_draft,
            base_ref: self.base_ref_name,
            base_oid: self.base_ref_oid,
            head_ref: self.head_ref_name,
            head_oid: self.head_ref_oid,
            cross_repository: self.is_cross_repository,
            head_owner: self.head_repository_owner.map(|owner| owner.login),
            url: self.url,
            threads: Vec::new(),
        })
    }
}

#[derive(Deserialize)]
struct ThreadNode {
    #[serde(flatten)]
    fields: ThreadFields,
    comments: Connection<CommentNode>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ThreadFields {
    id: String,
    path: String,
    diff_side: String,
    line: Option<u32>,
    start_line: Option<u32>,
    original_line: Option<u32>,
    is_outdated: bool,
    is_resolved: bool,
    subject_type: Option<String>,
}

impl ThreadFields {
    fn thread(self) -> Result<ReviewThread, ForgeError> {
        let side = match self.diff_side.as_str() {
            "LEFT" => Side::Left,
            "RIGHT" => Side::Right,
            other => return Err(unknown("diffSide", other)),
        };
        // Threads from before file comments have no subject: a line's.
        let subject = match self.subject_type.as_deref() {
            None | Some("LINE") => Subject::Line,
            Some("FILE") => Subject::File,
            Some(other) => return Err(unknown("subjectType", other)),
        };
        Ok(ReviewThread {
            id: self.id,
            path: self.path,
            side,
            line: self.line,
            start_line: self.start_line,
            original_line: self.original_line,
            outdated: self.is_outdated,
            resolved: self.is_resolved,
            subject,
            comments: Vec::new(),
        })
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CommentNode {
    id: String,
    body: String,
    created_at: String,
    url: String,
    author: Option<Actor>,
}

impl CommentNode {
    fn comment(self) -> Result<ReviewComment, ForgeError> {
        Ok(ReviewComment {
            id: self.id,
            author: login(self.author),
            body: self.body,
            created_at: unix_secs(&self.created_at)?,
            url: self.url,
        })
    }
}

#[derive(Deserialize)]
struct NodeData {
    node: Option<ThreadCommentsNode>,
}

#[derive(Deserialize)]
struct ThreadCommentsNode {
    comments: Option<Connection<CommentNode>>,
}
