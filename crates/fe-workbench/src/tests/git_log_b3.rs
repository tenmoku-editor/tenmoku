//! The Git log in B3 (`docs/design/design-system.md#signals` and
//! `#surfaces`): the graph's lane colours and the avatars' come from the
//! theme's signal roles, never the accent or the agent colour; the card is
//! the floating surface, `surface.raised` with the float shadow, and shows
//! 300 ms after the pointer rests on a row; an agent's commit is told by
//! its trailer.

use std::{fs, path::Path, process::Command, time::Duration};

use fe_gpui::{EditorSettings, EditorTheme};
use fe_ui::{ActiveTheme as _, ROW_HEIGHT, SHADOW_FLOAT};
use gpui::{Entity, Focusable as _, Modifiers, TestAppContext, VisualTestContext, hsla, point, px};

use crate::{
    Launch, Workbench,
    workbench::git_commands::git_log::{
        CARD_DELAY, CLEARANCE, GitLogPanel, GraphColors, PieceRole, float_shadow, is_agent_commit,
        lane_palette, piece_color, rgb_distance, signed_added, signed_removed, totals_line,
        totals_row, trailer_line,
    },
};

/// Runs `git` in `dir`, with the developer's own config shut out.
fn git(dir: &Path, args: &[&str]) {
    let output = Command::new("git")
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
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
}

/// A repository of two commits, the second credited to an agent.
fn fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q"]);
    fs::write(root.join("a.rs"), "one\n").unwrap();
    git(root, &["add", "."]);
    git(root, &["commit", "-q", "-m", "one"]);
    fs::write(root.join("a.rs"), "two\n").unwrap();
    git(root, &["add", "."]);
    let message = "two\n\nCo-Authored-By: Claude <noreply@anthropic.com>";
    git(root, &["commit", "-q", "-m", message]);
    dir
}

fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.run_until_parked();
}

/// A window on `root` with the Git Log panel listed and drawn.
fn open(
    cx: &mut TestAppContext,
    root: &Path,
) -> (Entity<Workbench>, Entity<GitLogPanel>, VisualTestContext) {
    cx.update(|cx| {
        fe_gpui::init(cx);
        crate::init(cx);
    });
    cx.update(super::no_servers);
    let launch = Launch {
        root: Some(root.to_owned()),
        file: None,
    };
    let window = cx.add_window(move |window, cx| {
        let theme = EditorTheme::default_dark(cx);
        Workbench::new(launch, theme, EditorSettings::default(), window, cx)
    });
    let workbench = window.root(cx).unwrap();
    let mut vcx = VisualTestContext::from_window(window.into(), cx);
    vcx.update(|window, cx| {
        window.activate_window();
        window.focus(&workbench.focus_handle(cx), cx);
    });
    draw(&mut vcx);
    super::trust(&workbench, &mut vcx);
    vcx.update(|window, cx| {
        let run =
            fe_gpui::commands::RunCommand(fe_command::Invocation::of("git.log").unwrap().context(
                fe_command::ContextStack::new().with(fe_command::ContextFrame::new("workbench")),
            ));
        window.dispatch_action(Box::new(run), cx);
    });
    draw(&mut vcx);
    let panel = workbench.read_with(&vcx, |workbench, cx| {
        workbench
            .git_log_panel(cx)
            .expect("the dock has its Git Log")
    });
    (workbench, panel, vcx)
}

