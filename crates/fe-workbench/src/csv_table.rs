//! CSV and TSV table mode: an editor on a csv or tsv file lines its columns
//! up with virtual padding ([`EditorView::set_virtual_padding`]) and pins
//! its first record at the top once it has scrolled off
//! ([`EditorView::set_sticky_header`]). The text is never changed: typing,
//! undo, save and the dirty state see only the text, and vim motions move
//! over it, the padding not being a column.
//!
//! - **Columns.** Records come from [`csv_records::records`]. Each column is
//!   as wide as its widest field, at most [`MAX_WIDTH`] display columns. A
//!   field narrower than its column has padding after it, before its
//!   separator, so the next field starts where it does in every row. A
//!   field over the cap has none, and the columns after it in its row shift
//!   right (Rainbow CSV's limit). Fields are measured as the editor lays
//!   their row out ([`cells`]): a tab, in tsv the separator, reaches the
//!   next tab stop by the text's own columns, whatever padding is before
//!   it. A record over several rows has only its first row lined up.
//! - **Following.** Worked out afresh on a background thread from a
//!   snapshot once edits have been quiet for [`REST`]; a newer version's
//!   rest drops an older search. Between results the padding follows edits
//!   as anchors do.
//! - **Too large.** A file over [`MAX_RECORDS`] records or [`MAX_BYTES`]
//!   bytes gets no padding and no header, and its editor says so once.
//! - **Switch.** On by default in every csv and tsv editor, which gets the
//!   `csv` key context flag; `csv.toggle_table_mode` turns it off and on for
//!   one editor ([`Workbench::toggle_csv_table_mode`]). Off, the padding and
//!   header are cleared.
//!
//! [`csv_records::records`]: crate::csv_records::records

use std::{cell::RefCell, collections::HashMap, ops::Range, rc::Rc, time::Duration};

use fe_buffer::Version;
use fe_gpui::EditorView;
use gpui::{
    App, AppContext as _, Context, Entity, EntityId, Global, Subscription, Task, WeakEntity,
};
use kiln_l10n::{tr, verbatim};
use unicode_width::UnicodeWidthStr as _;

use crate::{Workbench, csv_records, quickfix_commands};

/// How long an editor's edits must be quiet before its table is worked out
/// again.
pub(crate) const REST: Duration = Duration::from_millis(100);

/// Files with more records than this get no table.
pub(crate) const MAX_RECORDS: usize = 50_000;

/// ... and files longer than this, in bytes.
pub(crate) const MAX_BYTES: usize = 10 * 1024 * 1024;

/// The widest a column is padded to, in display columns.
pub(crate) const MAX_WIDTH: usize = 40;

/// The key context flag of a csv or tsv editor.
pub(crate) const FLAG: &str = verbatim!("csv");

/// The languages' names.
const CSV: &str = verbatim!("csv");
const TSV: &str = verbatim!("tsv");

/// How a file's fields are separated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Csv,
    Tsv,
}

impl Kind {
    /// The kind of `view`'s language, if it's csv or tsv.
    pub(crate) fn of(view: &EditorView) -> Option<Kind> {
        match view.syntax()?.language().name() {
            CSV => Some(Kind::Csv),
            TSV => Some(Kind::Tsv),
            _ => None,
        }
    }

    /// What separates its fields, for [`csv_records::records`].
    pub(crate) fn separator(self) -> u8 {
        match self {
            Kind::Csv => b',',
            Kind::Tsv => b'\t',
        }
    }
}

/// What an editor's table is, or would be, worked out for: its buffer's
/// version, its kind, its tab size and whether table mode is on.
type Made = (Version, Option<Kind>, usize, bool);

/// A table worked out for a text.
#[derive(Debug, PartialEq, Eq)]
enum Table {
    /// The padding, `(offset, columns)`, and the header's rows.
    Aligned {
        padding: Vec<(usize, u32)>,
        header: Option<Range<u32>>,
    },
    /// Over [`MAX_RECORDS`] or [`MAX_BYTES`].
    TooLarge,
}

