//! File: Show Timeline (design-timeline.md, part 4): `timeline.show` opens
//! a Timeline tab for the active file, a [`DiffView`] whose right side is the
//! file's buffer and whose left side, read-only, is the file at the point
//! chosen on a [`TimelineStrip`] across its top: the kiln-ui [`Scrubber`],
//! a mark for each point of the file's timeline (`file_timeline.rs`), its
//! commits, local history entries and undo states, oldest left, and **Now**
//! right.
//!
//! Moving the handle titles the left side with the point's label and reads
//! its text, one read at a time, the newest point asked for winning: a read
//! that lands after another point was chosen is dropped and the newest one
//! read. The text lands as one edit of the span that changed, so the diff
//! view re-diffs as on any edit. The list is a snapshot of when the tab
//! opened; running `timeline.show` again reads it again.
//!
//! Restore This Version, the strip's button and `timeline.restore`, makes
//! the buffer the chosen point's text, as local history's restore does.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use fe_buffer::{Buffer, Origin, Version};
use fe_command::Invocation;
use fe_editor::{EditorModel, text_diff::Side};
use fe_gpui::{DiffSide, DiffView, commands::RunCommand};
use fe_ui::{ActiveTheme as _, Button, Icon, Scrubber, ScrubberMark, ScrubberStyle, UI_SMALL};
use gpui::{
    AppContext as _, Context, Entity, FocusHandle, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, Styled as _, Subscription, Task,
    WeakEntity, Window, div, prelude::FluentBuilder as _, px,
};
use kiln_l10n::{text, tr, verbatim};

use super::Workbench;
use super::file_timeline::{Point, Source, TextOf, Timeline, day, label};
use crate::{
    workbench::git_commands::commit_rows,
    workbench::{
        git_diff::changed_span,
        toast::{self, Toast},
    },
};

/// How often, while Now is shown, the buffer is looked at for an edit made
/// in another editor of it, which tells nothing else: as often as the diff
/// view looks.
const FOLLOW: Duration = Duration::from_millis(250);

/// A mark's tallest tick: a commit's. The scrubber cuts it to fit.
const FULL: f32 = 18.;

/// The command the strip's button runs.
const RESTORE: &str = "timeline.restore";

/// The strip's mark styles, by [`style_of`]'s index.
const COMMIT: usize = 0;
const HISTORY: usize = 1;
const UNDO: usize = 2;
const NOW: usize = 3;

/// The style of a mark for `point`: its first source's.
fn style_of(point: &Point) -> usize {
    match point.sources.first() {
        Some(Source::Commit { .. }) => COMMIT,
        Some(Source::History { .. }) => HISTORY,
        Some(Source::Undo { .. }) | None => UNDO,
    }
}

/// The Timeline tab's strip: the scrubber over the file's points, and the
/// reads of the text at the one selected.
pub(crate) struct TimelineStrip {
    workbench: WeakEntity<Workbench>,
    diff: WeakEntity<DiffView>,
    path: PathBuf,
    focus: FocusHandle,
    /// The file's points, oldest first, as the tab last read them.
    points: Vec<Point>,
    /// A mark per point, then Now's.
    marks: Vec<ScrubberMark>,
    /// Whether the points have been read.
    loaded: bool,
    /// The mark selected: an index into `marks`, Now being the last.
    selected: usize,
    /// Bumped by each mark selected: a read for an older one is dropped.
    generation: u64,
    /// Whether a read of a point's text is in flight.
    reading: bool,
    /// How many texts have landed on the left side.
    landed: usize,
    /// Whether the left side has the selected point's text: not while its
    /// read is in flight, nor after it failed.
    current: bool,
    /// While Now is selected and shown, the buffer's version the left side
    /// has: an edit since is copied across.
    now_shown: Option<Version>,
    _load: Task<()>,
    _read: Task<()>,
    /// While Now is shown, looks at the buffer every [`FOLLOW`].
    _follow: Task<()>,
    /// Hears the diff view move on, as an edit in its sides does.
    _diff_changed: Subscription,
}

