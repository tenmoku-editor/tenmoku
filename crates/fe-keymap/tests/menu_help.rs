//! The Help menu's items, in order, on macOS and on Linux and Windows.

use fe_keymap::{ItemKind, MenuBar};

fn check(bar: MenuBar, os: &str) {
    let help = bar.menus.last().expect("a menu");
    assert_eq!(help.title_key.as_deref(), Some("keymap-menu-help"), "{os}");
    // A separator reads "-".
    let items: Vec<_> = (help.items.iter())
        .map(|item| match item.command() {
            Some(item) => (item.command.as_str(), item.title.as_str()),
            None => {
                assert_eq!(item.kind, ItemKind::Separator, "{os}");
                ("-", "")
            }
        })
        .collect();
    assert_eq!(
        items,
        [
            ("help.open_documentation", "Documentation"),
            ("help.open_keyboard_shortcuts", "Keyboard Shortcuts"),
            ("help.report_issue", "Report an Issue…"),
            ("-", ""),
            ("app.show_whats_new", "What's New"),
        ],
        "{os}"
    );
}

#[test]
fn help_menu_order_on_macos() {
    let (bar, diagnostics) = fe_keymap::default_menus_macos(None);
    assert_eq!(diagnostics, []);
    check(bar.expect("menus"), "macOS");
}

#[test]
fn help_menu_order_on_linux() {
    let (bar, diagnostics) = fe_keymap::default_menus_linux(None);
    assert_eq!(diagnostics, []);
    check(bar.expect("menus"), "Linux");
}
