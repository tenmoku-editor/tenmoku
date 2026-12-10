//! The branches menu on a repository with hundreds of branches (T2467):
//! only the rows in view are drawn.

use std::{fs, path::Path};

use gpui::{Entity, ScrollDelta, ScrollWheelEvent, TestAppContext, VisualTestContext, point, px};

use super::{actions, draw, fixture, head, highlighted, keys, lines, open, open_menu};
use crate::Workbench;

/// Packs `refs`, full names, at `work`'s HEAD in one write.
fn pack(work: &Path, mut refs: Vec<String>) {
    let sha = head(work);
    let packed = work.join(".git/packed-refs");
    assert!(!packed.exists(), "the fixture packs no refs");
    refs.sort();
    let refs: String = refs.iter().map(|name| format!("{sha} {name}\n")).collect();
    fs::write(
        packed,
        format!("# pack-refs with: peeled fully-peeled sorted\n{refs}"),
    )
    .unwrap();
}

fn branches(count: usize) -> Vec<String> {
    (0..count)
        .map(|n| format!("refs/heads/many-{n:03}"))
        .collect()
}

/// Whether the highlighted row is drawn in the rows' view.
fn highlighted_in_view(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> bool {
    draw(cx);
    let line = highlighted(workbench, cx).expect("a highlighted row");
    let shown = lines(workbench, cx);
    let row = shown.iter().rposition(|l| *l == line).unwrap();
    let search = cx.debug_bounds("git-branches-search").unwrap();
    let menu = cx.debug_bounds("git-branches-menu").unwrap();
    cx.debug_bounds(format!("git-branches-row:{row}").leak())
        .is_some_and(|row| row.top() >= search.bottom() && row.bottom() <= menu.bottom())
}

/// Moves the highlight down to `line`.
fn down_until(workbench: &Entity<Workbench>, line: &str, cx: &mut VisualTestContext) {
    for _ in 0..lines(workbench, cx).len() {
        if highlighted(workbench, cx).as_deref() == Some(line) {
            return;
        }
        keys("down", cx);
    }
    panic!("{line} isn't reached");
}

#[gpui::test]
fn a_menu_of_hundreds_of_branches_draws_only_the_rows_in_view(cx: &mut TestAppContext) {
    let fixture = fixture();
    let work = &fixture.work;
    pack(work, branches(400));
    let (workbench, cx) = open(cx, work);
    open_menu(&workbench, cx);

    let shown = lines(&workbench, cx);
    for n in 0..400 {
        let name = format!("  many-{n:03}");
        assert!(shown.iter().any(|line| line.starts_with(&name)), "{name}");
    }
    assert!(cx.debug_bounds("git-branches-row:0").is_some());
    let last = shown.len() - 1;
    for row in [last, last / 2] {
        let selector = format!("git-branches-row:{row}").leak();
        assert_eq!(cx.debug_bounds(selector), None);
    }

    keys("up", cx);
    assert_eq!(highlighted(&workbench, cx).as_ref(), shown.last());
    draw(cx);
    let selector = format!("git-branches-row:{last}").leak();
    assert!(cx.debug_bounds(selector).is_some());
}

#[gpui::test]
fn unfolding_a_short_list_into_a_long_one_keeps_the_title_in_view(cx: &mut TestAppContext) {
    let fixture = fixture();
    let work = &fixture.work;
    let mut refs = branches(6);
    refs.extend((0..60).map(|n| format!("refs/tags/t-{n:02}")));
    pack(work, refs);
    let (workbench, cx) = open(cx, work);
    open_menu(&workbench, cx);

    down_until(&workbench, "# Tags", cx);
    keys("left", cx);
    assert!(lines(&workbench, cx).len() <= 40, "a short list");
    assert!(highlighted_in_view(&workbench, cx));
    keys("right", cx);
    assert!(lines(&workbench, cx).len() > 40, "a long list");
    assert!(highlighted_in_view(&workbench, cx));
}

#[gpui::test]
fn clearing_the_search_scrolls_to_a_first_tag_far_down(cx: &mut TestAppContext) {
    let fixture = fixture();
    let work = &fixture.work;
    let mut refs: Vec<String> = (0..20)
        .map(|n| format!("refs/remotes/r{n:02}/topic"))
        .collect();
    refs.extend((0..40).map(|n| format!("refs/tags/t-{n:02}")));
    pack(work, refs);
    let (workbench, cx) = open(cx, work);
    open_menu(&workbench, cx);

    // Every group before Tags, folded.
    for title in ["# Recent", "# Local", "## origin"] {
        down_until(&workbench, title, cx);
        keys("left", cx);
    }
    for n in 0..20 {
        down_until(&workbench, &format!("## r{n:02}"), cx);
        keys("left", cx);
    }
    keys("z", cx);
    keys("backspace", cx);
    assert!(lines(&workbench, cx).len() > 40, "a long list");
    let line = highlighted(&workbench, cx).unwrap();
    assert!(line.contains("t-"), "{line}");
    assert!(highlighted_in_view(&workbench, cx));
}

#[gpui::test]
fn wheeling_a_branchs_row_out_of_view_closes_its_actions(cx: &mut TestAppContext) {
    let fixture = fixture();
    let work = &fixture.work;
    pack(work, branches(100));
    let (workbench, cx) = open(cx, work);
    open_menu(&workbench, cx);

    down_until(&workbench, "# Local", cx);
    keys("down right", cx);
    assert!(actions(&workbench, cx).is_some());
    let rows = cx.debug_bounds("git-branches-menu").unwrap().center();
    let wheel = |y: f32, cx: &mut VisualTestContext| {
        cx.simulate_event(ScrollWheelEvent {
            position: rows,
            delta: ScrollDelta::Pixels(point(px(0.), px(y))),
            ..Default::default()
        });
        draw(cx);
    };
    // A little, with the row still in view.
    wheel(-20., cx);
    assert!(actions(&workbench, cx).is_some());
    wheel(-1000., cx);
    assert_eq!(actions(&workbench, cx), None);
}