impl TimelineStrip {
    fn new(
        workbench: WeakEntity<Workbench>,
        diff: &Entity<DiffView>,
        path: PathBuf,
        cx: &mut Context<Self>,
    ) -> Self {
        let diff_changed = cx.observe(diff, |strip, _, cx| strip.follow_now(cx));
        let mut strip = Self {
            workbench,
            diff: diff.downgrade(),
            path,
            focus: cx.focus_handle(),
            points: Vec::new(),
            marks: Vec::new(),
            loaded: false,
            selected: 0,
            generation: 0,
            reading: false,
            landed: 0,
            current: false,
            now_shown: None,
            _load: Task::ready(()),
            _read: Task::ready(()),
            _follow: Task::ready(()),
            _diff_changed: diff_changed,
        };
        strip.marks = strip.marks_of(&[], commit_rows::now());
        strip
    }

    /// A mark per point of `points`, seen at `now`, then Now's.
    fn marks_of(&self, points: &[Point], now: i64) -> Vec<ScrubberMark> {
        let mut marks: Vec<ScrubberMark> = (points.iter())
            .map(|point| ScrubberMark {
                style: style_of(point),
                label: label(point, now).into(),
                group: Some(day(point, now).into()),
            })
            .collect();
        marks.push(ScrubberMark {
            style: NOW,
            label: tr!("workbench-navigation-timeline-now"),
            group: Some(tr!("workbench-navigation-timeline-today")),
        });
        marks
    }

    /// Takes the file's points as `read` lands, and selects the newest
    /// before Now, or Now if there are none.
    fn load(&mut self, read: Task<Timeline>, cx: &mut Context<Self>) {
        self._load = cx.spawn(async move |strip, cx| {
            let timeline = read.await;
            (strip.update(cx, |strip, cx| {
                strip.marks = strip.marks_of(&timeline.points, commit_rows::now());
                strip.points = timeline.points;
                strip.loaded = true;
                let newest = strip.points.len().saturating_sub(1);
                strip.select(newest, cx);
            }))
            .ok();
        });
    }

