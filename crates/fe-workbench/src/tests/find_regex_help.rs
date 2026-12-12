//! The find bar's regex help (find_regex_help.rs): Explain lists the
//! pattern's parts, an invalid pattern's error points at where it is, and
//! with the replace row shown the current match's replacement is previewed
//! with its groups.

use std::ops::Range;

use fe_gpui::EditorView;
use gpui::{
    Bounds, Focusable as _, Keystroke, Modifiers, Pixels, Role, ScrollDelta, ScrollWheelEvent,
    TestAppContext, VisualTestContext, point, px, size,
};

use super::find_bar::{
    draw, editor, focus, input_focused, label, opened, pane, run, select, selection,
};
use crate::{
    Pane,
    find_bar::regex_help::{Help, Preview},
};

fn drawn(selector: &'static str, cx: &mut VisualTestContext) -> bool {
    cx.debug_bounds(selector).is_some()
}

fn click(selector: &'static str, cx: &mut VisualTestContext) {
    let at = (cx.debug_bounds(selector))
        .unwrap_or_else(|| panic!("{selector} is drawn"))
        .center();
    cx.simulate_click(at, Modifiers::none());
    draw(cx);
}

fn help(pane: &gpui::Entity<Pane>, cx: &mut VisualTestContext) -> Option<Help> {
    pane.read_with(cx, |pane, cx| pane.find_bar().unwrap().regex_help(cx))
}

/// The preview once its lookup has landed, and the pane drawn with it.
fn preview(pane: &gpui::Entity<Pane>, cx: &mut VisualTestContext) -> Option<Preview> {
    draw(cx);
    preview_now(pane, cx)
}

/// The preview as it is, its lookup landed or not.
fn preview_now(pane: &gpui::Entity<Pane>, cx: &mut VisualTestContext) -> Option<Preview> {
    pane.read_with(cx, |pane, cx| {
        let editor = pane.active_editor();
        pane.find_bar().unwrap().replace_preview(editor, cx)
    })
}

/// How many times the preview's match has been looked up.
fn previews(pane: &gpui::Entity<Pane>, cx: &mut VisualTestContext) -> usize {
    pane.read_with(cx, |pane, _| pane.find_bar().unwrap().previews())
}

/// Whether the preview's lookup is running.
fn looking_up(pane: &gpui::Entity<Pane>, cx: &mut VisualTestContext) -> bool {
    pane.read_with(cx, |pane, _| pane.find_bar().unwrap().looking_up())
}

/// Selects `range` in `editor` and draws, running none of the work
/// waiting, so a lookup the draw starts hasn't landed after it. (A test
/// window is drawn at the end of the update that changed it.)
fn select_only(editor: &gpui::Entity<EditorView>, range: Range<usize>, cx: &mut VisualTestContext) {
    editor.update(cx, |editor, cx| editor.select_and_reveal(range, cx));
}

/// Types `key` where focus is, as [`select_only`] selects.
fn type_only(key: &str, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        window.dispatch_keystroke(Keystroke::parse(key).unwrap(), cx);
    });
}

/// Whether the preview shows as pending: its line held, with nothing of a
/// match in it.
fn pending(preview: Option<Preview>) -> bool {
    preview.is_some_and(|preview| {
        preview.pending && preview.groups.is_empty() && preview.replaced == "Finding the match…"
    })
}

fn bounds(selector: &'static str, cx: &mut VisualTestContext) -> Bounds<Pixels> {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
}

/// Whether `inner` lies across within `outer`'s left and right.
fn across_inside(inner: Bounds<Pixels>, outer: Bounds<Pixels>) -> bool {
    inner.left() >= outer.left() && inner.right() <= outer.right()
}

