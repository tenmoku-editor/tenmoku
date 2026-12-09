//! Rainbow variables, as JetBrains' semantic highlighting: each local
//! variable and parameter is drawn in one of five theme colours,
//! `variable.rainbow.1` to `.5`, chosen by a fixed hash of its name
//! ([`fe_editor::decorations::rainbow_variable`]), so the same name is the
//! same colour everywhere, in every session. Two different variables of
//! one name share a colour, as there. Fields, properties, constants and
//! everything else keep their colours.
//!
//! - **Switch.** [`rainbow_variables_enabled`] is the one place that says
//!   whether any are drawn; off by default, and
//!   following the `editor.rainbow_variables` setting live.
//! - **Where names come from.** A buffer showing a language server's
//!   semantic tokens gets its colours with them
//!   ([`crate::lsp_semantic_tokens`]), from its `variable` and `parameter`
//!   tokens. Any other gets them here, from the highlight spans its grammar
//!   names `variable` and `variable.parameter`, in the rows in view and
//!   [`MARGIN`](crate::spell_squiggles::MARGIN) either side: found
//!   [`REST`] after its last change or scroll, once its parse has caught
//!   up. A buffer never has both.
//! - **Provider.** Each open editor has its own [`DecorationSet`],
//!   installed in place of any copy a split made of another's.

use std::{cell::RefCell, collections::HashMap, ops::Range, rc::Rc};

use fe_buffer::{BufferId, Version};
use fe_editor::decorations::{
    Decoration, DecorationKind, DecorationSet, ProviderId, Tint, rainbow_variable,
};
use fe_gpui::EditorView;
use gpui::{App, AppContext as _, Context, Entity, EntityId, Subscription, Task, WeakEntity};

use crate::{
    Workbench,
    spell_squiggles::{REST, language_of, rows_to_check},
};

/// How many more rests rows are looked at again while their parse is behind
/// or their highlights didn't finish.
const RETRIES: u32 = 8;

/// The highlights whose text is drawn in a rainbow colour.
const NAMED: [&str; 2] = ["variable", "variable.parameter"];

/// Whether locals and parameters are drawn in rainbow colours: the
/// workbench's flag, off by default.
pub(crate) fn rainbow_variables_enabled(workbench: &Workbench) -> bool {
    workbench.rainbow_variables
}

/// A local or parameter named `name` over `range` drawn in its rainbow
/// colour, over the colour its grammar or server gives it.
pub(crate) fn rainbow_decoration(range: Range<usize>, name: &str) -> Decoration {
    Decoration::new(
        range,
        DecorationKind::Foreground(rainbow_variable(name).into()),
        Tint::Muted,
    )
}

