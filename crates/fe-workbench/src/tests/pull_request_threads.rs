//! A pull request's review threads in its multi-file diff
//! (`commit_diff.rs`, `commit_diff_view.rs`): each under the row it's on,
//! on its side, resolved ones collapsed, outdated and file-level ones
//! under the file's header. The model is a range's, as a pull request's
//! is, over a repository built with the `git` CLI in a temporary
//! directory, its threads made here as fe-forge reads them.

use std::{path::Path, sync::Arc};

use fe_forge::{ReviewComment, ReviewThread, Side, Subject};
use fe_git::Repo;
use gpui::{
    AppContext as _, Entity, Modifiers, ScrollDelta, ScrollWheelEvent, TestAppContext,
    VisualTestContext, WeakEntity, point, px, size,
};

use super::{committed_repo, draw, git};
use crate::{
    git::GitTrust,
    workbench::git_commands::git_log::{
        commit_diff::{CommitDiff, Line, Row, Texts, wrap},
        commit_diff_view::{CommitDiffView, Drawn},
    },
};

/// a.txt's 40 lines, `line <n>`, `changed` ones `<n> changed`.
fn a_txt(changed: &[u32]) -> String {
    let line = |n| match changed.contains(&n) {
        true => format!("{n} changed\n"),
        false => format!("line {n}\n"),
    };
    (1..=40).map(line).collect()
}

/// A repository whose head changes a.txt's lines 12 and 30 and b.txt,
/// against its base: the root, and the base and head.
fn fixture() -> (tempfile::TempDir, [String; 2]) {
    let dir = committed_repo(&[("a.txt", &a_txt(&[])), ("b.txt", "b\n")]);
    let root = dir.path();
    let base = git(root, &["rev-parse", "HEAD"]);
    std::fs::write(root.join("a.txt"), a_txt(&[12, 30])).unwrap();
    std::fs::write(root.join("b.txt"), "b changed\n").unwrap();
    git(root, &["commit", "-qam", "head"]);
    let head = git(root, &["rev-parse", "HEAD"]);
    (dir, [base, head])
}

/// A body of 50 characters, five words, that wraps at 20 columns into 3
/// rows.
const FIFTY: &str = "aaaaaaaaa bbbbbbbbb ccccccccc ddddddddd eeeeeeeee!";

/// A comment by `author`, two days old.
fn comment(id: &str, author: &str, body: &str) -> ReviewComment {
    let now = crate::workbench::git_commands::commit_rows::now();
    ReviewComment {
        id: format!("c-{id}"),
        author: author.to_owned(),
        body: body.to_owned(),
        created_at: now - 2 * 24 * 60 * 60,
        url: String::new(),
    }
}

/// A thread on `path`'s line `line` of `side`, with `comments`.
fn thread(
    id: &str,
    path: &str,
    side: Side,
    line: Option<u32>,
    comments: Vec<ReviewComment>,
) -> ReviewThread {
    ReviewThread {
        id: id.to_owned(),
        path: path.to_owned(),
        side,
        line,
        start_line: None,
        original_line: line,
        outdated: false,
        resolved: false,
        subject: Subject::Line,
        comments,
    }
}

/// The threads, in this order: [`RIGHT`] (a.txt's right line 12, its
/// body [`FIFTY`]), [`LEFT`] (left line 12), [`FOLDED`] (right line 20,
/// folded away), [`SPANNING`] (right lines 27 to 30), [`RESOLVED`] (right
/// line 32, two comments), [`OUTDATED`] (no line, once line 41), [`FILE`]
/// (on the whole file), [`STALE`] (outdated, though it still has lines 4
/// to 5): 9 comments on a.txt.
fn threads() -> Vec<ReviewThread> {
    let mut spanning = thread(
        "spanning",
        "a.txt",
        Side::Right,
        Some(30),
        vec![comment("s", "dana", "These four go together.")],
    );
    spanning.start_line = Some(27);
    let mut resolved = thread(
        "resolved",
        "a.txt",
        Side::Right,
        Some(32),
        vec![
            comment("r1", "carol", "Is this right?"),
            comment("r2", "alice", "Yes."),
        ],
    );
    resolved.resolved = true;
    let mut outdated = thread(
        "outdated",
        "a.txt",
        Side::Right,
        None,
        vec![comment("o", "erin", "This moved.")],
    );
    (outdated.outdated, outdated.original_line) = (true, Some(41));
    let mut file = thread(
        "file",
        "a.txt",
        Side::Right,
        Some(1),
        vec![comment("f", "frank", "Split this file.")],
    );
    file.subject = Subject::File;
    let mut stale = thread(
        "stale",
        "a.txt",
        Side::Right,
        Some(5),
        vec![comment("x", "gina", "Old news.")],
    );
    (stale.outdated, stale.start_line) = (true, Some(4));
    vec![
        thread(
            "right",
            "a.txt",
            Side::Right,
            Some(12),
            vec![comment("1", "alice", FIFTY)],
        ),
        thread(
            "left",
            "a.txt",
            Side::Left,
            Some(12),
            vec![comment("2", "bob", "Why was this removed?")],
        ),
        thread(
            "folded",
            "a.txt",
            Side::Right,
            Some(20),
            vec![comment("3", "bob", "And here?")],
        ),
        spanning,
        resolved,
        outdated,
        file,
        stale,
    ]
}

