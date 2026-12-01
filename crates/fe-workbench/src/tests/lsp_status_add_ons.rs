//! The status item, restart and log of a document with an add-on beside
//! its primary, and the one-time toast for a missing add-on
//! (docs/decisions/q5j03ax2af-lsp-add-on-servers.md §6.3).

use fe_command::{ContextFrame, ContextStack, Invocation};
use fe_gpui::commands::RunCommand;
use fe_lsp::{ServerSpec, ServerStatus};
use gpui::{Entity, TestAppContext, VisualTestContext};
use kiln_shell::StatusSide;

use super::lsp_add_ons::{ADD_ON, AddOns, PRIMARY, STYLE, script};
use crate::{Workbench, lsp::hand_extension_servers};

/// The extension add-on the launcher never finds, and its npm package.
const MISSING: &str = "ext-vars";
const PACKAGE: &str = "ext-vars-npm";

fn run(s: &mut AddOns, id: &str) {
    let run = RunCommand(
        Invocation::of(id)
            .unwrap()
            .context(ContextStack::new().with(ContextFrame::new("workbench"))),
    );
    s.cx.update(|window, cx| window.dispatch_action(Box::new(run), cx));
    s.draw();
}

fn item(s: &mut AddOns) -> Option<String> {
    let bar = s.workbench.read_with(&s.cx, |w, _| w.status_bar().clone());
    let items = bar.read_with(&s.cx, |bar, _| bar.drawn(StatusSide::Right));
    (items.into_iter())
        .find(|(id, _)| id == crate::lsp::ITEM)
        .map(|(_, text)| text.to_string())
}

fn toasts(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Vec<String> {
    let layer = workbench.read_with(cx, |workbench, _| workbench.toasts().clone());
    layer.read_with(cx, |layer, _| {
        (layer.queue().shown().iter())
            .map(|entry| entry.toast.message.clone())
            .collect()
    })
}

/// Hands an extension add-on for CSS that no launcher finds.
fn hand_missing(s: &mut AddOns) {
    let mut spec = ServerSpec::new(MISSING, MISSING);
    spec.languages = vec!["css".into()];
    spec.add_on = true;
    spec.package = Some(PACKAGE.into());
    s.cx.update(|_, cx| hand_extension_servers(cx, vec![spec]));
    s.draw();
}

#[gpui::test]
fn status_item_shows_primary_state_when_primary_never_placed(cx: &mut TestAppContext) {
    let mut s = AddOns::new(cx, script(|_| {}), script(|_| {}), true);
    s.open(STYLE);
    s.draw();
    let text = item(&mut s).unwrap_or_default();
    // The lead's state, though the add-on runs beside it.
    assert!(text.starts_with(PRIMARY), "{text:?}");
    assert!(!text.contains(ADD_ON), "{text:?}");
}

#[gpui::test]
fn failed_add_on_appended_in_error_tone(cx: &mut TestAppContext) {
    let mut s = AddOns::new(cx, script(|_| {}), script(|_| {}), false);
    s.open_style();
    s.until("the lead to be ready", |s| item(s).is_none());
    let status = ServerStatus::Stopped(Some("crashed".into()));
    s.workbench
        .update(&mut s.cx, |w, cx| w.force_named_status(ADD_ON, status, cx));
    s.draw();
    let text = item(&mut s).expect("an item");
    assert_eq!(text, format!("{ADD_ON} stopped"));
    let bar = s.workbench.read_with(&s.cx, |w, _| w.status_bar().clone());
    let items = bar.read_with(&s.cx, |bar, cx| bar.items(cx));
    let shown = items.iter().find(|i| i.id == crate::lsp::ITEM).unwrap();
    assert_eq!(shown.tone, kiln_shell::StatusTone::Error);
}

#[gpui::test]
fn restart_and_log_reach_both_servers_by_name_and_root(cx: &mut TestAppContext) {
    let mut s = AddOns::new(cx, script(|_| {}), script(|_| {}), false);
    s.open_style();
    run(&mut s, "lsp.restart");
    s.primary.wait_initialized_at(1);
    s.add_on.wait_initialized_at(1);
    assert_eq!((s.primary.launches(), s.add_on.launches()), (2, 2));

    run(&mut s, "lsp.show_log");
    let picker = s
        .workbench
        .read_with(&s.cx, |w, cx| w.log_picker(cx))
        .expect("the log picker shows");
    let names = picker.read_with(&s.cx, |picker, _| picker.delegate.names());
    assert_eq!(names.len(), 2, "{names:?}");
    assert!(names[0].starts_with(PRIMARY), "{names:?}");
    assert!(names[1].starts_with(ADD_ON), "{names:?}");
    assert!(names[0].contains(" — "), "{names:?}");
}

#[gpui::test]
fn missing_add_on_raises_one_info_toast_naming_the_npm_package(cx: &mut TestAppContext) {
    let mut s = AddOns::new(cx, script(|_| {}), script(|_| {}), false);
    hand_missing(&mut s);
    s.open_style();
    s.until("the toast", |s| !toasts(&s.workbench, &mut s.cx).is_empty());
    let shown = toasts(&s.workbench, &mut s.cx);
    assert_eq!(shown.len(), 1, "{shown:?}");
    assert!(shown[0].contains(MISSING), "{shown:?}");
    let detail = s.workbench.read_with(&s.cx, |w, _| w.toasts().clone());
    let detail = detail.read_with(&s.cx, |layer, _| {
        layer.queue().shown()[0].toast.detail.clone()
    });
    assert!(detail.is_some_and(|d| d.contains(PACKAGE)));
}

#[gpui::test]
fn missing_add_on_toast_is_not_repeated_for_a_second_document_or_a_restart(
    cx: &mut TestAppContext,
) {
    let mut s = AddOns::new(cx, script(|_| {}), script(|_| {}), false);
    hand_missing(&mut s);
    s.open_style();
    s.until("the toast", |s| !toasts(&s.workbench, &mut s.cx).is_empty());
    s.until("the lead to be ready", |s| item(s).is_none());
    // No status text for it.
    assert_eq!(item(&mut s), None);

    s.open("src/theme.scss");
    s.open(STYLE);
    run(&mut s, "lsp.restart");
    s.draw();
    assert_eq!(toasts(&s.workbench, &mut s.cx).len(), 1);
    assert!(!item(&mut s).unwrap_or_default().contains(MISSING));
}
