---
task_uid: "01m9cdeb199rffzfx66mgk5bxy"
task: "T879"
rev: 2
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-forge test github_list passes: Mine, Review requested and All send repo:\u003co\u003e/\u003cn\u003e is:pr is:open with author:@me, review-requested:@me or neither; a two-page reply is followed to the end; number, title, author, draft, head/base ref, fork, updated time and review decision parse"
    required: true
    manual: false
  - id: "C2"
    text: "fe-forge test github_pull passes: base/head ref and oid, fork flag and body parse; review threads across two pages with side, line, start line, original line, outdated, resolved and file-level subject; an outdated thread (line null) is kept; a thread's second comments page is read"
    required: true
    manual: false
  - id: "C3"
    text: "fe-forge test github_errors passes: 401 is Unauthorized, 403/429 with x-ratelimit-remaining 0 is RateLimited with the reset, 404 NotFound, GraphQL errors Api, bad JSON Malformed; no error's Display or Debug contains the token"
    required: true
    manual: false
  - id: "C4"
    text: "fe-forge test github_request passes: every request is POST https://api.github.com/graphql with authorization bearer, user-agent Tenmoku/\u003cversion\u003e; NetTransport's client is granted net:api.github.com only and refuses another host before connecting"
    required: true
    manual: false
  - id: "C5"
    text: "cargo nextest run -p fe-forge passes, its l10n test included; fe-forge depends on no gpui crate (the no_gpui stage passes)"
    required: true
    manual: false
---

# fe-forge: list a GitHub repository's open pull requests (mine, review requested, all) and read one with its review threads over GraphQL, headless and tested on recorded replies (Mac T2415)

# fe-forge: read GitHub pull requests and review threads over GraphQL

Part 1 of GitHub pull requests in the editor (phase 1, read-only). A new
headless crate, `fe-forge`, that lists a repository's open pull requests and
reads one with its review threads from GitHub's GraphQL API, through `fe-net`.
Nothing in the app calls it yet; cards 03-05 do. It must not depend on GPUI.
It is named for forges, not GitHub, so GitLab merge requests can be a second
module later behind the same model.

## Why GraphQL

REST has no thread `isResolved` and no thread grouping; GraphQL's
`reviewThreads` has `path`, `line`, `startLine`, `originalLine`, `diffSide`,
`startDiffSide`, `isOutdated`, `isResolved`, `subjectType` and the comments,
and the phase-2 mutations (reply, resolve, submit a review) are GraphQL-only
too. Every request is one `POST https://api.github.com/graphql`.

## What to build

`crates/fe-forge/` (workspace members are `crates/*`; add `fe-forge = { path
= "crates/fe-forge" }` to the root `[workspace.dependencies]` as fe-net is at
Cargo.toml:57).