/// The table of `text`, a file of `kind` shown with tabs `tab_size` wide.
fn table(text: &str, kind: Kind, tab_size: usize) -> Table {
    if text.len() > MAX_BYTES {
        return Table::TooLarge;
    }
    let records = csv_records::records(text, kind.separator());
    if records.len() > MAX_RECORDS {
        return Table::TooLarge;
    }
    let rows: Vec<Vec<Cell>> = (records.iter())
        .map(|record| cells(text, record, kind, tab_size))
        .collect();
    // Each column's span: the widest field's, a record's final field among
    // them, a field over the cap counted as if it were at the cap.
    let mut spans: Vec<usize> = Vec::new();
    for row in &rows {
        if spans.len() < row.len() {
            spans.resize(row.len(), 0);
        }
        for (column, cell) in row.iter().enumerate() {
            let capped = cell.span - cell.width.saturating_sub(MAX_WIDTH);
            spans[column] = spans[column].max(capped);
        }
    }
    let mut padding = Vec::new();
    for row in &rows {
        for (column, cell) in row.iter().enumerate() {
            if cell.padded && cell.width <= MAX_WIDTH && spans[column] > cell.span {
                padding.push((cell.end, (spans[column] - cell.span) as u32));
            }
        }
    }
    Table::Aligned {
        padding,
        header: records.first().map(|record| record.rows.clone()),
    }
}

/// A field to line up, measured in display columns as the editor lays its
/// row out.
struct Cell {
    /// Its end, where its padding goes.
    end: usize,
    /// How wide it is.
    width: usize,
    /// How far from its start the next field starts: its width and its
    /// separator's, or for a record's final field, those of a separator
    /// after it.
    span: usize,
    /// Whether a separator follows it, so it may be padded: a record's
    /// final field only sets its column's width.
    padded: bool,
}

/// The fields of `record`, a record of a `kind` file, to line up: those on
/// its first row, up to the first field holding a line break.
///
/// A tab reaches the next tab stop counting each char as one column, as
/// [`fe_display::ExpandedRow`] expands it, whatever the padding before it;
/// the text between tabs is as wide as its display width, measured as a
/// whole, so a composed emoji is 2 ([`unicode_width::UnicodeWidthStr`]).
fn cells(text: &str, record: &csv_records::Record, kind: Kind, tab_size: usize) -> Vec<Cell> {
    let fields = &record.fields;
    let lined = (fields.iter())
        .take_while(|field| !text[(*field).clone()].contains('\n'))
        .count();
    let tab_size = tab_size.max(1);
    // Where the row has reached: in chars, for tab stops, and in display
    // columns.
    let (mut chars, mut column) = (0, 0);
    let walk = |range: Range<usize>, chars: &mut usize, column: &mut usize| {
        for (k, piece) in text[range].split('\t').enumerate() {
            if k > 0 {
                let tab = tab_size - *chars % tab_size;
                *chars += tab;
                *column += tab;
            }
            *chars += piece.chars().count();
            *column += piece.width();
        }
    };
    let mut at = fields.first().map_or(0, |field| field.start);
    let mut cells = Vec::with_capacity(lined);
    for (k, field) in fields[..lined].iter().enumerate() {
        walk(at..field.start, &mut chars, &mut column);
        let start = column;
        walk(field.clone(), &mut chars, &mut column);
        let width = column - start;
        let separator = match kind {
            Kind::Csv => 1,
            Kind::Tsv => tab_size - chars % tab_size,
        };
        cells.push(Cell {
            end: field.end,
            width,
            span: width + separator,
            padded: k + 1 < fields.len(),
        });
        at = field.end;
    }
    cells
}

/// An editor followed.
struct Slot {
    editor: WeakEntity<EditorView>,
    /// Whether `csv.toggle_table_mode` turned table mode off here.
    off: bool,
    /// Whether the editor has the [`FLAG`].
    flagged: bool,
    /// Whether padding or a header may be shown.
    shown: bool,
    /// Whether the editor has said its file is too large.
    told: bool,
    /// What the table shown was worked out for.
    made: Option<Made>,
    /// The rest, then the search, for what was asked for.
    finding: Option<(Made, Task<()>)>,
    _subscription: Subscription,
}

