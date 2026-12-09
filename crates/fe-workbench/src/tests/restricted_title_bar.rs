//! Restricted Mode in the title bar (T2326 part 4): while the window's
//! folder isn't trusted, the bar is on `restricted.ground` with a
//! `restricted.border` line along its bottom, and the Restricted Mode chip
//! follows the project widget, reviewing the folder's trust
//! (`workbench.manage_trust`). Trusted, unresolved, with no root or no
//! trust file, the bar draws as it always did.

use std::path::{Path, PathBuf};

use fe_ui::ActiveTheme as _;
use gpui::{
    Bounds, Entity, Focusable as _, Hsla, Modifiers, Pixels, TestAppContext, VisualTestContext, px,
};
use kiln_shell::Shell;

use crate::{
    Launch, Workbench,
    pane_toolbar::NavButtons,
    tests::{draw, no_servers, open, run_command, trust_file_deciding, trust_folder},
    title_bar::{self, DRAWN, DrawnRestricted, RESTRICTED_DRAWN, RESTRICTED_ID, State, Tracking},
    trust::{Restricted, set_trust_file},
};

const TRUST_QUESTION: &str = "Do you trust the authors of the files in this folder?";

/// A folder `name` (`/` separating folders within folders) under `dir`,
/// decided `decided` in the trust file there, which is the app's.
fn folder(
    dir: &tempfile::TempDir,
    name: &str,
    decided: Option<bool>,
    cx: &mut TestAppContext,
) -> PathBuf {
    let path = trust_folder(dir, name);
    let decided: Vec<_> = decided
        .map(|trusted| (path.as_path(), trusted))
        .into_iter()
        .collect();
    let file = trust_file_deciding(dir, &decided);
    cx.update(|cx| set_trust_file(cx, file));
    path
}

/// A window on `root` (none: no root), opened as a folder, its title bar
/// shown, active and focused on the workbench.
fn window(root: Option<&Path>, cx: &mut TestAppContext) -> (Entity<Workbench>, VisualTestContext) {
    cx.update(no_servers);
    let launch = Launch {
        root: root.map(Path::to_owned),
        file: None,
    };
    let (workbench, vcx, _) = open(cx, launch);
    let mut vcx = vcx.clone();
    vcx.update(|window, cx| {
        window.activate_window();
        window.focus(&workbench.focus_handle(cx), cx);
        workbench.update(cx, |workbench, cx| workbench.set_title_bar(true, cx));
    });
    draw(&mut vcx);
    (workbench, vcx)
}

fn bounds(selector: &'static str, cx: &mut VisualTestContext) -> Option<Bounds<Pixels>> {
    cx.debug_bounds(selector)
}

/// The ids of the buttons the bar's left side last drew, left to right.
fn drawn() -> Vec<&'static str> {
    DRAWN.with_borrow(|drawn| drawn.iter().map(|(id, _)| *id).collect())
}

fn chip() -> Option<DrawnRestricted> {
    RESTRICTED_DRAWN.with_borrow(Clone::clone)
}

fn near(a: Pixels, b: Pixels) -> bool {
    (a - b).abs() <= px(0.5)
}

/// The solid fills the last frame painted across the whole bar, and along
/// its bottom a pixel tall.
fn bar_fills(cx: &mut VisualTestContext) -> (Vec<Hsla>, Vec<Hsla>) {
    let bar = bounds("title-bar", cx).expect("the bar");
    cx.update(|window, _| {
        let scale = window.scale_factor();
        let px_of = |scaled: gpui::ScaledPixels| px(scaled.0 / scale);
        let (mut ground, mut edge) = (Vec::new(), Vec::new());
        for quad in window.painted_quads() {
            let Some(fill) = quad.background.as_solid() else {
                continue;
            };
            let (top, width) = (px_of(quad.bounds.origin.y), px_of(quad.bounds.size.width));
            let height = px_of(quad.bounds.size.height);
            if !near(width, bar.size.width) {
                continue;
            }
            if near(top, bar.top()) && near(height, bar.size.height) {
                ground.push(fill);
            }
            if near(height, px(1.)) && near(top + height, bar.bottom()) {
                edge.push(fill);
            }
        }
        (ground, edge)
    })
}

