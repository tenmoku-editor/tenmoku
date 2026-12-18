//! The Pull Requests panel (`pull_requests_panel.rs`) on a temporary
//! repository whose origin is `https://github.com/octo/hello.git`, GitHub
//! played by a fake transport answering with fe-forge's recorded replies
//! (`crates/fe-forge/tests/fixtures/github/`), the token from a
//! `TokenSource` of the test's own: nothing reaches the network or the
//! developer's keychain.

use std::{
    collections::VecDeque,
    path::Path,
    sync::{Arc, Mutex},
};

use fe_config::recent::ProjectLocation;
use fe_forge::{PullFilter, Reply, Transport};
use fe_gpui::{EditorSettings, EditorTheme};
use fe_ui::RowState;
use futures::{FutureExt as _, future::BoxFuture};
use gpui::{Entity, Focusable as _, Modifiers, TestAppContext, VisualTestContext, point, px};
use kiln::core::secrets::MemoryStore;
use serde_json::Value;

use super::{draw, git, open_root, open_trusted_root, rail, run_command};
use crate::{
    DockPanel, Launch, Workbench,
    dock::DockOp,
    github_auth::{SET_TOKEN, TokenSource, token},
    pull_requests_panel::{
        ForgeTransport, MenuItem, PullRequestsPanel, ROW_HEIGHT, SIDEBAR, Shown,
    },
    workbench::git_commands::{commit_rows, git_untrusted},
};

/// The token the tests' source gives.
const TOKEN: &str = "ghp_test0123456789";

/// One of fe-forge's recorded replies.
fn fixture(name: &str) -> Vec<u8> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../fe-forge/tests/fixtures/github");
    std::fs::read(dir.join(name)).unwrap()
}

/// GitHub, as far as the panel can tell: queued replies, given in order,
/// and each request's body and `authorization` header, recorded.
#[derive(Default)]
struct FakeGitHub {
    replies: Mutex<VecDeque<Reply>>,
    sent: Mutex<Vec<(Value, Option<String>)>>,
}

impl FakeGitHub {
    /// Queues a 200 with fixture `name`.
    fn ok(&self, name: &str) -> &Self {
        self.reply(200, &[], fixture(name))
    }