    /// Selects mark `ix`: titles the left side with its label and reads its
    /// text, unless a read is in flight, whose landing reads the newest.
    pub(crate) fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(mark) = self.marks.get(ix) else {
            return;
        };
        let title = mark.label.clone();
        self.selected = ix;
        self.generation += 1;
        self.current = false;
        self.now_shown = None;
        self._follow = Task::ready(());
        self.set_title(title, cx);
        self.read(cx);
        cx.notify();
    }

    /// Reads the selected mark's text onto the left side, unless a read is
    /// in flight: Now's, the buffer's text, at once.
    fn read(&mut self, cx: &mut Context<Self>) {
        if self.reading {
            return;
        }
        let Some(diff) = self.diff.upgrade() else {
            return;
        };
        let right = diff.read(cx).right().clone();
        let Some(point) = self.points.get(self.selected).cloned() else {
            let (now, version) = {
                let buffer = right.read(cx).model().buffer();
                (buffer.text().to_string(), buffer.version())
            };
            self.set_left(&now, cx);
            if self.now_shown.replace(version).is_none() {
                self._follow = cx.spawn(async move |strip, cx| {
                    loop {
                        cx.background_executor().timer(FOLLOW).await;
                        let following = strip.update(cx, |strip, cx| {
                            strip.follow_now(cx);
                            strip.now_shown.is_some()
                        });
                        if !following.unwrap_or(false) {
                            break;
                        }
                    }
                });
            }
            return;
        };
        let Some(workbench) = self.workbench.upgrade() else {
            return;
        };
        let path = self.path.clone();
        let read = workbench.update(cx, |workbench, cx| {
            workbench.text_of(&point, &path, &right, cx)
        });
        let generation = self.generation;
        self.reading = true;
        self._read = cx.spawn(async move |strip, cx| {
            let text = read.await;
            (strip.update(cx, |strip, cx| strip.landed(generation, text, cx))).ok();
        });
    }

    /// With Now selected and shown, copies the buffer's text to the left
    /// side again if it has changed since.
    fn follow_now(&mut self, cx: &mut Context<Self>) {
        let (Some(shown), Some(diff)) = (self.now_shown, self.diff.upgrade()) else {
            return;
        };
        let version = diff.read(cx).right().read(cx).model().buffer().version();
        if version != shown {
            self.read(cx);
        }
    }

    /// A read for `generation` landed with `text`: shown if it's still the
    /// mark selected's, else dropped for a read of that one.
    fn landed(&mut self, generation: u64, text: TextOf, cx: &mut Context<Self>) {
        self.reading = false;
        if generation != self.generation {
            return self.read(cx);
        }
        match text {
            TextOf::Ready(text) => {
                self.set_left(&text, cx);
                self.current = true;
            }
            // The text shown stays.
            TextOf::Failed(message) => self.set_title(message.into(), cx),
        }
        cx.notify();
    }

    /// Whether the left side shows an earlier point's text, which can be
    /// restored: not Now's.
    fn restorable(&self) -> bool {
        self.current && self.selected < self.points.len()
    }

    fn set_title(&self, title: SharedString, cx: &mut Context<Self>) {
        if let Some(diff) = self.diff.upgrade() {
            diff.update(cx, |diff, cx| diff.set_title(Side::Left, title, cx));
        }
    }

    /// Makes the left side's text `text`, its line endings read as a file's
    /// are, as one edit of only the span that changed.
    fn set_left(&mut self, text: &str, cx: &mut Context<Self>) {
        let Some(diff) = self.diff.upgrade() else {
            return;
        };
        let normalized;
        let text = if text.contains('\r') {
            normalized = Buffer::from_file_contents(text).text().to_string();
            normalized.as_str()
        } else {
            text
        };
        let left = diff.read(cx).left().clone();
        left.update(cx, |view, cx| {
            let model = view.model_mut();
            model.sync_display();
            let old = model.buffer().text().to_string();
            let (span, replacement) = changed_span(&old, text);
            if span.is_empty() && replacement.is_empty() {
                return;
            }
            let mut buffer = model.buffer_mut();
            let version = buffer.version();
            buffer.edit([(span, replacement)], Origin::User);
            buffer.note_edits_since(version);
            drop(buffer);
            cx.notify();
        });
        self.landed += 1;
    }

    #[cfg(test)]
    /// The marks: one per point, then Now's.
    pub(crate) fn marks(&self) -> &[ScrubberMark] {
        &self.marks
    }

    #[cfg(test)]
    pub(crate) fn selected(&self) -> usize {
        self.selected
    }

    #[cfg(test)]
    /// Whether the points have been read.
    pub(crate) fn loaded(&self) -> bool {
        self.loaded
    }

    #[cfg(test)]
    /// How many texts have landed on the left side.
    pub(crate) fn texts_landed(&self) -> usize {
        self.landed
    }

    /// The line shown under the strip, if any: with no points, that there
    /// are none yet.
    pub(crate) fn empty_line(&self) -> Option<SharedString> {
        (self.loaded && self.points.is_empty()).then(|| tr!("workbench-navigation-timeline-empty"))
    }
}

impl Render for TimelineStrip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.theme().colors;
        // A save or disk change two thirds of a commit, an undo state a
        // third: kiln's secondary text is `muted`, the step below `faint`.
        let styles = vec![
            ScrubberStyle {
                icon: Some(Icon::GitCommitVertical),
                color: c.vcs.modified,
                height: px(FULL),
            },
            ScrubberStyle {
                icon: Some(Icon::Save),
                color: c.text.muted,
                height: px(FULL * 2. / 3.),
            },
            ScrubberStyle {
                icon: None,
                color: c.text.faint,
                height: px(FULL / 3.),
            },
            ScrubberStyle {
                icon: None,
                color: c.text.primary,
                height: px(FULL),
            },
        ];
        let scrubber = Scrubber::new(
            "file-timeline",
            tr!("workbench-navigation-timeline-strip"),
            self.marks.clone(),
            styles,
            self.selected,
        )
        .track_focus(&self.focus)
        .on_change(cx.listener(|strip, ix: &usize, _, cx| strip.select(*ix, cx)));
        let restore = Button::new(
            verbatim!("timeline-restore"),
            text!("workbench-navigation-timeline-restore"),
        )
        .small()
        .disabled(!self.restorable())
        .debug_selector(|| "timeline-restore".into())
        .on_click(|_, window, cx| {
            let invocation = Invocation::of(RESTORE).expect("a valid command ID");
            window.dispatch_action(Box::new(RunCommand(invocation)), cx);
        });
        div()
            .flex()
            .flex_col()
            .w_full()
            .px_2()
            .pt_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(scrubber))
                    .child(div().flex_none().child(restore)),
            )
            .when_some(self.empty_line(), |strip, line| {
                strip.child(
                    div()
                        .text_size(UI_SMALL.size)
                        .line_height(UI_SMALL.line_height)
                        .font_weight(FontWeight(f32::from(UI_SMALL.weight)))
                        .text_color(c.text.muted)
                        .child(line),
                )
            })
    }
}

