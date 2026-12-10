//! Restore This Version: `timeline.restore` and the strip's button make the
//! buffer the chosen point's text as one undoable edit.

use std::time::{Duration, SystemTime};

use fe_buffer::{LocalHistory, Origin, local_history::Reason};
use fe_command::Invocation;
use fe_gpui::{DiffView, EditorView, commands::RunCommand};
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};

use super::file_timeline_view::{TimelineStrip, strip_of};
use crate::{
    Workbench,
    tests::{
        find_bar::{draw, editor, opened, pane, run},
        toasts,
    },
};

const RESTORE: &str = "timeline.restore";
const SAVED: &str = "ONE\ntwo\n";
const TYPED: &str = "xone\ntwo\n";

/// `a.txt` with one saved version, `x` typed since, and its Timeline tab
/// shown with that save's mark selected.
struct Shown<'a> {
    workbench: Entity<Workbench>,
    cx: &'a mut VisualTestContext,
    tab: Entity<EditorView>,
    strip: Entity<TimelineStrip>,
    _dirs: [tempfile::TempDir; 2],
}

fn shown(cx: &mut TestAppContext) -> Shown<'_> {
    let (dir, workbench, cx) = opened(cx, &[("a.txt", "one\ntwo\n")]);
    let store_dir = tempfile::tempdir().unwrap();
    let store = LocalHistory::new(store_dir.path().join("history"));
    cx.update(|_, cx| fe_gpui::pane_item::set_local_history(cx, Some(store.clone())));
    let tab = editor(&pane(&workbench, cx), cx);
    let path = tab.read_with(cx, |tab, _| tab.model().path().unwrap().to_owned());
    let at = SystemTime::now() - Duration::from_secs(3600);
    store
        .record(&path, SAVED.as_bytes(), Reason::Saved, at)
        .unwrap();
    cx.simulate_input("x");
    draw(cx);
    run("timeline.show", cx);

    let diff = workbench.read_with(cx, |workbench, cx| {
        (workbench.pane().read(cx).active_item())
            .and_then(|item| item.downcast_ref::<DiffView>().cloned())
            .expect("a diff view is shown")
    });
    let strip = cx.update(|_, cx| strip_of(&diff, cx)).expect("a strip");
    let saved = strip.read_with(cx, |strip, _| {
        (strip.marks().iter())
            .position(|mark| mark.label.starts_with("Saved"))
            .expect("the save is a mark")
    });
    strip.update(cx, |strip, cx| strip.select(saved, cx));
    draw(cx);
    Shown {
        workbench,
        cx,
        tab,
        strip,
        _dirs: [dir, store_dir],
    }
}

impl Shown<'_> {
    fn text(&mut self) -> String {
        self.tab
            .read_with(self.cx, |tab, _| tab.model().buffer().text().to_string())
    }

    fn click_button(&mut self) {
        let button = self.cx.debug_bounds("timeline-restore").expect("drawn");
        self.cx
            .simulate_click(button.center(), Modifiers::default());
        draw(self.cx);
    }
}

#[gpui::test]
fn restore_makes_the_buffer_the_version(cx: &mut TestAppContext) {
    let mut f = shown(cx);
    assert_eq!(f.text(), TYPED);

    run(RESTORE, f.cx);

    assert_eq!(f.text(), SAVED);
    assert!(
        f.tab
            .read_with(f.cx, |tab, _| tab.model().buffer().is_dirty())
    );
    run("editor.undo", f.cx);
    assert_eq!(f.text(), TYPED);

    // The strip's button does the same.
    f.click_button();
    assert_eq!(f.text(), SAVED);
    assert!(toasts(&f.workbench, f.cx).is_empty());
}

#[gpui::test]
fn restore_on_now_is_refused(cx: &mut TestAppContext) {
    let mut f = shown(cx);
    let now = f.strip.read_with(f.cx, |strip, _| strip.marks().len() - 1);
    f.strip.update(f.cx, |strip, cx| strip.select(now, cx));
    draw(f.cx);

    // Disabled, the button runs nothing.
    f.click_button();
    assert!(toasts(&f.workbench, f.cx).is_empty());

    run(RESTORE, f.cx);
    assert_eq!(
        toasts(&f.workbench, f.cx),
        ["Choose an earlier version on the timeline first."]
    );
    assert_eq!(f.text(), TYPED);
}

#[gpui::test]
fn buffer_edited_meanwhile_restores_nothing(cx: &mut TestAppContext) {
    let mut f = shown(cx);
    // The command runs as the update ends; its rows are diffed only once
    // the executor does, after the edit.
    f.cx.update(|window, cx| {
        let run = RunCommand(Invocation::of(RESTORE).unwrap());
        window.dispatch_action(Box::new(run), cx);
    });
    f.tab.update(f.cx, |tab, cx| {
        let model = tab.model_mut();
        model.sync_display();
        model.buffer_mut().edit([(0..0, "y")], Origin::User);
        cx.notify();
    });
    draw(f.cx);

    assert_eq!(f.text(), "yxone\ntwo\n");
    assert_eq!(
        toasts(&f.workbench, f.cx),
        ["a.txt changed while it was restored"]
    );
}
