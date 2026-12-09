// SPDX-License-Identifier: Apache-2.0

//! The clipboard log: `write_text` writes the clipboard and records the
//! text when a log is installed and recording, and a TextField's copy and
//! cut go through it, a masked field's never.

use gpui::{
    AppContext as _, Context, Entity, Focusable as _, IntoElement, ParentElement as _, Render,
    Styled as _, TestAppContext, VisualTestContext, Window, div, px,
};
use kiln_ui::TextField;
use kiln_ui::clipboard::{
    self, ClipboardLog, Limits, Origin, OriginKind, history, set_recording, write_text,
};

/// The recorded texts and their origins' kinds, top to bottom.
fn recorded(cx: &gpui::App) -> Vec<(String, OriginKind)> {
    let history = history(cx).expect("a log is installed");
    let history = history.borrow();
    (history.entries())
        .map(|entry| (entry.text.to_string(), entry.origin.kind))
        .collect()
}

fn clipboard_text(cx: &mut TestAppContext) -> Option<String> {
    cx.read_from_clipboard().and_then(|item| item.text())
}

#[gpui::test]
fn write_text_writes_and_records(cx: &mut TestAppContext) {
    cx.update(|cx| ClipboardLog::install(cx, Limits::default()));
    let observed = std::rc::Rc::new(std::cell::Cell::new(0));
    let _observer = cx.update(|cx| {
        let observed = observed.clone();
        cx.observe_global::<ClipboardLog>(move |_| observed.set(observed.get() + 1))
    });

    cx.update(|cx| write_text(cx, "hello".into(), Origin::new(OriginKind::Copy)));
    cx.run_until_parked();
    assert_eq!(clipboard_text(cx).as_deref(), Some("hello"));
    cx.update(|cx| {
        assert_eq!(recorded(cx), [("hello".into(), OriginKind::Copy)]);
        assert_eq!(clipboard::generation(cx), 1);
        assert!(clipboard::is_recording(cx));
    });
    assert!(observed.get() >= 1);

    // A sensitive text is written but never recorded.
    let secret = Origin {
        sensitive: true,
        ..Origin::new(OriginKind::Copy)
    };
    cx.update(|cx| write_text(cx, "sk-ant-x".into(), secret));
    assert_eq!(clipboard_text(cx).as_deref(), Some("sk-ant-x"));
    cx.update(|cx| {
        assert_eq!(recorded(cx), [("hello".into(), OriginKind::Copy)]);
        assert_eq!(clipboard::generation(cx), 1);
    });

    // record alone leaves the clipboard; update changes the history and
    // counts as a change.
    cx.update(|cx| clipboard::record(cx, "seen", Origin::new(OriginKind::External)));
    assert_eq!(clipboard_text(cx).as_deref(), Some("sk-ant-x"));
    cx.update(|cx| {
        assert_eq!(
            recorded(cx),
            [
                ("seen".into(), OriginKind::External),
                ("hello".into(), OriginKind::Copy),
            ]
        );
        assert_eq!(
            clipboard::update(cx, |history| history.clear(false)),
            Some(())
        );
        assert!(recorded(cx).is_empty());
        assert_eq!(clipboard::generation(cx), 3);
    });
}

#[gpui::test]
fn with_no_log_write_text_only_writes(cx: &mut TestAppContext) {
    cx.update(|cx| {
        write_text(cx, "hello".into(), Origin::new(OriginKind::Copy));
        assert!(history(cx).is_none());
        assert!(!clipboard::is_recording(cx));
        assert_eq!(clipboard::generation(cx), 0);
        // Nothing to stop or change.
        set_recording(cx, false);
        assert_eq!(clipboard::update(cx, |history| history.len()), None);
    });
    assert_eq!(clipboard_text(cx).as_deref(), Some("hello"));
}

#[gpui::test]
fn not_recording_writes_without_recording(cx: &mut TestAppContext) {
    cx.update(|cx| {
        ClipboardLog::install(cx, Limits::default());
        set_recording(cx, false);
        assert!(!clipboard::is_recording(cx));
        write_text(cx, "hello".into(), Origin::new(OriginKind::Copy));
        clipboard::record(cx, "seen", Origin::new(OriginKind::External));
        assert!(recorded(cx).is_empty());
    });
    assert_eq!(clipboard_text(cx).as_deref(), Some("hello"));

    cx.update(|cx| {
        set_recording(cx, true);
        write_text(cx, "again".into(), Origin::new(OriginKind::Cut));
        assert_eq!(recorded(cx), [("again".into(), OriginKind::Cut)]);
    });
}

struct Host {
    field: Entity<TextField>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().w(px(200.)).child(self.field.clone())
    }
}

/// A focused TextField, `masked` or not, with the log installed.
fn open(cx: &mut TestAppContext, masked: bool) -> (Entity<TextField>, &mut VisualTestContext) {
    cx.update(|cx| {
        cx.bind_keys(TextField::key_bindings(false));
        ClipboardLog::install(cx, Limits::default());
    });
    let (host, cx) = cx.add_window_view(|window, cx| Host {
        field: cx.new(|cx| TextField::new(window, cx).masked(masked)),
    });
    let field = host.read_with(cx, |host, _| host.field.clone());
    cx.update(|window, cx| {
        window.activate_window();
        window.focus(&field.focus_handle(cx), cx);
    });
    cx.run_until_parked();
    (field, cx)
}

#[gpui::test]
fn a_text_fields_copy_and_cut_are_recorded(cx: &mut TestAppContext) {
    let (field, cx) = open(cx, false);
    cx.simulate_input("hello world");
    cx.simulate_keystrokes("secondary-a secondary-c");
    assert_eq!(
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .as_deref(),
        Some("hello world")
    );
    cx.update(|_, cx| assert_eq!(recorded(cx), [("hello world".into(), OriginKind::Copy)]));

    // Cut the last word.
    cx.simulate_keystrokes("end shift-left shift-left shift-left shift-left shift-left");
    cx.simulate_keystrokes("secondary-x");
    assert_eq!(
        field.read_with(cx, |field, _| field.value().to_string()),
        "hello "
    );
    assert_eq!(
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .as_deref(),
        Some("world")
    );
    cx.update(|_, cx| {
        assert_eq!(
            recorded(cx),
            [
                ("world".into(), OriginKind::Cut),
                ("hello world".into(), OriginKind::Copy),
            ]
        )
    });

    // Copying with nothing selected records nothing.
    cx.simulate_keystrokes("end secondary-c");
    cx.update(|_, cx| assert_eq!(recorded(cx).len(), 2));
}

#[gpui::test]
fn a_masked_fields_copy_records_nothing(cx: &mut TestAppContext) {
    let (field, cx) = open(cx, true);
    cx.simulate_input("sk-ant-x");
    cx.simulate_keystrokes("secondary-a secondary-c");
    cx.simulate_keystrokes("secondary-x");
    assert_eq!(
        field.read_with(cx, |field, _| field.value().to_string()),
        "sk-ant-x"
    );
    assert_eq!(cx.read_from_clipboard().and_then(|item| item.text()), None);
    cx.update(|_, cx| {
        assert!(recorded(cx).is_empty());
        assert_eq!(clipboard::generation(cx), 0);
    });
}
