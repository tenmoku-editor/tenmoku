//! Fetching a pull request into private refs from a local bare repository
//! that serves `refs/pull/<n>/head` as GitHub does.
//!
//! The library's git calls inherit the process environment, so each test runs
//! again in a child process whose git sees no global or system config.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use fe_git::{PullRefs, RemoteError, Repo};

fn git(dir: &Path, args: &[&str]) -> String {
    let output = run_git(dir, args);
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

fn run_git(dir: &Path, args: &[&str]) -> std::process::Output {
    Command::new("git")
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "init.defaultBranch=main",
            "-c",
            "protocol.file.allow=always",
        ])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .expect("run git")
}

fn commit(root: &Path, rela: &str, text: &str) -> String {
    fs::write(root.join(rela), text).unwrap();
    git(root, &["add", "."]);
    git(root, &["commit", "-q", "-m", text]);
    git(root, &["rev-parse", "HEAD"])
}

fn open(root: &Path) -> Repo {
    Repo::discover(root).unwrap().expect("a repository")
}

fn rev(root: &Path, name: &str) -> String {
    git(root, &["rev-parse", name])
}

fn has_ref(root: &Path, name: &str) -> bool {
    run_git(root, &["show-ref", "--verify", "--quiet", name])
        .status
        .success()
}

/// Set in the child process a test reruns itself in.
const ISOLATED: &str = "FE_GIT_PULL_REQUEST_TEST_ISOLATED";

/// `true` in the child process, where the test's body runs. In the test
/// process itself, runs test `name` in a child whose git sees no global or
/// system config, no proxy and no ssh command of the user's, fails if it
/// fails, and returns `false`.
fn isolated(name: &str) -> bool {
    if std::env::var_os(ISOLATED).is_some() {
        return true;
    }
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args([name, "--exact", "--nocapture", "--test-threads=1"])
        .env(ISOLATED, "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1");
    for (var, value) in [
        ("GIT_AUTHOR_NAME", "t"),
        ("GIT_AUTHOR_EMAIL", "t@t"),
        ("GIT_COMMITTER_NAME", "t"),
        ("GIT_COMMITTER_EMAIL", "t@t"),
    ] {
        command.env(var, value);
    }
    for var in [
        "GIT_SSH",
        "GIT_SSH_COMMAND",
        "GIT_DIR",
        "GIT_WORK_TREE",
        "http_proxy",
        "https_proxy",
        "all_proxy",
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
    ] {
        command.env_remove(var);
    }
    let output = command.output().expect("rerun the test");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("1 passed"),
        "{name} failed in isolation:\n{stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    false
}

struct Setup {
    _dir: tempfile::TempDir,
    /// Where the pull request's commits are made.
    seed: PathBuf,
    origin: PathBuf,
    clone: PathBuf,
    fork: String,
    head: String,
    base: String,
}

/// A bare `origin.git` whose PR 7 and `main` have each moved on from `fork`,
/// and a clone made before either did.
fn setup() -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let seed = dir.path().join("seed");
    fs::create_dir(&seed).unwrap();
    git(&seed, &["init", "-q"]);
    let fork = commit(&seed, "f", "one\n");
    git(dir.path(), &["clone", "-q", "--bare", "seed", "origin.git"]);
    git(dir.path(), &["clone", "-q", "origin.git", "clone"]);
    let origin = dir.path().join("origin.git");
    git(&seed, &["checkout", "-q", "-b", "topic"]);
    let head = commit(&seed, "g", "from the pull request\n");
    git(&seed, &["tag", "on-the-pr"]);
    git(&seed, &["checkout", "-q", "main"]);
    let base = commit(&seed, "h", "on main\n");
    let url = origin.to_str().unwrap();
    git(&seed, &["push", "-q", url, "main", "topic", "on-the-pr"]);
    git(&origin, &["update-ref", "refs/pull/7/head", &head]);
    git(&origin, &["update-ref", "-d", "refs/heads/topic"]);
    Setup {
        clone: dir.path().join("clone"),
        seed,
        origin,
        fork,
        head,
        base,
        _dir: dir,
    }
}

#[derive(Debug, PartialEq)]
struct State {
    head: String,
    refs: String,
    index: Vec<u8>,
    fetch_head: Option<Vec<u8>>,
    files: Vec<(PathBuf, Vec<u8>)>,
}

/// Everything a fetch of a pull request must leave alone: HEAD, the other
/// refs, the index, `FETCH_HEAD`'s bytes if any, and every working-tree file.
fn state(root: &Path) -> State {
    fn walk(dir: &Path, root: &Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.file_name().unwrap() == ".git" {
                continue;
            }
            if path.is_dir() {
                walk(&path, root, out);
            } else {
                out.push((
                    path.strip_prefix(root).unwrap().to_owned(),
                    fs::read(&path).unwrap(),
                ));
            }
        }
    }
    let mut files = Vec::new();
    walk(root, root, &mut files);
    files.sort();
    State {
        head: git(root, &["rev-parse", "--symbolic-full-name", "HEAD"]),
        refs: git(
            root,
            &["for-each-ref", "refs/heads", "refs/remotes", "refs/tags"],
        ),
        index: fs::read(root.join(".git/index")).unwrap(),
        fetch_head: fs::read(root.join(".git/FETCH_HEAD")).ok(),
        files,
    }
}