/// The accessibility nodes drawn with `role`, by name.
fn named(role: Role, cx: &mut VisualTestContext) -> Vec<String> {
    cx.update(|_, cx| fe_ui::clear_nodes(cx));
    draw(cx);
    let nodes = cx.update(|window, cx| fe_ui::nodes(window, cx));
    (nodes.into_iter())
        .filter(|node| node.role == role)
        .map(|node| node.label.to_string())
        .collect()
}

/// Focuses the query input, or with `replace` the replace input.
fn focus_input(pane: &gpui::Entity<Pane>, replace: bool, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        let bar = pane.read(cx).find_bar().unwrap();
        let input = match replace {
            true => bar.replace_input(),
            false => bar.input(),
        };
        window.focus(&input.focus_handle(cx), cx);
    });
    draw(cx);
}

/// Clears the focused input and types `text` there.
fn retype(text: &str, cx: &mut VisualTestContext) {
    run("text_input.clear", cx);
    cx.simulate_input(text);
    draw(cx);
}

#[gpui::test]
fn explain_lists_the_parts_and_an_error_is_pointed_at(cx: &mut TestAppContext) {
    let (_dir, workbench, cx) = opened(cx, &[("a.txt", "2024-12\n2025-01\n")]);
    let pane = pane(&workbench, cx);
    run("find.show", cx);
    retype(r"(\d{4})-(\d\d)", cx);
    // Regex off: no Explain, no help.
    assert!(!drawn("find-explain", cx));
    assert_eq!(help(&pane, cx), None);

    run("find.toggle_regex", cx);
    assert!(drawn("find-explain", cx), "Explain is in the field");
    assert!(
        cx.debug_bounds("find-explain").unwrap().left()
            >= cx.debug_bounds("find-toggle:2").unwrap().right(),
        "after Regex"
    );
    assert_eq!(help(&pane, cx), None, "Explain is off");
    assert!(!drawn("find-explain-row", cx));

    click("find-explain", cx);
    assert!(input_focused(&pane, cx), "the toggle keeps focus");
    let Some(Help::Parts { parts, rules, .. }) = help(&pane, cx) else {
        panic!("the parts: {:?}", help(&pane, cx));
    };
    let sentences: Vec<_> = (parts.iter())
        .map(|part| (part.depth, part.text.as_str()))
        .collect();
    assert_eq!(
        sentences,
        [
            (0, "group 1:"),
            (1, "a digit, exactly 4 times"),
            (0, "the text `-`"),
            (0, "group 2:"),
            (1, "a digit"),
            (1, "a digit"),
        ]
    );
    assert_eq!(rules[1], "Case is ignored.");
    // A row each, under the find row, indented by depth.
    for ix in 0..6 {
        let row: &'static str = format!("find-explain-part:{ix}").leak();
        assert!(drawn(row, cx), "{row}");
    }
    let (header, inside) = (
        cx.debug_bounds("find-explain-part:0").unwrap(),
        cx.debug_bounds("find-explain-part:1").unwrap(),
    );
    assert!(header.top() >= cx.debug_bounds("find-field").unwrap().bottom());
    assert!(inside.top() >= header.bottom());
    assert_eq!(
        named(Role::ListItem, cx),
        [
            r"(\d{4}): group 1:",
            r"\d{4}: a digit, exactly 4 times",
            "-: the text `-`",
            r"(\d\d): group 2:",
            r"\d: a digit",
            r"\d: a digit",
        ]
    );
    assert!(named(Role::List, cx).contains(&"Explain Pattern".to_owned()));

    // It follows the query.
    retype("(ab", cx);
    assert_eq!(
        help(&pane, cx),
        Some(Help::Error {
            pattern: "(ab".into(),
            message: "unclosed group".into(),
            span: Some(0..1),
        })
    );
    assert!(drawn("find-regex-error-span", cx));
    assert!(!drawn("find-explain-row", cx));
    let (count, error) = label(&pane, cx).unwrap();
    assert!(error && count.starts_with("invalid regex: "), "{count}");

    // The error shows with Explain off too; Explain's state is kept.
    click("find-explain", cx);
    assert!(drawn("find-regex-error-span", cx));
    run("find.close", cx);
    run("find.show", cx);
    let explains = |cx: &mut VisualTestContext| {
        pane.read_with(cx, |pane, _| pane.find_bar().unwrap().explains())
    };
    assert!(!explains(cx));
    click("find-explain", cx);
    run("find.close", cx);
    run("find.show", cx);
    assert!(explains(cx), "kept as the options are");

    // Regex off: Explain and the error go.
    run("find.toggle_regex", cx);
    assert!(!drawn("find-explain", cx));
    assert!(!drawn("find-regex-error", cx));
    assert_eq!(help(&pane, cx), None);
}