#[gpui::test]
fn lane_colours_are_signals_never_the_accent_or_the_agent(cx: &mut TestAppContext) {
    let graph = cx.update(|cx| GraphColors::new(cx));
    cx.update(|cx| {
        let colors = &cx.theme().colors;
        let signals = [
            colors.status.modified,
            colors.status.success,
            colors.status.warning,
            colors.status.error,
        ];
        let lanes: Vec<_> = (0..16).map(|lane| graph.lane(lane)).collect();
        assert!(lanes.len() > 1);
        for lane in &lanes {
            let signals = [
                &signals[..],
                &[
                    colors.vcs.added,
                    colors.vcs.deleted,
                    colors.vcs.conflict,
                    colors.vcs.untracked,
                    colors.status.info,
                ],
            ]
            .concat();
            assert!(signals.contains(lane), "{lane:?} is a signal");
            assert_ne!(*lane, colors.accent.base);
            assert_ne!(*lane, colors.agent.base);
        }
        assert_ne!(graph.lane(0), graph.lane(1), "neighbouring lanes differ");
        // The avatars are from the same list, the same for an email in any
        // case.
        for email in ["a@b.c", "ada@example.com", "t@t"] {
            assert!(lanes.contains(&graph.avatar(email)), "{email}");
        }
        assert_eq!(
            graph.avatar(" Ada@Example.com "),
            graph.avatar("ada@example.com")
        );
        assert_ne!(graph.raised, colors.surface.panel);
        assert_eq!(graph.raised, colors.surface.raised);
    });
}

#[test]
fn an_agents_commit_is_told_by_a_vendor_trailer() {
    let yes = |message| assert!(is_agent_commit(message), "{message}");
    let no = |message| assert!(!is_agent_commit(message), "{message}");
    yes("s\n\nCo-Authored-By: Claude <noreply@anthropic.com>");
    yes("s\n\nco-authored-by: Codex <NOREPLY@openai.com>");
    no("s\n\nCo-authored-by: Ada <ada@example.com>");
    no("s\n\nSigned-off-by: Claude <noreply@anthropic.com>");
    no("Claude <noreply@anthropic.com> wrote this");
    // A person at the vendor is a person; a trailer in the body isn't one.
    no("s\n\nCo-authored-by: Ada <ada@openai.com>");
    no("s\n\nCo-authored-by: Claude <noreply@anthropic.com>\n\nmore text");
    no("Co-authored-by: Claude <noreply@anthropic.com>");
    // A last paragraph of prose with an example in it is no trailer block.
    no("s\n\nIt reads like this:\nCo-authored-by: Claude <noreply@anthropic.com>\nand so on.");
    // Prose quoting an address inline is no trailer; the same address in a
    // real trailer after it is.
    no("s\n\nUse Co-authored-by: Claude <noreply@anthropic.com> for agents.");
    yes("s\n\nUse it for agents.\n\nCo-authored-by: Claude <noreply@anthropic.com>");
    yes("s\n\nbody\n\nSigned-off-by: A <a@b.c>\nCo-authored-by: Claude <noreply@anthropic.com>");
}

#[test]
fn colliding_roles_leave_no_lane_the_accent_or_the_agent() {
    use gpui::hsla;
    let (accent, agent) = (hsla(0.1, 0.5, 0.5, 1.), hsla(0.6, 0.5, 0.5, 1.));
    let other = hsla(0.3, 0.5, 0.5, 1.);
    let palette = |signals: &[gpui::Hsla]| lane_palette(signals, accent, agent);
    // Only signals, never the reserved two, each once.
    assert_eq!(palette(&[accent, other, agent, other]), [other]);
    // Every role the reserved two: shifted signals, still off both.
    let lanes = palette(&[accent, agent, accent, agent]);
    assert!(lanes.len() > 1);
    for lane in &lanes {
        assert_ne!(*lane, accent);
        assert_ne!(*lane, agent);
        assert!(lane.a > 0.);
    }
    // Greys and black/white, which a hue can't move: still drawn apart.
    for (accent, agent) in [
        (hsla(0., 0., 0.5, 1.), hsla(0., 0., 0.75, 1.)),
        (hsla(0., 0., 0., 1.), hsla(0., 0., 1., 1.)),
    ] {
        let lanes = lane_palette(&[accent, agent, accent], accent, agent);
        assert!(!lanes.is_empty());
        for lane in &lanes {
            assert!(rgb_distance(*lane, accent) >= CLEARANCE, "{lane:?}");
            assert!(rgb_distance(*lane, agent) >= CLEARANCE, "{lane:?}");
        }
    }
    // No signal to derive from: transparent, no one's colour.
    let lanes = palette(&[]);
    assert_eq!(lanes.len(), 1);
    assert_eq!(lanes[0].a, 0.);
}

