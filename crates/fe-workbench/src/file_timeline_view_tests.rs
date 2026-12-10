//! File: Show Timeline: `timeline.show` opens a Timeline tab, a diff view of
//! the file at the point a strip selects against its buffer, which follows
//! the strip, the newest point asked for winning.

use std::{path::PathBuf, time::Duration};

use fe_buffer::{LocalHistory, Origin};
use fe_gpui::{DiffView, EditorView};
use gpui::{Entity, TestAppContext, VisualTestContext};

use super::file_timeline_view::{TimelineStrip, strip_of};
use crate::{
    Workbench,
    tests::{
        find_bar::{draw, editor, opened, pane, run},
        toasts,
    },
};

const SHOW: &str = "timeline.show";

/// `a.txt` open with `one\n`, a local history store installed, no
/// repository.
struct Fixture<'a> {
    workbench: Entity<Workbench>,
    cx: &'a mut VisualTestContext,
    path: PathBuf,
    tab: Entity<EditorView>,
    _dir: tempfile::TempDir,
    _store_dir: tempfile::TempDir,
}

fn fixture(cx: &mut TestAppContext) -> Fixture<'_> {
    let (dir, workbench, cx) = opened(cx, &[("a.txt", "one\n")]);
    let store_dir = tempfile::tempdir().unwrap();
    let store = LocalHistory::new(store_dir.path().join("history"));
    cx.update(|_, cx| fe_gpui::pane_item::set_local_history(cx, Some(store)));
    let tab = editor(&pane(&workbench, cx), cx);
    let path = tab.read_with(cx, |tab, _| tab.model().path().unwrap().to_owned());
    Fixture {
        workbench,
        cx,
        path,
        tab,
        _dir: dir,
        _store_dir: store_dir,
    }
}

impl Fixture<'_> {
    /// Types `text` at the end of the buffer: one undo state.
    fn append(&mut self, text: &str) {
        self.tab.update(self.cx, |tab, cx| {
            let model = tab.model_mut();
            model.sync_display();
            let mut buffer = model.buffer_mut();
            let end = buffer.len();
            buffer.edit([(end..end, text)], Origin::User).unwrap();
            drop(buffer);
            cx.notify();
        });
        draw(self.cx);
    }

    /// Lets the strip look at the buffer again, as it does every 250 ms
    /// while Now is shown.
    fn wait(&mut self) {
        self.cx.executor().advance_clock(Duration::from_millis(300));
        draw(self.cx);
    }

    /// Saves the file, which local history keeps.
    fn save(&mut self) {
        run("editor.save", self.cx);
        draw(self.cx);
    }

    /// Saved twice and edited: `one\ntwo\n` saved, `three\n` typed,
    /// `four\n` typed and saved, `five\n` typed.
    fn saved_twice_and_edited(&mut self) {
        self.append("two\n");
        self.save();
        self.append("three\n");
        self.append("four\n");
        self.save();
        self.append("five\n");
    }

    fn tab_count(&mut self) -> usize {
        pane(&self.workbench, self.cx).read_with(self.cx, |pane, _| pane.tabs().len())
    }

    fn diff(&mut self) -> Entity<DiffView> {
        self.workbench.read_with(self.cx, |workbench, cx| {
            (workbench.pane().read(cx).active_item())
                .and_then(|item| item.downcast_ref::<DiffView>().cloned())
                .expect("a diff view is shown")
        })
    }

    fn strip(&mut self) -> Entity<TimelineStrip> {
        let diff = self.diff();
        self.cx
            .update(|_, cx| strip_of(&diff, cx))
            .expect("the diff view has a timeline strip")
    }

    fn labels(&mut self) -> Vec<String> {
        let strip = self.strip();
        strip.read_with(self.cx, |strip, _| {
            (strip.marks().iter())
                .map(|mark| mark.label.to_string())
                .collect()
        })
    }

    /// The index of the first mark whose label starts with `prefix`.
    fn mark(&mut self, prefix: &str) -> usize {
        let labels = self.labels();
        (labels.iter())
            .position(|label| label.starts_with(prefix))
            .unwrap_or_else(|| panic!("no mark {prefix:?} in {labels:?}"))
    }

    fn select(&mut self, ix: usize) {
        let strip = self.strip();
        strip.update(self.cx, |strip, cx| strip.select(ix, cx));
        draw(self.cx);
    }

    fn left_text(&mut self) -> String {
        let diff = self.diff();
        let left = diff.read_with(self.cx, |diff, _| diff.left().clone());
        left.read_with(self.cx, |left, _| left.model().buffer().text().to_string())
    }

    fn left_title(&mut self) -> String {
        let diff = self.diff();
        diff.read_with(self.cx, |diff, _| diff.titles()[0].to_string())
    }

    fn hunks(&mut self) -> usize {
        let diff = self.diff();
        diff.read_with(self.cx, |diff, _| diff.diff().hunks().len())
    }

    /// The marks the file's timeline has now, Now's included.
    async fn points_now(&mut self) -> usize {
        let (path, tab) = (self.path.clone(), self.tab.clone());
        let read = self.workbench.update(self.cx, |workbench, cx| {
            workbench.read_timeline(&path, &tab, cx)
        });
        read.await.points.len() + 1
    }
}