- `src/model.rs`
  - `RepoId { owner, name }`, plain strings. fe-forge does not parse
    remote URLs or depend on fe-git: the workbench (card 04) makes a
    `RepoId` from `fe_git::remote_link::parse_remote` (`remote_link.rs:48`)
    when the `GitHub` provider (`:29`) matches.
  - `PullFilter::{Mine, ReviewRequested, All}`.
  - `PullRequestSummary { number, title, author, draft, head_ref, base_ref,
    cross_repository, updated_at (unix secs), url, review_decision }`.
  - `PullRequest { number, title, body, author, state, draft, base_ref,
    base_oid, head_ref, head_oid, cross_repository, head_owner, url,
    threads: Vec<ReviewThread> }`.
  - `ReviewThread { id, path, side: Side::{Left, Right}, line: Option<u32>,
    start_line: Option<u32>, original_line: Option<u32>, outdated, resolved,
    subject: Subject::{Line, File}, comments: Vec<ReviewComment> }`
    (lines 1-based as GitHub gives them).
  - `ReviewComment { id, author, body, created_at (unix secs), url }`.
  - `ForgeError::{Unauthorized, RateLimited { reset: Option<i64> },
    NotFound, Api(String), Malformed(String), Net(String)}`, its `Display`
    through kiln-l10n `tr!` (see fe-net's `error.rs` and `l10n.rs`).
- `src/transport.rs`: `trait Transport: Send + Sync { fn post(&self, url,
  headers, body: Vec<u8>) -> BoxFuture<Result<Reply, String>> }` with `Reply
  { status, headers, body }`; `NetTransport` over `fe_net::Client` built
  from grants holding `net:api.github.com` only, as
  `fe-workbench/src/update_check.rs:345-366` builds its client (`Capability::
  parse`, `Client::new(&grants).with_idle_timeout(..)`), the body read to a
  cap (1 MiB a page).
- `src/github.rs`: `GitHub::new(transport, token: kiln_core::secrets::
  Secret)`; `async fn pulls(&self, repo, filter) -> Result<Vec<
  PullRequestSummary>, ForgeError>` via `search(type: ISSUE, first: 50,
  after: $cursor, query: "repo:<o>/<n> is:pr is:open [author:@me |
  review-requested:@me]")`, following `pageInfo` to the end with a ceiling of
  10 pages; `async fn pull_request(&self, repo, number) -> Result<
  PullRequest, ForgeError>` via `repository.pullRequest(number)` with
  `reviewThreads(first: 100, after: $cursor)` paged to the end and each
  thread's `comments(first: 100)` (a thread with more pages fetched by its
  node id). Headers: `authorization: bearer <token>`, `user-agent:
  Tenmoku/<version>`, `content-type: application/json`.
  Status mapping: 401 → `Unauthorized`; 403 or 429 with
  `x-ratelimit-remaining: 0` → `RateLimited` with `x-ratelimit-reset`; 404
  → `NotFound`; a 200 whose JSON has `errors` → `Api(first message)`;
  anything unparseable → `Malformed`.
- `src/lib.rs`, `src/l10n.rs`, `l10n/en-US/fe-forge.ftl`, `l10n-allow.toml`
  as fe-net has them.

The token is a `Secret` (kiln-core, GPUI-free, `Debug` redacted) and is only
ever `expose()`d into the header; no error, log line or `Debug` carries it.

## Precedents

- New headless crate with recorded fixtures: fe-runlog, 335042663 (Cargo.toml,
  src, tests, tests/fixtures, Cargo.lock).
- GitHub through fe-net: Check for Updates, 8b74f58f5
  (`fe-workbench/src/update_check.rs`, `net:api.github.com`).
- Crate l10n catalogue: `crates/fe-net/src/l10n.rs`, `crates/fe-net/tests/l10n.rs`.

## Reuse

- `fe_net::Client` (`crates/fe-net/src/lib.rs:27`), not a new HTTP stack.
- `kiln_core::secrets::Secret` (`kiln/crates/kiln-core/src/secrets.rs:35`).
- serde/serde_json (workspace).

## Tests (new files)

Fixtures in `crates/fe-forge/tests/fixtures/github/*.json`: replies recorded
from a public repository's real API and trimmed, never containing a token.
A `FakeTransport` in `tests/support/mod.rs` returns them in order and records
each request.

- `tests/github_list.rs`: the three filters send `author:@me`,
  `review-requested:@me` or neither with `repo:o/r is:pr is:open`; a
  two-page reply is followed to the end; fields parse (draft, fork,
  updated_at, review decision).
- `tests/github_pull.rs`: base/head ref and oid, fork flag, body; threads
  across two pages; a Left-side thread; a multi-line thread
  (`start_line`); an outdated thread with `line: null` kept with its
  `original_line`; a file-level thread; a thread with a second comments page.
- `tests/github_errors.rs`: 401, 403/429 rate limit with reset, 404, GraphQL
  `errors`, malformed JSON; no error's `Display` or `Debug` contains the token.
