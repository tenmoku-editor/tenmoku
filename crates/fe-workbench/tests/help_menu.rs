//! The Help menu's commands: the documentation and the issue chooser go to
//! the browser (the test platform's opener records the URL), Keyboard
//! Shortcuts to the app's own tab. Each is also chosen from the installed
//! Help menu: the native one as on macOS, and the one drawn in the window
//! as on Linux and Windows.

mod support;

use std::path::Path;

use fe_command::Invocation;
use fe_gpui::{commands::RunCommand, menu::MenuCommand};
use fe_keymap::{DEFAULT_KEYMAP_PATH, DEFAULT_LINUX, Keymap, KeymapLayer, MenuBar};
use fe_test_support::draw_refreshed;
use fe_ui::{Role, nodes};
use fe_workbench::{ConfigDirOverride, Workbench};
use gpui::{Entity, OwnedMenuItem, TestAppContext, VisualTestContext};

const DOCS: &str = "https://tenmoku.dev/docs";
const CHOOSER: &str = "https://github.com/tenmoku-editor/tenmoku/issues/new/choose";

fn setup(cx: &mut TestAppContext) -> &mut VisualTestContext {
    workbench(cx).1
}

fn workbench(cx: &mut TestAppContext) -> (Entity<Workbench>, &mut VisualTestContext) {
    cx.update(|cx| {
        fe_gpui::init(cx);
        fe_workbench::init(cx);
        cx.set_global(ConfigDirOverride(None));
    });
    let (workbench, vcx) = support::window(cx, None);
    draw_refreshed(vcx);
    (workbench, vcx)
}

/// Installs `bar`, which the app's commands must all know.
fn install(bar: (Option<MenuBar>, Vec<fe_config::Diagnostic>), cx: &mut VisualTestContext) {
    let (bar, diagnostics) = bar;
    assert_eq!(diagnostics, []);
    cx.update(|_, cx| fe_gpui::menu::install(cx, bar.expect("menus")));
    cx.run_until_parked();
}

fn has_shortcuts_tab(cx: &mut VisualTestContext) -> bool {
    tabs(cx)
        .iter()
        .any(|label| label.contains("Keyboard Shortcuts"))
}

fn run(id: &str, cx: &mut VisualTestContext) {
    let run = RunCommand(Invocation::of(id).expect("a command ID"));
    cx.update(|window, cx| window.dispatch_action(Box::new(run), cx));
    cx.run_until_parked();
    draw_refreshed(cx);
}

fn opened(id: &str, cx: &mut TestAppContext) -> Option<String> {
    let cx = setup(cx);
    run(id, cx);
    cx.opened_url()
}

fn tabs(cx: &mut VisualTestContext) -> Vec<String> {
    cx.update(|window, cx| nodes(window, cx))
        .into_iter()
        .filter(|node| node.role == Role::Tab)
        .map(|node| node.label.to_string())
        .collect()
}

#[gpui::test]
fn documentation_opens_the_docs_url(cx: &mut TestAppContext) {
    assert_eq!(opened("help.open_documentation", cx).as_deref(), Some(DOCS));
}

#[gpui::test]
fn report_issue_opens_the_chooser_with_the_version(cx: &mut TestAppContext) {
    let url = opened("help.report_issue", cx).expect("a URL opened");
    let version = env!("CARGO_PKG_VERSION");
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    assert_eq!(url, format!("{CHOOSER}?version={version}&os={os}%20{arch}"));
}

#[gpui::test]
fn keyboard_shortcuts_opens_the_editor_not_a_url(cx: &mut TestAppContext) {
    let cx = setup(cx);
    assert!(!has_shortcuts_tab(cx));
    run("help.open_keyboard_shortcuts", cx);
    assert!(has_shortcuts_tab(cx), "{:?}", tabs(cx));
    assert_eq!(cx.opened_url(), None);
}

#[gpui::test]
fn help_urls_are_https_and_on_known_hosts(cx: &mut TestAppContext) {
    let cx = setup(cx);
    for id in ["help.open_documentation", "help.report_issue"] {
        run(id, cx);
        let url = cx.opened_url().expect("a URL opened");
        let rest = url.strip_prefix("https://").expect("https");
        let host = rest.split('/').next().unwrap_or_default();
        assert!(["tenmoku.dev", "github.com"].contains(&host), "{url}");
    }
}

#[gpui::test]
fn the_macos_help_menu_dispatches_each_item(cx: &mut TestAppContext) {
    let cx = setup(cx);
    let catalog = fe_workbench::command_catalog();
    install(fe_keymap::default_menus_macos(Some(&*catalog)), cx);
    let menus = cx.update(|_, cx| cx.get_menus()).expect("menus installed");
    let help = menus.last().expect("a menu");
    assert_eq!(help.name.as_ref(), "Help");
    let items: Vec<(String, MenuCommand)> = (help.items.iter())
        .filter_map(|item| match item {
            OwnedMenuItem::Action { name, action, .. } => {
                let action = action.as_any().downcast_ref::<MenuCommand>()?;
                Some((name.clone(), action.clone()))
            }
            _ => None,
        })
        .collect();
    let names: Vec<_> = items.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(
        names,
        [
            "Documentation",
            "Keyboard Shortcuts",
            "Report an Issue…",
            "What's New"
        ]
    );
    let choose = |name: &str, cx: &mut VisualTestContext| {
        let (_, action) = items.iter().find(|item| item.0 == name).expect("an item");
        let action = Box::new(action.clone());
        cx.update(|window, cx| window.dispatch_action(action, cx));
        cx.run_until_parked();
        draw_refreshed(cx);
    };

    // Keyboard Shortcuts first: nothing has opened a URL yet.
    choose("Keyboard Shortcuts", cx);
    assert!(has_shortcuts_tab(cx), "{:?}", tabs(cx));
    assert_eq!(cx.opened_url(), None);
    choose("Documentation", cx);
    assert_eq!(cx.opened_url().as_deref(), Some(DOCS));
    choose("Report an Issue…", cx);
    let url = cx.opened_url().expect("a URL opened");
    assert!(url.starts_with(CHOOSER), "{url}");
}

#[gpui::test]
fn the_in_window_help_menu_dispatches_each_item(cx: &mut TestAppContext) {
    let (workbench, cx) = workbench(cx);
    cx.update(|_, cx| {
        let (layer, _) = KeymapLayer::parse(Path::new(DEFAULT_KEYMAP_PATH), DEFAULT_LINUX, None);
        fe_gpui::set_user_keymap(cx, Keymap::from_layers([layer.expect("a keymap")]));
    });
    let catalog = fe_workbench::command_catalog();
    install(fe_keymap::default_menus_linux(Some(&*catalog)), cx);
    workbench.update(cx, |workbench, cx| workbench.set_menu_bar(true, cx));
    draw_refreshed(cx);
    // F10 opens the first menu and Left wraps to the last, Help, on its
    // first item; `downs` steps to another, over the separator.
    let choose = |downs: usize, cx: &mut VisualTestContext| {
        cx.simulate_keystrokes("f10 left");
        for _ in 0..downs {
            cx.simulate_keystrokes("down");
        }
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        draw_refreshed(cx);
    };

    choose(1, cx);
    assert!(has_shortcuts_tab(cx), "{:?}", tabs(cx));
    assert_eq!(cx.opened_url(), None);
    choose(0, cx);
    assert_eq!(cx.opened_url().as_deref(), Some(DOCS));
    choose(2, cx);
    let url = cx.opened_url().expect("a URL opened");
    assert!(url.starts_with(CHOOSER), "{url}");
}