const RIGHT: usize = 0;
const LEFT: usize = 1;
const FOLDED: usize = 2;
const SPANNING: usize = 3;
const RESOLVED: usize = 4;
const OUTDATED: usize = 5;
const FILE: usize = 6;
const STALE: usize = 7;

/// The range base..head of the repository at `root`, as a pull request's
/// diff shows it, its texts read; with `threads` set before them if
/// `early`, else after.
fn diff_of(
    root: &Path,
    [base, head]: [String; 2],
    threads: Vec<ReviewThread>,
    early: bool,
    cx: &mut TestAppContext,
) -> Entity<CommitDiff> {
    let repo = Arc::new(Repo::discover(root).unwrap().unwrap());
    let diff = cx.new(|cx| {
        let trust = Some(GitTrust::new());
        CommitDiff::range("#3 Fix".into(), "Fetching #3…".into(), trust, cx)
    });
    let set = |diff: &Entity<CommitDiff>, threads, cx: &mut TestAppContext| {
        diff.update(cx, |diff, cx| diff.set_threads(threads, cx));
    };
    if early {
        set(&diff, threads.clone(), cx);
    }
    diff.update(cx, |diff, cx| {
        diff.set_range(repo, [base, head], cx);
        diff.set_viewport(0..100, cx);
    });
    cx.run_until_parked();
    if !early {
        set(&diff, threads, cx);
    }
    diff
}

/// The model rows right after the line of a.txt's row `row` (0-based) on
/// `side`: the threads' under it.
fn under(diff: &Entity<CommitDiff>, side: Side, row: u32, cx: &TestAppContext) -> Vec<Row> {
    diff.read_with(cx, |diff, _| {
        let Texts::Read(diffed) = &diff.sections()[0].texts else {
            panic!("a.txt isn't read");
        };
        let rows = diff.rows();
        let on = |line: &Line| match (line, side) {
            (Line::Same { left, .. } | Line::Removed(left), Side::Left) => *left == row,
            (Line::Same { right, .. } | Line::Added(right), Side::Right) => *right == row,
            _ => false,
        };
        let at = (rows.iter())
            .position(|at| matches!(*at, Row::Line(0, line) if on(&diffed.lines[line])))
            .unwrap_or_else(|| panic!("{side:?} row {row} isn't laid out"));
        let after = rows[at + 1..].iter().take_while(|at| at.thread().is_some());
        after.copied().collect()
    })
}

/// Thread `thread`'s rows in section 0, with `lines` rows of text for its
/// one comment.
fn one_comment(thread: usize, lines: usize) -> Vec<Row> {
    let body = (0..lines).map(|line| Row::ThreadLine(0, thread, 0, line));
    std::iter::once(Row::ThreadHeader(0, thread))
        .chain(body)
        .collect()
}

/// `text` without Fluent's isolation marks.
fn plain(text: &str) -> String {
    text.replace(['\u{2068}', '\u{2069}'], "")
}

/// The text of model row `row`.
fn text_of(diff: &Entity<CommitDiff>, row: Row, cx: &TestAppContext) -> String {
    diff.read_with(cx, |diff, _| {
        let ix = (diff.rows().iter()).position(|at| *at == row);
        plain(&diff.row_text(ix.expect("the row is laid out")).unwrap())
    })
}

/// Section 0's rows from its header up to its first line's.
fn head_rows(diff: &Entity<CommitDiff>, cx: &TestAppContext) -> Vec<Row> {
    diff.read_with(cx, |diff, _| {
        let rows = diff.rows().iter();
        let rows = rows.take_while(|row| !matches!(row, Row::Line(..)));
        rows.copied().collect()
    })
}

