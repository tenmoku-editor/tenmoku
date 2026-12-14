//! Paste from History (`clipboard.show_history`): a [`Picker`] in the modal
//! layer over the clipboard history ([`kiln_ui::clipboard`], filled by the
//! editor's copies and cuts, vim's yanks and deletes, and the terminal's
//! copies), and Clear History (`clipboard.clear_history`).
//!
//! - **Rows.** Pinned entries, then the rest, each newest first; each row
//!   the entry's first non-blank line, with a pin when pinned, and under
//!   it, dimmed, where it came from, its size and its age. The query
//!   matches the entry's text (its first [`MATCHED`] bytes), as the other
//!   pickers match ([`FilteredRows`]). The selected entry's first
//!   [`PREVIEW_LINES`] lines show under the list.
//! - **Keys** (`picker && clipboard_history`). Enter pastes the entry into
//!   the editor that had focus when the picker opened, as Cmd-V would
//!   ([`PasteMode::AsPaste`]: format on paste, and with vim in normal mode
//!   as `p`), then focuses it again; Shift-Enter (`clipboard.paste_plain`)
//!   pastes it as plain text. With no such editor (opened from the terminal
//!   or a panel) both put the entry on the system clipboard instead, which
//!   moves it to the top, and say so in the status bar. Alt-P
//!   (`clipboard.toggle_pin`) pins or unpins the selected entry, which stays
//!   selected; Secondary-Backspace (`clipboard.remove_entry`) removes it,
//!   the next row selected.
//! - **Off.** With `clipboard.history = false` the picker lists nothing and
//!   says the history is off; empty, it says nothing was copied yet.
//! - **Clear History** empties it, asking first whether pinned entries go
//!   too when there are any.

use std::time::SystemTime;

use fe_gpui::{EditorView, PasteMode};
use fe_ui::{FamilySlot, FontFamilies, Icon};
use gpui::{
    AnyElement, App, AppContext as _, Context, DismissEvent, FocusHandle, Focusable as _,
    IntoElement as _, ParentElement as _, PromptButton, PromptLevel, SharedString, Styled as _,
    Subscription, WeakEntity, Window, div, px, svg,
};
use kiln::ui::clipboard::{self, ClipboardLog, Entry, OriginKind};
use kiln_l10n::{text, tr, verbatim};
use kiln_shell::picker::{FilteredRows, joined_label};

use crate::{
    Workbench,
    extensions_picker::two_line_row,
    picker::{Picker, PickerDelegate},
    query_results_view::cut,
    workbench::Palette,
    workbench::git_commands::commit_rows::ago,
};

/// The picker's own key context, beside `picker`.
pub(crate) const KEY_CONTEXT: &str = "clipboard_history";

/// The most chars of a row's first line shown.
const SHOWN: usize = 120;

/// The most bytes of an entry's text the query is matched against.
const MATCHED: usize = 4 * 1024;

/// The most lines of the selected entry the preview shows.
const PREVIEW_LINES: usize = 20;

/// The status bar item saying an entry was put on the clipboard.
const COPIED_ITEM: &str = verbatim!("clipboard_history");

/// One of the picker's rows: an entry of the history.
struct Row {
    entry: Entry,
    /// Its first non-blank line, as the row shows it.
    first: String,
    /// Where it came from, as "Copy" or "Yank \"a".
    origin: SharedString,
    /// "3 lines" or "42 characters".
    size: SharedString,
    /// "just now", "4 minutes ago".
    age: String,
}

impl Row {
    fn new(entry: &Entry, now: SystemTime) -> Self {
        let line = (entry.text.lines())
            .find(|line| !line.trim().is_empty())
            .unwrap_or_default()
            .trim();
        let line: String = (line.chars())
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        let lines = entry.text.lines().count();
        let size = if lines > 1 || entry.origin.linewise {
            tr!("workbench-clipboard-lines", count = lines as i64)
        } else {
            let chars = entry.text.chars().count();
            tr!("workbench-clipboard-characters", count = chars as i64)
        };
        let seconds = (now.duration_since(entry.at)).map_or(0, |age| age.as_secs());
        Self {
            entry: entry.clone(),
            first: cut(&line, SHOWN),
            origin: origin_label(entry),
            size,
            age: ago(i64::try_from(seconds).unwrap_or(i64::MAX)),
        }
    }

    /// The text the query matches: its first [`MATCHED`] bytes.
    fn matched(&self) -> &str {
        let text = &*self.entry.text;
        &text[..text.floor_char_boundary(MATCHED)]
    }

