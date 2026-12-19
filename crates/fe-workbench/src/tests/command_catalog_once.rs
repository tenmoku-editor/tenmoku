//! [`crate::init`] builds the command list and the full catalog once, and
//! shares them.

use std::rc::Rc;

use fe_command::{CommandId, Value};
use gpui::TestAppContext;

use crate::{CATALOGS_BUILT, LISTS_BUILT, ListedCommands};

fn init(cx: &mut TestAppContext) {
    cx.update(|cx| {
        fe_gpui::init(cx);
        crate::init(cx);
    });
}

#[gpui::test]
fn init_builds_the_command_list_once(cx: &mut TestAppContext) {
    init(cx);
    assert_eq!(LISTS_BUILT.get(), 1);
    cx.update(|cx| {
        let listed = &cx.global::<ListedCommands>().0;
        assert!(!listed.is_empty());
        // What fe-gpui's which-key popup titles each by: the commit box's
        // is one only the host's list holds.
        for meta in listed {
            assert_eq!(
                fe_gpui::which_key::command_title(meta.id.as_str(), cx),
                meta.label().to_string(),
                "{}",
                meta.id
            );
        }
        assert!((listed.iter()).any(|meta| meta.id.as_str() == crate::git_panel::COMMIT_COMMAND));
    });
}

#[gpui::test]
fn the_shared_catalog_is_the_one_init_installs(cx: &mut TestAppContext) {
    init(cx);
    let shared = crate::shared_command_catalog();
    assert_eq!(CATALOGS_BUILT.get(), 1);
    assert!(Rc::ptr_eq(&shared, &crate::shared_command_catalog()));
    // This thread's, the one in hand, and fe-gpui's host catalog.
    assert_eq!(Rc::strong_count(&shared), 3);

    let fresh = crate::command_catalog();
    for id in [
        "editor.cut",
        "editor.insert",
        "project_panel.focus",
        "chat.send",
        "nope.nothing",
    ] {
        let id = CommandId::parse(id).unwrap();
        assert_eq!(
            shared.check(&id, &Value::Null),
            fresh.check(&id, &Value::Null),
            "{id}"
        );
    }
}