#[gpui::test]
fn threads_sit_under_their_rows_on_their_side(cx: &mut TestAppContext) {
    let (dir, revs) = fixture();
    let diff = diff_of(dir.path(), revs, threads(), true, cx);

    // Right row 12, an added row: its header, then its text's one row at
    // 80 columns.
    assert_eq!(under(&diff, Side::Right, 11, cx), one_comment(RIGHT, 1));
    assert_eq!(
        text_of(&diff, Row::ThreadLine(0, RIGHT, 0, 0), cx),
        FIFTY,
        "the text is plain, as written"
    );
    let header = text_of(&diff, Row::ThreadHeader(0, RIGHT), cx);
    assert_eq!(header, "alice · 2 days ago");
    // Left row 12, a removed row.
    assert_eq!(under(&diff, Side::Left, 11, cx), one_comment(LEFT, 1));
    // A thread on lines 27 to 30 under its last, 30, and not under 27.
    assert_eq!(under(&diff, Side::Right, 29, cx), one_comment(SPANNING, 1));
    assert_eq!(under(&diff, Side::Right, 26, cx), []);
    let spanned = diff.read_with(cx, |diff, _| {
        (0..40)
            .filter(|&row| diff.spanned(0, Side::Right, row))
            .collect::<Vec<_>>()
    });
    assert_eq!(
        spanned,
        [26, 27, 28, 29],
        "rows 27 to 30, not the stale 4 to 5"
    );
    // Each laid out on its side.
    diff.read_with(cx, |diff, _| {
        assert_eq!(diff.thread_side(RIGHT), Some(Side::Right));
        assert_eq!(diff.thread_side(LEFT), Some(Side::Left));
        assert_eq!(diff.thread_side(OUTDATED), None);
        assert_eq!(
            diff.thread_side(STALE),
            None,
            "outdated, though it has a line"
        );
    });
}

#[gpui::test]
fn a_thread_in_a_folded_run_unfolds_it(cx: &mut TestAppContext) {
    let (dir, revs) = fixture();
    // Without threads, right row 20 is folded away.
    let bare = diff_of(dir.path(), revs.clone(), Vec::new(), true, cx);
    let folded = bare.read_with(cx, |diff, _| {
        let Texts::Read(diffed) = &diff.sections()[0].texts else {
            panic!("a.txt isn't read");
        };
        (diffed.lines.iter())
            .any(|line| matches!(line, Line::Hidden { right, .. } if right.contains(&19)))
    });
    assert!(folded);

    // Threads read before the texts, and after them.
    for early in [true, false] {
        let diff = diff_of(dir.path(), revs.clone(), threads(), early, cx);
        assert_eq!(under(&diff, Side::Right, 19, cx), one_comment(FOLDED, 1));
        // The rows around it show; the rest of the run stays folded.
        let hidden: Vec<_> = diff.read_with(cx, |diff, _| {
            let Texts::Read(diffed) = &diff.sections()[0].texts else {
                panic!("a.txt isn't read");
            };
            (diffed.lines.iter())
                .filter_map(|line| match line {
                    Line::Hidden { right, .. } => Some(right.clone()),
                    _ => None,
                })
                .collect()
        });
        assert_eq!(hidden, [0..8, 15..16, 23..26, 33..40], "early: {early}");
    }
}

#[gpui::test]
fn a_resolved_thread_is_one_row_until_expanded_and_stays_so_through_reload(
    cx: &mut TestAppContext,
) {
    let (dir, revs) = fixture();
    let diff = diff_of(dir.path(), revs, threads(), true, cx);
    assert_eq!(
        under(&diff, Side::Right, 31, cx),
        [Row::ThreadHeader(0, RESOLVED)]
    );
    let collapsed = text_of(&diff, Row::ThreadHeader(0, RESOLVED), cx);
    assert_eq!(collapsed, "Resolved · carol: Is this right?…");

    diff.update(cx, |diff, cx| diff.toggle_thread(RESOLVED, cx));
    let expanded = [
        Row::ThreadHeader(0, RESOLVED),
        Row::ThreadLine(0, RESOLVED, 0, 0),
        Row::ThreadAuthor(0, RESOLVED, 1),
        Row::ThreadLine(0, RESOLVED, 1, 0),
    ];
    assert_eq!(under(&diff, Side::Right, 31, cx), expanded);
    let header = text_of(&diff, Row::ThreadHeader(0, RESOLVED), cx);
    assert_eq!(header, "carol · 2 days ago · Resolved · 1 reply");
    let reply = text_of(&diff, Row::ThreadAuthor(0, RESOLVED, 1), cx);
    assert_eq!(reply, "alice · 2 days ago");

    // Read again, and its threads read again: still expanded.
    diff.update(cx, |diff, cx| diff.reload(cx));
    cx.run_until_parked();
    diff.update(cx, |diff, cx| diff.set_threads(threads(), cx));
    assert_eq!(under(&diff, Side::Right, 31, cx), expanded);

    diff.update(cx, |diff, cx| diff.toggle_thread(RESOLVED, cx));
    assert_eq!(
        under(&diff, Side::Right, 31, cx),
        [Row::ThreadHeader(0, RESOLVED)]
    );
    // An open thread doesn't collapse.
    diff.update(cx, |diff, cx| diff.toggle_thread(RIGHT, cx));
    assert_eq!(under(&diff, Side::Right, 11, cx), one_comment(RIGHT, 1));
}