    fn reply(&self, status: u16, headers: &[(&str, &str)], body: Vec<u8>) -> &Self {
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

    /// The search each request sent, in order.
    fn searches(&self) -> Vec<String> {
        (self.sent.lock().unwrap().iter())
            .map(|(body, _)| body["variables"]["query"].as_str().unwrap().to_owned())
            .collect()
    }

    /// The `authorization` header each request sent.
    fn authorizations(&self) -> Vec<Option<String>> {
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

/// A repository of one commit whose `origin` is `url`.
fn repo(url: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    std::fs::write(root.join("a.txt"), "a\n").unwrap();
    git(root, &["add", "."]);
    git(root, &["commit", "-q", "-m", "init"]);
    git(root, &["remote", "add", "origin", url]);
    dir
}

/// The tests' token source: `GH_TOKEN` set to [`TOKEN`] if `signed_in`,
/// else nothing anywhere.
fn source(signed_in: bool) -> TokenSource {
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
fn serve(source: TokenSource, github: &Arc<FakeGitHub>, cx: &mut VisualTestContext) {
    let transport = ForgeTransport(github.clone());
    cx.update(|window, cx| {
        cx.set_global(source);
        cx.set_global(transport);
        window.activate_window();
    });
}

/// A trusted workbench on a repository whose origin is GitHub's
/// `octo/hello`, signed in if `signed_in`, its GitHub `github`.
fn opened<'a>(
    cx: &'a mut TestAppContext,
    signed_in: bool,
    github: &Arc<FakeGitHub>,
) -> (
    Entity<Workbench>,
    &'a mut VisualTestContext,
    tempfile::TempDir,
) {
    let dir = repo("https://github.com/octo/hello.git");
    let (workbench, cx) = open_trusted_root(cx, dir.path());
    serve(source(signed_in), github, cx);
    cx.update(|window, cx| window.focus(&workbench.focus_handle(cx), cx));
    draw(cx);
    (workbench, cx, dir)
}

fn panel(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Entity<PullRequestsPanel> {
    workbench.read_with(cx, |workbench, cx| {
        (workbench.dock().read(cx).pull_requests().cloned()).expect("the panel is made")
    })
}

fn shown(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Shown {
    let panel = panel(workbench, cx);
    panel.read_with(cx, |panel, _| panel.shown().clone())
}

/// The heading and hint it shows in place of rows, the isolation marks
/// around placeables taken out.
fn texts(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> (String, Option<String>) {
    let panel = panel(workbench, cx);
    let (heading, hint) = panel
        .read_with(cx, |panel, _| panel.state_texts())
        .expect("a state shows");
    (plain(&heading), hint.map(|hint| plain(&hint)))
}

/// `text` without Fluent's isolation marks.
fn plain(text: &str) -> String {
    text.replace(['\u{2068}', '\u{2069}'], "")
}

/// Each row's `#123`, title, badges and second line.
fn rows(
    workbench: &Entity<Workbench>,
    cx: &mut VisualTestContext,
) -> Vec<(String, String, Vec<String>, String)> {
    let panel = panel(workbench, cx);
    let rows = panel.read_with(cx, |panel, cx| panel.rows(cx));
    (rows.into_iter())
        .map(|(number, title, badges, detail)| {
            let badges = badges.iter().map(|badge| plain(badge)).collect();
            (plain(&number), title, badges, plain(&detail))
        })
        .collect()
}

/// Whether the dock shows, and which panel.
fn dock(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> (bool, DockPanel) {
    workbench.read_with(cx, |workbench, cx| {
        let dock = workbench.dock().read(cx);
        (dock.is_visible(), dock.active())
    })
}

/// The search for `octo/hello`'s open pull requests `filter` picks.
fn search(filter: PullFilter) -> String {
    fe_forge::search_query(&fe_forge::RepoId::new("octo", "hello"), filter)
}

/// Picks `filter`'s segment, as a click on it does.
fn choose(workbench: &Entity<Workbench>, filter: PullFilter, cx: &mut VisualTestContext) {
    let panel = panel(workbench, cx);
    panel.update(cx, |panel, cx| panel.choose_for_test(filter, cx));
    draw(cx);
}

#[gpui::test]
fn show_panel_shows_it_and_it_joins_the_rail(cx: &mut TestAppContext) {
    let github = Arc::new(FakeGitHub::default());
    github.ok("search_empty.json");
    let (workbench, cx, _dir) = opened(cx, true, &github);
    let id = DockPanel::PullRequests.id();
    assert!(
        !rail(&workbench, cx).contains(&id),
        "not on the rail at first"
    );
    assert!(github.searches().is_empty(), "nothing read before it shows");

    run_command("pr.show_panel", cx);
    assert_eq!(dock(&workbench, cx), (true, DockPanel::PullRequests));
    assert!(
        rail(&workbench, cx).contains(&id),
        "{:?}",
        rail(&workbench, cx)
    );
    let title = workbench.read_with(cx, |workbench, cx| {
        let title = workbench.dock().read(cx).state().title(cx);
        title.unwrap_or_default().to_string()
    });
    assert_eq!(title, "Pull Requests");
    let panel = panel(&workbench, cx);
    let focused = cx.update(|window, cx| panel.focus_handle(cx).contains_focused(window, cx));
    assert!(focused, "it takes focus, for its keys");
    let repo = panel.read_with(cx, |panel, _| panel.repo_shown());
    assert_eq!(repo.as_deref(), Some("octo/hello"));
    assert_eq!(github.searches(), [search(PullFilter::Mine)]);
    assert_eq!(github.authorizations(), [Some(format!("bearer {TOKEN}"))]);
    assert_eq!(
        texts(&workbench, cx),
        ("No open pull requests".to_owned(), None)
    );
}

/// `root` on the ssh host `neon`.
fn ssh(root: &Path) -> ProjectLocation {
    // The path part is POSIX: on Windows `/C:/Users/...`, not `C:\Users\...`.
    let root = root.to_string_lossy().replace('\\', "/");
    let root = if root.starts_with('/') {
        root
    } else {
        format!("/{root}")
    };
    ProjectLocation::parse(&format!("ssh://neon{root}")).unwrap()
}

#[gpui::test]
fn a_remote_window_doesnt_offer_it(cx: &mut TestAppContext) {
    assert!(SIDEBAR.offered(false));
    assert!(!SIDEBAR.offered(true));
    let dir = repo("https://github.com/octo/hello.git");
    let root = dunce::canonicalize(dir.path()).unwrap();
    cx.update(|cx| {
        fe_gpui::init(cx);
        crate::init(cx);
    });
    let launch = Launch {
        root: Some(root.clone()),
        file: None,
    };
    let (workbench, cx) = cx.add_window_view(move |window, cx| {
        let theme = EditorTheme::default_dark(cx);
        let settings = EditorSettings::default();
        let hosts = crate::local_hosts();
        Workbench::with_location(launch, Some(ssh(&root)), hosts, theme, settings, window, cx)
    });
    let github = Arc::new(FakeGitHub::default());
    serve(source(true), &github, cx);
    cx.update(|window, cx| window.focus(&workbench.focus_handle(cx), cx));
    draw(cx);

    run_command("pr.show_panel", cx);
    let made = workbench.read_with(cx, |workbench, cx| {
        workbench.dock().read(cx).pull_requests().is_some()
    });
    assert!(!made);
    assert!(!rail(&workbench, cx).contains(&DockPanel::PullRequests.id()));
    let ops = workbench.read_with(cx, |workbench, cx| workbench.dock().read(cx).ops().to_vec());
    assert!(!ops.contains(&DockOp::ShowPullRequests), "{ops:?}");
    assert!(github.searches().is_empty());
    // A show op that reaches it anyway says so in the panel's own words.
    let notice = cx.update(|_, _| crate::dock::remote_notice(DockOp::ShowPullRequests));
    assert_eq!(
        notice,
        "Pull requests aren't available in remote windows yet"
    );
}

#[gpui::test]
fn each_segment_sends_its_filter_and_the_last_is_kept(cx: &mut TestAppContext) {
    let github = Arc::new(FakeGitHub::default());
    (github.ok("search_empty.json").ok("search_empty.json"))
        .ok("search_page1.json")
        .ok("search_page2.json");
    let (workbench, cx, _dir) = opened(cx, true, &github);
    run_command("pr.show_panel", cx);
    assert_eq!(github.searches(), [search(PullFilter::Mine)]);

    choose(&workbench, PullFilter::ReviewRequested, cx);
    assert_eq!(github.searches().len(), 2);
    assert_eq!(github.searches()[1], search(PullFilter::ReviewRequested));
    assert_eq!(shown(&workbench, cx), Shown::Pulls(Vec::new()));

    choose(&workbench, PullFilter::All, cx);
    // Both pages of All.
    let all = search(PullFilter::All);
    assert_eq!(github.searches()[2..], [all.clone(), all.clone()]);
    let numbers: Vec<String> = rows(&workbench, cx).into_iter().map(|row| row.0).collect();
    assert_eq!(
        numbers,
        [
            "#15297", "#15294", "#15293", "#15292", "#15108", "#13982", "#3650"
        ]
    );

    // Hidden and shown again, within the minute: All, as it was, not read
    // again.
    run_command("dock.toggle", cx);
    assert!(!dock(&workbench, cx).0);
    run_command("pr.show_panel", cx);
    assert_eq!(dock(&workbench, cx), (true, DockPanel::PullRequests));
    let panel = panel(&workbench, cx);
    assert_eq!(
        panel.read_with(cx, |panel, _| panel.filter()),
        PullFilter::All
    );
    assert_eq!(
        github.searches().len(),
        4,
        "not read again within the minute"
    );
    assert_eq!(rows(&workbench, cx).len(), 7);

    // Refresh reads All again.
    github.ok("search_empty.json");
    run_command("pr.refresh", cx);
    assert_eq!(github.searches().len(), 5);
    assert_eq!(github.searches()[4], all);
    assert_eq!(shown(&workbench, cx), Shown::Pulls(Vec::new()));
}

#[gpui::test]
fn a_row_shows_number_title_badges_author_refs_and_ago(cx: &mut TestAppContext) {
    let github = Arc::new(FakeGitHub::default());
    (github.ok("search_empty.json").ok("search_page1.json")).ok("search_page2.json");
    let (workbench, cx, _dir) = opened(cx, true, &github);
    run_command("pr.show_panel", cx);
    choose(&workbench, PullFilter::All, cx);

    let rows = rows(&workbench, cx);
    let ago = |updated: i64| commit_rows::ago(commit_rows::now() - updated);
    // A draft from a fork: 2026-12-08T23:28:43Z.
    assert_eq!(
        rows[0],
        (
            "#15297".to_owned(),
            "B5690EEEBB952194Add GitHub CLI installation to devcontainer".to_owned(),
            vec!["Draft".to_owned(), "Fork".to_owned()],
            format!(
                "mm2847515-sys · patch-1 → trunk · updated {}",
                ago(1_796_772_523)
            ),
        )
    );
    // Neither.
    assert_eq!(rows[1].0, "#15294");
    assert!(rows[1].2.is_empty(), "{:?}", rows[1]);
    assert!(rows[1].3.starts_with("dependabot · "), "{:?}", rows[1]);
    // From a fork, not a draft.
    assert_eq!(rows[5].0, "#13982");
    assert_eq!(rows[5].2, ["Fork"]);
}

#[gpui::test]
fn one_click_on_a_row_opens_it(cx: &mut TestAppContext) {
    let github = Arc::new(FakeGitHub::default());
    (github.ok("search_empty.json").ok("search_page1.json")).ok("search_page2.json");
    let (workbench, cx, _dir) = opened(cx, true, &github);
    run_command("pr.show_panel", cx);
    choose(&workbench, PullFilter::All, cx);
    let Shown::Pulls(pulls) = shown(&workbench, cx) else {
        panic!("rows show");
    };
    let panel = panel(&workbench, cx);
    cx.update(|window, cx| window.focus(&panel.focus_handle(cx), cx));
    cx.simulate_keystrokes("down");
    draw(cx);
    let list = panel.read_with(cx, |panel, _| panel.list().clone());
    assert_eq!(list.read_with(cx, |list, _| list.selected()), Some(0));

    // The row two below the selected one, clicked once.
    let selected = cx
        .debug_bounds(RowState::ACTIVE_DESCENDANT)
        .expect("the selected row is drawn");
    let at = point(selected.center().x, selected.center().y + ROW_HEIGHT * 2.);
    assert_eq!(cx.opened_url(), None);
    cx.simulate_click(at, Modifiers::none());
    draw(cx);
    assert_eq!(list.read_with(cx, |list, _| list.selected()), Some(2));
    assert_eq!(cx.opened_url().as_deref(), Some(pulls[2].url.as_str()));
}

#[gpui::test]
fn enter_on_a_row_opens_it_and_its_menu_copies_its_link(cx: &mut TestAppContext) {
    let github = Arc::new(FakeGitHub::default());
    (github.ok("search_empty.json").ok("search_page1.json")).ok("search_page2.json");
    let (workbench, cx, _dir) = opened(cx, true, &github);
    run_command("pr.show_panel", cx);
    choose(&workbench, PullFilter::All, cx);
    let panel = panel(&workbench, cx);
    cx.update(|window, cx| window.focus(&panel.focus_handle(cx), cx));
    draw(cx);

    cx.simulate_keystrokes("down down");
    draw(cx);
    let list = panel.read_with(cx, |panel, _| panel.list().clone());
    assert_eq!(list.read_with(cx, |list, _| list.selected()), Some(1));
    assert_eq!(cx.opened_url(), None);
    cx.simulate_keystrokes("enter");
    draw(cx);
    assert_eq!(
        cx.opened_url().as_deref(),
        Some("https://github.com/cli/cli/pull/15294")
    );

    // A right click's menu: Copy Link, then Open on GitHub.
    panel.update_in(cx, |panel, window, cx| {
        panel.open_menu_for_test(5, point(px(40.), px(40.)), window, cx);
        panel.run_menu_item_for_test(MenuItem::CopyLink, cx);
    });
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(
        copied.as_deref(),
        Some("https://github.com/cli/cli/pull/13982")
    );
    assert_eq!(list.read_with(cx, |list, _| list.selected()), Some(5));
    panel.update_in(cx, |panel, window, cx| {
        panel.open_menu_for_test(6, point(px(40.), px(40.)), window, cx);
        panel.run_menu_item_for_test(MenuItem::Open, cx);
    });
    assert_eq!(
        cx.opened_url().as_deref(),
        Some("https://github.com/BurntSushi/ripgrep/pull/3650")
    );
}

#[gpui::test]
fn signed_out_offers_set_github_token(cx: &mut TestAppContext) {
    let github = Arc::new(FakeGitHub::default());
    let (workbench, cx, _dir) = opened(cx, false, &github);
    run_command("pr.show_panel", cx);
    assert_eq!(shown(&workbench, cx), Shown::SignedOut { refused: false });
    assert!(github.searches().is_empty(), "nothing sent without a token");
    assert_eq!(
        texts(&workbench, cx),
        (
            "Sign in to GitHub to see pull requests".to_owned(),
            Some("Set a token here, or run gh auth login in a terminal.".to_owned())
        )
    );

    let button = cx
        .debug_bounds("pr-set-token")
        .expect("Set GitHub Token… shows");
    cx.simulate_click(button.center(), Default::default());
    draw(cx);
    let modal = workbench.read_with(cx, |workbench, cx| {
        workbench.shell().read(cx).modals().read(cx).modal()
    });
    assert_eq!(modal, Some(SET_TOKEN), "github.set_token ran");

    // The token kept, the panel reads with it at once: rows, no Refresh.
    github.ok("search_page2.json");
    cx.simulate_input("ghp_typed0123456789");
    cx.simulate_keystrokes("enter");
    draw(cx);
    assert_eq!(github.searches(), [search(PullFilter::Mine)]);
    assert_eq!(
        github.authorizations(),
        [Some("bearer ghp_typed0123456789".to_owned())]
    );
    let Shown::Pulls(pulls) = shown(&workbench, cx) else {
        panic!("rows show: {:?}", shown(&workbench, cx));
    };
    assert!(!pulls.is_empty());
}

#[gpui::test]
fn a_token_set_while_hidden_is_read_with_as_it_next_shows(cx: &mut TestAppContext) {
    let github = Arc::new(FakeGitHub::default());
    let (workbench, cx, _dir) = opened(cx, false, &github);
    run_command("pr.show_panel", cx);
    assert_eq!(shown(&workbench, cx), Shown::SignedOut { refused: false });
    run_command("dock.toggle", cx);
    assert!(!dock(&workbench, cx).0);

    run_command("github.set_token", cx);
    cx.simulate_input("ghp_typed0123456789");
    cx.simulate_keystrokes("enter");
    draw(cx);
    assert!(github.searches().is_empty(), "nothing read while hidden");

    github.ok("search_empty.json");
    run_command("pr.show_panel", cx);
    assert_eq!(github.searches(), [search(PullFilter::Mine)]);
    assert_eq!(shown(&workbench, cx), Shown::Pulls(Vec::new()));
}

/// The window's token's generation, as resolved now.
fn generation(cx: &mut VisualTestContext) -> u64 {
    let resolving = cx.update(|window, cx| token(window.window_handle().window_id(), cx));
    draw(cx);
    let token = resolving.now_or_never().expect("resolved");
    token.expect("a token").generation
}

#[gpui::test]
fn a_401_invalidates_the_token_and_retries_once(cx: &mut TestAppContext) {
    let github = Arc::new(FakeGitHub::default());
    let refused = || fixture("error_bad_credentials.json");
    github.reply(401, &[], refused()).ok("search_empty.json");
    let (workbench, cx, _dir) = opened(cx, true, &github);
    run_command("pr.show_panel", cx);
    assert_eq!(shown(&workbench, cx), Shown::Pulls(Vec::new()));
    assert_eq!(github.searches().len(), 2, "retried once");
    let first = generation(cx);
    assert!(first > 0, "resolved again after the 401");

    // Refused again with the fresh token: signed out, and no third try.
    github.reply(401, &[], refused()).reply(401, &[], refused());
    run_command("pr.refresh", cx);
    assert_eq!(shown(&workbench, cx), Shown::SignedOut { refused: true });
    assert_eq!(github.searches().len(), 4);
    assert_eq!(generation(cx), first + 1);
    assert_eq!(texts(&workbench, cx).0, "GitHub refused the token");
    let button = cx.debug_bounds("pr-set-token");
    assert!(button.is_some(), "Set GitHub Token… shows");
}

#[gpui::test]
fn rate_limited_says_when_it_resets(cx: &mut TestAppContext) {
    let github = Arc::new(FakeGitHub::default());
    let reset = (commit_rows::now() + 600).to_string();
    let headers = [
        ("x-ratelimit-remaining", "0"),
        ("x-ratelimit-reset", reset.as_str()),
    ];
    github.reply(403, &headers, fixture("error_rate_limit.json"));
    let (workbench, cx, _dir) = opened(cx, true, &github);
    run_command("pr.show_panel", cx);
    let Shown::RateLimited { reset: Some(_) } = shown(&workbench, cx) else {
        panic!("{:?}", shown(&workbench, cx));
    };
    let (heading, hint) = texts(&workbench, cx);
    assert_eq!(heading, "GitHub's rate limit was reached");
    let hint = hint.unwrap();
    // 600 s, or a second or two under as the clock moved on.
    assert_eq!(hint, "It resets in 10 minutes.");
}

#[gpui::test]
fn an_origin_elsewhere_says_so_and_sends_nothing(cx: &mut TestAppContext) {
    let github = Arc::new(FakeGitHub::default());
    let dir = repo("https://gitlab.com/octo/hello.git");
    let (workbench, cx) = open_trusted_root(cx, dir.path());
    serve(source(true), &github, cx);
    cx.update(|window, cx| window.focus(&workbench.focus_handle(cx), cx));
    run_command("pr.show_panel", cx);
    assert_eq!(shown(&workbench, cx), Shown::NotGitHub);
    assert_eq!(
        texts(&workbench, cx),
        (
            "This repository's origin isn't on github.com".to_owned(),
            None
        )
    );
    let panel = panel(&workbench, cx);
    assert_eq!(panel.read_with(cx, |panel, _| panel.repo_shown()), None);
    assert!(github.searches().is_empty());
}

/// Reads with HEAD on branch `topic`, which tracks `upstream`
/// (`octo/hello` on GitHub) while `origin` is `origin`: the panel lists
/// `octo/hello`'s pull requests, as `Repo::fetch_remote` picks.
fn reads_the_tracked_remote(origin: &str, cx: &mut TestAppContext) {
    let github = Arc::new(FakeGitHub::default());
    github.ok("search_empty.json");
    let dir = repo(origin);
    let root = dir.path();
    git(
        root,
        &[
            "remote",
            "add",
            "upstream",
            "https://github.com/octo/hello.git",
        ],
    );
    git(root, &["checkout", "-q", "-b", "topic"]);
    git(root, &["config", "branch.topic.remote", "upstream"]);
    git(root, &["config", "branch.topic.merge", "refs/heads/main"]);
    let (workbench, cx) = open_trusted_root(cx, root);
    serve(source(true), &github, cx);
    cx.update(|window, cx| window.focus(&workbench.focus_handle(cx), cx));
    run_command("pr.show_panel", cx);
    let panel = panel(&workbench, cx);
    let repo = panel.read_with(cx, |panel, _| panel.repo_shown());
    assert_eq!(repo.as_deref(), Some("octo/hello"));
    assert_eq!(github.searches(), [search(PullFilter::Mine)]);
}

#[gpui::test]
fn a_branch_tracking_upstream_reads_upstream_not_the_fork(cx: &mut TestAppContext) {
    reads_the_tracked_remote("git@github.com:fork/hello.git", cx);
}

#[gpui::test]
fn a_branch_tracking_github_reads_it_though_origin_is_elsewhere(cx: &mut TestAppContext) {
    reads_the_tracked_remote("https://gitlab.com/octo/hello.git", cx);
}

#[gpui::test]
fn an_untrusted_root_sends_nothing_and_says_to_trust_it(cx: &mut TestAppContext) {
    let github = Arc::new(FakeGitHub::default());
    github.ok("search_empty.json");
    let dir = repo("https://github.com/octo/hello.git");
    let (workbench, cx) = open_root(cx, dir.path());
    serve(source(true), &github, cx);
    cx.update(|window, cx| window.focus(&workbench.focus_handle(cx), cx));
    run_command("pr.show_panel", cx);
    assert_eq!(dock(&workbench, cx), (true, DockPanel::PullRequests));
    assert_eq!(shown(&workbench, cx), Shown::Untrusted);
    assert_eq!(texts(&workbench, cx), (git_untrusted(), None));
    run_command("pr.refresh", cx);
    assert!(github.searches().is_empty(), "{:?}", github.searches());
}