#[gpui::test]
async fn show_opens_a_timeline_tab(cx: &mut TestAppContext) {
    let mut f = fixture(cx);
    f.saved_twice_and_edited();
    let marks = f.points_now().await;
    assert!(marks > 3, "saves and edits are points: {marks}");

    run(SHOW, f.cx);
    assert_eq!(f.tab_count(), 2);
    let diff = f.diff();
    let (left, right) = diff.read_with(f.cx, |diff, _| (diff.left().clone(), diff.right().clone()));
    assert!(left.read_with(f.cx, |left, _| left.is_read_only()));
    // The right side is the file's buffer: an edit in the tab shows there.
    f.append("six\n");
    let right_text = right.read_with(f.cx, |right, _| right.model().buffer().text().to_string());
    assert_eq!(right_text, "one\ntwo\nthree\nfour\nfive\nsix\n");
    assert_eq!(f.tab_count(), 2);

    let strip = f.strip();
    let (labels, selected, loaded) = strip.read_with(f.cx, |strip, _| {
        let labels: Vec<String> = (strip.marks().iter())
            .map(|mark| mark.label.to_string())
            .collect();
        (labels, strip.selected(), strip.loaded())
    });
    assert!(loaded);
    assert_eq!(labels.len(), marks, "a mark per point plus Now: {labels:?}");
    assert_eq!(labels.last().map(String::as_str), Some("Now"));
    // The newest point before Now is selected, and titles the left side.
    assert_eq!(selected, marks - 2);
    assert_eq!(f.left_title(), labels[marks - 2]);

    // Again, from the file's tab: the same tab is shown.
    f.workbench.update_in(f.cx, |workbench, window, cx| {
        let pane = workbench.pane().clone();
        pane.update(cx, |pane, cx| pane.activate(0, window, cx));
    });
    draw(f.cx);
    run(SHOW, f.cx);
    assert_eq!(f.tab_count(), 2);
    assert_eq!(f.diff(), diff);
    // And from the Timeline tab itself.
    run(SHOW, f.cx);
    assert_eq!(f.tab_count(), 2);
    assert_eq!(f.diff(), diff);
}

#[gpui::test]
async fn scrubbing_shows_the_file_then(cx: &mut TestAppContext) {
    let mut f = fixture(cx);
    f.saved_twice_and_edited();
    run(SHOW, f.cx);

    // The first save: its text, titled with its label.
    let saved = f.mark("Saved");
    f.select(saved);
    assert_eq!(f.left_text(), "one\ntwo\n");
    assert_eq!(f.left_title(), f.labels()[saved]);
    assert!(f.hunks() > 0);

    // An undo state: the text at that change.
    let change = f.mark("Change 2 ");
    f.select(change);
    assert_eq!(f.left_text(), "one\ntwo\nthree\n");
    assert_eq!(f.left_title(), f.labels()[change]);

    // Now: the buffer's text, no differences.
    let now = f.labels().len() - 1;
    f.select(now);
    assert_eq!(f.left_text(), "one\ntwo\nthree\nfour\nfive\n");
    assert_eq!(f.left_title(), "Now");
    assert_eq!(f.hunks(), 0);
}

#[gpui::test]
async fn latest_read_wins(cx: &mut TestAppContext) {
    let mut f = fixture(cx);
    f.saved_twice_and_edited();
    run(SHOW, f.cx);
    let labels = f.labels();
    let saves: Vec<usize> = (labels.iter().enumerate())
        .filter(|(_, label)| label.starts_with("Saved"))
        .map(|(ix, _)| ix)
        .collect();
    let [first, second] = saves[..] else {
        panic!("two saves: {labels:?}");
    };
    let change = f.mark("Change 2 ");
    let strip = f.strip();
    let landed = strip.read_with(f.cx, |strip, _| strip.texts_landed());

    // Three marks in one frame: the first's read is in flight as the
    // others are asked for, so only the third's text lands.
    strip.update(f.cx, |strip, cx| {
        strip.select(first, cx);
        strip.select(second, cx);
        strip.select(change, cx);
    });
    draw(f.cx);

    assert_eq!(f.left_text(), "one\ntwo\nthree\n");
    assert_eq!(f.left_title(), f.labels()[change]);
    let landed_now = strip.read_with(f.cx, |strip, _| strip.texts_landed());
    assert_eq!(landed_now, landed + 1, "the first two reads were dropped");
}

