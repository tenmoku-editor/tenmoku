//! The branches menu's tags (T2198): a Tags group below Remote, which folds
//! and searches like the others; a tag's actions, Checkout (detached), New
//! Branch from and Merge; and Checkout Tag or Revision…, which asks for a
//! revision in the name prompt, checks it out detached with a toast, and
//! shows git's refusal in the prompt.

use gpui::TestAppContext;

use super::{
    ALL, Fixture, actions, click_action, click_row, draw, fixture, git, head, head_branch, held,
    highlighted, keys, lines, name_rows, open, open_menu, release, row_of, run, toasts,
};
use crate::workbench::{git_commands::GitCommand, toast::Level};

/// The fixture, with `v1` annotated at main's one commit and `v2`
/// lightweight at feat-login's, a commit later.
fn tagged() -> Fixture {
    let fixture = fixture();
    let work = &fixture.work;
    git(work, &["tag", "-a", "-m", "Release one", "v1", "main"]);
    git(work, &["tag", "v2", "feat-login"]);
    fixture
}

fn commit_of(fixture: &Fixture, rev: &str) -> String {
    git(&fixture.work, &["rev-parse", &format!("{rev}^{{commit}}")])
}

/// The branch name prompt's text and status line, while it shows.
fn prompt(
    workbench: &gpui::Entity<crate::Workbench>,
    cx: &mut gpui::VisualTestContext,
) -> Option<(String, Option<String>)> {
    workbench.read_with(cx, |workbench, cx| workbench.branch_name_prompt(cx))
}

#[gpui::test]
fn tags_group_below_remote_folds_and_searches(cx: &mut TestAppContext) {
    let fixture = tagged();
    let (workbench, cx) = open(cx, &fixture.work);
    open_menu(&workbench, cx);
    // Newest commit first.
    let mut all = ALL.to_vec();
    all.extend(["-", "# Tags", "  v2", "  v1"]);
    assert_eq!(lines(&workbench, cx), all);

    // Its title folds it.
    let title = all.iter().position(|line| *line == "# Tags").unwrap();
    click_row(title, cx);
    assert_eq!(lines(&workbench, cx), all[..=title]);

    // A search finds what's in it, folded or not, and the action too.
    keys("v 1", cx);
    assert_eq!(lines(&workbench, cx), ["# Tags", "  v1"]);
    // The tag found is highlighted, and Right opens its actions.
    assert_eq!(highlighted(&workbench, cx).as_deref(), Some("  v1"));
    keys("right", cx);
    let (_, at) = actions(&workbench, cx).expect("its actions are open");
    assert_eq!(at.as_deref(), Some("Checkout"));
    keys("left", cx);
    assert!(actions(&workbench, cx).is_none());
    keys("backspace backspace t a g", cx);
    assert_eq!(lines(&workbench, cx), ["Checkout Tag or Revision…"]);
    keys("backspace backspace backspace", cx);
    assert_eq!(lines(&workbench, cx), all[..=title]);
}

#[gpui::test]
fn a_tags_actions_check_it_out_branch_from_it_and_merge_it(cx: &mut TestAppContext) {
    let fixture = tagged();
    let work = &fixture.work;
    let (workbench, cx) = open(cx, work);
    toasts(&workbench, cx);

    // Checkout detaches HEAD at the tag's commit, and says so.
    open_menu(&workbench, cx);
    click_row(row_of(&workbench, "Tags", "v1", cx), cx);
    let (titles, _) = actions(&workbench, cx).expect("its actions are open");
    assert_eq!(
        titles,
        [
            "Checkout",
            "New Branch from 'v1'…",
            "Merge 'v1' into 'main'"
        ]
    );
    click_action("Checkout", cx);
    assert_eq!(head_branch(work), "HEAD");
    assert_eq!(head(work), commit_of(&fixture, "v1"));
    assert_eq!(
        toasts(&workbench, cx),
        [(
            Level::Info,
            "Checked out v1 (detached HEAD)".to_owned(),
            false
        )]
    );

    // Detached, there's nothing to merge into; New Branch from asks for a
    // name, then makes it at the tag's commit, tracking nothing.
    open_menu(&workbench, cx);
    click_row(row_of(&workbench, "Tags", "v2", cx), cx);
    let (titles, _) = actions(&workbench, cx).expect("its actions are open");
    assert_eq!(titles, ["Checkout", "New Branch from 'v2'…"]);
    click_action("New Branch from 'v2'…", cx);
    cx.simulate_input("from-v2");
    draw(cx);
    assert_eq!(
        name_rows(&workbench, cx),
        Some(vec![
            "Create branch 'from-v2' from 'v2' and switch to it".to_owned()
        ])
    );
    keys("enter", cx);
    assert_eq!(head_branch(work), "from-v2");
    assert_eq!(head(work), commit_of(&fixture, "v2"));
    let upstream = ["config", "--default", "", "--get", "branch.from-v2.merge"];
    assert_eq!(git(work, &upstream), "");

    // Merge brings the tag's commit into HEAD's branch.
    git(work, &["switch", "-q", "main"]);
    open_menu(&workbench, cx);
    click_row(row_of(&workbench, "Tags", "v2", cx), cx);
    click_action("Merge 'v2' into 'main'", cx);
    assert_eq!(head_branch(work), "main");
    assert_eq!(head(work), commit_of(&fixture, "v2"));
    assert_eq!(
        toasts(&workbench, cx),
        [(Level::Info, "Merged v2 into main".to_owned(), false)]
    );
}