#[gpui::test]
fn the_preview_shows_the_current_match_and_its_groups(cx: &mut TestAppContext) {
    let (_dir, workbench, cx) = opened(cx, &[("a.txt", "2024-12\n2025-01\n")]);
    let pane = pane(&workbench, cx);
    let editor = editor(&pane, cx);
    run("find.show_replace", cx);
    retype("$2/$1", cx);
    run("find.toggle_regex", cx);
    focus_input(&pane, false, cx);
    retype(r"(\d{4})-(\d\d)", cx);
    assert_eq!(selection(&editor, cx), 0..7);

    assert_eq!(
        preview(&pane, cx),
        Some(Preview {
            replaced: "2024-12 → 12/2024".into(),
            groups: vec![r#"$1 = "2024""#.into(), r#"$2 = "12""#.into()],
            missing: vec![],
            pending: false,
        })
    );
    let shown = cx.debug_bounds("find-replace-preview").expect("drawn");
    assert!(shown.top() >= cx.debug_bounds("find-replace-field").unwrap().bottom());
    assert!(
        named(Role::Label, cx).contains(&r#"2024-12 → 12/2024  $1 = "2024"  $2 = "12""#.to_owned())
    );

    // Drawing it again searches nothing; a change searches again.
    let searched = previews(&pane, cx);
    for _ in 0..3 {
        cx.update(|window, _| window.refresh());
        draw(cx);
    }
    assert_eq!(
        previews(&pane, cx),
        searched,
        "unchanged, it isn't searched"
    );

    // A group the pattern lacks is flagged.
    focus_input(&pane, true, cx);
    cx.simulate_input(" $3");
    draw(cx);
    let missing = preview(&pane, cx).unwrap().missing;
    assert_eq!(missing, ["$3: the pattern has no group 3"]);
    assert_eq!(
        previews(&pane, cx),
        searched,
        "the replacement is expanded from the groups found"
    );
    assert!(drawn("find-replace-preview-missing:0", cx));
    assert_eq!(
        preview(&pane, cx).unwrap().replaced,
        "2024-12 → 12/2024 ",
        "it expands to nothing"
    );

    // Find Next moves it to the next match.
    run("find.next", cx);
    assert_eq!(selection(&editor, cx), 8..15);
    let moved = preview(&pane, cx).unwrap();
    assert_eq!(moved.replaced, "2025-01 → 01/2025 ");
    assert_eq!(moved.groups, [r#"$1 = "2025""#, r#"$2 = "01""#]);

    // The replace row hidden: no preview.
    run("find.toggle_replace", cx);
    assert_eq!(preview(&pane, cx), None);
    run("find.toggle_replace", cx);
    assert!(drawn("find-replace-preview", cx));

    // Regex off: no preview.
    run("find.toggle_regex", cx);
    assert_eq!(preview(&pane, cx), None);
    assert!(!drawn("find-replace-preview", cx));
}

#[gpui::test]
fn a_narrow_bar_keeps_warnings_and_the_error_in_view(cx: &mut TestAppContext) {
    let (_dir, workbench, cx) = opened(cx, &[("a.txt", "2024-12-31 and more\n")]);
    let pane = pane(&workbench, cx);
    cx.simulate_resize(size(px(640.), px(600.)));
    draw(cx);
    run("find.show_replace", cx);
    retype("$3.$2.$1 $7 $8", cx);
    run("find.toggle_regex", cx);
    focus_input(&pane, false, cx);
    retype(r"(\d{4})-(\d\d)-(\d\d) and more", cx);
    assert_eq!(preview(&pane, cx).unwrap().missing.len(), 2);

    // The pieces wrap: each warning shows whole within the row, on a
    // line under the first.
    let row = bounds("find-replace-preview", cx);
    let first = bounds("find-replace-preview-missing:0", cx);
    for selector in [
        "find-replace-preview-missing:0",
        "find-replace-preview-missing:1",
    ] {
        let warning = bounds(selector, cx);
        assert!(
            across_inside(warning, row),
            "{selector} {warning:?} in {row:?}"
        );
        assert!(warning.bottom() <= row.bottom());
    }
    assert!(first.top() > row.top(), "wrapped onto a later line");

    // A long pattern's error near its end still shows its span.
    retype(&format!("{}(b", "a".repeat(80)), cx);
    let error = bounds("find-regex-error", cx);
    let span = bounds("find-regex-error-span", cx);
    assert!(across_inside(span, error), "{span:?} in {error:?}");
    assert!(span.top() >= bounds("find-regex-error-code", cx).top());
}

#[gpui::test]
fn a_long_part_scrolls_its_sentence_into_view(cx: &mut TestAppContext) {
    let (_dir, workbench, cx) = opened(cx, &[("a.txt", "x\n")]);
    let pane = pane(&workbench, cx);
    cx.simulate_resize(size(px(640.), px(600.)));
    draw(cx);
    run("find.show", cx);
    run("find.toggle_regex", cx);
    click("find-explain", cx);
    retype(&format!(r"{}\d", "x".repeat(120)), cx);
    let Some(Help::Parts { parts, .. }) = help(&pane, cx) else {
        panic!("the parts: {:?}", help(&pane, cx));
    };
    assert_eq!(parts[1].text, "a digit");

    // The long part's row is as wide as its source and sentence, wider
    // than the list, whose clip hides the sentence.
    let list = bounds("find-explain-list", cx);
    let sentence = bounds("find-explain-sentence:0", cx);
    assert!(sentence.left() > list.right(), "{sentence:?} past {list:?}");

    // Scrolled across to the end, its end shows: it holds the long text
    // too, so it's wider than the list itself.
    for _ in 0..20 {
        cx.simulate_event(ScrollWheelEvent {
            position: list.center(),
            delta: ScrollDelta::Pixels(point(px(-200.), px(0.))),
            ..Default::default()
        });
        draw(cx);
    }
    let sentence = bounds("find-explain-sentence:0", cx);
    assert!(
        sentence.right() > list.left() && sentence.right() <= list.right(),
        "{sentence:?} ends in {list:?}"
    );
}

#[gpui::test]
fn typing_a_replacement_for_a_late_match_searches_nothing(cx: &mut TestAppContext) {
    // A long row of matches, the current one its last.
    let row = "a1 ".repeat(2_000);
    let (_dir, workbench, cx) = opened(cx, &[("a.txt", &format!("{row}\n"))]);
    let pane = pane(&workbench, cx);
    let editor = editor(&pane, cx);
    run("find.show_replace", cx);
    run("find.toggle_regex", cx);
    focus_input(&pane, false, cx);
    retype(r"a(\d)", cx);
    let last = row.len() - 3..row.len() - 1;
    select(&editor, last.clone(), cx);
    assert_eq!(selection(&editor, cx), last);
    focus_input(&pane, true, cx);
    let searched = previews(&pane, cx);
    assert_eq!(preview(&pane, cx).unwrap().replaced, "a1 → ");

    // Each keystroke redraws the preview from the groups found.
    for (typed, replaced) in [("x", "a1 → x"), ("$", "a1 → x$"), ("1", "a1 → x1")] {
        cx.simulate_input(typed);
        draw(cx);
        assert_eq!(preview(&pane, cx).unwrap().replaced, replaced);
    }
    run("find.toggle_preserve_case", cx);
    assert_eq!(
        previews(&pane, cx),
        searched,
        "typing searched the row again"
    );

    // Another match searches again.
    select(&editor, 0..2, cx);
    assert_eq!(preview(&pane, cx).unwrap().replaced, "a1 → x1");
    assert_eq!(previews(&pane, cx), searched + 1);
}

#[gpui::test]
fn a_late_match_is_looked_up_off_the_draw(cx: &mut TestAppContext) {
    // A long row of matches, the last one different.
    let row = format!("{}a2 ", "a1 ".repeat(2_000));
    let (_dir, workbench, cx) = opened(cx, &[("a.txt", &format!("{row}\n"))]);
    let pane = pane(&workbench, cx);
    let editor = editor(&pane, cx);
    run("find.show_replace", cx);
    run("find.toggle_regex", cx);
    focus_input(&pane, false, cx);
    retype(r"a(\d)", cx);
    // Off any match: no preview.
    select(&editor, 1..2, cx);
    assert_eq!(preview(&pane, cx), None);

    // Onto the last match: the draw only starts the lookup, and there's
    // no preview until it lands.
    let looked_up = previews(&pane, cx);
    let last = row.len() - 3..row.len() - 1;
    select_only(&editor, last, cx);
    assert_eq!(previews(&pane, cx), looked_up + 1);
    assert!(looking_up(&pane, cx), "it runs after the draw");
    assert_eq!(preview_now(&pane, cx), None);
    assert_eq!(preview(&pane, cx).unwrap().groups, [r#"$1 = "2""#]);
    assert!(!looking_up(&pane, cx));
    assert!(drawn("find-replace-preview", cx));

    // Another match: until its lookup lands the line is pending, holding
    // its place, never with the last match's groups. One changed again
    // before it lands is stopped.
    select_only(&editor, 2..4, cx);
    assert!(looking_up(&pane, cx));
    assert!(pending(preview_now(&pane, cx)));
    select_only(&editor, 0..2, cx);
    assert!(pending(preview_now(&pane, cx)));
    assert_eq!(previews(&pane, cx), looked_up + 3);
    assert_eq!(preview(&pane, cx).unwrap().groups, [r#"$1 = "1""#]);
    assert_eq!(previews(&pane, cx), looked_up + 3, "a landed one is kept");

    // An edit: pending until it lands, then none, the caret on no match.
    focus(&editor, cx);
    type_only("x", cx);
    assert!(looking_up(&pane, cx));
    assert!(pending(preview_now(&pane, cx)));
    assert_eq!(preview(&pane, cx), None);

    // A change to the query: pending until it lands, then its groups.
    select(&editor, 2..4, cx);
    assert_eq!(preview(&pane, cx).unwrap().groups, [r#"$1 = "1""#]);
    focus_input(&pane, false, cx);
    type_only("?", cx);
    assert!(looking_up(&pane, cx));
    assert!(pending(preview_now(&pane, cx)));
    let landed = preview(&pane, cx).unwrap();
    assert!(!landed.pending);
    assert_eq!(landed.groups, [r#"$1 = "1""#]);

    // A new query looks it up again (each valid pattern on the way does).
    focus_input(&pane, false, cx);
    retype(r"(a)(\d)", cx);
    assert_eq!(selection(&editor, cx), 2..4, "the first match, after the x");
    assert_eq!(
        preview(&pane, cx).unwrap().groups,
        [r#"$1 = "a""#, r#"$2 = "1""#]
    );
    assert!(previews(&pane, cx) > looked_up + 3, "looked up again");
}
