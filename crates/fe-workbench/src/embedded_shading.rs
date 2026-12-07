//! Embedded languages shaded: a faint ground ([`Tint::Embedded`]) behind
//! code in another language than the text around it, as JetBrains tints a
//! request's body or a template's code. A Markdown fence's code, an HTML
//! `<style>` or `<script>`, or a template language's islands, as Blade's
//! `{{ }}` and directives between its HTML, read at a glance as what they
//! are. Which bytes those are is the parse's to say
//! ([`fe_syntax::Syntax::embedded_regions`]).
//!
//! Off until `editor.shade_embedded` turns it on: everything here is behind
//! [`embedded_shading_enabled`]. Off from the start, editors get no provider
//! and nothing runs after a draw; turned off, the next draw takes away every
//! provider given out.
//!
//! Each editor that has been shown has a [`DecorationSet`] of its own, whose
//! marks follow edits. After each draw, [`Workbench::sync_embedded_shading`]
//! sets the marks of the editors showing anew for the rows in view and
//! [`MARGIN`](crate::spell_squiggles::MARGIN) rows either side, from the
//! layers their highlighting just kept, on this thread: nothing is parsed,
//! and nothing goes to the background. A template language's islands that
//! weren't all found in time leave the marks as they are and ask for another
//! draw, a few times, to go on looking. A fragment's rows read as one block: a row it covers whole, through its line
//! break, is shaded as a band across the editor; its first and last rows,
//! where it starts or ends partway, behind their text.

use std::{cell::RefCell, collections::HashMap, collections::HashSet, ops::Range, rc::Rc};

use fe_buffer::Version;
use fe_editor::decorations::{
    Decoration, DecorationKind, DecorationProvider, DecorationSet, ProviderId, Tint,
};
use fe_gpui::EditorView;
use fe_text::Text;
use gpui::{App, Context, Entity, EntityId};

use crate::{Workbench, spell_squiggles::rows_to_check};

/// Under every other decoration: a selection, a match or a diagnostic's
/// band paints over it.
const PRIORITY: i32 = -1;

/// How many draws in a row ask for another when a template language's
/// islands weren't all found in time: each goes on where the last stopped,
/// and a later edit or scroll goes on further.
const RETRIES: u32 = 16;

/// An editor's marks.
struct Slot {
    set: Rc<RefCell<DecorationSet>>,
    /// What the marks were last set to, and the text's version then, so a
    /// draw that changes neither sets nothing, and asks for no other draw.
    shown: Option<(Version, Vec<Decoration>)>,
    /// How many draws in a row found the islands not all there.
    retries: u32,
}

/// The workbench's shading of embedded languages.
#[derive(Default)]
pub(crate) struct EmbeddedShading {
    /// `editor.shade_embedded`, false until the setting reaches it. Tests set
    /// it directly.
    pub(crate) on: bool,
    slots: HashMap<EntityId, Slot>,
    /// Every provider given out: a split copies its original's, so those go
    /// from an editor before it gets its own.
    issued: Vec<ProviderId>,
    /// Makes every look at an editor's islands find them not all there.
    #[cfg(test)]
    pub(crate) incomplete: bool,
}

impl EmbeddedShading {
    /// Shading as `settings` have it, for a workbench that starts with
    /// `editor.shade_embedded` already on.
    pub(crate) fn new(settings: &fe_gpui::EditorSettings) -> Self {
        Self {
            on: settings.shade_embedded,
            ..Self::default()
        }
    }

    /// Whether a draw is to be followed by [`Workbench::sync_embedded_shading`]:
    /// while shading is on, and, after it goes off, until the providers it
    /// gave out have gone. Never for a workbench that has had it off all
    /// along.
    pub(crate) fn needs_sync(&self) -> bool {
        self.on || !self.issued.is_empty()
    }

    /// How many editors have a provider.
    #[cfg(test)]
    pub(crate) fn slot_count(&self) -> usize {
        self.slots.len()
    }
}

/// Whether embedded languages are shaded: every mark goes through this.
pub(crate) fn embedded_shading_enabled(workbench: &Workbench) -> bool {
    workbench.embedded_shading.on
}