    /// What the row says under its first line.
    fn detail(&self) -> String {
        [self.origin.as_ref(), &self.size, &self.age].join(verbatim!(" · "))
    }
}

/// Where `entry` came from, as its row says it.
fn origin_label(entry: &Entry) -> SharedString {
    let register = entry.origin.register.map(String::from).unwrap_or_default();
    match (entry.origin.kind, entry.origin.register) {
        (OriginKind::Copy, _) => tr!("workbench-clipboard-origin-copy"),
        (OriginKind::Cut, _) => tr!("workbench-clipboard-origin-cut"),
        (OriginKind::Yank, None) => tr!("workbench-clipboard-origin-yank"),
        (OriginKind::Yank, Some(_)) => {
            tr!(
                "workbench-clipboard-origin-yank-register",
                register = register
            )
        }
        (OriginKind::Delete, None) => tr!("workbench-clipboard-origin-delete"),
        (OriginKind::Delete, Some(_)) => {
            tr!(
                "workbench-clipboard-origin-delete-register",
                register = register
            )
        }
        (OriginKind::Terminal, _) => tr!("workbench-clipboard-origin-terminal"),
        (OriginKind::External, _) => tr!("workbench-clipboard-origin-external"),
    }
}

/// A picker command, which the workbench's handler hands the picker
/// showing ([`Workbench::clipboard_picker_command`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PickerCommand {
    /// `clipboard.paste_plain`.
    PastePlain,
    /// `clipboard.toggle_pin`.
    TogglePin,
    /// `clipboard.remove_entry`.
    Remove,
}

/// The history, matched against the query.
pub(crate) struct ClipboardPicker {
    workbench: WeakEntity<Workbench>,
    /// The editor that had focus as it opened, which Enter pastes into.
    editor: Option<WeakEntity<EditorView>>,
    /// Focused before it opened.
    previous_focus: Option<FocusHandle>,
    rows: FilteredRows<Row>,
    query: String,
    /// Whether the history records (`clipboard.history`).
    on: bool,
    /// Follows the history while the picker shows.
    _history: Option<Subscription>,
}

impl ClipboardPicker {
    /// Reads the history's entries into the rows, none if it's off.
    fn load(&mut self, cx: &App) {
        self.on = clipboard::is_recording(cx);
        let now = SystemTime::now();
        let rows = match clipboard::history(cx).filter(|_| self.on) {
            Some(history) => (history.borrow().entries())
                .map(|entry| Row::new(entry, now))
                .collect(),
            None => Vec::new(),
        };
        self.rows.set_rows(rows);
        self.rows.refilter(&self.query, Row::matched);
    }

    /// The match whose entry's id is `id`.
    fn row_by_id(&self, id: &str) -> Option<&Row> {
        let id: u64 = id.parse().ok()?;
        (0..self.rows.matches().len())
            .map(|ix| self.rows.row(ix))
            .find(|row| row.entry.id == id)
    }

    fn restore_focus(&mut self, window: &mut Window, cx: &mut App) {
        if let Some(focus) = self.previous_focus.take() {
            window.focus(&focus, cx);
        }
    }

    /// Pastes `entry` as `mode` into the editor it was opened from, focused
    /// again; with none, puts it on the system clipboard and says so.
    fn paste(&mut self, entry: &Entry, mode: PasteMode, window: &mut Window, cx: &mut App) {
        match self.editor.take().and_then(|editor| editor.upgrade()) {
            Some(editor) => {
                self.previous_focus = None;
                window.focus(&editor.focus_handle(cx), cx);
                let (text, linewise) = (entry.text.clone(), entry.origin.linewise);
                editor.update(cx, |view, cx| view.paste_text(&text, linewise, mode, cx));
            }
            None => {
                self.restore_focus(window, cx);
                clipboard::write_text(cx, entry.text.to_string(), entry.origin);
                if let Some(workbench) = self.workbench.upgrade() {
                    let bar = workbench.read(cx).status_bar().clone();
                    let item = crate::StatusItem {
                        id: COPIED_ITEM.into(),
                        side: crate::StatusSide::Left,
                        priority: 100,
                        text: tr!("workbench-clipboard-copied"),
                        command: None,
                    };
                    bar.update(cx, |bar, cx| {
                        bar.show_expiring(item.into(), crate::nav::SOURCE_SHOWN, cx)
                    });
                }
            }
        }
    }