#[gpui::test]
fn outdated_and_file_threads_are_one_row_under_the_header(cx: &mut TestAppContext) {
    let (dir, revs) = fixture();
    let diff = diff_of(dir.path(), revs, threads(), true, cx);
    assert_eq!(
        head_rows(&diff, cx),
        [Row::Header(0), Row::Outdated(0)],
        "one row, and nowhere else"
    );
    let rows = diff.read_with(cx, |diff, _| diff.rows().to_vec());
    for thread in [OUTDATED, FILE, STALE] {
        assert!(!rows.iter().any(|row| row.thread() == Some(thread)));
    }
    let row = text_of(&diff, Row::Outdated(0), cx);
    assert_eq!(row, "2 outdated comments · 1 comment on this file");

    diff.update(cx, |diff, cx| diff.toggle_outdated(0, cx));
    let mut expanded = vec![Row::Header(0), Row::Outdated(0)];
    expanded.extend(one_comment(OUTDATED, 1));
    expanded.extend(one_comment(FILE, 1));
    expanded.extend(one_comment(STALE, 1));
    assert_eq!(head_rows(&diff, cx), expanded);
    let header = text_of(&diff, Row::ThreadHeader(0, OUTDATED), cx);
    assert_eq!(header, "erin · 2 days ago · was line 41");
    let header = text_of(&diff, Row::ThreadHeader(0, FILE), cx);
    assert_eq!(header, "frank · 2 days ago");
    let header = text_of(&diff, Row::ThreadHeader(0, STALE), cx);
    assert_eq!(header, "gina · 2 days ago · was line 5");

    diff.update(cx, |diff, cx| diff.toggle_outdated(0, cx));
    assert_eq!(head_rows(&diff, cx), [Row::Header(0), Row::Outdated(0)]);
}

#[gpui::test]
fn comments_wrap_at_the_columns_given(cx: &mut TestAppContext) {
    let (dir, revs) = fixture();
    let diff = diff_of(dir.path(), revs, threads(), true, cx);
    assert_eq!(under(&diff, Side::Right, 11, cx), one_comment(RIGHT, 1));
    diff.update(cx, |diff, cx| diff.set_wrap_columns(20, cx));
    assert_eq!(under(&diff, Side::Right, 11, cx), one_comment(RIGHT, 3));
    let lines: Vec<_> = (0..3)
        .map(|line| text_of(&diff, Row::ThreadLine(0, RIGHT, 0, line), cx))
        .collect();
    assert_eq!(
        lines,
        ["aaaaaaaaa bbbbbbbbb", "ccccccccc ddddddddd", "eeeeeeeee!"]
    );
}

#[test]
fn wrapping_keeps_a_comments_spacing() {
    // Indented code keeps its indent and spacing; a tab is four spaces;
    // blank lines at the ends go.
    let body = "\n  \nTry:\n\n    let x  =  1;\n\tfoo()  \n\n";
    assert_eq!(
        wrap(body, 80),
        ["Try:", "", "    let x  =  1;", "    foo()"]
    );
    // A break drops the spaces it's at, and nothing else.
    assert_eq!(wrap("ab  cd   ef", 6), ["ab  cd", "ef"]);
    assert_eq!(wrap("  abcdefgh", 4), ["  ab", "cdef", "gh"]);
}

#[gpui::test]
fn the_header_counts_its_files_comments(cx: &mut TestAppContext) {
    let (dir, revs) = fixture();
    let diff = diff_of(dir.path(), revs, threads(), true, cx);
    let counts = diff.read_with(cx, |diff, _| [diff.comment_count(0), diff.comment_count(1)]);
    assert_eq!(counts, [9, 0], "a.txt's 9 comments, none on b.txt");
}