/// The bar is drawn in Restricted Mode: on its ground with its edge, the
/// chip with the shield and its label right after the project widget.
fn assert_restricted(cx: &mut VisualTestContext) {
    let restricted = cx.update(|_, cx| cx.theme().colors.restricted);
    let (ground, edge) = bar_fills(cx);
    assert!(ground.contains(&restricted.ground), "{ground:?}");
    assert_eq!(edge, [restricted.border]);
    let bar = bounds("title-bar", cx).expect("the bar");
    let line = bounds("title-bar-edge", cx).expect("the edge");
    assert_eq!(line.size.height, px(1.));
    assert_eq!(line.bottom(), bar.bottom());

    let ids = drawn();
    let at = |id| ids.iter().position(|drawn| *drawn == id);
    assert_eq!(
        at(RESTRICTED_ID),
        at("title-project").map(|at| at + 1),
        "{ids:?}"
    );
    let label = DRAWN.with_borrow(|drawn| {
        (drawn.iter().find(|(id, _)| *id == RESTRICTED_ID)).map(|(_, name)| name.to_string())
    });
    assert_eq!(label.as_deref(), Some("Restricted Mode"));
    assert_eq!(chip().expect("the chip").icon, fe_ui::Icon::ShieldAlert);
    let project = bounds("title-project", cx).expect("project ▾");
    let drawn = bounds(RESTRICTED_ID, cx).expect("the chip drawn");
    assert!(project.right() <= drawn.left(), "{project:?} {drawn:?}");
    assert_eq!(drawn.size.height, px(24.));
    let icon = bounds("title-restricted-icon", cx).expect("the shield");
    assert!(drawn.contains(&icon.origin) && drawn.contains(&icon.bottom_right()));
    assert!(bounds("title-restricted-label", cx).is_some(), "its label");
}

/// The bar is drawn as with a trusted root: on `surface.chrome`, with no
/// edge and no chip.
fn assert_as_trusted(cx: &mut VisualTestContext) {
    let chrome = cx.update(|_, cx| cx.theme().colors.surface.chrome);
    let (ground, edge) = bar_fills(cx);
    assert!(ground.contains(&chrome), "{ground:?}");
    assert_eq!(edge, []);
    assert_eq!(bounds("title-bar-edge", cx), None);
    assert_eq!(bounds(RESTRICTED_ID, cx), None);
    assert!(chip().is_none());
    assert!(!drawn().contains(&RESTRICTED_ID));
}

#[gpui::test]
fn an_untrusted_folder_tints_the_bar(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let root = folder(&dir, "app", Some(false), cx);
    let (first, mut a) = window(Some(&root), cx);
    assert!(!a.has_pending_prompt(), "decided: not asked");
    assert_restricted(&mut a);

    // Trust This Folder: gone the next frame; Untrust: back.
    run_command("workbench.trust_folder", &mut a);
    assert_as_trusted(&mut a);
    run_command("workbench.untrust_folder", &mut a);
    assert_restricted(&mut a);

    // Trusted in a second window: gone from the first's next frame.
    let (_, mut b) = window(Some(&root), cx);
    assert_restricted(&mut b);
    run_command("workbench.trust_folder", &mut b);
    assert_as_trusted(&mut b);
    a.update(|window, cx| window.draw(cx).clear(cx));
    assert_as_trusted(&mut a);
    assert!(first.read_with(&a, |workbench, _| workbench.root_trusted()));

    // A theme switch recolours the band.
    run_command("workbench.untrust_folder", &mut b);
    a.update(|window, cx| window.draw(cx).clear(cx));
    assert_restricted(&mut a);
    a.update(|_, cx| fe_ui::set_theme(cx, fe_ui::Theme::light()));
    draw(&mut a);
    assert_restricted(&mut a);
}