/// What an editor's marks were found for: its buffer's version, its
/// language, whether a server's semantic tokens show in it instead, and
/// its parse.
type Made = (Version, Option<&'static str>, bool, Parse);

/// Where an editor's parse stands: the version its syntax is at, whether
/// that needs parsing, whether there's a full tree, and the window parsed
/// without one. A parse landing changes it, so rows found while it was
/// behind are looked at again.
type Parse = Option<(Version, bool, bool, Option<Range<usize>>)>;

/// An editor with rainbow marks.
struct Slot {
    editor: WeakEntity<EditorView>,
    provider: ProviderId,
    set: Rc<RefCell<DecorationSet>>,
    /// What the marks shown were found for, and the rows they cover.
    made: Option<(Made, Vec<Range<u32>>)>,
    /// The rest before the next look, with what it was asked for, and how
    /// many looks found the parse behind since the last change.
    task: Option<(Made, Task<()>)>,
    retries: u32,
    _subscription: Subscription,
}

/// A window's editors with marks, and every provider given out, which a
/// split copies.
#[derive(Default)]
struct State {
    slots: HashMap<EntityId, Slot>,
    issued: Vec<ProviderId>,
}

type Shared = Rc<RefCell<State>>;

pub(crate) fn init(cx: &mut App) {
    cx.observe_new(|workbench: &mut Workbench, window, cx| {
        if window.is_none() {
            return;
        }
        let state = Shared::default();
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
/// longer open, and looks at each again; or, while the flag is off, takes
/// them all away.
fn adopt(workbench: &mut Workbench, state: &Shared, cx: &mut Context<Workbench>) {
    let open_editors = workbench.open_editors(cx);
    let on = rainbow_variables_enabled(workbench);
    let editors = if on { open_editors.clone() } else { Vec::new() };
    let (new, gone, ids, copies) = {
        let Ok(mut shared) = state.try_borrow_mut() else {
            return;
        };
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
    for slot in gone {
        if let Some(editor) = slot.editor.upgrade() {
            editor.update(cx, |view, cx| {
                view.model_mut().remove_decoration_provider(slot.provider);
                cx.notify();
            });
        }
    }
    for id in ids {
        follow(workbench, id, state, cx);
    }
    for editor in new {
        attach(workbench, editor, state, cx);
    }
}

/// Gives `editor` its marks, in place of any of ours a split copied, and
/// finds them.
fn attach(
    workbench: &Workbench,
    editor: Entity<EditorView>,
    state: &Shared,
    cx: &mut Context<Workbench>,
) {
    let id = editor.entity_id();
    let set = Rc::new(RefCell::new(DecorationSet::new()));
    let copied = state.borrow().issued.clone();
    let provider = editor.update(cx, |view, _| {
        for provider in copied {
            view.model_mut().remove_decoration_provider(provider);
        }
        view.model_mut().add_decoration_provider(set.clone())
    });
    let subscription = cx.observe(&editor, {
        let state = state.clone();
        move |workbench, _, cx| follow(workbench, id, &state, cx)
    });
    {
        let mut shared = state.borrow_mut();
        shared.issued.push(provider);
        shared.slots.insert(
            id,
            Slot {
                editor: editor.downgrade(),
                provider,
                set,
                made: None,
                task: None,
                retries: 0,
                _subscription: subscription,
            },
        );
    }
    follow(workbench, id, state, cx);
}

/// What `view`'s marks would be found for now, `buffer` being its buffer.
fn wanted(workbench: &Workbench, view: &EditorView, buffer: BufferId) -> Made {
    (
        view.model().snapshot().version(),
        language_of(view),
        workbench.shows_semantic_tokens(buffer),
        view.syntax().map(parse_of),
    )
}

/// Where `syntax`'s parse stands ([`Parse`]).
fn parse_of(syntax: &fe_syntax::Syntax) -> (Version, bool, bool, Option<Range<usize>>) {
    (
        syntax.version(),
        syntax.needs_parse(),
        syntax.tree().is_some(),
        syntax.window(),
    )
}

/// As editor `id` changes, scrolls or has a parse land: for new text, a new
/// language, a new parse or rows come into view that weren't looked at, its
/// marks are found again once it has rested. Where a server's semantic
/// tokens show, it has none.
fn follow(workbench: &Workbench, id: EntityId, state: &Shared, cx: &mut Context<Workbench>) {
    let Some(editor) =
        (state.try_borrow().ok()).and_then(|shared| shared.slots.get(&id)?.editor.upgrade())
    else {
        return;
    };
    let view = editor.read(cx);
    let now = wanted(workbench, view, view.model().buffer().id());
    let rows = rows_to_check(view);
    let mut shared = state.borrow_mut();
    let Some(slot) = shared.slots.get_mut(&id) else {
        return;
    };
    // Plain text has no variables, and a server's tokens colour them: then
    // no rows need looking at.
    let none = now.1.is_none() || now.2;
    let covered = |(made, done): &(Made, Vec<Range<u32>>)| {
        *made == now
            && (none
                || (rows.as_ref()).is_none_or(|rows| rows.iter().all(|rows| within(rows, done))))
    };
    if slot.made.as_ref().is_some_and(covered) {
        return;
    }
    if none {
        slot.task = None;
        slot.retries = 0;
        slot.made = Some((now, Vec::new()));
        let mut set = slot.set.borrow_mut();
        if set.is_empty() {
            return;
        }
        set.clear();
        drop(set);
        drop(shared);
        editor.update(cx, |_, cx| cx.notify());
        return;
    }
    // A change starts the rest over; a scroll waits for the rest under way.
    if slot.task.as_ref().is_none_or(|(asked, _)| *asked != now) {
        slot.retries = 0;
        let task = rest_then_find(id, state, Vec::new(), cx);
        slot.task = Some((now, task));
    }
}

/// Whether `rows` lie within one of `done`'s, sorted and apart.
fn within(rows: &Range<u32>, done: &[Range<u32>]) -> bool {
    rows.is_empty() || (done.iter()).any(|done| done.start <= rows.start && rows.end <= done.end)
}

/// Finds editor `id`'s marks once it has rested. A look can find `missing`
/// languages where nothing is drawn, which leaves none to compile them.
fn rest_then_find(
    id: EntityId,
    state: &Shared,
    missing: Vec<&'static str>,
    cx: &mut Context<Workbench>,
) -> Task<()> {
    let state = state.clone();
    cx.spawn(async move |workbench, cx| {
        if !missing.is_empty() {
            cx.background_spawn(async move {
                for name in missing {
                    fe_syntax::language_by_name(name);
                }
            })
            .await;
        }
        cx.background_executor().timer(REST).await;
        workbench
            .update(cx, |workbench, cx| find(workbench, id, &state, cx))
            .ok();
    })
}

/// The rest is over: the marks of editor `id`'s rows in view, from its
/// grammar's highlights, if its parse has caught up with its text; looked
/// at again after another rest, while retries last, if it hadn't or the
/// highlights weren't finished ([`outcome`]).
fn find(workbench: &Workbench, id: EntityId, state: &Shared, cx: &mut Context<Workbench>) {
    let Some(editor) =
        (state.try_borrow().ok()).and_then(|shared| shared.slots.get(&id)?.editor.upgrade())
    else {
        return;
    };
    let view = editor.read(cx);
    let model = view.model();
    let snapshot = model.snapshot().clone();
    let now = wanted(workbench, view, model.buffer().id());
    let syntax = view.syntax();
    let behind = model.buffer().version() != snapshot.version()
        || syntax.is_some_and(|it| it.version() != snapshot.version() || it.needs_parse());
    let window = rows_to_check(view);
    let found = match (syntax, &window) {
        _ if now.2 || now.1.is_none() => Some((Vec::new(), true)),
        (Some(syntax), Some(window)) if !behind && !view.is_loading_language() => {
            Some(marks(syntax, snapshot.text(), window))
        }
        _ => None,
    };
    let missing = match found {
        Some((_, true)) => Vec::new(),
        _ => syntax
            .map(|it| it.take_missing_languages())
            .unwrap_or_default(),
    };
    let window = window.unwrap_or_default();
    let mut shared = state.borrow_mut();
    let Some(slot) = shared.slots.get_mut(&id) else {
        return;
    };
    slot.task = None;
    let (items, done) = outcome(found, slot.retries);
    let shown = items.is_some();
    if let Some(items) = items {
        slot.set
            .borrow_mut()
            .apply(&snapshot, snapshot.version(), items);
    }
    if done {
        slot.retries = 0;
        slot.made = Some((now, window));
    } else {
        slot.retries += 1;
        let task = rest_then_find(id, state, missing, cx);
        slot.task = Some((now, task));
    }
    drop(shared);
    if shown {
        editor.update(cx, |_, cx| cx.notify());
    }
}

/// What a look that found `found` after `retries` looks since the last
/// change shows: the marks, if any, and whether its rows count as done.
/// Marks found while highlighting is unfinished are shown, as the editor
/// draws them, and the rows looked at again. Out of tries, the rows count as
/// done until the next change or parse; with the parse still behind, what's
/// there is of text that has changed since, so it goes.
fn outcome(
    found: Option<(Vec<Decoration>, bool)>,
    retries: u32,
) -> (Option<Vec<Decoration>>, bool) {
    let out_of_tries = retries >= RETRIES;
    match found {
        Some((items, complete)) => (Some(items), complete || out_of_tries),
        None => (out_of_tries.then(Vec::new), out_of_tries),
    }
}

/// The rainbow marks of `rows` of `text`, from the spans `syntax`
/// highlights as variables and parameters, those the editor draws; and
/// whether those are all there will be. A window's, parsed without a full
/// tree, are all its rows will have until it's parsed again.
fn marks(
    syntax: &fe_syntax::Syntax,
    text: &fe_text::Text,
    rows: &[Range<u32>],
) -> (Vec<Decoration>, bool) {
    let windowed = syntax.tree().is_none() && syntax.window().is_some();
    let mut complete = true;
    let mut items = Vec::new();
    for rows in rows {
        if rows.is_empty() || rows.start >= text.row_count() {
            continue;
        }
        let end = match rows.end < text.row_count() {
            true => text.row_start(rows.end),
            false => text.len(),
        };
        let highlights = syntax.checked_highlights(text.row_start(rows.start)..end);
        complete &= highlights.complete || windowed;
        for span in highlights.spans {
            if !NAMED.contains(&span.highlight.name()) || span.range.is_empty() {
                continue;
            }
            let name = text.slice_to_string(span.range.clone());
            items.push(rainbow_decoration(span.range, &name));
        }
    }
    (items, complete)
}

#[cfg(test)]
#[path = "tests/rainbow_variables.rs"]
pub(crate) mod tests;