- `tests/github_request.rs`: method, URL, headers; `NetTransport`'s grants
  refuse another host (`NetError::HostNotAllowed`) before connecting.
- `tests/l10n.rs` as fe-net's.

## Implementation notes

Name the reused components here. Keep the GraphQL query text in `github.rs`
as consts so phase-2 mutations sit beside them.

### Worker notes (T879)

- **Reused:** `fe_net::Client` (`NetTransport`, granted by
  `kiln_command::Capability::parse("net:api.github.com")` as
  `update_check.rs` builds its client), `kiln_core::secrets::Secret` (the
  token, `expose()`d only into the `authorization` header), kiln-l10n `tr!`,
  `verbatim!` and its `resources!`/lint tests as fe-net has them, serde/serde_json.
- **Scope widened** (respec, revision 2): `crates/fastedit/Cargo.toml` and
  `crates/fastedit/tests/l10n_catalogue.rs`. A crate with an `l10n/` directory
  fails `fastedit::l10n_catalogue catalogue_loads_without_duplicates` unless
  the app links it; fe-forge is a fastedit dependency (nothing calls it yet)
  and the test has `use fe_forge as _;`, as fe-dap did.
- **Copied, for a follow-up to share:** the RFC 3339 → Unix seconds reading
  (`unix_secs` and `days_from_civil`, `crates/fe-forge/src/github.rs`) is
  `crates/fe-workbench/src/crash_notice.rs:632` `parse_time` and `:656`
  `days_from_civil`. Its shared home would be kiln-core (both crates depend on
  it), outside this card's scope: a follow-up for the lead (review round 1,
  F3, low). fe-chat-anthropic's `Transport`
  (`crates/fe-chat-anthropic/src/transport.rs:11`) is a different seam (a
  streamed body, its own error) and fe-forge doesn't depend on it; the
  header-map conversion in `NetTransport` mirrors its `net.rs:35` `header_map`.
- **GraphQL errors** on a 200 are `Api` with the first error's message,
  whatever their `type` (`NOT_FOUND`, `RATE_LIMITED` …), as the spec maps
  them (review round 1, F2: an earlier version mapped those two types to
  `NotFound`/`RateLimited`). A pull request that's `null` with no `errors` is
  `NotFound`.
- **Redaction** (review round 1, F1): `pulls` and `pull_request` cut the
  token out of every error they return, at the public boundary, so a value
  read from the reply (a time, an enum value) that echoes it can't show it
  through `Malformed`; `github_errors::a_token_echoed_in_a_field_is_not_shown`
  covers both reads.
- **Beyond the spec, on purpose:** a 403 with `retry-after` (GitHub's secondary limit) is
  `RateLimited` with the reset `now + retry-after`, and a 429 is always
  `RateLimited`. A 403 that's neither is `Api` with the reply's message.
  An owner or name holding anything but letters, digits, `-`, `_` or `.` is
  `NotFound` with nothing sent, so a space or qualifier can't widen the
  search. Every error's text has the token cut out should a server or
  transport echo it (see Redaction). A page saying there's more without a new cursor is
  `Malformed`; threads and a thread's comments stop at 100 pages each
  (`MAX_THREAD_PAGES`, `Malformed` beyond); the list stops after 10 pages
  (`MAX_LIST_PAGES`) and returns what it has. A deleted author is `ghost`, as
  GitHub shows one.
- **Fixtures:** recorded with `gh api graphql` from public repositories and
  trimmed: the search pages and pull request 13982 from cli/cli; to cover
  every kind of thread on one pull request, page 2 splices in a Left-side
  thread (cli/cli 15223), a file-level one (astral-sh/uv 23558; GitHub gives
  it `line: 1`) and a resolved one (cli/cli 15250); the null review decision
  is BurntSushi/ripgrep 3650. The 401, `NOT_FOUND` and undefined-field
  replies are recorded; the two rate-limit bodies are GitHub's documented
  ones (not recordable on demand). No token was ever in a reply.