/// In a remote window the chip follows the remote pill and the project
/// widget.
#[cfg(unix)]
#[gpui::test]
fn the_chip_follows_the_remote_pill(cx: &mut TestAppContext) {
    use super::remote_window::{HOST_ROOT, Served, app, window_on};
    use crate::remote_pill::PILL_ID;

    let served = Served::new(&[("a.txt", "\n")]);
    app(cx);
    cx.update(|cx| served.dial(cx));
    // A long host, whose name gives way in a narrow bar.
    let host = "a-build-machine-with-a-rather-long-host-name.example.internal";
    let location = format!("ssh://{host}{HOST_ROOT}");
    let location = fe_config::recent::ProjectLocation::parse(&location).unwrap();
    let state = tempfile::tempdir().unwrap();
    let file = state.path().join("trust.toml");
    let key = kiln::core::layout::LocationKey::Remote(location.to_string());
    let mut store = fe_config::trust::TrustStore::load(&file);
    store.set_location(&key, false).unwrap();
    cx.update(|cx| set_trust_file(cx, file));
    let (_, mut vcx) = window_on(&location, cx);
    let cx = &mut vcx;
    draw(cx);
    assert_restricted(cx);
    let ids = drawn();
    let at = |id| ids.iter().position(|drawn| *drawn == id).expect(id);
    assert_eq!(at(PILL_ID) + 1, at("title-project"), "{ids:?}");
    assert_eq!(at("title-project") + 1, at(RESTRICTED_ID), "{ids:?}");
    let pill = bounds(PILL_ID, cx).expect("the pill");
    let wide = bounds(RESTRICTED_ID, cx).expect("the chip");
    assert!(pill.right() <= wide.left());

    // Narrow, the host's name ends in an ellipsis, and the chip stays whole
    // in view.
    cx.simulate_resize(gpui::size(px(460.), px(400.)));
    draw(cx);
    let left = bounds("title-bar-left", cx).expect("the left side");
    let pill_now = bounds(PILL_ID, cx).expect("the pill");
    let chip = bounds(RESTRICTED_ID, cx).expect("the chip");
    let label = bounds("title-restricted-label", cx).expect("its label");
    assert!(pill_now.size.width < pill.size.width, "{pill_now:?}");
    assert_eq!(chip.size.width, wide.size.width);
    assert!(label.right() <= chip.right(), "its label whole");
    assert!(pill_now.right() <= chip.left());
    assert!(left.left() <= chip.left() && chip.right() <= left.right() + px(0.5));
}

/// What the bar drew: its buttons, and the bounds of the bar, its left
/// side and project ▾.
type Drawn = (Vec<&'static str>, [Option<Bounds<Pixels>>; 3]);

fn snapshot(cx: &mut VisualTestContext) -> Drawn {
    let at = [
        bounds("title-bar", cx),
        bounds("title-bar-left", cx),
        bounds("title-project", cx),
    ];
    (drawn(), at)
}

#[gpui::test]
fn trusted_and_unresolved_bars_draw_as_before(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    // Each `app`, so their names are as wide.
    let untrusted = trust_folder(&dir, "untrusted/app");
    let trusted = trust_folder(&dir, "trusted/app");

    // No trust file: nothing is restricted, an untrusted folder neither.
    let (_, mut vcx) = window(Some(&untrusted), cx);
    vcx.update(|_, cx| kiln_shell::trust::decide(&untrusted, false, cx));
    draw(&mut vcx);
    assert_as_trusted(&mut vcx);
    let no_file = snapshot(&mut vcx);
    vcx.update(|window, _| window.remove_window());

    let file = trust_file_deciding(&dir, &[(&untrusted, false), (&trusted, true)]);
    cx.update(|cx| set_trust_file(cx, file));
    let (workbench, mut vcx) = window(Some(&trusted), cx);
    assert!(workbench.read_with(&vcx, |workbench, _| workbench.root_trusted()));
    assert_as_trusted(&mut vcx);
    let as_trusted = snapshot(&mut vcx);
    assert!(as_trusted.1.iter().all(Option::is_some), "{as_trusted:?}");
    assert_eq!(no_file, as_trusted);

    // Re-rooted at the untrusted folder, drawn before its trust lands.
    vcx.update(|window, cx| {
        workbench.update(cx, |workbench, cx| {
            workbench.set_root(untrusted.clone(), window, cx)
        });
        window.draw(cx).clear(cx);
    });
    let unresolved = workbench.read_with(&vcx, |workbench, _| workbench.trust.folder().is_none());
    assert!(unresolved, "not resolved yet");
    assert_as_trusted(&mut vcx);
    assert_eq!(snapshot(&mut vcx), as_trusted);
    // Resolved, it shows.
    draw(&mut vcx);
    assert_restricted(&mut vcx);
    vcx.update(|window, _| window.remove_window());

    // No root: back and forward and Tenmoku, on the bar as wide.
    let (_, mut vcx) = window(None, cx);
    assert_as_trusted(&mut vcx);
    let (ids, [bar, ..]) = snapshot(&mut vcx);
    assert_eq!(ids, as_trusted.0);
    assert_eq!(bar, as_trusted.1[0]);
}

/// Presses `key` down and up, as a focused button clicks on its release.
fn press(key: &str, cx: &mut VisualTestContext) {
    cx.simulate_keystrokes(key);
    cx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse(key).unwrap(),
    });
    draw(cx);
}

