//! A pull request's changes in the commit diff tab (`pull_request.rs`,
//! `Workbench::open_pull_request_diff`), on a temporary clone of a bare
//! origin holding `refs/pull/3/head` as GitHub serves it: two commits off
//! `main`, `main` moved on since. GitHub's detail comes from a fake
//! transport ([`fake_github`]), naming the head the test says.
//!
//! [`fake_github`]: super::fake_github

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use fe_forge::RepoId;
use gpui::{AppContext as _, Entity, Modifiers, TestAppContext, VisualTestContext};
use kiln_shell::PaneItem as _;
use serde_json::json;

use super::{
    draw, executable,
    fake_github::{FakeGitHub, serve, source},
    git, open_root, open_trusted_root,
};
use crate::{
    Workbench,
    workbench::git_commands::{
        git_log::{
            commit_diff::Texts,
            commit_diff_view::{
                CommitDiffView,
                pull_request::{OpenPullRequest, PullOrigin, PullState},
            },
        },
        git_untrusted,
    },
};

/// The repository on GitHub, as the Pull Requests panel names it.
fn octo() -> RepoId {
    RepoId::new("octo", "hello")
}

/// `octo/hello` found by the clone at `root`'s `origin`, as the Pull
/// Requests panel finds it, its URL as read now.
fn origin(root: &Path) -> PullOrigin {
    let repo = fe_git::Repo::discover(root).unwrap().unwrap();
    PullOrigin {
        repo: octo(),
        remote: "origin".to_owned(),
        url: repo.remote_url("origin").expect("an origin"),
    }
}

/// The commits and folders of [`fixture`].
struct Fixture {
    _dir: tempfile::TempDir,
    /// The clone the window opens.
    root: PathBuf,
    /// The bare repository it was cloned from.
    origin: PathBuf,
    /// Where `main` was as the pull request forked from it.
    fork: String,
    /// The pull request's head.
    head: String,
    /// The file the clone's `post-checkout` hook writes, if it ever runs.
    hooked: PathBuf,
}

/// A bare origin whose `main` has a.txt, b.txt and m.txt, then m.txt
/// changed after `refs/pull/3/head` forked from it, two commits that
/// change a.txt and add c.txt; and a clone of it, with a `post-checkout`
/// hook that writes a file.
fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let top = dunce::canonicalize(dir.path()).unwrap();
    git(&top, &["init", "-q", "--bare", "origin.git"]);
    git(&top, &["init", "-q", "work"]);
    let work = top.join("work");
    let write = |file: &str, text: &str| std::fs::write(work.join(file), text).unwrap();
    let commit = |summary: &str| {
        git(&work, &["add", "-A"]);
        git(&work, &["commit", "-q", "-m", summary]);
        git(&work, &["rev-parse", "HEAD"])
    };
    write("a.txt", "one\ntwo\n");
    write("b.txt", "b\n");
    write("m.txt", "m\n");
    let fork = commit("base");
    let origin = top.join("origin.git");
    git(
        &work,
        &["remote", "add", "origin", origin.to_str().unwrap()],
    );
    git(&work, &["push", "-q", "origin", "main"]);
    git(&work, &["checkout", "-q", "-b", "topic"]);
    write("a.txt", "one\n2\n");
    commit("edit a");
    write("c.txt", "c\n");
    let head = commit("add c");
    git(&work, &["push", "-q", "origin", "topic:refs/pull/3/head"]);
    git(&work, &["checkout", "-q", "main"]);
    write("m.txt", "main moved on\n");
    commit("main moves on");
    git(&work, &["push", "-q", "origin", "main"]);
    git(&top, &["clone", "-q", origin.to_str().unwrap(), "local"]);
    let root = top.join("local");
    let hooked = top.join("hook-ran");
    let hook = format!("#!/bin/sh\necho ran > '{}'\n", hooked.display());
    executable(&root.join(".git/hooks/post-checkout"), &hook);
    Fixture {
        _dir: dir,
        root,
        origin,
        fork,
        head,
        hooked,
    }
}

/// GitHub's reply to a read of pull request `number`, titled `Fix the
/// thing`, from `topic` into `main`, its head at `head`.
fn detail(number: u64, head: &str) -> Vec<u8> {
    let pull = json!({
        "number": number,
        "title": "Fix the thing",
        "body": "",
        "url": format!("https://github.com/octo/hello/pull/{number}"),
        "state": "OPEN",
        "isDraft": false,
        "author": { "login": "octocat" },
        "baseRefName": "main",
        "baseRefOid": "0000000000000000000000000000000000000000",
        "headRefName": "topic",
        "headRefOid": head,
        "isCrossRepository": false,
        "headRepositoryOwner": { "login": "octo" },
        "reviewThreads": {
            "pageInfo": { "hasNextPage": false, "endCursor": null },
            "nodes": []
        }
    });
    let reply = json!({ "data": { "repository": { "pullRequest": pull } } });
    reply.to_string().into_bytes()
}

