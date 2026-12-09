//! Restricted Mode (T2326 part 3): while the window's folder isn't trusted,
//! the status bar's `trust` pill and the shield on the project tree's root
//! row, each running Manage Folder Trust… (`workbench.manage_trust`), which
//! reviews the root's decision. The title bar is part 4's.

use std::path::{Path, PathBuf};

use fe_buffer::Buffer;
use fe_ui::ActiveTheme as _;
use gpui::{
    AppContext as _, Bounds, Entity, Focusable as _, Modifiers, Pixels, TestAppContext,
    VisualTestContext,
};
use kiln_shell::trust::decided_location_itself;

use crate::{
    Launch, StatusItem, Workbench,
    project_panel::RESTRICTED_ID,
    status_bar::StatusSide,
    tests::{draw, no_servers, open, run_command, trust_file_deciding, trust_folder},
    trust::{MANAGE_TRUST, set_trust_file},
};

/// The folders a test opens, under a temporary directory that also holds
/// the trust file with their decisions ([`trust_file_deciding`]).
struct Folders {
    dir: tempfile::TempDir,
}

impl Folders {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        Self { dir }
    }

    /// A new folder `name`, by its canonical path, decided `decided` in
    /// the trust file (`None`: undecided).
    fn folder(&self, name: &str, decided: Option<bool>) -> PathBuf {
        let path = trust_folder(&self.dir, name);
        if let Some(trusted) = decided {
            trust_file_deciding(&self.dir, &[(&path, trusted)]);
        }
        path
    }

    /// Has the app keep its decisions in the trust file.
    fn set(&self, cx: &mut TestAppContext) {
        let file = trust_file_deciding(&self.dir, &[]);
        cx.update(|cx| set_trust_file(cx, file));
    }
}

/// A window on `launch`, active and focused on the workbench.
fn window(launch: Launch, cx: &mut TestAppContext) -> (Entity<Workbench>, VisualTestContext) {
    cx.update(no_servers);
    let (workbench, vcx, _) = open(cx, launch);
    let vcx = vcx.clone();
    vcx.clone().update(|window, cx| {
        window.activate_window();
        window.focus(&workbench.focus_handle(cx), cx);
    });
    (workbench, vcx)
}

/// A window on folder `root`, opened as one.
fn on_folder(root: &Path, cx: &mut TestAppContext) -> (Entity<Workbench>, VisualTestContext) {
    let launch = Launch {
        root: Some(root.to_owned()),
        file: None,
    };
    window(launch, cx)
}

/// A window on a file in `root`, so its root isn't asked about.
fn on_file(root: &Path, cx: &mut TestAppContext) -> (Entity<Workbench>, VisualTestContext) {
    let launch = Launch {
        root: Some(root.to_owned()),
        file: Some((
            root.join("main.rs"),
            Some(Buffer::new("fn main() {}\n").into()),
        )),
    };
    window(launch, cx)
}

/// The `trust` pill as the bar would draw it now, if it shows.
fn pill(
    workbench: &Entity<Workbench>,
    cx: &mut VisualTestContext,
) -> Option<kiln_shell::StatusItem> {
    let bar = workbench.read_with(cx, |workbench, _| workbench.status_bar().clone());
    let items = cx.read_entity(&bar, |bar, cx| bar.items(cx));
    items.into_iter().find(|item| item.id == StatusItem::TRUST)
}