#[gpui::test]
fn a_theme_of_only_reserved_signals_gets_shifted_signal_lanes(cx: &mut TestAppContext) {
    let (graph, accent, agent, signals) = cx.update(|cx| {
        let mut theme = fe_ui::ActiveTheme::theme(cx).clone();
        let (accent, agent) = (theme.colors.accent.base, theme.colors.agent.base);
        let c = &mut theme.colors;
        for role in [
            &mut c.status.modified,
            &mut c.status.success,
            &mut c.status.warning,
            &mut c.status.error,
            &mut c.vcs.added,
            &mut c.vcs.deleted,
            &mut c.vcs.conflict,
            &mut c.vcs.untracked,
            &mut c.status.info,
        ] {
            *role = accent;
        }
        c.vcs.deleted = agent;
        let signals = [c.status.modified, c.vcs.deleted];
        fe_ui::set_theme(cx, theme);
        (GraphColors::new(cx), accent, agent, signals)
    });
    assert_ne!(accent, agent);
    assert!(signals.contains(&accent) && signals.contains(&agent));
    let lanes: Vec<_> = (0..16).map(|lane| graph.lane(lane)).collect();
    for lane in &lanes {
        assert_ne!(*lane, accent);
        assert_ne!(*lane, agent);
        assert!(lane.a > 0.);
    }
    assert_ne!(graph.lane(0), graph.lane(1));
}

#[gpui::test]
fn the_card_is_the_raised_surface_with_the_float_shadow_after_300_ms(cx: &mut TestAppContext) {
    assert_eq!(CARD_DELAY, Duration::from_millis(300));
    let dir = fixture();
    let (_workbench, panel, mut cx) = open(cx, dir.path());
    let cx = &mut cx;
    let probe = panel.read_with(cx, |panel, _| panel.card_probe());
    let list = panel.read_with(cx, |panel, _| panel.list_bounds());
    let row = point(list.left() + px(40.), list.top() + ROW_HEIGHT * 0.5);
    cx.simulate_mouse_move(row, None, Modifiers::none());
    cx.executor().advance_clock(Duration::from_millis(299));
    draw(cx);
    assert_eq!(probe.borrow().built, 0, "not before 300 ms");
    cx.executor().advance_clock(Duration::from_millis(2));
    draw(cx);
    draw(cx);
    assert_eq!(probe.borrow().built, 1, "at 300 ms");

    let raised = cx.update(|_, cx| cx.theme().colors.surface.raised);
    let hairline = cx.update(|_, cx| cx.theme().colors.border.default);
    let probe = probe.borrow();
    assert_eq!(probe.background, Some(raised));
    assert_eq!(probe.border, Some(hairline));
    assert_eq!(probe.shadow, vec![float_shadow(raised)]);
    let shadow = &probe.shadow[0];
    assert_eq!(shadow.offset, point(px(0.), SHADOW_FLOAT.y));
    assert_eq!(shadow.blur_radius, SHADOW_FLOAT.blur);
    let graph = cx.update(|_, cx| GraphColors::new(cx));
    let avatar = probe.avatar.expect("an avatar");
    assert!((0..8).any(|lane| graph.lane(lane) == avatar));
}

/// The card's, a file row's and a ref pill's messages that were once built
/// from fragments are whole catalogue messages, and read as they did.
#[gpui::test]
fn assembled_messages_are_whole_and_render_as_before(_cx: &mut TestAppContext) {
    use kiln_l10n::tr;
    let render = |text: gpui::SharedString| text.to_string();
    assert_eq!(
        render(tr!(
            "workbench-git-log-card-dates",
            ago = "2 days ago",
            date = "Jan 1"
        )),
        "2 days ago (Jan 1)"
    );
    assert_eq!(
        render(tr!(
            "workbench-git-log-card-trailer",
            key = "Co-Authored-By",
            name = "Ann"
        )),
        "Co-Authored-By: Ann"
    );
    assert_eq!(signed_added(12), "+12");
    assert_eq!(signed_removed(3), "-3");
    assert_eq!(
        render(tr!("workbench-git-log-parent-rev", short = "abc1234")),
        "abc1234^"
    );
    assert_eq!(
        render(tr!(
            "workbench-git-log-card-totals",
            files = "1 file changed",
            added = "2 insertions(+)",
            removed = "1 deletion(-)"
        )),
        "1 file changed, 2 insertions(+), 1 deletion(-)"
    );
    assert_eq!(
        render(tr!("workbench-git-log-renamed-from", from = "a")),
        "← a"
    );
    assert_eq!(
        render(tr!("workbench-git-log-refs-more", count = 3u64)),
        "+3"
    );
}

