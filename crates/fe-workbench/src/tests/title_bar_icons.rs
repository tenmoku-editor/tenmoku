//! The title bar's icons (T2195): a folder before the project's name and a
//! branch before the branch's, inside their buttons; muted chevrons; and
//! ahead/behind as angled arrows, each only when non-zero, capped at `99+`,
//! in `vcs.added` and `vcs.modified`.

use gpui::{
    Bounds, Context, IntoElement, ParentElement as _, Pixels, Render, Styled as _, TestAppContext,
    VisualTestContext, Window, div, px, size,
};
use kiln::{
    core::theme::ThemeData,
    ui::{ActiveTheme as _, Icon, Theme, ThemeMode, set_themes},
};

use super::{State, Tracking, left};
use crate::{git::sync_arrow_parts, pane_toolbar::NavButtons};

const LONG: &str = "feature/a-very-long-branch-name-that-cannot-fit-in-the-widget-at-all";

/// The bar's left side for its state, as the title bar lays it out.
struct Bar(State);

impl Render for Bar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .size_full()
            .min_w_0()
            .items_center()
            .child(left(&self.0, cx))
    }
}

fn state(branch: &str, ahead: u32, behind: u32) -> State {
    State {
        nav: NavButtons::default(),
        project: "demo".into(),
        branch: Some(branch.to_owned().into()),
        tracking: Tracking::Upstream(fe_git::Upstream {
            name: format!("origin/{branch}"),
            ahead,
            behind,
        }),
        working: 0,
    }
}

fn init(cx: &mut TestAppContext) {
    cx.update(|cx| {
        fe_gpui::init(cx);
        crate::init(cx);
    });
}

/// The bar for `state` in a new window `width` wide, drawn.
fn bar(cx: &mut TestAppContext, state: State, width: f32) -> &mut VisualTestContext {
    let (_, cx) = cx.add_window_view(move |_, _| Bar(state));
    cx.simulate_resize(size(px(width), px(38.)));
    draw(cx);
    cx
}

fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

fn bounds(selector: &'static str, cx: &mut VisualTestContext) -> Bounds<Pixels> {
    cx.debug_bounds(selector).expect(selector)
}

/// Asserts `parts` are inside `widget` and left to right, each starting
/// where the one before ends or later.
fn assert_inside_and_ordered(widget: Bounds<Pixels>, parts: &[(&str, Bounds<Pixels>)]) {
    for (name, part) in parts {
        assert!(
            part.left() >= widget.left() && part.right() <= widget.right(),
            "assertion failed: {name} {part:?} inside {widget:?}"
        );
    }
    for pair in parts.windows(2) {
        let ((a, a_bounds), (b, b_bounds)) = (pair[0], pair[1]);
        assert!(
            a_bounds.right() <= b_bounds.left(),
            "assertion failed: {a} {a_bounds:?} before {b} {b_bounds:?}"
        );
    }
}

#[gpui::test]
fn a_narrow_bar_keeps_icon_name_arrows_chevron_in_the_widget_and_only_the_name_gives_way(
    cx: &mut TestAppContext,
) {
    init(cx);
    let cx = bar(cx, state(LONG, 2, 1), 1000.);
    let wide = (
        bounds("title-branch-icon", cx),
        bounds("title-branch-label", cx),
        bounds("title-branch-sync", cx),
        bounds("title-branch-chevron", cx),
    );
    cx.simulate_resize(size(px(320.), px(38.)));
    draw(cx);
    let widget = bounds("title-branch", cx);
    let (icon, name, arrows, chevron) = (
        bounds("title-branch-icon", cx),
        bounds("title-branch-label", cx),
        bounds("title-branch-sync", cx),
        bounds("title-branch-chevron", cx),
    );
    assert_inside_and_ordered(
        widget,
        &[
            ("icon", icon),
            ("name", name),
            ("arrows", arrows),
            ("chevron", chevron),
        ],
    );
    assert!(
        name.size.width < wide.1.size.width && name.size.width > px(0.),
        "assertion failed: the name gives way: {name:?} vs {:?}",
        wide.1
    );
    assert_eq!(icon.size, wide.0.size, "the icon keeps its size");
    assert_eq!(icon.size.width, px(14.));
    assert_eq!(
        arrows.size.width, wide.2.size.width,
        "the arrows keep theirs"
    );
    assert_eq!(chevron.size, wide.3.size, "the chevron keeps its size");
    // Both arrows are drawn, ahead's first.
    let (ahead, behind) = (bounds("sync-ahead", cx), bounds("sync-behind", cx));
    assert_inside_and_ordered(arrows, &[("ahead", ahead), ("behind", behind)]);

    // The project's folder sits before its name the same way.
    let project = bounds("title-project", cx);
    assert_inside_and_ordered(
        project,
        &[
            ("folder", bounds("title-project-icon", cx)),
            ("project name", bounds("title-project-label", cx)),
            ("project chevron", bounds("title-project-chevron", cx)),
        ],
    );
    assert_eq!(bounds("title-project-icon", cx).size.width, px(14.));
}