impl Workbench {
    /// `editor.shade_embedded` after a settings load: on or off live, with
    /// a draw to shade or unshade what's open.
    pub(crate) fn reload_embedded_shading(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.embedded_shading.on != on {
            self.embedded_shading.on = on;
            cx.notify();
        }
    }

    /// The embedded code's marks in `editor`, in its model's text, in order.
    pub fn embedded_decorations(&self, editor: &Entity<EditorView>, cx: &App) -> Vec<Decoration> {
        let Some(slot) = self.embedded_shading.slots.get(&editor.entity_id()) else {
            return Vec::new();
        };
        let snapshot = editor.read(cx).model().snapshot();
        let mut out = Vec::new();
        (slot.set.borrow()).decorations(snapshot, 0..snapshot.len(), &mut out);
        out.retain(|it| !it.range.is_empty());
        out
    }

    /// Brings the marks of what's shown up to date: run after each draw, as
    /// that's what follows an edit, a scroll or a tab shown, and what keeps
    /// the layers the marks are read from.
    pub(crate) fn sync_embedded_shading(&mut self, cx: &mut Context<Self>) {
        if !embedded_shading_enabled(self) {
            self.drop_embedded_shading(cx);
            return;
        }
        let open: HashSet<EntityId> = (self.open_editors(cx).iter())
            .map(Entity::entity_id)
            .collect();
        self.embedded_shading
            .slots
            .retain(|id, _| open.contains(id));
        let shown: Vec<_> = (self.panes(cx).iter())
            .filter_map(|pane| pane.read(cx).active_editor().cloned())
            .collect();
        for editor in shown {
            if !self
                .embedded_shading
                .slots
                .contains_key(&editor.entity_id())
            {
                self.attach_embedded_shading(editor.clone(), cx);
            }
            let marks = embedded_marks(editor.read(cx));
            #[cfg(test)]
            let marks = match marks {
                Marks::Found((version, _)) if self.embedded_shading.incomplete => {
                    Marks::Incomplete(version)
                }
                marks => marks,
            };
            let Some(slot) = self.embedded_shading.slots.get_mut(&editor.entity_id()) else {
                continue;
            };
            let found = match marks {
                Marks::NotReady => continue,
                Marks::Found(found) => {
                    slot.retries = 0;
                    found
                }
                // The marks it has stand only if they're of this text: an
                // edit since can have put text that isn't the island's
                // inside one, which its marks would stretch over. Without
                // them till the islands are found.
                Marks::Incomplete(version) => {
                    let stale = (slot.shown.as_ref()).is_some_and(|(shown, _)| *shown != version);
                    if stale {
                        // Tries afresh for this text.
                        slot.retries = 0;
                    }
                    if slot.retries < RETRIES {
                        slot.retries += 1;
                        cx.notify();
                    }
                    if !stale {
                        continue;
                    }
                    (version, Vec::new())
                }
            };
            if slot.shown.as_ref() == Some(&found) {
                continue;
            }
            let (version, marks) = found.clone();
            let applied = editor.update(cx, |view, cx| {
                let snapshot = view.model().snapshot();
                let applied = slot.set.borrow_mut().apply(snapshot, version, marks);
                cx.notify();
                applied
            });
            if applied {
                slot.shown = Some(found);
            }
        }
    }

    /// Takes every provider given out from every open editor, a split's
    /// copies too, and with them their marks: shading went off.
    fn drop_embedded_shading(&mut self, cx: &mut Context<Self>) {
        let issued = std::mem::take(&mut self.embedded_shading.issued);
        self.embedded_shading.slots.clear();
        if issued.is_empty() {
            return;
        }
        for editor in self.open_editors(cx) {
            editor.update(cx, |view, cx| {
                for id in &issued {
                    view.model_mut().remove_decoration_provider(*id);
                }
                cx.notify();
            });
        }
    }

