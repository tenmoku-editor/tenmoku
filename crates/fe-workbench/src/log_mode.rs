//! Log mode in the editor (docs/decisions/ywp7wcc7qq-log-viewer.md §6): a
//! mode over a file's language, not a language. An editor in log mode has
//! its shown rows styled by `fe-logstyle` through a [`DecorationProvider`],
//! as `Foreground` decorations in the `log.*` names fe-syntax aliases onto
//! colours every theme has.
//!
//! - **Entry by name.** A Plain Text file named `*.log`, `*.log.<n>` or
//!   `*.log.<date>` (a rotation; not a compressed one), `*.out`, `syslog` or
//!   `messages`, or under a directory named `log` or `logs` ([`by_name`]).
//!   It is in log mode whatever it holds: the generic layer, unless its
//!   sample is JSON lines or logfmt.
//! - **Entry by content.** Any other Plain Text file, and a `.jsonl`,
//!   `.ndjson` or `.jsonlines` file (JSON), if its sample is a log by
//!   [`fe_logstyle::detect`]'s stricter rule. A file with another language,
//!   a `.rs` file say, never is.
//! - **Following.** Detection reads the text's first
//!   [`fe_logstyle::SAMPLE_BYTES`] on a background thread, once edits have
//!   been quiet for [`REST`] (csv_table's), a newer version's rest dropping
//!   an older search. Between results the styler found last keeps styling.
//! - **Styling.** Only the rows a frame asks for, each cached by the
//!   buffer's version, within [`fe_logstyle::FRAME_BUDGET`] a frame, shared
//!   by the calls for its runs of shown text ([`Pass`]): rows past it are
//!   drawn plain and the editor is asked to draw again, which styles
//!   them. A row over [`fe_logstyle::CAP`] bytes is styled over the
//!   part asked for only, with the generic pass.
//! - **Entry colours.** A row at warning, error or fatal level is drawn
//!   whole in its level's colour but for its timestamps; other rows get
//!   their tokens' colours.
//! - **Switch.** `log.toggle_log_mode` turns log mode off in one editor, or
//!   on, whatever the file ([`Workbench::toggle_log_mode`]). An editor in
//!   log mode has the `log` key context flag.