#[gpui::test]
fn untitled_buffer_answers_e32(cx: &mut TestAppContext) {
    let f = fixture(cx);
    run("workbench.new_file", f.cx);
    let before = pane(&f.workbench, f.cx).read_with(f.cx, |pane, _| pane.tabs().len());

    run(SHOW, f.cx);

    let after = pane(&f.workbench, f.cx).read_with(f.cx, |pane, _| pane.tabs().len());
    assert_eq!(after, before);
    assert_eq!(toasts(&f.workbench, f.cx), ["E32: No file name"]);
}

#[gpui::test]
fn no_history_shows_the_empty_line(cx: &mut TestAppContext) {
    let mut f = fixture(cx);

    run(SHOW, f.cx);

    let strip = f.strip();
    let (labels, line) = strip.read_with(f.cx, |strip, _| {
        let labels: Vec<String> = (strip.marks().iter())
            .map(|mark| mark.label.to_string())
            .collect();
        (labels, strip.empty_line().map(|line| line.to_string()))
    });
    assert_eq!(labels, ["Now"]);
    assert_eq!(
        line.as_deref(),
        Some("No earlier versions of this file: saves, edits and commits will appear here.")
    );
    assert_eq!(f.left_text(), "one\n");
    assert_eq!(f.hunks(), 0);
}

#[gpui::test]
fn now_follows_the_buffer(cx: &mut TestAppContext) {
    let mut f = fixture(cx);
    // No points: Now is selected as the list lands.
    run(SHOW, f.cx);
    assert_eq!(f.labels(), ["Now"]);

    // An edit while Now is selected shows on the left too.
    f.append("two\n");
    f.wait();
    assert_eq!(f.left_text(), "one\ntwo\n");
    assert_eq!(f.left_title(), "Now");
    assert_eq!(f.hunks(), 0);

    // As after another mark: Now chosen again follows edits again.
    f.save();
    f.append("three\n");
    run(SHOW, f.cx);
    let saved = f.mark("Saved");
    f.select(saved);
    assert_eq!(f.left_text(), "one\ntwo\n");
    let now = f.labels().len() - 1;
    f.select(now);
    f.append("four\n");
    f.wait();
    assert_eq!(f.left_text(), "one\ntwo\nthree\nfour\n");
    assert_eq!(f.hunks(), 0);
    // A point selected again stops following.
    f.select(saved);
    f.append("five\n");
    f.wait();
    assert_eq!(f.left_text(), "one\ntwo\n");
}

#[gpui::test]
fn a_staged_diff_opens_the_working_file(cx: &mut TestAppContext) {
    use crate::workbench::git_diff::git_diff_tests::{diff, fixture, window};

    let dir = fixture();
    let (workbench, mut vcx) = window(cx, dir.path(), None);
    let cx = &mut vcx;
    // The Changes panel's first row: `a.rs` staged, HEAD against the
    // index, with no editor of the file open.
    run("git.show_changes", cx);
    cx.simulate_keystrokes("down");
    draw(cx);
    cx.simulate_keystrokes("enter");
    draw(cx);
    let staged = diff(&workbench, cx);
    let title = staged.read_with(cx, |staged, cx| {
        kiln_shell::PaneItem::tab_title(staged, cx).to_string()
    });
    assert_eq!(title, "a.rs (HEAD ↔ Index)");
    let tabs = pane(&workbench, cx).read_with(cx, |pane, _| pane.tabs().len());

    run(SHOW, cx);

    // Against the file on disk, not the index: its own, editable.
    let timeline = diff(&workbench, cx);
    assert_ne!(timeline, staged);
    assert!(cx.update(|_, cx| strip_of(&timeline, cx)).is_some());
    let right = timeline.read_with(cx, |timeline, _| timeline.right().clone());
    let working = std::fs::read_to_string(dir.path().join("a.rs")).unwrap();
    let (text, path, read_only) = right.read_with(cx, |right, _| {
        let model = right.model();
        (
            model.buffer().text().to_string(),
            model.path().map(ToOwned::to_owned),
            right.is_read_only(),
        )
    });
    assert_eq!(text, working);
    assert_eq!(path.as_deref(), Some(dir.path().join("a.rs").as_path()));
    assert!(!read_only);
    let tabs_now = pane(&workbench, cx).read_with(cx, |pane, _| pane.tabs().len());
    assert_eq!(tabs_now, tabs + 1);

    // Again, from the Timeline tab: the same tab.
    run(SHOW, cx);
    assert_eq!(diff(&workbench, cx), timeline);
    let again = pane(&workbench, cx).read_with(cx, |pane, _| pane.tabs().len());
    assert_eq!(again, tabs + 1);
}