    /// Gives `editor` its provider, in place of any it copied.
    fn attach_embedded_shading(&mut self, editor: Entity<EditorView>, cx: &mut Context<Self>) {
        let copied = self.embedded_shading.issued.clone();
        let set = Rc::new(RefCell::new(DecorationSet::new()));
        let provider = editor.update(cx, |view, _| {
            for id in copied {
                view.model_mut().remove_decoration_provider(id);
            }
            view.model_mut().add_decoration_provider(set.clone())
        });
        self.embedded_shading.issued.push(provider);
        let slot = Slot {
            set,
            shown: None,
            retries: 0,
        };
        self.embedded_shading.slots.insert(editor.entity_id(), slot);
    }
}

/// What [`embedded_marks`] found.
enum Marks {
    /// Nothing yet: no frame has laid rows out, or the parse is behind the
    /// text.
    NotReady,
    /// A template language's islands weren't all found in time in this
    /// version of the text.
    Incomplete(Version),
    /// The marks, and the version of the text they're bytes of. None for
    /// plain text.
    Found((Version, Vec<Decoration>)),
}

/// The marks of `view`'s embedded code in the rows in view and
/// [`MARGIN`](crate::spell_squiggles::MARGIN) either side.
fn embedded_marks(view: &EditorView) -> Marks {
    let snapshot = view.model().snapshot();
    let version = snapshot.version();
    let Some(syntax) = view.syntax() else {
        return Marks::Found((version, Vec::new()));
    };
    if syntax.version() != version {
        return Marks::NotReady;
    }
    let Some(runs) = rows_to_check(view) else {
        return Marks::NotReady;
    };
    let text = snapshot.text();
    let mut marks = Vec::new();
    for rows in runs {
        let bytes = text.row_start(rows.start)..row_end(text, rows.end);
        let found = syntax.checked_embedded_regions(bytes);
        if !found.complete {
            return Marks::Incomplete(version);
        }
        let ranges = (found.regions.into_iter())
            .flat_map(|region| region.ranges)
            .collect();
        for range in merged(ranges) {
            shade(text, range, &mut marks);
        }
    }
    Marks::Found((version, marks))
}

/// The start of `row`, or the end of the text past its last row.
fn row_end(text: &Text, row: u32) -> usize {
    match row < text.row_count() {
        true => text.row_start(row),
        false => text.len(),
    }
}

/// `ranges` sorted, those that overlap or meet joined: a layer inside
/// another, as a template string's CSS in a `<script>`, is shaded once.
fn merged(mut ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    ranges.sort_by_key(|range| range.start);
    let mut merged: Vec<Range<usize>> = Vec::new();
    for range in ranges.into_iter().filter(|range| !range.is_empty()) {
        match merged.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => merged.push(range),
        }
    }
    merged
}

/// Adds the marks shading `range` of `text` as one block: a band
/// ([`DecorationKind::RowBackground`]) across each row it covers whole,
/// through the row's line break, and a highlight behind the text of a row
/// it starts or ends partway along, as a highlight goes no further than a
/// row's text.
pub(crate) fn shade(text: &Text, range: Range<usize>, out: &mut Vec<Decoration>) {
    let mark = |range: Range<usize>, kind| {
        Decoration::new(range, kind, Tint::Embedded).with_priority(PRIORITY)
    };
    let first = text.offset_to_point(range.start).row;
    let end = text.offset_to_point(range.end);
    // The rows past `first` that it covers through their line breaks.
    let (mut whole_from, whole_to) = (first + 1, end.row);
    if range.start == text.row_start(first) && end.row > first {
        whole_from = first;
    } else {
        let row_end = text.row_start(first) + text.row_len(first) as usize;
        let to = range.end.min(row_end);
        if range.start < to {
            out.push(mark(range.start..to, DecorationKind::Highlight));
        }
    }
    if whole_from < whole_to {
        let rows = text.row_start(whole_from)..text.row_start(whole_to);
        out.push(mark(rows, DecorationKind::RowBackground));
    }
    // Partway along a last row of its own.
    if end.row > first && end.column > 0 {
        let start = text.row_start(end.row);
        out.push(mark(start..range.end, DecorationKind::Highlight));
    }
}