#[gpui::test]
fn checkout_tag_or_revision_asks_and_shows_gits_refusal(cx: &mut TestAppContext) {
    let fixture = tagged();
    let work = &fixture.work;
    let (workbench, cx) = open(cx, work);
    toasts(&workbench, cx);

    // After New Branch…, it asks in the name prompt.
    open_menu(&workbench, cx);
    let shown = lines(&workbench, cx);
    let new = shown.iter().position(|line| line == "New Branch…").unwrap();
    assert_eq!(shown[new + 1], "Checkout Tag or Revision…");
    click_action_row(&workbench, "Checkout Tag or Revision…", cx);
    assert_eq!(prompt(&workbench, cx), Some((String::new(), None)));
    assert_eq!(name_rows(&workbench, cx), Some(vec![]));

    // A revision git can't resolve: the prompt again, with git's word.
    cx.simulate_input("nope");
    draw(cx);
    assert_eq!(
        name_rows(&workbench, cx),
        Some(vec!["Checkout 'nope' detached".to_owned()])
    );
    keys("enter", cx);
    let (typed, status) = prompt(&workbench, cx).expect("the prompt shows again");
    assert_eq!(typed, "nope");
    assert_eq!(status.as_deref(), Some("fatal: invalid reference: nope"));
    assert_eq!(head_branch(work), "main");
    assert_eq!(toasts(&workbench, cx), []);
    // Typing clears it.
    keys("backspace backspace backspace backspace", cx);
    assert_eq!(prompt(&workbench, cx), Some((String::new(), None)));

    // One it can: checked out detached, and said so.
    cx.simulate_input("v2~1");
    keys("enter", cx);
    assert_eq!(prompt(&workbench, cx), None);
    assert_eq!(head_branch(work), "HEAD");
    assert_eq!(head(work), commit_of(&fixture, "main"));
    assert_eq!(
        toasts(&workbench, cx),
        [(
            Level::Info,
            "Checked out v2~1 (detached HEAD)".to_owned(),
            false
        )]
    );
}

#[gpui::test]
fn a_refusal_landing_after_another_prompt_opened_keeps_that_prompt(cx: &mut TestAppContext) {
    let fixture = tagged();
    let (workbench, cx) = open(cx, &fixture.work);
    toasts(&workbench, cx);
    cx.update(|_, cx| crate::Workbench::hold_git_work(cx));
    open_menu(&workbench, cx);
    click_action_row(&workbench, "Checkout Tag or Revision…", cx);
    cx.simulate_input("nope");
    keys("enter", cx);
    assert_eq!(held(cx), 1, "the checkout is held");

    // New Branch… meanwhile, something typed in it.
    run(&workbench, GitCommand::CreateBranch, cx);
    cx.simulate_input("keep");
    draw(cx);
    release(cx);
    // Its prompt stays as it is; a toast says what git said.
    assert_eq!(prompt(&workbench, cx), Some(("keep".to_owned(), None)));
    let told = toasts(&workbench, cx);
    let [(Level::Error, message, false)] = told.as_slice() else {
        panic!("one error toast: {told:?}");
    };
    assert_eq!(message, "Can't switch to nope");
}

/// Clicks the menu's action row titled `title`.
fn click_action_row(
    workbench: &gpui::Entity<crate::Workbench>,
    title: &str,
    cx: &mut gpui::VisualTestContext,
) {
    let row = lines(workbench, cx).iter().position(|line| line == title);
    click_row(row.unwrap_or_else(|| panic!("{title} in the menu")), cx);
}