/// The view of `diff` in a window, drawn.
fn view_of(
    diff: Entity<CommitDiff>,
    cx: &mut TestAppContext,
) -> (Entity<CommitDiffView>, &mut VisualTestContext) {
    cx.update(fe_gpui::init);
    let (view, cx) =
        cx.add_window_view(move |_, cx| CommitDiffView::new(WeakEntity::new_invalid(), diff, cx));
    for _ in 0..3 {
        draw(cx);
    }
    (view, cx)
}

/// The rows drawn last, by index.
fn drawn(view: &Entity<CommitDiffView>, cx: &mut VisualTestContext) -> Vec<(usize, Drawn)> {
    let seen = view.read_with(cx, |view, _| view.seen());
    let seen = seen.borrow();
    (seen.rows.iter())
        .map(|(ix, row)| (*ix, row.clone()))
        .collect()
}

/// The view row of the thread row drawn with text starting `start`, and
/// its side.
fn thread_row(
    view: &Entity<CommitDiffView>,
    start: &str,
    cx: &mut VisualTestContext,
) -> Option<(usize, Option<usize>)> {
    drawn(view, cx).into_iter().find_map(|(ix, row)| match row {
        Drawn::Thread(side, text) if plain(&text).starts_with(start) => Some((ix, side)),
        _ => None,
    })
}

#[gpui::test]
fn the_view_draws_threads_on_their_side_and_a_click_expands(cx: &mut TestAppContext) {
    let (dir, revs) = fixture();
    let diff = diff_of(dir.path(), revs, threads(), true, cx);
    let (view, cx) = view_of(diff, cx);

    // On their sides, under the pair of rows 12: the left side's thread,
    // its header and its line, then the right side's.
    let rows = drawn(&view, cx);
    let pair = rows.iter().find_map(|(ix, row)| match row {
        Drawn::Pair([Some(left), Some(right)]) if (left.number, right.number) == (12, 12) => {
            Some(*ix)
        }
        _ => None,
    });
    let pair = pair.expect("rows 12 are drawn");
    assert_eq!(thread_row(&view, "bob · ", cx), Some((pair + 1, Some(0))));
    assert_eq!(thread_row(&view, "Why was", cx), Some((pair + 2, Some(0))));
    assert_eq!(thread_row(&view, "alice · ", cx), Some((pair + 3, Some(1))));
    let seen = view.read_with(cx, |view, _| view.seen());
    assert_eq!(seen.borrow().comments.get(&0), Some(&9), "a.txt's badge");
    assert_eq!(seen.borrow().comments.get(&1), None, "b.txt has none");

    // A click on the resolved thread expands it, and again collapses it.
    let (resolved, _) = thread_row(&view, "Resolved · carol", cx).expect("drawn");
    let click = |cx: &mut VisualTestContext| {
        let selector = format!("commit-diff-thread:{resolved}");
        let at = cx.debug_bounds(selector.leak()).expect("the row is drawn");
        cx.simulate_click(at.center(), Modifiers::none());
        draw(cx);
    };
    click(cx);
    assert_eq!(thread_row(&view, "Resolved · carol", cx), None);
    assert!(thread_row(&view, "Yes.", cx).is_some());
    click(cx);
    assert!(thread_row(&view, "Resolved · carol", cx).is_some());

    // A click on the outdated row expands it.
    let at = cx.debug_bounds("commit-diff-outdated:0").expect("drawn");
    cx.simulate_click(at.center(), Modifiers::none());
    draw(cx);
    let (outdated, side) = thread_row(&view, "erin · ", cx).expect("expanded");
    assert_eq!(side, None, "across both sides");
    let rows = drawn(&view, cx);
    let outdated_row = rows.iter().find(|(ix, _)| *ix == outdated - 1);
    assert!(
        matches!(outdated_row, Some((_, Drawn::Outdated(_, true)))),
        "{outdated_row:?}"
    );
}

