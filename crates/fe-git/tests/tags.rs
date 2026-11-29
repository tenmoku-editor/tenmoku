//! Tags (`Repo::tags`) and checking out a revision detached
//! (`Repo::checkout_detached`), against temp repositories.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use fe_git::{BranchRef, Head, Repo, SwitchError, Tag};

/// Runs `git` in `dir` with the developer's config shut out, committing at
/// `date`; its output, trimmed.
fn git_at(dir: &Path, args: &[&str], date: &str) -> String {
    let output = Command::new("git")
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "tag.gpgsign=false",
            "-c",
            "init.defaultBranch=main",
            "-c",
            "advice.nestedTag=false",
        ])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_AUTHOR_DATE", date)
        .env("GIT_COMMITTER_DATE", date)
        .output()
        .expect("run git");
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

fn git(dir: &Path, args: &[&str]) -> String {
    git_at(dir, args, "2026-01-05T00:00:00Z")
}

/// Commits `file` holding `text` at `date`, its subject `text`; the commit.
fn commit(root: &Path, file: &str, text: &str, date: &str) -> String {
    fs::write(root.join(file), format!("{text}\n")).unwrap();
    git_at(root, &["add", "."], date);
    git_at(root, &["commit", "-q", "-m", text], date);
    git(root, &["rev-parse", "HEAD"])
}

fn open(root: &Path) -> Repo {
    Repo::discover(root).unwrap().expect("a repository")
}

/// Seconds since the epoch of the fixture's dates.
const JAN_1: i64 = 1_767_225_600;
const JAN_2: i64 = JAN_1 + 86_400;
const JAN_3: i64 = JAN_2 + 86_400;

/// A repository on main with three commits, a day apart; `v1` annotated at
/// the first, `light` lightweight at the second, and the third is HEAD.
/// Their commits, oldest first.
fn init() -> (tempfile::TempDir, PathBuf, [String; 3]) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    git(&root, &["init", "-q"]);
    git(&root, &["config", "user.name", "t"]);
    git(&root, &["config", "user.email", "t@t"]);
    let first = commit(&root, "a.txt", "First", "2026-01-01T00:00:00Z");
    // Its own message, which the listing doesn't show: the commit's does.
    git(&root, &["tag", "-a", "-m", "Release one", "v1"]);
    let second = commit(&root, "a.txt", "Second", "2026-01-02T00:00:00Z");
    git(&root, &["tag", "light"]);
    let third = commit(&root, "a.txt", "Third", "2026-01-03T00:00:00Z");
    (dir, root, [first, second, third])
}

fn tag(name: &str, commit: &str, committed: i64, summary: &str) -> Tag {
    Tag {
        name: name.to_owned(),
        commit: commit.to_owned(),
        committed,
        summary: summary.to_owned(),
    }
}

#[test]
fn tags_list_each_peeled_commit_newest_first() {
    let (_dir, root, [first, second, third]) = init();
    // A tag of a tag peels to the commit too; one of a tree is left out.
    git(&root, &["tag", "-a", "-m", "Again", "v1-again", "v1"]);
    git(&root, &["tag", "tree", "HEAD^{tree}"]);
    // Ties go by name; a branch of a tag's name changes nothing.
    git(&root, &["tag", "-a", "-m", "Three", "b-three"]);
    git(&root, &["tag", "a-three"]);
    git(&root, &["branch", "a-three", &first]);
    let tags = open(&root).tags().unwrap();
    assert_eq!(
        tags,
        [
            tag("a-three", &third, JAN_3, "Third"),
            tag("b-three", &third, JAN_3, "Third"),
            tag("light", &second, JAN_2, "Second"),
            tag("v1", &first, JAN_1, "First"),
            tag("v1-again", &first, JAN_1, "First"),
        ]
    );
}

#[test]
fn no_tags_lists_none() {
    let dir = tempfile::tempdir().unwrap();
    git(dir.path(), &["init", "-q"]);
    assert_eq!(open(dir.path()).tags().unwrap(), []);
    commit(dir.path(), "a.txt", "First", "2026-01-01T00:00:00Z");
    assert_eq!(open(dir.path()).tags().unwrap(), []);
}