/// Answers the prompt showing, the first-open question, with Stay
/// Restricted.
fn stay_restricted(cx: &mut VisualTestContext) {
    let (asked, _) = cx.pending_prompt().expect("a prompt");
    assert_eq!(asked, TRUST_QUESTION);
    cx.simulate_prompt_answer("Stay Restricted");
    draw(cx);
    assert!(!cx.has_pending_prompt());
}

#[gpui::test]
fn the_chip_is_named_described_and_runs_manage_trust(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let root = folder(&dir, "app", Some(false), cx);
    let (workbench, mut vcx) = window(Some(&root), cx);
    let cx = &mut vcx;

    // A button named Restricted Mode, described with the root's path.
    cx.update(|window, cx| {
        fe_ui::clear_nodes(cx);
        window.refresh();
        window.draw(cx).clear(cx);
    });
    let nodes = cx.update(|window, cx| fe_ui::nodes(window, cx));
    let node = (nodes.iter())
        .find(|node| node.id == RESTRICTED_ID.into())
        .expect("the chip's node");
    assert_eq!(node.role, fe_ui::Role::Button);
    assert_eq!(node.label, "Restricted Mode");
    let path = root.display().to_string();
    let description = chip().expect("the chip").description;
    assert!(description.contains(&path), "{description}");
    assert!(
        description.contains("won't run this folder's code"),
        "{description}"
    );

    // A click asks about the folder; focus stays where it was.
    let at = bounds(RESTRICTED_ID, cx).expect("the chip").center();
    cx.simulate_click(at, Modifiers::none());
    draw(cx);
    let focused = cx.update(|window, cx| workbench.focus_handle(cx).contains_focused(window, cx));
    assert!(focused, "the click took no focus");
    stay_restricted(cx);

    // A tab stop: the window's focus order reaches it, and Enter asks.
    let focus = chip().expect("the chip").focus;
    let reached = (0..100).any(|_| {
        cx.update(|window, cx| {
            window.focus_next(cx);
            focus.is_focused(window)
        })
    });
    assert!(reached, "the chip is in the tab order");
    draw(cx);
    press("enter", cx);
    // Focused from the keyboard, it's ringed.
    let ring = bounds("focus-ring", cx).expect("the focus ring");
    let drawn = bounds(RESTRICTED_ID, cx).expect("the chip");
    assert!(
        near(ring.center().x, drawn.center().x),
        "{ring:?} {drawn:?}"
    );
    stay_restricted(cx);
    press("space", cx);
    stay_restricted(cx);
    assert!(cx.update(|window, _| focus.is_focused(window)));
}

/// A shell showing the title bar with `state`'s items, the root `root` in
/// Restricted Mode.
fn bar_alone<'a>(
    state: State,
    root: &Path,
    cx: &'a mut TestAppContext,
) -> &'a mut VisualTestContext {
    cx.update(|cx| {
        fe_gpui::init(cx);
        crate::init(cx);
    });
    let restricted = Restricted(kiln::core::layout::LocationKey::Local(root.to_owned()));
    let (_, cx) = cx.add_window_view(move |window, cx| {
        let mut shell = Shell::new("workbench", window, cx);
        shell.set_title_bar(true, cx);
        shell.set_title_bar_items(title_bar::items_for(state, Some(restricted)), cx);
        shell
    });
    draw(cx);
    cx
}