    /// Changes the history with `f`, given the entry with id `selected`.
    /// The history's observer then relists the rows.
    fn change(
        &self,
        selected: Option<SharedString>,
        cx: &mut App,
        f: impl FnOnce(&mut clipboard::ClipboardHistory, &Entry),
    ) {
        let Some(entry) = (selected.as_deref())
            .and_then(|id| self.row_by_id(id))
            .map(|row| row.entry.clone())
        else {
            return;
        };
        clipboard::update(cx, |history| f(history, &entry));
    }

    /// Does `command` to the entry with id `selected`: pastes it as plain
    /// text, the picker then dismissed; or pins, unpins or removes it.
    fn run(
        &mut self,
        command: PickerCommand,
        selected: Option<SharedString>,
        window: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) {
        match command {
            PickerCommand::PastePlain => {
                let entry = (selected.as_deref())
                    .and_then(|id| self.row_by_id(id))
                    .map(|row| row.entry.clone());
                if let Some(entry) = entry {
                    self.paste(&entry, PasteMode::Plain, window, cx);
                    cx.emit(DismissEvent);
                }
            }
            PickerCommand::TogglePin => self.change(selected, cx, |history, entry| {
                history.set_pinned(entry.id, !entry.pinned);
            }),
            PickerCommand::Remove => self.change(selected, cx, |history, entry| {
                history.remove(entry.id);
            }),
        }
    }
}

impl PickerDelegate for ClipboardPicker {
    fn update_matches(&mut self, query: String, cx: &mut Context<Picker<Self>>) {
        self.query = query;
        self.rows.refilter(&self.query, Row::matched);
        Picker::defer_matches_updated(cx, true);
    }

    fn match_count(&self) -> usize {
        self.rows.matches().len()
    }

    /// The entry's id, which pins and moves keep.
    fn match_id(&self, ix: usize) -> SharedString {
        self.rows.row(ix).entry.id.to_string().into()
    }

    fn rows_fill_width(&self) -> bool {
        true
    }

    fn render_match(&self, ix: usize, _: bool, cx: &App) -> AnyElement {
        let row = self.rows.row(ix);
        let pin = (row.entry.pinned).then(|| {
            svg()
                .path(Icon::Pin.path())
                .size(px(10.))
                .flex_none()
                .text_color(fe_ui::ui_theme(cx).icon)
        });
        let top = div().flex().items_center().gap_1().children(pin).child(
            div()
                .truncate()
                .child(row.first.replace('\t', verbatim!(" "))),
        );
        two_line_row(top, row.detail(), cx).into_any_element()
    }

    /// The entry's first line, then where it came from and its size.
    fn match_label(&self, ix: usize, _: &App) -> SharedString {
        let row = self.rows.row(ix);
        joined_label([row.first.as_str(), &row.origin, &row.size])
    }

    fn title(&self, _: &App) -> Option<SharedString> {
        Some(tr!("workbench-clipboard-title"))
    }

    fn key_context(&self) -> Option<&'static str> {
        Some(KEY_CONTEXT)
    }

    fn confirm(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Picker<Self>>) -> bool {
        let Some(entry) = self.rows.get(ix).map(|row| row.entry.clone()) else {
            return false;
        };
        self.paste(&entry, PasteMode::AsPaste, window, cx);
        true
    }

    fn dismissed(&mut self, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        self.restore_focus(window, cx);
    }

    fn status(&self) -> Option<SharedString> {
        if !self.on {
            Some(tr!("workbench-clipboard-off"))
        } else if self.rows.rows().is_empty() {
            Some(tr!("workbench-clipboard-empty"))
        } else if self.rows.matches().is_empty() {
            Some(tr!("workbench-clipboard-no-match"))
        } else {
            None
        }
    }

    /// The entry's first [`PREVIEW_LINES`] lines in the editor's font, each
    /// cut at the preview's edge, then how many more there are.
    fn render_preview(&self, ix: usize, cx: &App) -> Option<AnyElement> {
        let row = self.rows.get(ix)?;
        let code = (cx.try_global::<FontFamilies>().cloned().unwrap_or_default())
            .family(FamilySlot::Code, cx);
        let ui = fe_ui::ui_theme(cx);
        let total = row.entry.text.lines().count();
        let lines = (row.entry.text.lines()).take(PREVIEW_LINES).map(|line| {
            div()
                .whitespace_nowrap()
                .overflow_hidden()
                .child(line.replace('\t', verbatim!("    ")))
        });
        let more = (total > PREVIEW_LINES).then(|| {
            let count = (total - PREVIEW_LINES) as i64;
            div()
                .text_color(ui.muted_text)
                .child(tr!("workbench-clipboard-more-lines", count = count))
        });
        Some(
            div()
                .flex()
                .flex_col()
                .overflow_hidden()
                .font_family(code)
                .children(lines)
                .children(more)
                .into_any_element(),
        )
    }
}