/// A window on `root`, trusted if `trusted`, signed in to `github`.
fn opened<'a>(
    root: &Path,
    trusted: bool,
    github: &Arc<FakeGitHub>,
    cx: &'a mut TestAppContext,
) -> (Entity<Workbench>, &'a mut VisualTestContext) {
    let (workbench, cx) = match trusted {
        true => open_trusted_root(cx, root),
        false => open_root(cx, root),
    };
    serve(source(true), github, cx);
    draw(cx);
    (workbench, cx)
}

/// Opens pull request `number`'s tab, as Enter on its row does.
fn open(
    workbench: &Entity<Workbench>,
    number: u64,
    cx: &mut VisualTestContext,
) -> Entity<CommitDiffView> {
    let root = workbench.read_with(cx, |workbench, _| workbench.root().unwrap().to_owned());
    let view = workbench.update_in(cx, |workbench, window, cx| {
        workbench.open_pull_request_diff(origin(&root), number, None, window, cx)
    });
    view.expect("the tab opens")
}

/// Pull request 3 opened in `root` (the window's, or another into the same
/// repository) as another window would, with no tab.
fn holder(
    workbench: &Entity<Workbench>,
    root: &Path,
    cx: &mut VisualTestContext,
) -> Entity<OpenPullRequest> {
    workbench.update_in(cx, |workbench, window, cx| {
        let trust = workbench.git_trust(cx);
        let (weak, handle) = (cx.weak_entity(), window.window_handle());
        let root = root.to_owned();
        cx.new(|cx| OpenPullRequest::new(origin(&root), 3, None, root, trust, weak, handle, cx))
    })
}

/// Lets every piece of git work held go on, and what it starts.
fn release_all(cx: &mut VisualTestContext) {
    while cx.update(|_, cx| Workbench::git_work_held(cx)) > 0 {
        cx.update(|_, cx| Workbench::release_git_work(0, cx));
        draw(cx);
    }
}

/// Closes the active tab, dropping the test's handle on it first.
fn close_active(
    workbench: &Entity<Workbench>,
    view: Entity<CommitDiffView>,
    cx: &mut VisualTestContext,
) {
    drop(view);
    let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
    pane.update_in(cx, |pane, window, cx| pane.close_active(window, cx));
    settle(cx);
}

/// Lets the read, the fetch and the texts land, drawing between.
fn settle(cx: &mut VisualTestContext) {
    for _ in 0..4 {
        draw(cx);
    }
}

/// `text` without Fluent's isolation marks.
fn plain(text: &str) -> String {
    text.replace(['\u{2068}', '\u{2069}'], "")
}

/// What the tab shows in place of its sections, if anything.
fn message(view: &Entity<CommitDiffView>, cx: &mut VisualTestContext) -> Option<String> {
    let diff = view.read_with(cx, |view, _| view.diff().clone());
    diff.read_with(cx, |diff, _| diff.message().map(|message| plain(&message)))
}

fn title(view: &Entity<CommitDiffView>, cx: &mut VisualTestContext) -> String {
    view.read_with(cx, |view, cx| plain(&view.tab_title(cx)))
}

/// Its sections' paths, from the root.
fn paths(view: &Entity<CommitDiffView>, cx: &mut VisualTestContext) -> Vec<String> {
    let diff = view.read_with(cx, |view, _| view.diff().clone());
    diff.read_with(cx, |diff, _| {
        (diff.sections().iter())
            .map(|section| diff.display_path(&section.path))
            .collect()
    })
}

/// The texts of the section of `path`, left then right, once read.
fn texts(view: &Entity<CommitDiffView>, path: &str, cx: &mut VisualTestContext) -> [String; 2] {
    let diff = view.read_with(cx, |view, _| view.diff().clone());
    diff.read_with(cx, |diff, _| {
        let section = (diff.sections().iter())
            .find(|section| diff.display_path(&section.path) == path)
            .expect("a section of the path");
        let Texts::Read(diffed) = &section.texts else {
            panic!("{path} isn't read: {:?}", section.texts);
        };
        [diffed.left.text(), diffed.right.text()].map(str::to_owned)
    })
}