#[test]
fn checkout_detached_moves_head_to_the_commit() {
    let (_dir, root, [first, second, _]) = init();
    let repo = open(&root);
    // An uncommitted file that doesn't clash comes along.
    fs::write(root.join("new.txt"), "new\n").unwrap();
    repo.checkout_detached("v1", false).unwrap();
    assert_eq!(git(&root, &["rev-parse", "HEAD"]), first);
    assert_eq!(
        repo.current_branch().unwrap(),
        Head::Detached(first[..7].to_owned())
    );
    assert!(root.join("new.txt").exists());
    // Any revision: a branch's, by an expression.
    repo.checkout_detached("main~1", false).unwrap();
    assert_eq!(git(&root, &["rev-parse", "HEAD"]), second);
    assert_eq!(git(&root, &["rev-parse", "main~1"]), second);
    // A tag's ref switches the same way.
    repo.switch_to(&BranchRef::Tag("v1".into()), false).unwrap();
    assert_eq!(git(&root, &["rev-parse", "HEAD"]), first);
    assert!(matches!(
        repo.switch_to(&BranchRef::Tag("nope".into()), false),
        Err(SwitchError::NotFound)
    ));
}

#[test]
fn checkout_detached_refuses_over_local_changes_as_switch_does() {
    let (_dir, root, [_, _, third]) = init();
    let repo = open(&root);
    fs::write(root.join("a.txt"), "mine\n").unwrap();
    let Err(SwitchError::WouldOverwrite { paths }) = repo.checkout_detached("v1", false) else {
        panic!("local changes to a.txt refuse it");
    };
    assert_eq!(paths, [root.join("a.txt")]);
    assert_eq!(git(&root, &["rev-parse", "HEAD"]), third);
    assert_eq!(fs::read_to_string(root.join("a.txt")).unwrap(), "mine\n");
    // Stashing them first, or discarding them, goes ahead.
    repo.stash_and_checkout_detached("v1").unwrap();
    assert_eq!(fs::read_to_string(root.join("a.txt")).unwrap(), "First\n");
    assert_eq!(git(&root, &["stash", "list"]).lines().count(), 1);
    repo.checkout_detached("main", false).unwrap();
    fs::write(root.join("a.txt"), "mine again\n").unwrap();
    repo.checkout_detached("light", true).unwrap();
    assert_eq!(fs::read_to_string(root.join("a.txt")).unwrap(), "Second\n");
}

#[test]
fn checkout_detached_says_what_git_said_of_a_bad_revision() {
    let (_dir, root, [_, _, third]) = init();
    let repo = open(&root);
    fs::write(root.join("a.txt"), "mine\n").unwrap();
    // Taken as a revision, never an option that would drop the change.
    for rev in ["nope", "--discard-changes", "HEAD^{tree}"] {
        let Err(SwitchError::Failed { output }) = repo.checkout_detached(rev, false) else {
            panic!("{rev} isn't a commit");
        };
        assert!(output.starts_with("fatal: "), "{rev}: {output}");
        assert!(repo.stash_and_checkout_detached(rev).is_err());
    }
    assert_eq!(git(&root, &["stash", "list"]), "");
    assert_eq!(git(&root, &["rev-parse", "HEAD"]), third);
    assert_eq!(fs::read_to_string(root.join("a.txt")).unwrap(), "mine\n");
}

#[test]
fn tags_are_merge_and_branch_sources() {
    let (_dir, root, [first, _, third]) = init();
    let repo = open(&root);
    let v1 = BranchRef::Tag("v1".into());
    repo.create_branch_at("from-v1", &v1, true).unwrap();
    assert_eq!(
        repo.current_branch().unwrap(),
        Head::Branch("from-v1".into())
    );
    assert_eq!(git(&root, &["rev-parse", "HEAD"]), first);
    // Tracking nothing.
    assert_eq!(repo.upstream_status().unwrap(), None);
    git(&root, &["tag", "top", &third]);
    // Fast-forwards to the tag's commit.
    repo.merge_into_current(&BranchRef::Tag("top".into()))
        .unwrap();
    assert_eq!(git(&root, &["rev-parse", "HEAD"]), third);
}

#[test]
fn stash_and_checkout_detached_goes_where_the_revision_meant_before_the_stash() {
    let (_dir, root, _) = init();
    let repo = open(&root);
    fs::write(root.join("a.txt"), "stashed\n").unwrap();
    git(&root, &["stash", "push", "-q", "-m", "earlier"]);
    let earlier = git(&root, &["rev-parse", "stash@{0}"]);
    fs::write(root.join("a.txt"), "mine\n").unwrap();
    assert!(matches!(
        repo.checkout_detached("stash@{0}", false),
        Err(SwitchError::WouldOverwrite { .. })
    ));
    // Stashing makes a new stash@{0}; the checkout is the earlier one's.
    repo.stash_and_checkout_detached("stash@{0}").unwrap();
    assert_eq!(git(&root, &["rev-parse", "HEAD"]), earlier);
    assert_eq!(fs::read_to_string(root.join("a.txt")).unwrap(), "stashed\n");
    assert_eq!(git(&root, &["stash", "list"]).lines().count(), 2);
}