/// The strip of `diff`, if it's a Timeline tab's.
pub(crate) fn strip_of(diff: &Entity<DiffView>, cx: &gpui::App) -> Option<Entity<TimelineStrip>> {
    let toolbar = diff.read(cx).toolbar()?.clone();
    toolbar.downcast::<TimelineStrip>().ok()
}

impl Workbench {
    /// Opens the active file's Timeline tab, or shows the one open and reads
    /// its points again. An untitled buffer answers `E32: No file name`.
    pub(super) fn show_timeline(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The Timeline tab itself: its points read again.
        if let Some(diff) = self.active_timeline_diff(cx) {
            let path = diff
                .read(cx)
                .right()
                .read(cx)
                .model()
                .path()
                .map(Path::to_owned);
            if let Some(path) = path {
                return self.load_timeline(&diff, &path, cx);
            }
        }
        let editor = self.active_editor(cx).cloned();
        let Some(path) = editor.and_then(|editor| self.op_path(&editor, cx)) else {
            let message = tr!("workbench-navigation-timeline-no-file");
            return toast::show(cx, Toast::info(message));
        };
        if let Some(diff) = self.open_timeline_diff(&path, cx) {
            self.show_timeline_diff(&diff, window, cx);
            return self.load_timeline(&diff, &path, cx);
        }
        let left = EditorModel::new(Buffer::new(""), None);
        let left = DiffSide::new(tr!("workbench-navigation-timeline-title"), left);
        let at = path.clone();
        let setup = move |workbench: &mut Self, diff: &Entity<DiffView>, cx: &mut Context<Self>| {
            let loading = tr!("workbench-navigation-timeline-loading");
            diff.update(cx, |diff, cx| diff.set_title(Side::Left, loading, cx));
            let this = cx.entity().downgrade();
            let strip = cx.new(|cx| TimelineStrip::new(this, diff, at.clone(), cx));
            diff.update(cx, |diff, cx| diff.set_toolbar(Some(strip.into()), cx));
            workbench.load_timeline(diff, &at, cx);
        };
        self.new_timeline_diff(path, left, setup, window, cx);
    }

    /// Restores the point selected on the active Timeline tab, as
    /// [`Workbench::restore_version`] does. A toast says if there is no
    /// earlier point shown to restore.
    pub(super) fn restore_timeline(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let diff = self
            .active_timeline_diff(cx)
            .filter(|diff| strip_of(diff, cx).is_some_and(|strip| strip.read(cx).restorable()));
        let Some(diff) = diff else {
            let message = tr!("workbench-navigation-timeline-restore-choose");
            return toast::show(cx, Toast::info(message));
        };
        self.restore_version(diff, window, cx);
    }

    /// Reads the points of `path` for `diff`'s strip.
    fn load_timeline(&mut self, diff: &Entity<DiffView>, path: &Path, cx: &mut Context<Self>) {
        let Some(strip) = strip_of(diff, cx) else {
            return;
        };
        let right = diff.read(cx).right().clone();
        let read = self.read_timeline(path, &right, cx);
        strip.update(cx, |strip, cx| strip.load(read, cx));
    }
}