#[gpui::test]
fn threads_arriving_after_the_diff_keep_the_top_row_in_place(cx: &mut TestAppContext) {
    let (dir, revs) = fixture();
    let diff = diff_of(dir.path(), revs, Vec::new(), true, cx);
    let (view, cx) = view_of(diff.clone(), cx);
    // Too short for every row, scrolled down eight rows by hand, to the
    // rows after a.txt's first hunk.
    cx.simulate_resize(size(px(800.), px(240.)));
    draw(cx);
    scroll(&view, 8., cx);
    let before = top(&view, cx).expect("rows are drawn");
    assert!(matches!(before, Drawn::Pair(_)), "{before:?}");

    // The threads land, their rows above it: it stays at the top.
    diff.update(cx, |diff, cx| diff.set_threads(threads(), cx));
    draw(cx);
    draw(cx);
    assert_eq!(top(&view, cx), Some(before));
    assert!(view.read_with(cx, |view, _| view.viewport().start) > 8);
}

/// Scrolls the view's list by `rows` rows, down for more than 0.
fn scroll(view: &Entity<CommitDiffView>, rows: f32, cx: &mut VisualTestContext) {
    let list = view.read_with(cx, |view, _| view.list_bounds());
    cx.simulate_event(ScrollWheelEvent {
        position: list.center(),
        delta: ScrollDelta::Pixels(point(px(0.), -fe_ui::ROW_HEIGHT * rows)),
        ..ScrollWheelEvent::default()
    });
    draw(cx);
    draw(cx);
}

/// The row at the top of the view, as last drawn.
fn top(view: &Entity<CommitDiffView>, cx: &mut VisualTestContext) -> Option<Drawn> {
    // The list also draws its first row to measure it: the viewport's.
    let start = view.read_with(cx, |view, _| view.viewport().start);
    let mut rows = drawn(view, cx).into_iter();
    rows.find_map(|(ix, row)| (ix == start).then_some(row))
}

#[gpui::test]
fn a_fold_shown_by_hand_stays_shown_as_threads_split_another(cx: &mut TestAppContext) {
    let (dir, revs) = fixture();
    let diff = diff_of(dir.path(), revs, Vec::new(), true, cx);
    let (view, cx) = view_of(diff.clone(), cx);
    cx.simulate_resize(size(px(800.), px(180.)));
    draw(cx);
    // a.txt's last fold, rows 34 to 40, shown, and scrolled into.
    scroll(&view, 15., cx);
    let fold = drawn(&view, cx)
        .into_iter()
        .find_map(|(ix, row)| match row {
            Drawn::Hidden(text) if plain(&text) == "7 hidden lines" => Some(ix),
            _ => None,
        });
    let fold = fold.expect("the last fold is drawn");
    let at = cx.debug_bounds(format!("commit-diff-hidden:{fold}").leak());
    cx.simulate_click(at.expect("drawn").center(), Modifiers::none());
    draw(cx);
    scroll(&view, 4., cx);
    let before = top(&view, cx).expect("rows are drawn");
    let Drawn::Pair([Some(left), _]) = &before else {
        panic!("{before:?}");
    };
    assert!((34..=40).contains(&left.number), "in the fold: {before:?}");

    // The threads land, one splitting the fold before it: the one shown
    // stays shown, at the top.
    diff.update(cx, |diff, cx| diff.set_threads(threads(), cx));
    draw(cx);
    draw(cx);
    assert_eq!(top(&view, cx), Some(before));
}

#[gpui::test]
fn comments_fit_a_narrow_side_wide_characters_and_all(cx: &mut TestAppContext) {
    let (dir, revs) = fixture();
    let mut threads = threads();
    // Characters drawn two ems wide, as their width says.
    threads[RIGHT].comments[0].body = ["😀😀😀😀😀😀"; 8].join(" ");
    let diff = diff_of(dir.path(), revs, threads, true, cx);
    let (view, cx) = view_of(diff.clone(), cx);
    cx.simulate_resize(size(px(480.), px(900.)));
    for _ in 0..3 {
        draw(cx);
    }
    let lines = under(&diff, Side::Right, 11, cx).len() - 1;
    assert!(lines > 2, "wrapped to the narrow side: {lines} rows");
    let seen = view.read_with(cx, |view, _| view.seen());
    let seen = seen.borrow();
    let threads: Vec<usize> = (seen.rows.iter())
        .filter(|(_, row)| matches!(row, Drawn::Thread(..)))
        .map(|(ix, _)| *ix)
        .collect();
    assert!(!threads.is_empty());
    for ix in threads {
        let room = (seen.room.iter()).find(|((at, _), _)| *at == ix);
        let (_, room) = room.unwrap_or_else(|| panic!("row {ix}'s room is measured"));
        assert!(
            *room >= px(0.),
            "row {ix}'s text runs past its card by {room:?}"
        );
    }
}