#[gpui::test]
fn each_arrow_shows_only_when_its_count_is_non_zero(cx: &mut TestAppContext) {
    init(cx);
    let colors = cx.update(|cx| cx.theme().colors);
    let parts = |ahead, behind| -> Vec<(Icon, String)> {
        sync_arrow_parts(ahead, behind, &colors)
            .into_iter()
            .map(|arrow| (arrow.icon, arrow.count.to_string()))
            .collect()
    };
    assert_eq!(parts(0, 0), []);
    assert_eq!(parts(2, 0), [(Icon::ArrowUpRight, "2".to_owned())]);
    assert_eq!(parts(0, 3), [(Icon::ArrowDownLeft, "3".to_owned())]);
    assert_eq!(
        parts(2, 3),
        [
            (Icon::ArrowUpRight, "2".to_owned()),
            (Icon::ArrowDownLeft, "3".to_owned())
        ]
    );

    // As drawn: only the behind arrow on a branch only behind, and none,
    // nor their container, on one level with its upstream.
    let behind = bar(cx, state("main", 0, 3), 1000.);
    assert!(behind.debug_bounds("sync-ahead").is_none());
    assert!(behind.debug_bounds("sync-behind").is_some());
    let cx = bar(cx, state("main", 0, 0), 1000.);
    assert!(cx.debug_bounds("title-branch-sync").is_none());
    assert!(cx.debug_bounds("sync-behind").is_none());
    assert!(cx.debug_bounds("title-branch-icon").is_some());
}

#[gpui::test]
fn a_count_over_99_reads_99_plus(cx: &mut TestAppContext) {
    init(cx);
    let colors = cx.update(|cx| cx.theme().colors);
    let counts: Vec<String> = sync_arrow_parts(100, 99, &colors)
        .into_iter()
        .map(|arrow| arrow.count.to_string())
        .collect();
    assert_eq!(counts, ["99+", "99"]);
    assert_eq!(fe_ui::Badge::count_text(1000), "99+");
    assert_eq!(fe_ui::Badge::count(1000).text().as_deref(), Some("99+"));
}

#[gpui::test]
fn outgoing_is_vcs_added_and_incoming_vcs_modified_in_both_themes(cx: &mut TestAppContext) {
    init(cx);
    let theme = |title: &str| {
        let theme = fe_config::themes::find(title).expect("bundled");
        Theme::new(ThemeData::from_file(&theme.file()))
    };
    let (yohen, hakuji) = (theme("Yohen"), theme("Hakuji"));
    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        let colors = cx.update(|cx| {
            set_themes(cx, mode, yohen.clone(), hakuji.clone());
            cx.theme().colors
        });
        let drawn: Vec<_> = sync_arrow_parts(1, 1, &colors)
            .into_iter()
            .map(|arrow| arrow.color)
            .collect();
        assert_eq!(drawn, [colors.vcs.added, colors.vcs.modified], "{mode:?}");
        assert_ne!(drawn[0], drawn[1], "{mode:?}: two colours");
        for color in drawn {
            assert_ne!(color, colors.accent.base, "{mode:?}: never the accent");
        }
    }
}
