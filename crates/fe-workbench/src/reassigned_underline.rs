//! Reassigned variables and parameters underlined, as JetBrains does, in
//! JavaScript, TypeScript, TSX and Python: every use of one
//! [`fe_syntax::reassigned`] finds gets a
//! [`SyntaxUnderline`](DecorationKind::SyntaxUnderline) in the colour of a
//! `variable` (or `variable.parameter`), [`Tint::Muted`], the shape of the
//! `mutable` marks rust-analyzer's semantic tokens give Rust
//! ([`crate::lsp_semantic_tokens`]). Rust keeps those: it has no reassigned
//! query, so no buffer gets both and nothing is drawn twice.
//!
//! - **Provider.** Each open editor has its own [`Marks`], installed in
//!   place of any copy a split made of another's.
//! - **Following.** Found afresh [`REST`] after the editor's last change,
//!   once its parse has caught up with its text, on a background thread;
//!   the marks follow edits meanwhile. A parse lands inside the editor's
//!   frame, without a notification, so a parse found behind is looked at
//!   again, [`RETRIES`] times at most until the next change.
//! - **Rainbow variables.** While they're on
//!   ([`crate::rainbow_variables`]), each underline has no colour of its
//!   own and is drawn in the colour of the text under it: its name's
//!   rainbow colour where the name is drawn in it, and whatever colour a
//!   server's semantic tokens give it otherwise, not `variable`'s.
//! - **Switch.** `editor.underline_reassigned`, given each window by
//!   [`set_enabled`] as it opens and reloads. Off, the window's marks and
//!   their providers are taken away; rust-analyzer's stay.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    ops::Range,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use fe_buffer::{BufferSnapshot, Version};
use fe_editor::decorations::{
    Decoration, DecorationKind, DecorationProvider, DecorationSet, ProviderId, Tint,
};
use fe_gpui::EditorView;
use gpui::{
    App, AppContext as _, Context, Entity, EntityId, Global, Subscription, Task, WeakEntity,
};

use crate::{Workbench, rainbow_variables::rainbow_variables_enabled};

/// How long an editor holds still before its marks are found again.
pub(crate) const REST: Duration = Duration::from_millis(300);

/// How many more rests a parse found behind its text is waited for.
const RETRIES: u32 = 8;

/// The highlight whose colour a variable's underline is drawn in.
const VARIABLE: &str = "variable";

/// ... and a parameter's.
const PARAMETER: &str = "variable.parameter";

/// With rainbow variables on: no colour of its own, so the underline takes
/// the colour the text under it is drawn in.
const FOLLOWS_TEXT: &str = "";

/// The workbenches whose `editor.underline_reassigned` is off.
#[derive(Default)]
struct Off(HashSet<EntityId>);

impl Global for Off {}

/// Gives a window its `editor.underline_reassigned`; its marks follow.
pub(crate) fn set_enabled(on: bool, cx: &mut Context<Workbench>) {
    let id = cx.entity_id();
    let off = &mut cx.default_global::<Off>().0;
    let changed = match on {
        true => off.remove(&id),
        false => off.insert(id),
    };
    if changed {
        cx.notify();
    }
}

/// The stock [`DecorationSet`], but for a name that's been deleted: the set
/// keeps it as an empty range, which would be painted as a short underline.
#[derive(Default)]
struct Marks(DecorationSet);

impl DecorationProvider for Marks {
    fn decorations(
        &self,
        snapshot: &BufferSnapshot,
        range: Range<usize>,
        out: &mut Vec<Decoration>,
    ) {
        let from = out.len();
        self.0.decorations(snapshot, range, out);
        let mine = out.split_off(from);
        out.extend(mine.into_iter().filter(|it| !it.range.is_empty()));
    }

    fn refresh(&mut self, snapshot: &BufferSnapshot) {
        self.0.refresh(snapshot);
    }
}