/// A window's followed editors.
#[derive(Default)]
struct State {
    slots: HashMap<EntityId, Slot>,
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

/// Follows each open editor not yet followed, and forgets those no longer
/// open.
fn adopt(workbench: &mut Workbench, state: &Shared, cx: &mut Context<Workbench>) {
    let editors = workbench.open_editors(cx);
    let new: Vec<Entity<EditorView>> = {
        let Ok(mut shared) = state.try_borrow_mut() else {
            return;
        };
        shared.slots.retain(|id, slot| {
            slot.editor.upgrade().is_some() && editors.iter().any(|e| e.entity_id() == *id)
        });
        (editors.into_iter())
            .filter(|editor| !shared.slots.contains_key(&editor.entity_id()))
            .collect()
    };
    for editor in new {
        let id = editor.entity_id();
        let subscription = cx.observe(&editor, {
            let state = state.clone();
            move |_, _, cx| follow(id, &state, cx)
        });
        state.borrow_mut().slots.insert(
            id,
            Slot {
                editor: editor.downgrade(),
                off: false,
                flagged: false,
                shown: false,
                told: false,
                made: None,
                finding: None,
                _subscription: subscription,
            },
        );
        follow(id, state, cx);
    }
}

/// As editor `id` changes: flags it if it's csv or tsv, clears its table
/// if it isn't or table mode is off, and otherwise works its table out
/// again once its edits have rested.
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
    let kind = Kind::of(view);
    let model = view.model();
    let now: Made = (
        model.snapshot().version(),
        kind,
        model.tab_size(),
        !slot.off,
    );
    let flag = kind.is_some();
    let reflag = std::mem::replace(&mut slot.flagged, flag) != flag;
    // The editor notifies on every caret blink: nothing to do then. Back
    // where the table shown was made, a search for anything else is
    // dropped.
    let asked = (slot.finding.as_ref()).is_some_and(|(asked, _)| *asked == now);
    let settled = slot.made == Some(now);
    if settled {
        slot.finding = None;
    }
    if settled || asked {
        drop(shared);
        if reflag {
            editor.update(cx, |view, cx| view.set_key_context_flag(FLAG, flag, cx));
        }
        return;
    }
    let (Some(kind), false) = (kind, slot.off) else {
        slot.finding = None;
        slot.made = Some(now);
        let clear = std::mem::take(&mut slot.shown);
        drop(shared);
        editor.update(cx, |view, cx| {
            if reflag {
                view.set_key_context_flag(FLAG, flag, cx);
            }
            if clear {
                view.clear_virtual_padding();
                view.set_sticky_header(None);
                cx.notify();
            }
        });
        return;
    };
    let task = cx.spawn({
        let state = state.clone();
        async move |workbench, cx| {
            cx.background_executor().timer(REST).await;
            let Ok(Some((snapshot, kind, tab_size))) = workbench.update(cx, |_, cx| {
                let shared = state.borrow();
                let view = shared.slots.get(&id)?.editor.upgrade()?;
                let model = view.read(cx).model();
                Some((model.snapshot().clone(), kind, model.tab_size()))
            }) else {
                return;
            };
            let version = snapshot.version();
            let found = cx
                .background_spawn(async move {
                    let text = snapshot.text();
                    match text.len() > MAX_BYTES {
                        true => Table::TooLarge,
                        false => table(&text.to_string(), kind, tab_size),
                    }
                })
                .await;
            let made = (version, Some(kind), tab_size, true);
            workbench
                .update(cx, |_, cx| landed(id, &state, made, found, cx))
                .ok();
        }
    });
    slot.finding = Some((now, task));
    drop(shared);
    if reflag {
        editor.update(cx, |view, cx| view.set_key_context_flag(FLAG, flag, cx));
    }
}

/// Shows editor `id`'s table, worked out for `made`.
fn landed(id: EntityId, state: &Shared, made: Made, found: Table, cx: &mut Context<Workbench>) {
    let mut shared = state.borrow_mut();
    let Some(slot) = shared.slots.get_mut(&id) else {
        return;
    };
    let Some(editor) = slot.editor.upgrade() else {
        return;
    };
    slot.finding = None;
    // Worked out for a language, tab size or switch the editor no longer
    // has: `follow` drops such a search, so this is only a safeguard.
    let view = editor.read(cx);
    let wanted = (Kind::of(view), view.model().tab_size(), !slot.off);
    if wanted != (made.1, made.2, made.3) {
        return;
    }
    slot.made = Some(made);
    slot.shown = matches!(found, Table::Aligned { .. });
    let tell = matches!(found, Table::TooLarge) && !std::mem::replace(&mut slot.told, true);
    drop(shared);
    editor.update(cx, |view, cx| {
        match found {
            Table::Aligned { padding, header } => {
                view.set_virtual_padding(made.0, padding);
                view.set_sticky_header(header);
            }
            Table::TooLarge => {
                view.clear_virtual_padding();
                view.set_sticky_header(None);
            }
        }
        cx.notify();
    });
    if tell {
        quickfix_commands::say(Some(&editor), tr!("workbench-csv-too-large"), cx);
    }
}