/// The production trailer and totals paths (the lines the card draws from)
/// are the catalogue's English byte for byte, with the arguments' ranges
/// found and styled, and the punctuation attached to what it follows.
#[gpui::test]
fn production_lines_render_the_english_trailers_and_totals(_cx: &mut TestAppContext) {
    let trailer = trailer_line("Co-Authored-By", "Ann");
    assert_eq!(trailer.text(), "Co-Authored-By: Ann");
    assert_eq!(trailer.lead, "");
    let roles: Vec<_> = trailer.args.iter().map(|(arg, _)| arg.role).collect();
    assert_eq!(roles, [PieceRole::Key, PieceRole::Name]);
    assert_eq!(trailer.args[0].0.text, "Co-Authored-By");
    assert_eq!(trailer.args[0].1, ": ", "the colon goes with the key");
    assert_eq!(trailer.args[1].1, "");

    // The key and its colon are muted, the name is the text's.
    let (muted, added, deleted) = (
        hsla(0.1, 0.1, 0.5, 1.),
        hsla(0.3, 1., 0.4, 1.),
        hsla(0., 1., 0.4, 1.),
    );
    let color = |role| piece_color(role, muted, added, deleted);
    assert_eq!(color(PieceRole::Key), Some(muted));
    assert_eq!(color(PieceRole::Name), None);
    assert_eq!(color(PieceRole::Added), Some(added));
    assert_eq!(color(PieceRole::Removed), Some(deleted));
    assert_eq!(color(PieceRole::Files), None);

    // An RTL name is the formatter's own, whatever isolation it adds.
    let formatted = kiln_l10n::tr!(
        "workbench-git-log-card-trailer",
        key = "Signed-off-by",
        name = "שלום"
    );
    let rtl = trailer_line("Signed-off-by", "שלום");
    assert_eq!(rtl.text(), formatted.to_string());
    assert!(rtl.args[1].0.text.contains("שלום"));

    let totals = totals_line(3, 12, 1);
    assert_eq!(
        totals.text(),
        "3 files changed, 12 insertions(+), 1 deletion(-)"
    );
    let roles: Vec<_> = totals.args.iter().map(|(arg, _)| arg.role).collect();
    assert_eq!(
        roles,
        [PieceRole::Files, PieceRole::Added, PieceRole::Removed]
    );
    let after: Vec<_> = totals
        .args
        .iter()
        .map(|(_, after)| after.as_str())
        .collect();
    assert_eq!(after, [", ", ", ", ""], "each separator follows its count");
    assert_eq!(totals.args[0].0.text, "3 files changed");
    assert_eq!(
        totals_line(1, 1, 1).text(),
        "1 file changed, 1 insertion(+), 1 deletion(-)"
    );
}