/// The pull request's state, whether it changed, and its fetches.
fn pull_state(
    view: &Entity<CommitDiffView>,
    cx: &mut VisualTestContext,
) -> (PullState, bool, usize) {
    let pull = view.read_with(cx, |view, _| view.pull_request().cloned());
    let pull = pull.expect("a pull request's view");
    pull.read_with(cx, |pull, _| {
        (pull.state().clone(), pull.changed(), pull.fetches())
    })
}

/// Refs under `refs/tenmoku/pr/<number>/`, with their commits.
fn pull_refs(root: &Path, number: u64) -> String {
    let namespace = format!("refs/tenmoku/pr/{number}/");
    git(
        root,
        &[
            "for-each-ref",
            "--format=%(refname) %(objectname)",
            &namespace,
        ],
    )
}

/// HEAD, the index and the working tree's status.
fn checkout(root: &Path) -> [String; 3] {
    [
        git(root, &["rev-parse", "HEAD"]),
        git(root, &["ls-files", "-s"]),
        git(root, &["status", "--porcelain", "--ignored"]),
    ]
}

/// How many tabs the window has.
fn tabs(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> usize {
    workbench.read_with(cx, |workbench, cx| {
        (workbench.panes(cx).iter())
            .map(|pane| pane.read(cx).tabs().len())
            .sum()
    })
}

#[gpui::test]
fn opening_a_pull_request_fetches_it_and_shows_its_files_against_the_merge_base(
    cx: &mut TestAppContext,
) {
    let fixture = fixture();
    let root = &fixture.root;
    let github = Arc::new(FakeGitHub::default());
    github.reply(200, &[], detail(3, &fixture.head));
    let (workbench, cx) = opened(root, true, &github, cx);
    let before = checkout(root);
    let tabs_before = tabs(&workbench, cx);

    let view = open(&workbench, 3, cx);
    assert_eq!(message(&view, cx).as_deref(), Some("Fetching #3…"));
    assert_eq!(title(&view, cx), "#3");
    settle(cx);

    let bodies = github.bodies();
    assert_eq!(bodies.len(), 1, "{bodies:?}");
    assert_eq!(bodies[0]["variables"]["number"], 3);
    assert_eq!(bodies[0]["variables"]["owner"], "octo");
    assert_eq!(pull_state(&view, cx), (PullState::Ready, false, 1));
    assert_eq!(message(&view, cx), None);
    // The pull request's files alone, not `main`'s m.txt.
    assert_eq!(paths(&view, cx), ["a.txt", "c.txt"]);
    assert_eq!(title(&view, cx), "#3 Fix the thing (2 files)");
    // The left at the merge base, the right at the head.
    assert_eq!(texts(&view, "a.txt", cx), ["one\ntwo\n", "one\n2\n"]);
    assert_eq!(texts(&view, "c.txt", cx), ["", "c\n"]);
    let pull = view.read_with(cx, |view, _| view.pull_request().cloned().unwrap());
    let (merge_base, read) = pull.read_with(cx, |pull, _| {
        let refs = pull.refs().expect("fetched");
        let read = pull.pull().map(|pull| pull.title.clone());
        (refs.merge_base.clone(), read)
    });
    assert_eq!(merge_base.as_deref(), Some(fixture.fork.as_str()));
    assert_eq!(read.as_deref(), Some("Fix the thing"));
    assert!(
        pull_refs(root, 3).contains(&format!("refs/tenmoku/pr/3/head {}", fixture.head)),
        "{}",
        pull_refs(root, 3)
    );

    // Nothing checked out: HEAD, the index and the working tree as they
    // were, and no hook ran.
    assert_eq!(checkout(root), before);
    assert!(!fixture.hooked.exists(), "the post-checkout hook ran");

    // Asked again: the same tab, shown, nothing read again.
    let again = open(&workbench, 3, cx);
    settle(cx);
    assert_eq!(again.entity_id(), view.entity_id());
    assert_eq!(tabs(&workbench, cx), tabs_before + 1);
    assert_eq!(github.bodies().len(), 1);
    let active = workbench.read_with(cx, |workbench, cx| {
        let pane = workbench.pane().read(cx);
        let item = pane.active_item().expect("an active tab");
        (item.downcast_ref::<CommitDiffView>()).map(|view| view.entity_id())
    });
    assert_eq!(active, Some(view.entity_id()));
}

#[gpui::test]
fn a_head_still_moved_after_a_second_fetch_shows_that_it_changed_with_refresh(
    cx: &mut TestAppContext,
) {
    let fixture = fixture();
    let github = Arc::new(FakeGitHub::default());
    // GitHub names a head that isn't the one fetched.
    github.reply(200, &[], detail(3, &fixture.fork));
    let (workbench, cx) = opened(&fixture.root, true, &github, cx);
    let view = open(&workbench, 3, cx);
    settle(cx);
    assert_eq!(pull_state(&view, cx), (PullState::Ready, true, 2));
    assert_eq!(paths(&view, cx), ["a.txt", "c.txt"], "the diff still shows");
    assert!(cx.debug_bounds("commit-diff-pull-changed").is_some());

    // Refresh, GitHub now naming the head: read and fetched again, once.
    github.reply(200, &[], detail(3, &fixture.head));
    let refresh = (cx.debug_bounds("commit-diff-pull-refresh")).expect("Refresh shows");
    cx.simulate_click(refresh.center(), Modifiers::none());
    settle(cx);
    assert_eq!(github.bodies().len(), 2);
    assert_eq!(pull_state(&view, cx), (PullState::Ready, false, 1));
    assert!(cx.debug_bounds("commit-diff-pull-changed").is_none());
    assert_eq!(paths(&view, cx), ["a.txt", "c.txt"]);
}

#[gpui::test]
fn a_failed_fetch_shows_its_error(cx: &mut TestAppContext) {
    let fixture = fixture();
    let github = Arc::new(FakeGitHub::default());
    // The origin has no `refs/pull/4/head`.
    github.reply(200, &[], detail(4, &fixture.head));
    let (workbench, cx) = opened(&fixture.root, true, &github, cx);
    let view = open(&workbench, 4, cx);
    settle(cx);
    let (state, ..) = pull_state(&view, cx);
    let PullState::Failed(error) = state else {
        panic!("{state:?}");
    };
    assert!(error.contains("refs/pull/4/head"), "{error}");
    assert_eq!(message(&view, cx), Some(plain(&error)));
    assert!(paths(&view, cx).is_empty());
    assert_eq!(pull_refs(&fixture.root, 4), "");
}

#[gpui::test]
fn a_failed_read_shows_its_error(cx: &mut TestAppContext) {
    let fixture = fixture();
    let github = Arc::new(FakeGitHub::default());
    let missing = json!({ "data": { "repository": { "pullRequest": null } } });
    github.reply(200, &[], missing.to_string().into_bytes());
    let (workbench, cx) = opened(&fixture.root, true, &github, cx);
    let view = open(&workbench, 3, cx);
    settle(cx);
    let error = fe_forge::ForgeError::NotFound.to_string();
    assert_eq!(pull_state(&view, cx).0, PullState::Failed(error.clone()));
    assert_eq!(message(&view, cx), Some(plain(&error)));
    assert_eq!(pull_refs(&fixture.root, 3), "", "nothing fetched");
}

#[gpui::test]
fn an_untrusted_root_fetches_nothing(cx: &mut TestAppContext) {
    let fixture = fixture();
    let github = Arc::new(FakeGitHub::default());
    github.reply(200, &[], detail(3, &fixture.head));
    let (workbench, cx) = opened(&fixture.root, false, &github, cx);
    let view = open(&workbench, 3, cx);
    settle(cx);
    assert_eq!(message(&view, cx), Some(git_untrusted()));
    assert!(github.bodies().is_empty(), "nothing asked of GitHub");
    assert_eq!(pull_refs(&fixture.root, 3), "");
}

#[gpui::test]
fn closing_the_tab_deletes_the_pull_requests_refs(cx: &mut TestAppContext) {
    let fixture = fixture();
    let root = &fixture.root;
    let github = Arc::new(FakeGitHub::default());
    github.reply(200, &[], detail(3, &fixture.head));
    let (workbench, cx) = opened(root, true, &github, cx);
    let view = open(&workbench, 3, cx);
    settle(cx);
    assert_ne!(pull_refs(root, 3), "", "fetched");
    close_active(&workbench, view, cx);
    assert_eq!(pull_refs(root, 3), "");
    let open = workbench.read_with(cx, |workbench, cx| {
        workbench.pull_request_diff_tab(&octo(), 3, cx).is_some()
    });
    assert!(!open);
}

#[gpui::test]
fn a_remote_pointing_elsewhere_since_it_was_listed_fetches_nothing(cx: &mut TestAppContext) {
    let fixture = fixture();
    let root = &fixture.root;
    let github = Arc::new(FakeGitHub::default());
    github.reply(200, &[], detail(3, &fixture.head));
    let (workbench, cx) = opened(root, true, &github, cx);
    // Listed by `origin`'s URL as the panel read it; it's moved since.
    let listed = PullOrigin {
        url: "https://github.com/octo/hello.git".to_owned(),
        ..origin(root)
    };
    let view = workbench.update_in(cx, |workbench, window, cx| {
        workbench.open_pull_request_diff(listed, 3, None, window, cx)
    });
    let view = view.expect("the tab opens");
    settle(cx);
    let error = plain(&message(&view, cx).expect("an error shows"));
    assert!(
        error.starts_with("The remote origin no longer points"),
        "{error}"
    );
    assert_eq!(pull_refs(root, 3), "", "nothing fetched");
}

#[gpui::test]
fn closing_during_a_fetch_then_opening_it_again_keeps_the_new_tabs_refs(cx: &mut TestAppContext) {
    let fixture = fixture();
    let root = &fixture.root;
    let github = Arc::new(FakeGitHub::default());
    github.reply(200, &[], detail(3, &fixture.head));
    let (workbench, cx) = opened(root, true, &github, cx);
    cx.update(|_, cx| Workbench::hold_git_work(cx));
    let first = open(&workbench, 3, cx);
    settle(cx);
    assert_eq!(
        pull_state(&first, cx).0,
        PullState::Fetching,
        "its fetch is held"
    );

    // Closed while its fetch is under way, and opened again at once.
    close_active(&workbench, first, cx);
    github.reply(200, &[], detail(3, &fixture.head));
    let again = open(&workbench, 3, cx);
    release_all(cx);
    settle(cx);
    assert_eq!(pull_state(&again, cx), (PullState::Ready, false, 1));
    assert_eq!(paths(&again, cx), ["a.txt", "c.txt"]);
    // The first tab's clean-up, after its fetch, left the new tab's refs.
    assert!(
        pull_refs(root, 3).contains(&format!("refs/tenmoku/pr/3/head {}", fixture.head)),
        "{}",
        pull_refs(root, 3)
    );

    close_active(&workbench, again, cx);
    assert_eq!(pull_refs(root, 3), "");
}

#[gpui::test]
fn refs_held_by_another_window_stay_until_it_closes_too(cx: &mut TestAppContext) {
    let fixture = fixture();
    let root = &fixture.root;
    // A linked worktree of the clone: its own root, the same refs.
    let worktree = fixture.origin.with_file_name("linked");
    git(root, &["worktree", "add", "-q", worktree.to_str().unwrap()]);
    let github = Arc::new(FakeGitHub::default());
    github.reply(200, &[], detail(3, &fixture.head));
    github.reply(200, &[], detail(3, &fixture.head));
    let (workbench, cx) = opened(root, true, &github, cx);
    let here = holder(&workbench, root, cx);
    settle(cx);
    let there = holder(&workbench, &worktree, cx);
    settle(cx);
    for pull in [&here, &there] {
        let state = pull.read_with(cx, |pull, _| pull.state().clone());
        assert_eq!(state, PullState::Ready);
    }

    drop(here);
    settle(cx);
    assert_ne!(pull_refs(root, 3), "", "the other window still holds them");
    drop(there);
    settle(cx);
    assert_eq!(pull_refs(root, 3), "");
}

#[gpui::test]
fn a_retry_failing_after_the_tab_closed_still_deletes_the_refs(cx: &mut TestAppContext) {
    let fixture = fixture();
    let root = &fixture.root;
    let github = Arc::new(FakeGitHub::default());
    // A head that isn't the one fetched: a second fetch follows the first.
    github.reply(200, &[], detail(3, &fixture.fork));
    let (workbench, cx) = opened(root, true, &github, cx);
    cx.update(|_, cx| Workbench::hold_git_work(cx));
    let view = open(&workbench, 3, cx);
    settle(cx);
    // The first fetch, then held before the second.
    cx.update(|_, cx| Workbench::release_git_work(0, cx));
    settle(cx);
    assert_ne!(pull_refs(root, 3), "", "the first fetch wrote them");

    // The origin loses the pull request, and the tab closes, before the
    // second fetch, which fails.
    git(&fixture.origin, &["update-ref", "-d", "refs/pull/3/head"]);
    close_active(&workbench, view, cx);
    assert_ne!(pull_refs(root, 3), "", "not deleted under the fetch");
    release_all(cx);
    assert_eq!(pull_refs(root, 3), "");
}