impl Workbench {
    /// `csv.toggle_table_mode`: turns table mode off, or back on, in the
    /// active editor, if it's csv or tsv.
    pub(crate) fn toggle_csv_table_mode(&mut self, cx: &mut Context<Self>) {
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
            let Some(slot) = shared.slots.get_mut(&id).filter(|slot| slot.flagged) else {
                return;
            };
            slot.off = !slot.off;
        }
        follow(id, &state, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tsv_padding_lands_each_field_on_the_same_tab_stop() {
        // Tab size 4: "a" ends at stop 4, "abcdef" at stop 8.
        let text = "a\tx\nabcdef\ty\n";
        let Table::Aligned { padding, .. } = table(text, Kind::Tsv, 4) else {
            panic!("aligned");
        };
        assert_eq!(padding, [(1, 4)]);
    }

    #[test]
    fn a_field_over_the_cap_is_not_padded_and_a_multi_row_record_only_its_first_row() {
        let long = "x".repeat(MAX_WIDTH + 5);
        let text = format!("{long},a\nb,\"two\nrows\",c\nd,e\n");
        let Table::Aligned { padding, header } = table(&text, Kind::Csv, 4) else {
            panic!("aligned");
        };
        let b = text.find("b,").unwrap();
        let d = text.find("d,").unwrap();
        let cap = MAX_WIDTH as u32;
        assert_eq!(padding, [(b + 1, cap - 1), (d + 1, cap - 1)]);
        assert_eq!(header, Some(0..1));
    }

    #[test]
    fn a_tab_in_a_csv_field_is_measured_as_the_editor_expands_it() {
        // "a\t" reaches column 4, as wide as "bbbb".
        let text = "a\t,x\nbbbb,y\n";
        let Table::Aligned { padding, .. } = table(text, Kind::Csv, 4) else {
            panic!("aligned");
        };
        assert_eq!(padding, []);
    }

    #[test]
    fn a_wide_char_is_two_columns_but_one_for_tab_stops() {
        // "界" is 2 wide, and its tab, from char column 1, 3 more; "ab"'s
        // tab, from column 2, 2 more: "ab" is padded by 1.
        let text = "界\tx\nab\ty\n";
        let Table::Aligned { padding, .. } = table(text, Kind::Tsv, 4) else {
            panic!("aligned");
        };
        assert_eq!(padding, [(text.find("ab").unwrap() + 2, 1)]);
    }

    #[test]
    fn a_records_final_field_widens_its_column() {
        // "Alexandra" is the second column's widest, though it ends its
        // record: "b" and "x" are padded to it and its comma.
        let text = "a,b,c\n1,Alexandra\n2,x,y\n";
        let Table::Aligned { padding, .. } = table(text, Kind::Csv, 4) else {
            panic!("aligned");
        };
        assert_eq!(
            padding,
            [(text.find(",c").unwrap(), 8), (text.find(",y").unwrap(), 8)]
        );
    }

    #[test]
    fn a_tsv_records_final_field_widens_its_column() {
        // Tab size 4: "Alexandra" from column 4 ends at 13, as if a tab
        // took it to 16; "b" and "x" end at 5, their tabs taking them to
        // 8, so they're padded by 8.
        let text = "a\tb\tc\n1\tAlexandra\n2\tx\ty\n";
        let Table::Aligned { padding, .. } = table(text, Kind::Tsv, 4) else {
            panic!("aligned");
        };
        assert_eq!(
            padding,
            [
                (text.find("\tc").unwrap(), 8),
                (text.find("\ty").unwrap(), 8)
            ]
        );
    }

    #[test]
    fn a_composed_emoji_is_as_wide_as_it_shows() {
        // Both are 2 wide: nothing to pad.
        let text = "👩\u{200d}💻,x\n👩,y\n";
        let Table::Aligned { padding, .. } = table(text, Kind::Csv, 4) else {
            panic!("aligned");
        };
        assert_eq!(padding, []);
    }

    #[test]
    fn a_composed_emoji_in_tsv_is_2_wide_but_3_chars_for_tab_stops() {
        // Tab size 4. "👩‍💻" is 2 wide and 3 chars, so its tab takes it 1
        // more, to 3; "👩" is 2 wide and 1 char, so its tab takes it 3
        // more, to 5: the first is padded by 2. The second column lines up
        // by itself.
        let text = "👩\u{200d}💻\ta\tx\n👩\tbb\ty\n";
        let Table::Aligned { padding, .. } = table(text, Kind::Tsv, 4) else {
            panic!("aligned");
        };
        assert_eq!(padding, [(text.find("\ta").unwrap(), 2)]);
    }
}