/// What an editor's marks were found for: its buffer's version, its
/// language, `None` for one with no reassigned query, and whether rainbow
/// variables were on.
type Made = (Version, Option<&'static str>, bool);

/// An editor with marks.
struct Slot {
    editor: WeakEntity<EditorView>,
    provider: ProviderId,
    marks: Rc<RefCell<Marks>>,
    /// What the marks shown were found for.
    made: Option<Made>,
    /// The rest, then the search, for the version asked for, and the flag
    /// that stops its search.
    finding: Option<(Version, Arc<AtomicBool>, Task<()>)>,
    _subscription: Subscription,
}

impl Slot {
    /// Stops the search under way, if any.
    fn stop(&mut self) {
        if let Some((_, cancel, _)) = self.finding.take() {
            cancel.store(true, Ordering::Relaxed);
        }
    }
}

/// A window's marked editors, and every provider given out, which a split
/// copies.
#[derive(Default)]
struct State {
    slots: HashMap<EntityId, Slot>,
    issued: Vec<ProviderId>,
    /// Whether rainbow variables are on, as the workbench last said.
    rainbow: bool,
}

type Shared = Rc<RefCell<State>>;

pub(crate) fn init(cx: &mut App) {
    cx.observe_new(|workbench: &mut Workbench, window, cx| {
        if window.is_none() {
            return;
        }
        let state = Shared::default();
        let id = cx.entity_id();
        cx.on_release(move |_, cx| {
            cx.default_global::<Off>().0.remove(&id);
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

/// Gives each open editor without marks its own, drops those of editors no
/// longer open, and looks at each again; or, while marks are off, takes
/// them all away.
fn adopt(workbench: &mut Workbench, state: &Shared, cx: &mut Context<Workbench>) {
    let open_editors = workbench.open_editors(cx);
    let id = cx.entity_id();
    let on = !(cx.try_global::<Off>()).is_some_and(|off| off.0.contains(&id));
    let editors = if on { open_editors.clone() } else { Vec::new() };
    let (new, gone, ids, copies) = {
        let Ok(mut shared) = state.try_borrow_mut() else {
            return;
        };
        shared.rainbow = rainbow_variables_enabled(workbench);
        let open = |id: &EntityId| editors.iter().any(|e| e.entity_id() == *id);
        let gone: Vec<Slot> = {
            let ids: Vec<EntityId> = (shared.slots.iter())
                .filter(|(id, slot)| slot.editor.upgrade().is_none() || !open(id))
                .map(|(id, _)| *id)
                .collect();
            (ids.iter())
                .filter_map(|id| shared.slots.remove(id))
                .collect()
        };
        // Off, a split's copies go from every open editor too, so none is
        // left to copy.
        let copies = match on {
            true => Vec::new(),
            false => std::mem::take(&mut shared.issued),
        };
        let new: Vec<Entity<EditorView>> = (editors.iter())
            .filter(|editor| !shared.slots.contains_key(&editor.entity_id()))
            .cloned()
            .collect();
        let ids: Vec<EntityId> = shared.slots.keys().copied().collect();
        (new, gone, ids, copies)
    };
    if !copies.is_empty() {
        for editor in &open_editors {
            editor.update(cx, |view, cx| {
                for provider in &copies {
                    view.model_mut().remove_decoration_provider(*provider);
                }
                cx.notify();
            });
        }
    }
    for mut slot in gone {
        slot.stop();
        if let Some(editor) = slot.editor.upgrade() {
            editor.update(cx, |view, cx| {
                view.model_mut().remove_decoration_provider(slot.provider);
                cx.notify();
            });
        }
    }
    for id in ids {
        follow(id, state, 0, cx);
    }
    for editor in new {
        attach(editor, state, cx);
    }
}

/// Gives `editor` its marks, in place of any of ours a split copied, and
/// finds them.
fn attach(editor: Entity<EditorView>, state: &Shared, cx: &mut Context<Workbench>) {
    let id = editor.entity_id();
    let marks = Rc::new(RefCell::new(Marks::default()));
    let copied = state.borrow().issued.clone();
    let provider = editor.update(cx, |view, _| {
        for provider in copied {
            view.model_mut().remove_decoration_provider(provider);
        }
        view.model_mut().add_decoration_provider(marks.clone())
    });
    let subscription = cx.observe(&editor, {
        let state = state.clone();
        move |_, _, cx| follow(id, &state, 0, cx)
    });
    {
        let mut shared = state.borrow_mut();
        shared.issued.push(provider);
        shared.slots.insert(
            id,
            Slot {
                editor: editor.downgrade(),
                provider,
                marks,
                made: None,
                finding: None,
                _subscription: subscription,
            },
        );
    }
    follow(id, state, 0, cx);
}

/// What `view`'s marks would be found for now, `rainbow` saying whether
/// rainbow variables are on.
fn wanted(view: &EditorView, rainbow: bool) -> Made {
    let language = (view.syntax())
        .map(|syntax| syntax.language().name())
        .filter(|name| fe_syntax::reassigned_supported(name));
    (view.model().snapshot().version(), language, rainbow)
}

/// As editor `id` changes: for new text or a new language, its marks are
/// found again once it has rested, `retry` counting the rests already
/// waited for its parse.
fn follow(id: EntityId, state: &Shared, retry: u32, cx: &mut Context<Workbench>) {
    let Some(editor) =
        (state.try_borrow().ok()).and_then(|shared| shared.slots.get(&id)?.editor.upgrade())
    else {
        return;
    };
    let mut shared = state.borrow_mut();
    let now = wanted(editor.read(cx), shared.rainbow);
    let Some(slot) = shared.slots.get_mut(&id) else {
        return;
    };
    if slot.made == Some(now) {
        return;
    }
    if now.1.is_none() {
        // Plain text, or a language without the query: nothing to find.
        slot.stop();
        slot.marks.borrow_mut().0.clear();
        slot.made = Some(now);
        drop(shared);
        editor.update(cx, |_, cx| cx.notify());
        return;
    }
    let asked = (slot.finding.as_ref()).is_some_and(|(version, _, _)| *version == now.0);
    if asked && retry == 0 {
        return;
    }
    slot.stop();
    let cancel = Arc::new(AtomicBool::new(false));
    let task = cx.spawn({
        let state = state.clone();
        let cancel = cancel.clone();
        async move |workbench, cx| {
            cx.background_executor().timer(REST).await;
            let Ok(Some(job)) = workbench.update(cx, |_, cx| start(id, &state, retry, cx)) else {
                return;
            };
            let version = job.version();
            let found = cx
                .background_spawn(async move { job.run(&|| cancel.load(Ordering::Relaxed)) })
                .await;
            let Ok(found) = found else {
                return;
            };
            workbench
                .update(cx, |_, cx| landed(id, &state, version, found, cx))
                .ok();
        }
    });
    slot.finding = Some((now.0, cancel, task));
}

/// The rest is over: the search for editor `id`'s marks, if its parse has
/// caught up with its text; otherwise it's looked at again after another
/// rest, while retries last.
fn start(
    id: EntityId,
    state: &Shared,
    retry: u32,
    cx: &mut Context<Workbench>,
) -> Option<fe_syntax::ReassignedJob> {
    let editor = state.borrow().slots.get(&id)?.editor.upgrade()?;
    let view = editor.read(cx);
    let version = view.model().snapshot().version();
    let syntax = view.syntax()?;
    let job = match fe_syntax::reassigned_job(syntax) {
        Ok(job) if job.version() == version => job,
        Err(fe_syntax::NoReassigned::NotParsed) | Ok(_) => {
            if retry < RETRIES {
                follow(id, state, retry + 1, cx);
            } else if let Some(slot) = state.borrow_mut().slots.get_mut(&id) {
                // Out of tries: the next change asks again.
                slot.finding = None;
            }
            return None;
        }
        Err(error) => {
            // Too big, or the parse gave up: none to show.
            log::debug!("no reassigned marks: {error:?}");
            let mut shared = state.borrow_mut();
            let rainbow = shared.rainbow;
            let slot = shared.slots.get_mut(&id)?;
            slot.finding = None;
            slot.marks.borrow_mut().0.clear();
            slot.made = Some(wanted(view, rainbow));
            drop(shared);
            editor.update(cx, |_, cx| cx.notify());
            return None;
        }
    };
    Some(job)
}

/// Shows what the search for `version` of editor `id` found.
fn landed(
    id: EntityId,
    state: &Shared,
    version: Version,
    found: Vec<fe_syntax::Reassigned>,
    cx: &mut Context<Workbench>,
) {
    let mut shared = state.borrow_mut();
    let rainbow = shared.rainbow;
    let Some(slot) = shared.slots.get_mut(&id) else {
        return;
    };
    let Some(editor) = slot.editor.upgrade() else {
        return;
    };
    if (slot.finding.as_ref()).is_some_and(|(asked, _, _)| *asked == version) {
        slot.finding = None;
    }
    let view = editor.read(cx);
    let snapshot = view.model().snapshot();
    let items = (found.into_iter())
        .map(|it| {
            let name = match (rainbow, it.parameter) {
                (true, _) => FOLLOWS_TEXT,
                (false, true) => PARAMETER,
                (false, false) => VARIABLE,
            };
            Decoration::new(
                it.range,
                DecorationKind::SyntaxUnderline(name.into()),
                Tint::Muted,
            )
        })
        .collect();
    if slot.marks.borrow_mut().0.apply(snapshot, version, items) {
        let language = wanted(view, rainbow).1;
        slot.made = Some((version, language, rainbow));
    }
    drop(shared);
    editor.update(cx, |_, cx| cx.notify());
}