#[test]
fn fetches_into_private_refs_and_checks_nothing_out() {
    if !isolated("fetches_into_private_refs_and_checks_nothing_out") {
        return;
    }
    let s = setup();
    let repo = open(&s.clone);
    // Pruning on, a local-only tag and branch, a nested file, and a
    // `FETCH_HEAD` from an earlier fetch: none of it may change.
    git(&s.clone, &["config", "fetch.prune", "true"]);
    git(&s.clone, &["config", "fetch.pruneTags", "true"]);
    git(&s.clone, &["tag", "local-only"]);
    git(&s.clone, &["branch", "local-only"]);
    fs::create_dir(s.clone.join("dir")).unwrap();
    fs::write(s.clone.join("dir/untracked"), "mine\n").unwrap();
    fs::write(s.clone.join("f"), "edited\n").unwrap();
    fs::write(s.clone.join(".git/FETCH_HEAD"), "earlier\n").unwrap();
    let before = state(&s.clone);
    let refs = repo.fetch_pull_request("origin", 7, "main").unwrap();
    assert_eq!(
        refs,
        PullRefs {
            head: s.head.clone(),
            base: s.base.clone(),
            merge_base: Some(s.fork.clone()),
        }
    );
    assert_eq!(rev(&s.clone, "refs/tenmoku/pr/7/head"), s.head);
    assert_eq!(rev(&s.clone, "refs/tenmoku/pr/7/base"), s.base);
    assert_eq!(state(&s.clone), before);
    assert!(has_ref(&s.clone, "refs/tags/local-only"));
    assert!(has_ref(&s.clone, "refs/heads/local-only"));
    assert!(!has_ref(&s.clone, "refs/tags/on-the-pr"));

    // The pull request is force-pushed to a commit that isn't a descendant.
    git(&s.seed, &["checkout", "-q", "-b", "again", &s.fork]);
    let moved = commit(&s.seed, "i", "rewritten\n");
    let url = s.origin.to_str().unwrap();
    git(&s.seed, &["push", "-q", url, "again"]);
    git(&s.origin, &["update-ref", "refs/pull/7/head", &moved]);
    let refs = repo.fetch_pull_request("origin", 7, "main").unwrap();
    assert_eq!(refs.head, moved);
    assert_eq!(refs.merge_base, Some(s.fork.clone()));
    assert_eq!(rev(&s.clone, "refs/tenmoku/pr/7/head"), moved);
    assert_eq!(state(&s.clone), before);
}

#[test]
fn a_successful_fetch_leaves_an_absent_fetch_head_absent() {
    if !isolated("a_successful_fetch_leaves_an_absent_fetch_head_absent") {
        return;
    }
    let s = setup();
    let repo = open(&s.clone);
    assert!(!s.clone.join(".git/FETCH_HEAD").exists());
    let before = state(&s.clone);
    assert_eq!(before.fetch_head, None);
    repo.fetch_pull_request("origin", 7, "main").unwrap();
    assert_eq!(rev(&s.clone, "refs/tenmoku/pr/7/head"), s.head);
    assert!(!s.clone.join(".git/FETCH_HEAD").exists());
    assert_eq!(state(&s.clone), before);
}

#[test]
fn a_missing_pull_request_or_a_bad_base_fails() {
    if !isolated("a_missing_pull_request_or_a_bad_base_fails") {
        return;
    }
    let s = setup();
    let repo = open(&s.clone);
    let before = state(&s.clone);
    match repo.fetch_pull_request("origin", 8, "main") {
        Err(RemoteError::Failed { output }) => {
            assert!(output.contains("refs/pull/8/head"), "{output}");
        }
        other => panic!("{other:?}"),
    }
    for base in ["", "main/", "ma*n", "main:refs/heads/x", "a..b", "-x/ y"] {
        assert!(
            matches!(
                repo.fetch_pull_request("origin", 7, base),
                Err(RemoteError::Failed { .. })
            ),
            "{base:?}"
        );
    }
    assert!(!has_ref(&s.clone, "refs/tenmoku/pr/7/head"));
    assert!(!has_ref(&s.clone, "refs/tenmoku/pr/8/head"));
    assert_eq!(state(&s.clone), before);
}

#[test]
fn unrelated_histories_have_no_merge_base() {
    if !isolated("unrelated_histories_have_no_merge_base") {
        return;
    }
    let s = setup();
    git(&s.seed, &["checkout", "-q", "--orphan", "alone"]);
    let alone = commit(&s.seed, "j", "no parent\n");
    let repo = open(&s.seed);
    assert_eq!(repo.merge_base(&alone, "main").unwrap(), None);
    assert_eq!(repo.merge_base("topic", "main").unwrap(), Some(s.fork));
    assert!(repo.merge_base("nowhere", "main").is_err());
}

#[test]
fn deleting_removes_that_pull_requests_refs_alone() {
    if !isolated("deleting_removes_that_pull_requests_refs_alone") {
        return;
    }
    let s = setup();
    let repo = open(&s.clone);
    repo.fetch_pull_request("origin", 7, "main").unwrap();
    for other in ["refs/tenmoku/pr/70/head", "refs/tenmoku/lanes/k/1/r1"] {
        git(&s.clone, &["update-ref", other, &s.fork]);
    }
    assert_eq!(repo.delete_pull_request_refs(7).unwrap(), 2);
    assert_eq!(
        git(
            &s.clone,
            &["for-each-ref", "--format=%(refname)", "refs/tenmoku"]
        ),
        "refs/tenmoku/lanes/k/1/r1\nrefs/tenmoku/pr/70/head"
    );
    assert_eq!(repo.delete_pull_request_refs(7).unwrap(), 0);
}