/// The ids of the items the last frame drew on the bar's left.
fn left(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Vec<String> {
    let bar = workbench.read_with(cx, |workbench, _| workbench.status_bar().clone());
    let drawn = bar.read_with(cx, |bar, _| bar.drawn(StatusSide::Left));
    drawn.into_iter().map(|(id, _)| id.to_string()).collect()
}

/// The tree's shield's name and tooltip, as the last frame drew it.
fn shield(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Option<(String, String)> {
    let panel = workbench.read_with(cx, |workbench, _| workbench.panel().clone());
    panel.read_with(cx, |panel, _| panel.drawn_restricted())
}

/// What the window said of Restricted Mode turning on or off.
fn said(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Vec<String> {
    let bar = workbench.read_with(cx, |workbench, _| workbench.status_bar().clone());
    bar.read_with(cx, |bar, _| {
        bar.restricted_said()
            .iter()
            .map(ToString::to_string)
            .collect()
    })
}

fn bounds(selector: &'static str, cx: &mut VisualTestContext) -> Option<Bounds<Pixels>> {
    cx.debug_bounds(selector)
}

/// Neither the pill nor the shield is drawn, and the root's row is drawn
/// at `row`, as a trusted one's is.
fn drawn_as_trusted(
    workbench: &Entity<Workbench>,
    row: Option<Bounds<Pixels>>,
    cx: &mut VisualTestContext,
) {
    assert!(pill(workbench, cx).is_none());
    assert!(!left(workbench, cx).contains(&StatusItem::TRUST.to_owned()));
    assert_eq!(bounds("status-item:trust", cx), None);
    assert_eq!(shield(workbench, cx), None);
    assert_eq!(bounds(RESTRICTED_ID, cx), None);
    assert_eq!(bounds("project-root", cx), row);
}

/// Clicks the middle of what `selector` drew.
fn click(selector: &'static str, cx: &mut VisualTestContext) {
    let at = bounds(selector, cx).unwrap_or_else(|| panic!("{selector} drawn"));
    cx.simulate_click(at.center(), Modifiers::none());
    cx.run_until_parked();
}

/// Answers the prompt showing with `button`, and lets that land.
fn answer(question: &str, button: &str, cx: &mut VisualTestContext) {
    let (asked, _) = cx.pending_prompt().expect("a prompt");
    assert_eq!(asked, question);
    cx.simulate_prompt_answer(button);
    draw(cx);
    assert!(!cx.has_pending_prompt());
}

/// The decision recorded for `root` itself.
fn decided(root: &Path, cx: &mut VisualTestContext) -> Option<bool> {
    let key = kiln::core::layout::LocationKey::Local(root.to_owned());
    cx.update(|_, cx| decided_location_itself(&key, cx))
}

/// A fake locale, `qps-ploc`, for this binary: Restricted Mode's label and
/// detail.
static FAKE_LOCALE: kiln_l10n::Resources = kiln_l10n::Resources {
    crate_name: "fe-workbench-restricted-mode-fake-locale",
    manifest_dir: env!("CARGO_MANIFEST_DIR"),
    declared_in: file!(),
    files: &[kiln_l10n::ResourceFile {
        locale: "qps-ploc",
        path: "qps-ploc/restricted.ftl",
        source: "workbench-chrome-restricted-label = ⟦Résträctéd⟧\n\
                 workbench-chrome-restricted-detail = ⟦{ $folder } ünträstéd⟧\n",
    }],
    dynamic_prefixes: &[],
};

kiln_l10n::__private::inventory::submit! { kiln_l10n::Registered(&FAKE_LOCALE) }

const TRUST_QUESTION: &str = "Do you trust the authors of the files in this folder?";
const UNTRUST_QUESTION: &str = "Stop trusting this folder?";

#[gpui::test]
fn an_untrusted_folder_shows_restricted_mode(cx: &mut TestAppContext) {
    let folders = Folders::new();
    let root = folders.folder("app", Some(false));
    folders.set(cx);
    let (workbench, mut vcx) = on_folder(&root, cx);
    let cx = &mut vcx;
    draw(cx);
    assert!(!cx.has_pending_prompt(), "decided: not asked");

    for title_bar in [false, true] {
        workbench.update(cx, |workbench, cx| workbench.set_title_bar(title_bar, cx));
        draw(cx);
        let item = pill(&workbench, cx).expect("the pill");
        let restricted = cx.update(|_, cx| cx.theme().colors.restricted);
        let fill = item.fill.expect("a filled pill");
        assert_eq!(fill.background, restricted.ground, "title bar {title_bar}");
        assert_eq!(fill.foreground, restricted.text);
        assert_eq!(item.icon, Some(fe_ui::Icon::ShieldAlert));
        assert_eq!(item.text, "Restricted Mode");
        let command = item.command.as_ref().map(|run| run.command.to_string());
        assert_eq!(command.as_deref(), Some(MANAGE_TRUST));

        // Leftmost on the left side.
        assert_eq!(
            left(&workbench, cx).first().map(String::as_str),
            Some(StatusItem::TRUST)
        );
        let bar = bounds("status-bar", cx).expect("the bar");
        let drawn = bounds("status-item:trust", cx).expect("the pill drawn");
        assert_eq!(drawn.left(), bar.left());
        assert!(bounds("status-icon:trust", cx).is_some(), "the shield");

        // The tree's root row ends with the shield.
        let row = bounds("project-root", cx).expect("the root row");
        let glyph = bounds(RESTRICTED_ID, cx).expect("the shield drawn");
        assert!(
            row.contains(&glyph.origin) && row.contains(&glyph.bottom_right()),
            "{glyph:?} in {row:?}"
        );
        assert!(shield(&workbench, cx).is_some());
    }
}

#[gpui::test]
fn trusted_and_unresolved_windows_draw_as_before(cx: &mut TestAppContext) {
    let folders = Folders::new();
    let untrusted = folders.folder("untrusted", Some(false));
    let trusted = folders.folder("trusted", Some(true));

    // No trust file: nothing is ever asked, and nothing is restricted, an
    // untrusted folder neither.
    let (workbench, mut vcx) = on_folder(&untrusted, cx);
    vcx.update(|_, cx| kiln_shell::trust::decide(&untrusted, false, cx));
    draw(&mut vcx);
    assert!(!workbench.read_with(&vcx, |workbench, _| workbench.root_trusted()));
    let no_file = bounds("project-root", &mut vcx);
    drawn_as_trusted(&workbench, no_file, &mut vcx);
    vcx.update(|window, _| window.remove_window());

    folders.set(cx);
    let (workbench, mut vcx) = on_folder(&trusted, cx);
    draw(&mut vcx);
    assert!(workbench.read_with(&vcx, |workbench, _| workbench.root_trusted()));
    let row = bounds("project-root", &mut vcx);
    assert!(row.is_some(), "the trusted root's row");
    assert_eq!(row, no_file);
    drawn_as_trusted(&workbench, row, &mut vcx);

    // An untrusted root not resolved yet: the window re-rooted there and
    // drawn before its trust lands.
    vcx.update(|window, cx| {
        workbench.update(cx, |workbench, cx| {
            workbench.set_root(untrusted.clone(), window, cx)
        });
        window.draw(cx).clear(cx);
    });
    let unresolved = workbench.read_with(&vcx, |workbench, _| workbench.trust.folder().is_none());
    assert!(unresolved, "not resolved yet");
    drawn_as_trusted(&workbench, row, &mut vcx);
    // Resolved, it shows.
    draw(&mut vcx);
    assert!(pill(&workbench, &mut vcx).is_some());
    assert!(bounds(RESTRICTED_ID, &mut vcx).is_some());
    vcx.update(|window, _| window.remove_window());

    // No root.
    let (workbench, mut vcx) = window(
        Launch {
            root: None,
            file: None,
        },
        cx,
    );
    draw(&mut vcx);
    drawn_as_trusted(&workbench, None, &mut vcx);
}

#[gpui::test]
fn trusting_clears_it_at_once(cx: &mut TestAppContext) {
    let folders = Folders::new();
    let root = folders.folder("app", Some(false));
    folders.set(cx);
    let (first, mut a) = on_folder(&root, cx);
    draw(&mut a);
    assert!(pill(&first, &mut a).is_some());
    assert!(shield(&first, &mut a).is_some());
    assert_eq!(
        said(&first, &mut a),
        Vec::<String>::new(),
        "the first resolve isn't said"
    );

    const OFF: &str = "Restricted Mode off: this folder is trusted";
    const ON: &str = "Restricted Mode on: Tenmoku won't run this folder's code";

    // Trust This Folder: gone the next frame, and said once.
    run_command("workbench.trust_folder", &mut a);
    assert!(pill(&first, &mut a).is_none());
    assert!(!left(&first, &mut a).contains(&StatusItem::TRUST.to_owned()));
    assert_eq!(shield(&first, &mut a), None);
    assert_eq!(bounds(RESTRICTED_ID, &mut a), None);
    assert_eq!(said(&first, &mut a), [OFF]);

    // Untrust This Folder: back the next frame.
    run_command("workbench.untrust_folder", &mut a);
    assert!(left(&first, &mut a).contains(&StatusItem::TRUST.to_owned()));
    assert!(bounds(RESTRICTED_ID, &mut a).is_some());
    assert_eq!(said(&first, &mut a), [OFF, ON]);

    // Trusted in a second window on the folder: gone from the first's
    // next frame too, and said once in each.
    let (second, mut b) = on_folder(&root, cx);
    draw(&mut b);
    assert!(pill(&second, &mut b).is_some());
    run_command("workbench.trust_folder", &mut b);
    assert!(pill(&second, &mut b).is_none());
    a.update(|window, cx| window.draw(cx).clear(cx));
    assert!(!left(&first, &mut a).contains(&StatusItem::TRUST.to_owned()));
    assert_eq!(bounds(RESTRICTED_ID, &mut a), None);
    assert_eq!(said(&first, &mut a), [OFF, ON, OFF]);
    assert_eq!(said(&second, &mut b), [OFF]);

    // Untrusted there: back in the first.
    run_command("workbench.untrust_folder", &mut b);
    a.update(|window, cx| window.draw(cx).clear(cx));
    assert!(left(&first, &mut a).contains(&StatusItem::TRUST.to_owned()));
    assert!(bounds(RESTRICTED_ID, &mut a).is_some());
    assert_eq!(said(&first, &mut a), [OFF, ON, OFF, ON]);
    assert_eq!(said(&second, &mut b), [OFF, ON]);
}

#[gpui::test]
fn manage_trust_reviews_the_roots_decision(cx: &mut TestAppContext) {
    let folders = Folders::new();
    let undecided = folders.folder("undecided", None);
    let asked = folders.folder("asked", None);
    let untrusted = folders.folder("untrusted", Some(false));
    folders.set(cx);

    // No root: nothing to review.
    let (_, mut vcx) = window(
        Launch {
            root: None,
            file: None,
        },
        cx,
    );
    draw(&mut vcx);
    run_command(MANAGE_TRUST, &mut vcx);
    assert!(!vcx.has_pending_prompt());
    vcx.update(|window, _| window.remove_window());

    // The first-open prompt showing: no second one.
    let (_, mut vcx) = on_folder(&asked, cx);
    draw(&mut vcx);
    let (question, _) = vcx.pending_prompt().expect("the first-open prompt");
    assert_eq!(question, TRUST_QUESTION);
    run_command(MANAGE_TRUST, &mut vcx);
    vcx.simulate_prompt_answer("Trust Folder");
    draw(&mut vcx);
    assert!(!vcx.has_pending_prompt(), "only the first-open prompt");
    vcx.update(|window, _| window.remove_window());

    // Undecided (a file's parent, so not asked as it opens), restricted.
    let (workbench, mut vcx) = on_file(&undecided, cx);
    let cx = &mut vcx;
    draw(cx);
    assert!(pill(&workbench, cx).is_some());

    // The pill asks the first-open question; Stay Restricted (as Escape,
    // the prompt's cancel button) leaves it undecided.
    click("status-item:trust", cx);
    let (_, detail) = cx.pending_prompt().expect("a prompt");
    assert!(
        detail.contains(&undecided.display().to_string()),
        "{detail}"
    );
    answer(TRUST_QUESTION, "Stay Restricted", cx);
    assert_eq!(decided(&undecided, cx), None);
    assert!(pill(&workbench, cx).is_some());

    // Trust records it trusted.
    click("status-item:trust", cx);
    answer(TRUST_QUESTION, "Trust", cx);
    assert_eq!(decided(&undecided, cx), Some(true));
    assert!(pill(&workbench, cx).is_none());

    // Trusted: Keep Trusted (and Escape) changes nothing; Untrust records
    // it untrusted.
    run_command(MANAGE_TRUST, cx);
    answer(UNTRUST_QUESTION, "Keep Trusted", cx);
    assert_eq!(decided(&undecided, cx), Some(true));
    run_command(MANAGE_TRUST, cx);
    answer(UNTRUST_QUESTION, "Untrust", cx);
    assert_eq!(decided(&undecided, cx), Some(false));
    assert!(pill(&workbench, cx).is_some());

    // Untrusted: the tree's shield asks too, and Stay Restricted leaves it
    // untrusted, focus still where it was.
    let focused = cx.update(|window, cx| workbench.focus_handle(cx).contains_focused(window, cx));
    click(RESTRICTED_ID, cx);
    let still = cx.update(|window, cx| workbench.focus_handle(cx).contains_focused(window, cx));
    assert_eq!(still, focused, "the shield takes no focus");
    answer(TRUST_QUESTION, "Stay Restricted", cx);
    assert_eq!(decided(&undecided, cx), Some(false));
    click(RESTRICTED_ID, cx);
    answer(TRUST_QUESTION, "Trust", cx);
    assert_eq!(decided(&undecided, cx), Some(true));

    // A new root not resolved yet: nothing to review.
    cx.update(|window, cx| {
        workbench.update(cx, |workbench, cx| {
            workbench.set_root(untrusted.clone(), window, cx)
        });
        assert!(
            workbench.read(cx).trust.folder().is_none(),
            "not resolved yet"
        );
    });
    run_command(MANAGE_TRUST, cx);
    assert!(!cx.has_pending_prompt());
    assert!(pill(&workbench, cx).is_some(), "resolved since");
}

#[gpui::test]
fn restricted_mode_is_named_and_described(cx: &mut TestAppContext) {
    let folders = Folders::new();
    let root = folders.folder("app", Some(false));
    folders.set(cx);
    let (workbench, mut vcx) = on_folder(&root, cx);
    let cx = &mut vcx;
    draw(cx);
    // The bar drawn afresh, not from its last frame, in the frame that
    // draws the tree, so both are recorded.
    let bar = workbench.read_with(cx, |workbench, _| workbench.status_bar().clone());
    cx.update(|window, cx| {
        fe_ui::clear_nodes(cx);
        bar.update(cx, |_, cx| cx.notify());
        window.draw(cx).clear(cx);
    });
    let nodes = cx.update(|window, cx| fe_ui::nodes(window, cx));
    let named: Vec<_> = (nodes.iter())
        .filter(|node| node.label == "Restricted Mode")
        .collect();
    assert_eq!(named.len(), 2, "the pill and the shield: {named:?}");
    let path = root.display().to_string();
    for node in named {
        assert_eq!(node.role, fe_ui::Role::Button, "{node:?}");
        let description = node.states.description.as_deref().unwrap_or_default();
        assert!(description.contains(&path), "{description}");
        assert!(
            description.contains("won't run this folder's code"),
            "{description}"
        );
    }

    // The pill's tooltip and the shield's follow the language.
    let tooltip = |workbench: &Entity<Workbench>, cx: &mut VisualTestContext| {
        let pill = pill(workbench, cx).expect("the pill");
        let shield = shield(workbench, cx).expect("the shield");
        (
            pill.text.to_string(),
            pill.tooltip.map(|t| t.to_string()),
            shield,
        )
    };
    let english = tooltip(&workbench, cx);
    assert!(english.1.as_deref().is_some_and(|t| t.contains(&path)));
    assert_eq!(english.2.1, english.1.clone().unwrap());
    let fake: Vec<kiln_l10n::LanguageIdentifier> = vec!["qps-ploc".parse().unwrap()];
    cx.update(|_, cx| kiln_platform::locale::set_locale(cx, &fake));
    draw(cx);
    let pseudo = tooltip(&workbench, cx);
    assert_ne!(pseudo.0, english.0);
    assert_ne!(pseudo.1, english.1);
    assert_ne!(pseudo.2, english.2);
    cx.update(|_, cx| kiln_platform::locale::set_locale(cx, &[]));
    draw(cx);
    assert_eq!(tooltip(&workbench, cx), english);
}

#[gpui::test]
fn the_pill_stays_beside_vims_command_line(cx: &mut TestAppContext) {
    let folders = Folders::new();
    let root = folders.folder("app", Some(false));
    let file = root.join("a.txt");
    std::fs::write(&file, "one\nfoo\n").unwrap();
    folders.set(cx);
    let (workbench, mut vcx) = on_folder(&root, cx);
    let cx = &mut vcx;
    let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
    cx.update(|window, cx| pane.update(cx, |pane, cx| pane.open(file.clone(), window, cx)));
    cx.update(|_, cx| fe_gpui::set_vim_enabled(cx, true));
    draw(cx);
    let has_pill =
        |cx: &mut VisualTestContext| left(&workbench, cx).contains(&StatusItem::TRUST.to_owned());

    for prefix in [":", "/", "?"] {
        cx.simulate_keystrokes(prefix);
        draw(cx);
        let line = bounds("vim-line", cx).unwrap_or_else(|| panic!("{prefix}: the line"));
        let pill = bounds("status-item:trust", cx).unwrap_or_else(|| panic!("{prefix}: the pill"));
        assert!(
            pill.right() <= line.left(),
            "{prefix}: {pill:?} before {line:?}"
        );
        assert!(has_pill(cx), "{prefix}");

        // Trusted and untrusted again while the line is open.
        cx.update(|_, cx| kiln_shell::trust::decide(&root, true, cx));
        draw(cx);
        assert!(bounds("vim-line", cx).is_some(), "{prefix}: the line stays");
        assert_eq!(bounds("status-item:trust", cx), None, "{prefix}");
        cx.update(|_, cx| kiln_shell::trust::decide(&root, false, cx));
        draw(cx);
        assert!(bounds("status-item:trust", cx).is_some(), "{prefix}: back");

        // Pressed, a frame drawn, then released: the trust prompt.
        let at = bounds("status-item:trust", cx).expect("the pill").center();
        cx.simulate_mouse_down(at, gpui::MouseButton::Left, Modifiers::none());
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.simulate_mouse_up(at, gpui::MouseButton::Left, Modifiers::none());
        cx.run_until_parked();
        answer(TRUST_QUESTION, "Stay Restricted", cx);
        assert_eq!(decided(&root, cx), Some(false), "{prefix}");
        if bounds("vim-line", cx).is_none() {
            cx.simulate_keystrokes(prefix);
            draw(cx);
        }

        cx.simulate_keystrokes("escape");
        draw(cx);
        assert_eq!(bounds("vim-line", cx), None, "{prefix}: closed");
        assert!(has_pill(cx), "{prefix}: on the bar again");
        assert_eq!(
            left(&workbench, cx).first().map(String::as_str),
            Some(StatusItem::TRUST)
        );
    }
}
