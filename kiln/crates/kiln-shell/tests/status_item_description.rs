// SPDX-License-Identifier: Apache-2.0

//! A status item's description: carried to its AccessKit node after its
//! name, or its text if it has none, and absent from an item without one.

use gpui::{
    Context, ElementId, IntoElement, ParentElement as _, Render, Styled as _, TestAppContext,
    Window, div,
};
use kiln_shell::{Icon, StatusItem, StatusSide, status};
use kiln_ui::{Node, Role};

struct Bar(Vec<StatusItem>);

impl Render for Bar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(div().flex_1())
            .child(status::status_bar(self.0.clone(), cx))
    }
}

fn node<'a>(nodes: &'a [Node], id: &str) -> Option<&'a Node> {
    let id = ElementId::Name(format!("status-marked:{id}").into());
    nodes.iter().find(|node| node.id == id)
}

#[gpui::test]
fn a_described_item_carries_its_description(cx: &mut TestAppContext) {
    let items = vec![
        StatusItem::new("restricted", StatusSide::Left, 0, "Restricted Mode")
            .icon(Icon::ShieldAlert)
            .description("Language servers and tasks are off in this folder"),
        StatusItem::new("named", StatusSide::Left, 1, "")
            .icon(Icon::ShieldAlert)
            .name("Restricted")
            .description("Untrusted folder"),
        StatusItem::new("bell", StatusSide::Right, 0, "")
            .icon(Icon::Bell)
            .name("No notifications"),
        StatusItem::new("plain", StatusSide::Right, 1, "Plain"),
    ];
    let (_, cx) = cx.add_window_view(|_, _| Bar(items));
    cx.run_until_parked();
    let nodes = cx.update(|window, cx| kiln_ui::nodes(window, cx));

    // Named by its text, with no name of its own.
    let described = node(&nodes, "restricted").expect("a node");
    assert_eq!(described.role, Role::Label);
    assert_eq!(described.label, "Restricted Mode");
    assert_eq!(
        described.states.description.as_deref(),
        Some("Language servers and tasks are off in this folder")
    );
    let named = node(&nodes, "named").expect("a node");
    assert_eq!(named.label, "Restricted");
    assert_eq!(named.states.description.as_deref(), Some("Untrusted folder"));

    // Without one: a named item's node has none, and a plain item still
    // makes no node.
    let bell = node(&nodes, "bell").expect("a node");
    assert_eq!(bell.label, "No notifications");
    assert_eq!(bell.states.description, None);
    assert_eq!(node(&nodes, "plain"), None);
}
