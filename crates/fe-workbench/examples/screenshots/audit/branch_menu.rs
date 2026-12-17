//! The branches menu, open under the title bar's branch widget on the demo
//! repository, as a click on the widget opens it: the search field, the
//! actions, then the Recent, Local, Remote and Tags sections, Update Project
//! highlighted from the keyboard. The repository has an `origin` that main
//! is a commit ahead of and a commit behind, two more branches, each
//! checked out once (the scene's reflog, not its working tree), and two
//! tags.

use std::path::Path;

use gpui::Keystroke;

use crate::{
    audit_scenes::{self, DEFAULT, Step, Surface, idle, run},
    token_probe::{Probe, probe},
};

pub(crate) const SURFACE: Surface = Surface {
    name: "branch_menu",
    git: true,
    setup: |_, parent| with_origin(parent),
    // The branches are listed in the background, then the menu shows.
    steps: |_| vec![run("git.branches_menu"), idle(), idle(), key("down")],
    probes: PROBES,
    ..DEFAULT
};

/// The menu opens under the branch widget, from its left edge, 460 px wide:
/// the widget's left is between 150 and 300 px at the scene's size, so the
/// menu covers 300 to 610 px whatever the widget's width.
const PROBES: &[Probe] = &[
    // The menu, right of Update Project's title, over the editor; Update
    // Project is its first row, under the search field.
    probe(450., 102., "list.row_selected"),
    // The menu, right of Commit…'s title, the row below.
    probe(450., 125., "surface.raised"),
];

/// Presses `keys` in the focused element: the menu's search field.
fn key(keys: &'static str) -> Step {
    Box::new(move |_, window, cx| {
        let keystroke = Keystroke::parse(keys).expect("a keystroke");
        window.defer(cx, move |window, cx| {
            window.dispatch_keystroke(keystroke, cx);
        });
    })
}

/// Gives the demo repository in `parent` a bare `origin` that its main
/// tracks, a commit ahead of it and a commit behind; `feature/word-counts`
/// and `fix-readme` at main's first commit; and, in HEAD's reflog, a switch
/// to each and back; and tags `v0.1.0`, annotated, at main's first commit
/// and `v0.2.0` at its second. Its working tree's changes stay as they are.
fn with_origin(parent: &Path) {
    let git = |dir: &Path, args: &[&str]| -> String {
        audit_scenes::git(dir, args, "2026-11-02T10:00:00Z").expect("run git")
    };
    let root = parent.join("demo");
    git(
        parent,
        &["init", "-q", "--bare", "-b", "main", "origin.git"],
    );
    git(&root, &["remote", "add", "origin", "../origin.git"]);
    git(&root, &["push", "-q", "-u", "origin", "main"]);
    git(parent, &["clone", "-q", "origin.git", "other"]);
    let other = parent.join("other");
    std::fs::write(other.join("NOTES.md"), "Notes.\n").expect("write NOTES.md");
    git(&other, &["add", "NOTES.md"]);
    git(&other, &["commit", "-q", "-m", "Keep notes"]);
    git(&other, &["push", "-q", "origin", "main"]);
    git(&root, &["fetch", "-q"]);
    // A commit of HEAD's tree, so the staged file stays staged.
    let tree = git(&root, &["rev-parse", "HEAD^{tree}"]);
    let ahead = git(
        &root,
        &["commit-tree", &tree, "-p", "HEAD", "-m", "Tidy the counts"],
    );
    git(&root, &["update-ref", "refs/heads/main", &ahead]);
    for (branch, back) in [("feature/word-counts", "main"), ("fix-readme", "main")] {
        git(&root, &["branch", branch, "HEAD~2"]);
        let to = format!("checkout: moving from {back} to {branch}");
        git(
            &root,
            &[
                "symbolic-ref",
                "-m",
                &to,
                "HEAD",
                &format!("refs/heads/{branch}"),
            ],
        );
        let from = format!("checkout: moving from {branch} to {back}");
        git(
            &root,
            &["symbolic-ref", "-m", &from, "HEAD", "refs/heads/main"],
        );
    }
    git(
        &root,
        &["tag", "-a", "-m", "First release", "v0.1.0", "HEAD~2"],
    );
    git(&root, &["tag", "v0.2.0", "HEAD~1"]);
}