#[gpui::test]
fn a_narrow_bar_keeps_the_chip(cx: &mut TestAppContext) {
    let name = "a-project-with-a-very-long-folder-name-indeed".repeat(2);
    let branch = "a-branch-with-a-very-long-name-as-well-".repeat(2);
    let state = State {
        nav: NavButtons::default(),
        project: name.into(),
        branch: Some(branch.into()),
        tracking: Tracking::None,
        working: 0,
    };
    {
        let cx = bar_alone(state, Path::new("/projects/app"), cx);
        cx.simulate_resize(gpui::size(px(1200.), px(400.)));
        draw(cx);
        let wide = bounds(RESTRICTED_ID, cx).expect("the chip");
        let project = bounds("title-project", cx).expect("project ▾");
        let branch = bounds("title-branch", cx).expect("branch ▾");
        assert!(project.right() <= wide.left() && wide.right() <= branch.left());

        // Narrow, the names give way, the chip never does, and it stays in the
        // bar, before search.
        for width in [560., 460.] {
            cx.simulate_resize(gpui::size(px(width), px(400.)));
            draw(cx);
            let left = bounds("title-bar-left", cx).expect("the left side");
            let chip = bounds(RESTRICTED_ID, cx).expect("the chip");
            let label = bounds("title-restricted-label", cx).expect("its label");
            let project_now = bounds("title-project", cx).expect("project ▾");
            let branch_now = bounds("title-branch", cx).expect("branch ▾");
            let search = bounds("icon-button:title-search", cx).expect("search");
            assert_eq!(chip.size.width, wide.size.width, "{width}");
            assert!(label.right() <= chip.right(), "{width}: its label whole");
            assert!(project_now.size.width < project.size.width, "{width}");
            assert!(branch_now.size.width < branch.size.width, "{width}");
            assert!(project_now.right() <= chip.left(), "{width}");
            assert!(chip.right() <= branch_now.left(), "{width}");
            assert!(chip.right() <= left.right() + px(0.5), "{width}: in view");
            assert!(left.right() <= search.left(), "{width}");
        }
    }

    // A real window with the run widget showing a long task's label: the
    // task's label gives way first, then the project's name; the chip, the
    // play button and settings never do, and stay in view.
    let dir = tempfile::tempdir().unwrap();
    let root = folder(
        &dir,
        "a-project-with-a-rather-long-folder-name",
        Some(false),
        cx,
    );
    std::fs::create_dir(root.join(".tenmoku")).unwrap();
    std::fs::write(root.join(".tenmoku/tasks.toml"), LONG_TASK).unwrap();
    let files = crate::task_commands::TestFiles(std::sync::Arc::new(super::Disk));
    cx.update(|cx| cx.set_global(files));
    let (_, mut vcx) = window(Some(&root), cx);
    let cx = &mut vcx;
    cx.simulate_resize(gpui::size(px(1200.), px(400.)));
    draw(cx);
    let wide = bounds(RESTRICTED_ID, cx).expect("the chip");
    let project = bounds("title-project", cx).expect("project ▾");
    let run = bounds("title-run", cx).expect("the run widget's label");
    let play = bounds("icon-button:title-run-play", cx).expect("play");
    for width in [640., 500., 420.] {
        cx.simulate_resize(gpui::size(px(width), px(400.)));
        draw(cx);
        let bar = bounds("title-bar", cx).expect("the bar");
        let left = bounds("title-bar-left", cx).expect("the left side");
        // Its label's room, within 4 px of padding for its focus ring.
        let yields = bounds("title-bar-right-yields", cx).expect("the run label's room");
        let chip = bounds(RESTRICTED_ID, cx).expect("the chip");
        let label = bounds("title-restricted-label", cx).expect("its label");
        let project_now = bounds("title-project", cx).expect("project ▾");
        let run_now = bounds("title-run", cx).expect("the run widget's label");
        let play_now = bounds("icon-button:title-run-play", cx).expect("play");
        let settings = bounds("icon-button:title-settings", cx).expect("settings");
        assert_eq!(chip.size.width, wide.size.width, "{width}");
        assert!(label.right() <= chip.right(), "{width}: its label whole");
        assert!(
            run_now.size.width < run.size.width,
            "{width}: the task's label first"
        );
        match width {
            640. => assert_eq!(project_now.size.width, project.size.width, "{width}"),
            _ => {
                assert!(project_now.size.width < project.size.width, "{width}");
                assert!(
                    yields.size.width <= px(8.5),
                    "{width}: the task's label gone"
                );
            }
        }
        assert!(project_now.right() <= chip.left(), "{width}");
        assert!(chip.right() <= left.right() + px(0.5), "{width}: in view");
        assert!(left.right() <= yields.left() + px(4.5), "{width}");
        assert!(yields.right() <= play_now.left() + px(4.5), "{width}");
        assert_eq!(play_now.size, play.size, "{width}");
        assert!(settings.right() <= bar.right(), "{width}: settings in view");
    }
}

/// A build task whose label is longer than the run widget shows.
const LONG_TASK: &str = "[[task]]\nlabel = \"build the whole workspace in release\"\n\
                         command = \"true\"\ngroup = \"build\"\ndefault = true\n";