use std::{
    cell::RefCell,
    collections::HashMap,
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use fe_buffer::{BufferSnapshot, Version};
use fe_editor::decorations::{Decoration, DecorationKind, DecorationProvider, ProviderId, Tint};
use fe_gpui::{DiffView, EditorView};
use fe_logstyle::{
    Budget, CAP, Entry, Level, LineFacts, LineStyler as _, RowKey, SAMPLE_BYTES, SLICE_MARGIN,
    Span, StyleCache, StyledRow, Styler, names, slice_window,
};
use fe_text::{Bias, Text};
use gpui::{
    App, AppContext as _, Context, Entity, EntityId, Global, Subscription, Task, WeakEntity,
};
use kiln_l10n::verbatim;
use kiln_shell::PaneItem as _;

use crate::{Workbench, csv_table::REST};

/// The key context flag of an editor in log mode.
pub(crate) const FLAG: &str = verbatim!("log");

/// The JSON language's name, and the extensions of a JSON file that may be
/// JSON lines.
const JSON: &str = verbatim!("json");
const JSON_LINES: &[&str] = &["jsonl", "ndjson", "jsonlines"];

/// Compressed rotations, which aren't text.
const COMPRESSED: &[&str] = &["gz", "bz2", "xz", "zst", "zip", "lz4", "z"];

/// The most rows one call styles: past them rows are drawn plain, and not
/// asked for again, so a call over a whole file can't fill the cache past
/// [`StyleCache::MAX_ROWS`] and keep asking for frames.
const MAX_CALL_ROWS: usize = StyleCache::MAX_ROWS / 4;

/// The most bytes of a row over [`CAP`] one call styles: the part a frame
/// shows is a slice of a few KiB.
const MAX_LONG_WINDOW: usize = 8 * CAP;

/// The longest pause between two calls of one [`Pass`].
const PASS_GAP: Duration = Duration::from_millis(1);

/// Whether a file at `path` enters log mode by its name, if its language is
/// Plain Text: `*.log`, `*.log.<anything>`, `*.out`, `syslog`, `messages`,
/// or anything under a `log` or `logs` directory, but never a compressed
/// file (`.gz`, …). Names are matched in any case.
pub(crate) fn by_name(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let name = name.to_ascii_lowercase();
    let mut pieces = name.split('.');
    let stem = pieces.next().unwrap_or_default();
    let rest: Vec<&str> = pieces.collect();
    if (rest.last()).is_some_and(|extension| COMPRESSED.contains(extension)) {
        return false;
    }
    let named = rest.contains(&"log")
        || rest.last() == Some(&"out")
        || (rest.is_empty() && stem_is_log(stem));
    let under = (path.parent().into_iter())
        .flat_map(Path::components)
        .filter_map(|part| part.as_os_str().to_str())
        .any(|part| part.eq_ignore_ascii_case("log") || part.eq_ignore_ascii_case("logs"));
    named || under
}

fn stem_is_log(stem: &str) -> bool {
    matches!(stem, "syslog" | "messages")
}

/// How `view` would enter log mode now, by its language and path, or
/// `named_as` if it has none: `None` while its language loads, or if it has
/// another language.
fn entry_of(view: &EditorView, named_as: Option<&Path>) -> Option<Entry> {
    if view.is_loading_language() {
        return None;
    }
    let path = view.language_path().or(named_as);
    match view.syntax() {
        None if path.is_some_and(by_name) => Some(Entry::ByName),
        None => Some(Entry::ByContent),
        Some(syntax) if syntax.language().name() == JSON => {
            let extension = path
                .and_then(Path::extension)
                .and_then(|extension| extension.to_str())
                .map(str::to_ascii_lowercase);
            extension
                .is_some_and(|extension| JSON_LINES.contains(&extension.as_str()))
                .then_some(Entry::ByContent)
        }
        Some(_) => None,
    }
}

/// The text's first [`SAMPLE_BYTES`], and whether they reach its end.
fn sample(text: &Text) -> (Vec<u8>, bool) {
    let end = text.clip_offset(SAMPLE_BYTES, Bias::Left);
    let mut bytes = Vec::with_capacity(end);
    for chunk in text.chunks_in_range(0..end) {
        bytes.extend_from_slice(chunk.as_bytes());
    }
    (bytes, end == text.len())
}

/// The styler for `text`, entered by `entry`, or `None` if it isn't a log.
/// Runs off the UI thread.
fn detect(text: &Text, entry: Entry) -> Option<Styler> {
    let (bytes, at_end) = sample(text);
    let lines = fe_logstyle::sample_lines(&bytes, at_end);
    fe_logstyle::detect(&lines, entry)
}

/// The styled rows of one editor's text, for the styler it has.
#[derive(Default)]
struct Rows {
    cache: StyleCache,
    /// The version the cache is of, and its [`RowKey::snapshot`].
    version: Option<Version>,
    generation: u64,
    /// Bytes of the row being styled, kept between rows.
    bytes: Vec<u8>,
    pass: Option<Pass>,
}

/// One frame's calls, which share its budget. A provider isn't told of
/// frames, but one asks for its runs of shown text in order and back to back:
/// a call goes on with the pass if it's further on in the same version and
/// comes within [`PASS_GAP`] of the one before.
struct Pass {
    budget: Budget,
    version: u64,
    /// Where the last call's range ended, and when it returned.
    end: usize,
    at: Instant,
}

impl Rows {
    /// The cache's key for `version`, a new one for a new version.
    fn generation(&mut self, version: Version) -> u64 {
        if self.version != Some(version) {
            self.version = Some(version);
            self.generation += 1;
        }
        self.generation
    }

    /// Forgets every styled row: the styler changed.
    fn forget(&mut self) {
        self.version = None;
        self.cache.clear();
    }
}

/// An editor's log styling: nothing until it has a styler.
pub(crate) struct LogStyles {
    styler: Option<Styler>,
    rows: RefCell<Rows>,
    /// Asks for another frame, when one ran out of budget.
    again: async_channel::Sender<()>,
    /// Each of [`names::ALL`], shared by every decoration drawn in it.
    names: Vec<Arc<str>>,
    /// How many calls ran out of budget, and how many rows the last one
    /// styled, for tests.
    #[cfg(test)]
    deferred: std::cell::Cell<usize>,
    #[cfg(test)]
    styled: std::cell::Cell<usize>,
}

impl LogStyles {
    pub(crate) fn new(again: async_channel::Sender<()>) -> Self {
        Self {
            styler: None,
            rows: RefCell::default(),
            again,
            names: names::ALL.iter().map(|name| Arc::from(*name)).collect(),
            #[cfg(test)]
            deferred: Default::default(),
            #[cfg(test)]
            styled: Default::default(),
        }
    }

    pub(crate) fn styler(&self) -> Option<&Styler> {
        self.styler.as_ref()
    }

    /// Styles with `styler` from now on, or not at all; returns whether
    /// that changed anything.
    pub(crate) fn set_styler(&mut self, styler: Option<Styler>) -> bool {
        if self.styler == styler {
            return false;
        }
        self.styler = styler;
        self.rows.borrow_mut().forget();
        true
    }

    /// How many calls ran out of their budget so far.
    #[cfg(test)]
    pub(crate) fn deferred(&self) -> usize {
        self.deferred.get()
    }

    /// How many rows the last call styled, rather than found styled.
    #[cfg(test)]
    pub(crate) fn styled(&self) -> usize {
        self.styled.get()
    }

    /// `name`, one of [`names::ALL`], shared.
    fn named(&self, name: &'static str) -> Arc<str> {
        let at = names::ALL.iter().position(|known| *known == name);
        at.map_or_else(|| Arc::from(name), |at| self.names[at].clone())
    }
}

impl DecorationProvider for LogStyles {
    fn decorations(
        &self,
        snapshot: &BufferSnapshot,
        range: Range<usize>,
        out: &mut Vec<Decoration>,
    ) {
        let Some(styler) = &self.styler else {
            return;
        };
        // Nothing drawn in a colour: the frame asks for a sliced row's
        // start for the marks anchored there.
        if range.is_empty() {
            return;
        }
        let text = snapshot.text();
        let mut rows = self.rows.borrow_mut();
        let generation = rows.generation(snapshot.version());
        let Rows {
            cache, bytes, pass, ..
        } = &mut *rows;
        let first = text.offset_to_point(range.start).row;
        let last = text.offset_to_point(range.end).row;
        let mut pass_now = (pass.take())
            .filter(|pass| {
                pass.version == generation
                    && range.start >= pass.end
                    && pass.at.elapsed() < PASS_GAP
            })
            .unwrap_or_else(|| Pass {
                budget: Budget::frame(),
                version: generation,
                end: 0,
                at: Instant::now(),
            });
        let budget = &mut pass_now.budget;
        #[cfg(test)]
        let mut styled_rows = 0;
        for row in (first..=last).take(MAX_CALL_ROWS) {
            let start = text.row_start(row);
            let len = text.row_len(row) as usize;
            let window = match len > CAP {
                false => 0..len,
                true => {
                    let asked = range.start.saturating_sub(start).min(len)
                        ..range.end.saturating_sub(start).min(len);
                    let asked = asked.start..asked.end.min(asked.start + MAX_LONG_WINDOW);
                    let window = slice_window(len as u64, asked.start as u64..asked.end as u64);
                    // On char boundaries, once, for the key, the read and
                    // the decorations alike.
                    let from = text.clip_offset(start + window.start as usize, Bias::Left);
                    let to = text.clip_offset(start + window.end as usize, Bias::Right);
                    from - start..to.min(start + len) - start
                }
            };
            let key = RowKey {
                snapshot: generation,
                row: u64::from(row),
                slice: window.start as u64..window.end as u64,
            };
            let styled = cache.style(key, budget, |spans| {
                #[cfg(test)]
                {
                    styled_rows += 1;
                }
                style_row(styler, text, start, len, window.clone(), bytes, spans)
            });
            if let Some(styled) = styled {
                let at = start + window.start..start + window.end;
                emit(styled, at, &range, |name| self.named(name), out);
            }
        }
        #[cfg(test)]
        {
            self.styled.set(styled_rows);
            self.deferred
                .set(self.deferred.get() + usize::from(budget.deferred()));
        }
        if budget.deferred() {
            self.again.try_send(()).ok();
        }
        pass_now.end = range.end;
        pass_now.at = Instant::now();
        *pass = Some(pass_now);
    }
}

/// Styles bytes `window` of the row at `start`, `len` bytes long, the
/// window on char boundaries: whole if it's at most [`CAP`], else the
/// window alone with the generic pass, the facts from the row's start.
fn style_row(
    styler: &Styler,
    text: &Text,
    start: usize,
    len: usize,
    window: Range<usize>,
    bytes: &mut Vec<u8>,
    spans: &mut Vec<Span>,
) -> LineFacts {
    // Row-relative bytes on char boundaries.
    let read = |range: Range<usize>, bytes: &mut Vec<u8>| {
        bytes.clear();
        for chunk in text.chunks_in_range(start + range.start..start + range.end) {
            bytes.extend_from_slice(chunk.as_bytes());
        }
    };
    if len <= CAP {
        read(0..len, bytes);
        return styler.style(bytes, spans);
    }
    let prefix = text.clip_offset(start + SLICE_MARGIN, Bias::Left) - start;
    read(0..prefix, bytes);
    let facts = styler.long_row_facts(bytes);
    read(window, bytes);
    styler.style_slice(bytes, spans);
    facts
}

/// The decorations of a row styled over bytes `at`, those overlapping
/// `range`: a warning, error or fatal row's text in its level's colour but
/// for its timestamps, any other row's tokens in theirs. `named` gives each
/// name's shared string.
fn emit(
    styled: &StyledRow,
    at: Range<usize>,
    range: &Range<usize>,
    named: impl Fn(&'static str) -> Arc<str>,
    out: &mut Vec<Decoration>,
) {
    let (base, len) = (at.start, at.len());
    let mut push = |span: Range<usize>, name: &'static str| {
        let span = base + span.start..base + span.end;
        if span.start < range.end && range.start < span.end {
            out.push(Decoration::new(
                span,
                DecorationKind::Foreground(named(name)),
                Tint::Muted,
            ));
        }
    };
    let level = (styled.facts.level).filter(|level| *level >= Level::Warning);
    let Some(level) = level else {
        for span in &styled.spans {
            push(
                span.range.start as usize..span.range.end as usize,
                span.name,
            );
        }
        return;
    };
    let mut at = 0;
    for span in (styled.spans.iter()).filter(|span| span.name == names::TIMESTAMP) {
        let (start, end) = (span.range.start as usize, span.range.end as usize);
        if at < start {
            push(at..start, level.name());
        }
        push(start..end, span.name);
        at = end;
    }
    if at < len {
        push(at..len, level.name());
    }
}

/// What an editor's styler was, or would be, found for: its buffer's
/// version and how it enters log mode, `None` for not at all.
type Made = (Version, Option<Entry>);

/// An editor followed.
struct Slot {
    editor: WeakEntity<EditorView>,
    styles: Rc<RefCell<LogStyles>>,
    /// Turned off by the toggle.
    off: bool,
    /// Turned on by the toggle, as a file entering by name is.
    forced: bool,
    /// Whether it has the `log` flag.
    flagged: bool,
    /// The path it's named by if it has none: a diff's saved side, its
    /// working side's.
    named_as: Option<PathBuf>,
    /// What the styler it has was found for.
    made: Option<Made>,
    /// The detection resting or running, and what it's for.
    finding: Option<(Made, Task<()>)>,
    /// Redraws the editor when a frame ran out of budget.
    _redraw: Task<()>,
    _subscription: Subscription,
}

impl Slot {
    /// How the editor enters log mode now, the toggle included.
    fn entry(&self, view: &EditorView) -> Option<Entry> {
        match (self.off, self.forced) {
            (true, _) => None,
            (false, true) => Some(Entry::ByName),
            (false, false) => entry_of(view, self.named_as.as_deref()),
        }
    }

    /// Whether log mode is on, or asked for. The toggle's own ask comes
    /// first, whatever has landed; otherwise it's on if it enters by name,
    /// which always finds a styler, whether or not it has yet, or was
    /// found a log by content.
    fn is_on(&self, view: &EditorView) -> bool {
        match (self.off, self.forced) {
            (true, _) => false,
            (false, true) => true,
            (false, false) => {
                self.entry(view) == Some(Entry::ByName) || self.styles.borrow().styler().is_some()
            }
        }
    }
}

#[derive(Default)]
struct State {
    slots: HashMap<EntityId, Slot>,
    /// Every provider given out, which a split copies.
    issued: Vec<ProviderId>,
}

type Shared = Rc<RefCell<State>>;

/// Each window's [`State`], by its workbench, for the toggle.
#[derive(Default)]
struct Windows(HashMap<EntityId, Shared>);

impl Global for Windows {}

pub(crate) fn init(cx: &mut App) {
    cx.observe_new(|workbench: &mut Workbench, window, cx| {
        if window.is_none() {
            return;
        }
        let state = Shared::default();
        let id = cx.entity_id();
        cx.default_global::<Windows>().0.insert(id, state.clone());
        cx.on_release(move |_, cx| {
            cx.default_global::<Windows>().0.remove(&id);
        })
        .detach();
        cx.observe_self({
            let state = state.clone();
            move |workbench, cx| adopt(workbench, &state, cx)
        })
        .detach();
        adopt(workbench, &state, cx);
    })
    .detach();
}

/// The editors log mode follows, each with the path it's named by if it
/// has none: every editor tab's, and both sides of every diff view, which
/// `Workbench::active_editor` can give the toggle and whose working side's
/// model is split from its tab's, providers and all. A side without a path
/// (the saved text, a revision) is named by the other side's, or, neither
/// having one, by the diff tab's.
fn followed_editors(workbench: &Workbench, cx: &App) -> Vec<(Entity<EditorView>, Option<PathBuf>)> {
    let mut editors: Vec<_> = (workbench.open_editors(cx).into_iter())
        .map(|editor| (editor, None))
        .collect();
    for pane in workbench.panes(cx) {
        for tab in pane.read(cx).tabs() {
            if let Some(diff) = tab.item().downcast_ref::<DiffView>() {
                let diff = diff.read(cx);
                let [left, right] = [diff.left(), diff.right()];
                let path =
                    |side: &Entity<EditorView>| side.read(cx).language_path().map(Path::to_owned);
                let compared = || diff.tab_path(cx).map(Path::to_owned);
                editors.push((left.clone(), path(right).or_else(compared)));
                editors.push((right.clone(), path(left).or_else(compared)));
            }
        }
    }
    editors
}

/// Follows each editor ([`followed_editors`]) not yet followed, with a
/// provider of its own in place of any of ours a split copied, and forgets
/// those no longer open.
fn adopt(workbench: &mut Workbench, state: &Shared, cx: &mut Context<Workbench>) {
    let editors = followed_editors(workbench, cx);
    let new: Vec<(Entity<EditorView>, Option<PathBuf>)> = {
        let Ok(mut shared) = state.try_borrow_mut() else {
            return;
        };
        shared.slots.retain(|id, slot| {
            slot.editor.upgrade().is_some() && editors.iter().any(|(e, _)| e.entity_id() == *id)
        });
        (editors.into_iter())
            .filter(|(editor, _)| !shared.slots.contains_key(&editor.entity_id()))
            .collect()
    };
    for (editor, named_as) in new {
        let id = editor.entity_id();
        let (again, asked) = async_channel::bounded(1);
        let styles = Rc::new(RefCell::new(LogStyles::new(again)));
        let copied = state.borrow().issued.clone();
        let provider = editor.update(cx, |view, _| {
            for provider in copied {
                view.model_mut().remove_decoration_provider(provider);
            }
            view.model_mut().add_decoration_provider(styles.clone())
        });
        let redraw = cx.spawn({
            let editor = editor.downgrade();
            async move |_, cx| {
                while asked.recv().await.is_ok() {
                    if editor.update(cx, |_, cx| cx.notify()).is_err() {
                        break;
                    }
                }
            }
        });
        let subscription = cx.observe(&editor, {
            let state = state.clone();
            move |_, _, cx| follow(id, &state, cx)
        });
        let mut shared = state.borrow_mut();
        shared.issued.push(provider);
        shared.slots.insert(
            id,
            Slot {
                editor: editor.downgrade(),
                styles,
                off: false,
                forced: false,
                flagged: false,
                named_as,
                made: None,
                finding: None,
                _redraw: redraw,
                _subscription: subscription,
            },
        );
        drop(shared);
        follow(id, state, cx);
    }
}

/// As editor `id` changes: clears its styling if it can't be a log, and
/// otherwise finds its styler again once its edits have rested.
fn follow(id: EntityId, state: &Shared, cx: &mut Context<Workbench>) {
    let Some(editor) =
        (state.try_borrow().ok()).and_then(|shared| shared.slots.get(&id)?.editor.upgrade())
    else {
        return;
    };
    let mut shared = state.borrow_mut();
    let Some(slot) = shared.slots.get_mut(&id) else {
        return;
    };
    let view = editor.read(cx);
    // Unless the toggle says, its entry is unknown until the language
    // loads: a search for the old one could land only to be refused, so it
    // goes. The toggle's off or on is carried out at once.
    if view.is_loading_language() && !slot.off && !slot.forced {
        slot.finding = None;
        return;
    }
    let now: Made = (view.model().snapshot().version(), slot.entry(view));
    // The editor notifies on every caret blink: nothing to do then. Back
    // where the styler shown was found, a search for anything else is
    // dropped.
    let asked = (slot.finding.as_ref()).is_some_and(|(asked, _)| *asked == now);
    let settled = slot.made == Some(now);
    if settled {
        slot.finding = None;
    }
    if settled || asked {
        return;
    }
    let Some(entry) = now.1 else {
        slot.finding = None;
        drop(shared);
        landed(id, state, now, None, cx);
        return;
    };
    let task = cx.spawn({
        let state = state.clone();
        async move |workbench, cx| {
            cx.background_executor().timer(REST).await;
            let Ok(Some(snapshot)) = workbench.update(cx, |_, cx| {
                let shared = state.borrow();
                let view = shared.slots.get(&id)?.editor.upgrade()?;
                Some(view.read(cx).model().snapshot().clone())
            }) else {
                return;
            };
            let made = (snapshot.version(), Some(entry));
            let found = cx
                .background_spawn(async move { detect(snapshot.text(), entry) })
                .await;
            workbench
                .update(cx, |_, cx| landed(id, &state, made, found, cx))
                .ok();
        }
    });
    slot.finding = Some((now, task));
}

/// Styles editor `id` with `found`, found for `made`, and flags it if
/// that's log mode.
fn landed(
    id: EntityId,
    state: &Shared,
    made: Made,
    found: Option<Styler>,
    cx: &mut Context<Workbench>,
) {
    let mut shared = state.borrow_mut();
    let Some(slot) = shared.slots.get_mut(&id) else {
        return;
    };
    let Some(editor) = slot.editor.upgrade() else {
        return;
    };
    // This search is over, whatever it found, so the next `follow` that
    // wants one starts one.
    slot.finding = None;
    // Found for an entry the editor no longer has: `follow` drops such a
    // search, so this is only a safeguard.
    if slot.entry(editor.read(cx)) != made.1 {
        return;
    }
    slot.made = Some(made);
    let flag = found.is_some();
    let reflag = std::mem::replace(&mut slot.flagged, flag) != flag;
    let changed = slot.styles.borrow_mut().set_styler(found);
    drop(shared);
    if reflag || changed {
        editor.update(cx, |view, cx| {
            view.set_key_context_flag(FLAG, flag, cx);
            cx.notify();
        });
    }
}

impl Workbench {
    /// `log.toggle_log_mode`: turns log mode off in the active editor, or
    /// on, whatever its file.
    pub(crate) fn toggle_log_mode(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.active_editor(cx).cloned() else {
            return;
        };
        let id = editor.entity_id();
        let Some(state) =
            (cx.try_global::<Windows>()).and_then(|w| w.0.get(&cx.entity_id()).cloned())
        else {
            return;
        };
        {
            let mut shared = state.borrow_mut();
            let Some(slot) = shared.slots.get_mut(&id) else {
                return;
            };
            // What was asked for last, not what has landed, so a second
            // toggle within the rest undoes the first.
            let on = slot.is_on(editor.read(cx));
            slot.off = on;
            slot.forced = !on;
        }
        follow(id, &state, cx);
    }
}

/// Editor `editor`'s log styling, for tests: `None` if it isn't followed.
#[cfg(test)]
pub(crate) fn styles_of(
    workbench: &Entity<Workbench>,
    editor: &Entity<EditorView>,
    cx: &App,
) -> Option<Rc<RefCell<LogStyles>>> {
    let windows = cx.try_global::<Windows>()?;
    let state = windows.0.get(&workbench.entity_id())?;
    let shared = state.borrow();
    Some(shared.slots.get(&editor.entity_id())?.styles.clone())
}

/// A provider over `styler` alone, for timing tests, with what asks for
/// another frame.
#[cfg(test)]
pub(crate) fn provider(styler: Styler) -> (LogStyles, async_channel::Receiver<()>) {
    let (again, asked) = async_channel::bounded(1);
    styler.prepare();
    let mut styles = LogStyles::new(again);
    styles.set_styler(Some(styler));
    (styles, asked)
}

/// Whether editor `editor` has a search resting or running, for tests.
#[cfg(test)]
pub(crate) fn searching(
    workbench: &Entity<Workbench>,
    editor: &Entity<EditorView>,
    cx: &App,
) -> bool {
    let windows = cx.global::<Windows>();
    let shared = windows.0[&workbench.entity_id()].borrow();
    shared.slots[&editor.entity_id()].finding.is_some()
}

/// Lands a search's result for an entry editor `editor` doesn't have, as
/// one that ran across a language load does, for tests.
#[cfg(test)]
pub(crate) fn land_refused(
    workbench: &Entity<Workbench>,
    editor: &Entity<EditorView>,
    cx: &mut App,
) {
    let state = cx.global::<Windows>().0[&workbench.entity_id()].clone();
    let id = editor.entity_id();
    let version = editor.read(cx).model().snapshot().version();
    let wanted = {
        let shared = state.borrow();
        shared.slots[&id].entry(editor.read(cx))
    };
    let other = match wanted {
        Some(Entry::ByName) => Some(Entry::ByContent),
        _ => Some(Entry::ByName),
    };
    workbench.update(cx, |_, cx| {
        landed(id, &state, (version, other), Some(Styler::Generic), cx)
    });
}