/// Reordered, repeated and adjacent placeholders survive with the
/// whitespace between them, and an isolating formatter's marks stay.
#[test]
fn split_message_keeps_every_placeholder_whitespace_and_isolation() {
    use crate::workbench::git_commands::git_log::split_message_for_test;
    let marked = " \u{e001}\u{e000}  \u{e000}, \u{e001} ";
    let line = split_message_for_test(" BA  A, B ", marked, &["A", "B"]);
    assert_eq!(line.text(), " BA  A, B ");
    assert_eq!(line.lead, " ");
    assert_eq!(line.args.len(), 4);
    assert_eq!(line.args[1].1, "  ");

    // A formatter that isolates its arguments: the ranges include them.
    let real = "\u{2068}A\u{2069}-\u{2068}B\u{2069}";
    let line = split_message_for_test(real, "\u{e000}-\u{e001}", &["A", "B"]);
    assert_eq!(line.text(), real);
    assert_eq!(line.args[0].0.text, "\u{2068}A\u{2069}");

    // One that doesn't: nothing is added.
    let line = split_message_for_test("A-B", "\u{e000}-\u{e001}", &["A", "B"]);
    assert_eq!(line.args[0].0.text, "A");
}

/// The production totals row at a width too narrow for it: the pairs wrap
/// onto their own lines, and each separator stays on its count's line.
#[gpui::test]
fn narrow_totals_keep_each_separator_with_its_count(cx: &mut TestAppContext) {
    use gpui::{
        AnyElement, Context, IntoElement, ParentElement as _, Render, Styled as _, Window, div,
    };

    struct Narrow;
    impl Render for Narrow {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let colour = hsla(0., 0., 0.5, 1.);
            let files = |text: String| -> AnyElement { div().child(text).into_any_element() };
            let row = totals_row(totals_line(3, 12, 1), (colour, colour, colour), files);
            div().w(px(150.)).child(row)
        }
    }

    cx.update(|cx| {
        fe_gpui::init(cx);
        crate::init(cx);
    });
    let window = cx.add_window(|_, _| Narrow);
    let mut cx = VisualTestContext::from_window(window.into(), cx);
    draw(&mut cx);
    let mut bounds = |name: String| {
        cx.debug_bounds(Box::leak(name.clone().into_boxed_str()))
            .unwrap_or_else(|| panic!("{name} drawn"))
    };
    let pair_tops: Vec<_> = (0..3)
        .map(|ix| bounds(format!("totals-pair-{ix}")).top())
        .collect();
    assert!(
        pair_tops[0] < pair_tops[1] && pair_tops[1] < pair_tops[2],
        "the width is narrow enough to wrap every pair: {pair_tops:?}"
    );
    for ix in 0..2 {
        let count = bounds(format!("totals-count-{ix}"));
        let after = bounds(format!("totals-after-{ix}"));
        assert_eq!(
            after.top(),
            count.top(),
            "separator {ix} on its count's line"
        );
        assert!(
            after.left() >= count.right(),
            "separator {ix} follows its count"
        );
    }
}

/// A value that itself starts with the FSI isolate is the formatter's own
/// text when it matches exactly; a trailer name holding isolates keeps the
/// key's styling instead of the whole line falling back to plain text.
#[gpui::test]
fn a_value_starting_with_fsi_is_not_taken_for_an_added_isolate(_cx: &mut TestAppContext) {
    let name = "\u{2068}Ann\u{2069}";
    let line = trailer_line("Co-Authored-By", name);
    let formatted = kiln_l10n::tr!(
        "workbench-git-log-card-trailer",
        key = "Co-Authored-By",
        name = name
    );
    assert_eq!(line.text(), formatted.to_string());
    let roles: Vec<_> = line.args.iter().map(|(arg, _)| arg.role).collect();
    assert_eq!(roles, [PieceRole::Key, PieceRole::Name], "not plain text");
    assert_eq!(line.args[0].0.text, "Co-Authored-By");
    assert!(line.args[1].0.text.contains(name));

    // Exact match first; a wrapped one still strips the formatter's isolate.
    use crate::workbench::git_commands::git_log::split_message_for_test;
    let raw = split_message_for_test("\u{2068}A", "\u{e000}", &["\u{2068}A"]);
    assert_eq!(raw.args[0].0.text, "\u{2068}A");
    let wrapped = "\u{2068}\u{2068}A\u{2069}\u{2069}";
    let line = split_message_for_test(wrapped, "\u{e000}", &["\u{2068}A\u{2069}"]);
    assert_eq!(line.args.len(), 1);
    assert_eq!(line.args[0].0.text, wrapped);
}
