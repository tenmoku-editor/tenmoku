//! A range's files and line counts, against `git diff -M --numstat`.

use std::fs;
use std::path::Path;
use std::process::Command;

use fe_git::{ChangeKind, Repo};

fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .expect("run git");
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout)
        .trim_end()
        .to_owned()
}

fn commit(root: &Path, summary: &str) -> String {
    git(root, &["add", "-A"]);
    git(root, &["commit", "-q", "-m", summary]);
    git(root, &["rev-parse", "HEAD"])
}

#[test]
fn a_range_with_a_rename_an_add_and_a_delete() {
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    git(&root, &["init", "-q"]);
    let text: String = (0..20).map(|n| format!("line {n}\n")).collect();
    fs::write(root.join("old.txt"), &text).unwrap();
    fs::write(root.join("gone.txt"), "a\nb\n").unwrap();
    let base = commit(&root, "base");
    git(&root, &["mv", "old.txt", "new.txt"]);
    fs::write(root.join("new.txt"), format!("{text}extra\n")).unwrap();
    commit(&root, "rename");
    git(&root, &["rm", "-q", "gone.txt"]);
    fs::write(root.join("added.txt"), "1\n2\n3\n").unwrap();
    let head = commit(&root, "add and delete");

    let repo = Repo::discover(&root).unwrap().unwrap();
    let files: Vec<_> = repo
        .range_files(&base, &head)
        .unwrap()
        .into_iter()
        .map(|file| (file.path, file.from, file.kind))
        .collect();
    assert_eq!(
        files,
        [
            (root.join("added.txt"), None, ChangeKind::Added),
            (root.join("gone.txt"), None, ChangeKind::Deleted),
            (
                root.join("new.txt"),
                Some(root.join("old.txt")),
                ChangeKind::Modified
            ),
        ]
    );

    // `-z` gives a rename as `added removed \0 old \0 new \0`.
    let numstat = git(&root, &["diff", "-M", "--numstat", "-z", &base, &head]);
    let mut tokens = numstat.split_terminator('\0');
    let mut expected = Vec::new();
    while let Some(record) = tokens.next() {
        let mut fields = record.splitn(3, '\t');
        let added: u32 = fields.next().unwrap().parse().unwrap();
        let removed: u32 = fields.next().unwrap().parse().unwrap();
        let (from, path) = match fields.next().unwrap() {
            "" => {
                let from = root.join(tokens.next().unwrap());
                (Some(from), tokens.next().unwrap())
            }
            path => (None, path),
        };
        expected.push((root.join(path), from, Some(added), Some(removed)));
    }
    expected.sort();
    // Ref names resolve as ids do.
    let stats = repo.range_stats(&base, "HEAD").unwrap();
    let got: Vec<_> = stats
        .files
        .into_iter()
        .map(|file| (file.path, file.from, file.added, file.removed))
        .collect();
    assert_eq!(got.len(), 3);
    assert_eq!(got, expected);

    assert!(repo.range_files("nowhere", &head).is_err());
    assert!(repo.range_stats(&base, "--output=x").is_err());
}

#[test]
fn a_shallow_clones_oldest_commit_counts_as_a_root() {
    let dir = tempfile::tempdir().unwrap();
    let seed = dir.path().join("seed");
    fs::create_dir(&seed).unwrap();
    git(&seed, &["init", "-q"]);
    fs::write(seed.join("a"), "1\n").unwrap();
    commit(&seed, "one");
    fs::write(seed.join("b"), "2\n").unwrap();
    commit(&seed, "two");
    let url = format!("file://{}", seed.display());
    git(
        dir.path(),
        &["clone", "-q", "--depth", "1", &url, "shallow"],
    );
    let repo = Repo::discover(&dir.path().join("shallow"))
        .unwrap()
        .unwrap();
    assert_eq!(repo.commit_stats("HEAD").unwrap().total(), (2, 0));
}