impl Workbench {
    /// `clipboard.show_history`: see the module docs.
    pub(crate) fn show_clipboard_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_palette(window, cx);
        let editor = (self.active_editor(cx).cloned())
            .filter(|editor| editor.focus_handle(cx).contains_focused(window, cx));
        let mut delegate = ClipboardPicker {
            workbench: cx.weak_entity(),
            editor: editor.map(|editor| editor.downgrade()),
            previous_focus: window.focused(cx),
            rows: FilteredRows::default(),
            query: String::new(),
            on: false,
            _history: None,
        };
        delegate.load(cx);
        let picker = cx.new(|cx| {
            let placeholder = text!("workbench-clipboard-placeholder");
            Picker::new(delegate, placeholder, fe_ui::ui_theme(cx), cx)
        });
        picker.update(cx, |picker, cx| {
            // A change to the history relists the rows, the selection kept
            // on its entry, or else on the row that took its place.
            picker.delegate._history = Some(cx.observe_global::<ClipboardLog>(|picker, cx| {
                let selected = picker.selected_id();
                picker.delegate.load(cx);
                picker.matches_updated(false, cx);
                if let Some(id) = selected {
                    picker.select_id(&id, cx);
                }
            }));
            picker.show(window, cx);
        });
        self.show_palette(Palette::ClipboardHistory, picker, window, cx);
    }

    /// Does `command` to the selected entry of Paste from History, if it
    /// shows; else nothing.
    pub(crate) fn clipboard_picker_command(
        &mut self,
        command: PickerCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(picker) = self.shown_palette::<ClipboardPicker>(Palette::ClipboardHistory, cx)
        else {
            return;
        };
        // After this update: dismissing the picker reaches the workbench.
        window.defer(cx, move |window, cx| {
            picker.update(cx, |picker, cx| {
                let selected = picker.selected_id();
                picker.delegate.run(command, selected, window, cx);
            })
        });
    }

    /// `clipboard.clear_history`: empties the history; with pinned entries,
    /// asks first whether they go too.
    pub(crate) fn clear_clipboard_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(history) = clipboard::history(cx) else {
            return;
        };
        let pinned = history.borrow().entries().filter(|e| e.pinned).count();
        if pinned == 0 {
            clipboard::update(cx, |history| history.clear(false));
            return;
        }
        let answer = window.prompt(
            PromptLevel::Warning,
            &tr!("workbench-clipboard-clear-pinned", count = pinned as i64),
            None,
            &[
                PromptButton::new(tr!("workbench-clipboard-clear-all").to_string()),
                PromptButton::ok(tr!("workbench-clipboard-keep-pinned").to_string()),
                PromptButton::cancel(tr!("kiln-ui-cancel").to_string()),
            ],
            cx,
        );
        cx.spawn(async move |_, cx| {
            let keep_pinned = match answer.await {
                Ok(0) => false,
                Ok(1) => true,
                _ => return,
            };
            cx.update(|cx| {
                clipboard::update(cx, |history| history.clear(keep_pinned));
            });
        })
        .detach();
    }
}

#[cfg(test)]
impl Workbench {
    /// Paste from History, if it's the palette showing.
    pub(crate) fn clipboard_picker(
        &self,
        cx: &App,
    ) -> Option<gpui::Entity<Picker<ClipboardPicker>>> {
        self.shown_palette(Palette::ClipboardHistory, cx)
    }
}

#[cfg(test)]
impl ClipboardPicker {
    /// The matches: each entry's first line and origin.
    pub(crate) fn shown(&self) -> Vec<(String, String)> {
        (0..self.rows.matches().len())
            .map(|ix| {
                let row = self.rows.row(ix);
                (row.first.clone(), row.origin.to_string())
            })
            .collect()
    }

    /// Match `ix`'s row as it's drawn: its first line and what's under it.
    pub(crate) fn row_text(&self, ix: usize) -> (String, String) {
        let row = self.rows.row(ix);
        (row.first.clone(), row.detail())
    }
}
