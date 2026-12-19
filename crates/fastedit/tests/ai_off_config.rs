//! With `[experimental] ai = false` the shipped keymap and menus lead to no
//! AI command, and the config still sets up cleanly.

#[allow(dead_code)]
#[path = "../src/config.rs"]
mod config;
#[allow(dead_code)]
#[path = "../src/theme.rs"]
mod theme;

use fe_config::SettingsStore;
use fe_gpui::fe_keymap::ai::is_ai_command;
use kiln::core::Os;

#[gpui::test]
fn the_ai_off_config_is_clean_and_has_no_ai_keys_or_menu_items(cx: &mut gpui::TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let user = dir.path().join("settings.toml");
    std::fs::write(&user, "[experimental]\nai = false\n").unwrap();
    cx.update(|cx| {
        config::register_commands(cx);
        let config = config::shipped(SettingsStore::load(Some(user), None));
        kiln::testing::assert_clean_config(&config, cx);
        for os in [Os::MacOs, Os::Linux] {
            let (bar, _) = config.menu_bar_for(os, None);
            let view = bar.menu("View").expect("the View menu stays");
            assert!(view.item("terminal.toggle").is_some(), "{os:?}");
            assert!(view.item("chat.open").is_none(), "{os:?}");
            assert!(view.item("chat.setup").is_none(), "{os:?}");
            let (keymap, _) = config.keymap_for(os, None);
            let ai: Vec<_> = keymap
                .bindings()
                .iter()
                .filter(|b| is_ai_command(b.command.as_str()))
                .collect();
            assert!(ai.is_empty(), "{os:?}: {ai:?}");
        }
    });
}
