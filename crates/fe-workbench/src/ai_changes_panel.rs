//! The AI Changes panel in the sidebar dock: the files one AI turn proposed
//! edits to (a [`fe_editor::Changeset`]), reviewed together. The header says
//! `N files, M hunks pending` and has Accept All, Reject All and Revert Turn
//! (disabled until a hunk has been accepted); a row per file has its icon,
//! its path from the root, the lines its hunks add and remove, how many
//! hunks are pending, accepted and rejected, and Accept File and Reject File
//! buttons (`ai-changes-accept-<path>`, `ai-changes-reject-<path>`).
//!
//! The rows are a kiln-ui [`List`], which takes their keys. Clicking a row,
//! or Enter on it, opens the file in the active pane, shows
//! the file's proposal in its editor and moves to its first pending hunk;
//! the editor's own buttons then decide hunks one by one, and the counts
//! follow its [`fe_gpui::ProposalEvent`]s. The header's buttons run the
//! commands `ai.changes_accept_all`, `ai.changes_reject_all` and
//! `ai.changes_revert`; `ai.show_changes` shows the panel, and
//! `ai.changes_next_file` and `ai.changes_previous_file` move the
//! selection while the panel has focus ([`KEY_CONTEXT`]). There,
//! `ai_changes.accept_file` and `ai_changes.reject_file` press the
//! selected row's buttons, and `ai_changes.apply_preview` and
//! `ai_changes.cancel_preview` a refactor preview's Apply and Cancel.
//!
//! Under the rows is Request changes: a hunk of the selected file each with
//! a Comment button that adds its `path:rows` to a text box, and Send, which
//! hands the box's text, with the rejected hunks quoted, to the chat as its
//! next message or Claude Agent prompt ([`crate::ChatPanel::send_instruction`]).
//!
//! The panel is a view of lane 1's newest turn (`crate::lanes`): the
//! workbench holds that turn's changeset ([`Workbench::set_changeset`], one
//! at a time; an older one still undecided stays in the lane's work) and
//! lists it again into the panel after every decision. A
//! changeset with everything decided and nothing accepted leaves the panel
//! with `No pending changes`; one with accepted hunks keeps its rows so the
//! turn can still be reverted. Reverting a file edited since asks first,
//! naming the files, and only then overwrites them.
//!
//! The panel is in the right sidebar beside Problems, opened by a
//! changeset, but never on the activity rail, shown or not.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
};

use fe_buffer::{BufferId, HunkId, HunkStatus, ProposedChange, TransactionId, Version};
use fe_command::Source;
use fe_editor::{ChangesetError, Counts, FileEntry, RevertOutcome, Summary};
use fe_gpui::{EditorView, ProposalEvent};
use fe_ui::{
    Button, Icon, List, ListEvent, OwnedRows, ROW_HEIGHT, RowState, RowsOwner, file_icon_ref,
};
use gpui::{
    AnyElement, App, AppContext as _, Context, ElementId, Entity, EntityId, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, KeyContext, ParentElement as _, PromptButton,
    PromptLevel, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    WeakEntity, Window, div, prelude::FluentBuilder as _, px,
};
use kiln_l10n::{Text, text, tr, verbatim};

use crate::{
    Pane, Workbench,
    ai_changes_buffers::{Made, with_editors},
    lanes::LaneStore,
    workbench::toast::{self, Toast},
};
use fe_editor::Changeset;

#[cfg(test)]
#[path = "refactor_preview_view.rs"]
pub(crate) mod refactor_preview_view;
#[cfg(not(test))]
#[path = "refactor_preview_view.rs"]
mod refactor_preview_view;
pub(crate) use refactor_preview_view::OnApplied;

/// The key context the panel's element sets.
pub(crate) const KEY_CONTEXT: &str = "ai_changes";

/// The Send button's id.
const SEND_ID: &str = "ai-changes-send";

/// The command that shows the panel.
pub(crate) const SHOW: &str = "ai.show_changes";

/// The AI changes in the sidebar: never on the rail (see `dock_item!`);
/// focused when shown, for its keys.
pub(crate) const SIDEBAR: crate::dock::SidebarPanel = crate::dock::SidebarPanel {
    panel: crate::DockPanel::new("ai_changes"),
    name: verbatim!("AI Changes"),
    icon: Icon::FileDiff,
    show_command: SHOW,
    show_op: crate::dock::DockOp::ShowAiChanges,
    order: 75,
    always_on_rail: false,
    focus_on_show: true,
};

/// What an AI changes command asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AiChangesOp {
    AcceptAll,
    RejectAll,
    Revert,
    NextFile,
    PreviousFile,
}

/// A file of the changeset as the panel lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ListedFile {
    pub(crate) path: PathBuf,
    pub(crate) is_new: bool,
    pub(crate) counts: Counts,
    /// Lines the hunks add and remove.
    pub(crate) added: usize,
    pub(crate) removed: usize,
    /// What a preview's file operation does to it, if the row is one.
    pub(crate) operation: Option<String>,
}

/// A hunk of a listed file, for the request box: where it is, as 1-based
/// rows, and what it proposed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ListedHunk {
    pub(crate) path: PathBuf,
    pub(crate) rows: (u32, u32),
    pub(crate) status: HunkStatus,
    pub(crate) old_text: String,
    pub(crate) new_text: String,
}

/// What the workbench lists into the panel.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Listing {
    pub(crate) files: Vec<ListedFile>,
    pub(crate) summary: Summary,
    /// A language server's edit shown in place of a changeset.
    pub(crate) preview: Option<PreviewHead>,
}

/// A preview's header: its title, and the files and edits Apply makes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PreviewHead {
    pub(crate) title: String,
    pub(crate) files: usize,
    pub(crate) edits: usize,
    /// Whether its files can be kept or left out one by one.
    pub(crate) decidable: bool,
}

/// The workbench's active changeset and what it needs to reach buffers.
pub(crate) struct AiChanges {
    pub(crate) changeset: Changeset,
    /// The lane whose turn it is; `None` for a refactor preview's.
    pub(crate) lane: Option<fe_editor::lane::LaneId>,
    /// Which changeset this is, among those the workbench has shown.
    generation: u64,
    pub(crate) made: Made,
    /// Lines added and removed per file, as last read.
    lines: HashMap<PathBuf, (usize, usize)>,
    /// To the open editors' proposal events.
    editors: HashMap<EntityId, Subscription>,
    /// How many reopened files were last told of as not followed.
    told: usize,
    /// A file being read for a row that was clicked.
    opening: Option<Subscription>,
    /// The buffers of tabs showing new files still pending, by file: made
    /// to review them, not to keep. A decision closes them.
    previews: Vec<(PathBuf, BufferId)>,
    /// A language server's edit under review, shown in place of the
    /// changeset, which is then empty.
    refactor: Option<refactor_preview_view::Review>,
    /// Who takes the changeset back once another review replaces it, or
    /// the panel is cleared: its chat ([`Workbench::set_changeset_returning`]).
    pub(crate) returned: Option<Returned>,
    /// The chat that was showing when the turn's changeset was set: where
    /// Request changes goes, and nowhere else.
    pub(crate) chat: Option<fe_chat::ChatId>,
    /// What the user had under a hunk once it went stale, kept for after
    /// the hunk is rejected.
    stale: HashMap<(PathBuf, HunkId), String>,
}

/// Takes a changeset back when the panel lets it go, decisions, hunk memo
/// and checkpoint all as they stood.
pub(crate) type Returned = Box<dyn FnOnce(Changeset)>;

impl Drop for AiChanges {
    /// However the review is replaced or cleared, its changeset goes back
    /// to whoever asked for it.
    fn drop(&mut self) {
        if let Some(returned) = self.returned.take() {
            let empty = Changeset::new(String::new(), fe_buffer::Origin::User);
            returned(std::mem::replace(&mut self.changeset, empty));
        }
    }
}

impl AiChanges {
    pub(crate) fn new(changeset: Changeset) -> Self {
        static GENERATIONS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        Self {
            changeset,
            lane: None,
            generation: GENERATIONS.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            made: Made::default(),
            lines: HashMap::new(),
            editors: HashMap::new(),
            told: 0,
            opening: None,
            previews: Vec::new(),
            chat: None,
            stale: HashMap::new(),
            refactor: None,
            returned: None,
        }
    }

    /// Lets go of what showing it in the panel needs, as it leaves the
    /// panel to stay in its lane's work: its editors' events (the panel's
    /// turn follows them), a row being opened, and its new files' review
    /// tabs, already closed.
    pub(crate) fn set_aside(&mut self) {
        self.editors.clear();
        self.opening = None;
        self.previews.clear();
    }
}

pub(crate) struct AiChangesPanel {
    workbench: WeakEntity<Workbench>,
    focus: FocusHandle,
    root: Option<PathBuf>,
    listing: Listing,
    /// Moves on with each listing: the rows' ids carry it, so a press on a
    /// row and a release on the one that replaced it aren't a click.
    listed: u64,
    /// The rows: their selection, keys and scrolling.
    list: Entity<List<OwnedRows<Self>>>,
    /// The list's selection, read without the list.
    selection: Rc<dyn Fn() -> Option<usize>>,
    /// Redraws the panel as the list's selection moves: the selected
    /// file's hunks show under the rows.
    _selected: Subscription,
    /// The hunks of the listed files, for Comment and Send.
    hunks: Vec<ListedHunk>,
    /// The review the hunks and the request box belong to: its draft goes
    /// when another review replaces it.
    review: Option<u64>,
    /// The Request changes box: what the next message to the agent says.
    request: Entity<EditorView>,
}

impl AiChangesPanel {
    /// What it lists now.
    #[cfg(test)]
    pub(crate) fn listed(&self) -> &Listing {
        &self.listing
    }

    pub(crate) fn new(workbench: WeakEntity<Workbench>, cx: &mut Context<Self>) -> Self {
        let request = fe_chat_view::ChatView::composer_editor(cx);
        let rows = OwnedRows::new(cx.weak_entity()).confirm_on_click(true);
        let list = cx.new(|cx| List::new(rows, cx));
        let selected = cx.subscribe(&list, |_, _, event, cx| {
            if let ListEvent::Selected(_) = event {
                cx.notify();
            }
        });
        Self {
            workbench,
            focus: list.focus_handle(cx),
            root: None,
            listing: Listing::default(),
            listed: 0,
            selection: list.read(cx).selection(),
            list,
            _selected: selected,
            hunks: Vec::new(),
            review: None,
            request,
        }
    }

    /// Lists the hunks of the files, in step with [`Self::set_listing`].
    pub(crate) fn set_hunks(
        &mut self,
        hunks: Vec<ListedHunk>,
        review: Option<u64>,
        cx: &mut Context<Self>,
    ) {
        if self.review != review {
            self.review = review;
            set_request_text(&self.request, "", cx);
        }
        if self.hunks != hunks {
            self.hunks = hunks;
            cx.notify();
        }
    }

    /// The selected file's hunks.
    fn selected_hunks(&self) -> Vec<(usize, &ListedHunk)> {
        let Some(path) = self.selected_file().map(|file| file.path.as_path()) else {
            return Vec::new();
        };
        (self.hunks.iter())
            .enumerate()
            .filter(|(_, hunk)| hunk.path == path)
            .collect()
    }

    /// `path:rows`, as a comment and a quote name a hunk.
    fn hunk_name(&self, hunk: &ListedHunk) -> String {
        let (from, to) = hunk.rows;
        match from == to {
            true => format!("{}:{from}", self.display_path(&hunk.path)),
            false => format!("{}:{from}-{to}", self.display_path(&hunk.path)),
        }
    }

    /// Hunk `ix`'s Comment: its `path:rows` on a line of its own in the
    /// request box, ready for the comment, which takes focus.
    pub(crate) fn comment_on(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(hunk) = self.hunks.get(ix) else {
            return;
        };
        let line = format!("{}: ", self.hunk_name(hunk));
        let text = self.request_text(cx);
        let separator = if text.is_empty() || text.ends_with('\n') {
            ""
        } else {
            "\n"
        };
        set_request_text(&self.request, &format!("{text}{separator}{line}"), cx);
        window.focus(&self.request.focus_handle(cx), cx);
    }

    /// What the box holds.
    pub(crate) fn request_text(&self, cx: &App) -> String {
        self.request.read(cx).model().text().to_string()
    }

    /// What Send sends: the request, then the hunks the user rejected,
    /// quoted. Empty with nothing typed.
    pub(crate) fn request_message(&self, cx: &App) -> String {
        let request = self.request_text(cx).trim().to_owned();
        if request.is_empty() {
            return request;
        }
        let rejected: Vec<String> = (self.hunks.iter())
            .filter(|hunk| matches!(hunk.status, HunkStatus::Rejected | HunkStatus::Stale))
            .map(|hunk| {
                let name = self.hunk_name(hunk);
                let quote = |sign: &str, text: &str| {
                    text.lines()
                        .map(|line| [sign, line, "\n"].concat())
                        .collect::<String>()
                };
                [
                    name.as_str(),
                    "\n```diff\n",
                    &quote("-", &hunk.old_text),
                    &quote("+", &hunk.new_text),
                    "```",
                ]
                .concat()
            })
            .collect();
        if rejected.is_empty() {
            return request;
        }
        let heading = tr!("workbench-changes-request-rejected");
        [
            request.as_str(),
            "\n\n",
            heading.to_string().as_str(),
            "\n\n",
            rejected.join("\n\n").as_str(),
        ]
        .concat()
    }

    /// Send: the request goes to the chat as its next message or prompt,
    /// and the box empties once it has.
    pub(crate) fn send_request(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let message = self.request_message(cx);
        if message.is_empty() {
            return;
        }
        let (request, review) = (self.request.clone(), self.review);
        self.with_workbench(window, cx, move |workbench, window, cx| {
            // Still the review it was written for.
            let now = workbench.ai_changes.as_ref().map(|state| state.generation);
            if now != review {
                return;
            }
            if workbench.send_chat_instruction(&message, window, cx) {
                set_request_text(&request, "", cx);
            }
        });
    }

    /// Lists `listing`, with paths relative to `root`, keeping the selected
    /// file selected if it's still listed.
    pub(crate) fn set_listing(
        &mut self,
        root: Option<PathBuf>,
        listing: Listing,
        cx: &mut Context<Self>,
    ) {
        if self.listing == listing && self.root == root {
            return;
        }
        let was = self.list.read(cx).selected();
        let path = was.and_then(|ix| Some(self.listing.files.get(ix)?.path.clone()));
        let selected = path
            .and_then(|path| listing.files.iter().position(|file| file.path == path))
            .or_else(|| (was.is_some() && !listing.files.is_empty()).then_some(0));
        self.root = root;
        self.listing = listing;
        self.listed += 1;
        // A message shows in place of the rows.
        let count = match self.message() {
            Some(_) => 0,
            None => self.listing.files.len(),
        };
        let id = SharedString::from(format!("{}{}", verbatim!("ai-changes-"), self.listed));
        let listed = self.listed;
        self.list.update(cx, |list, cx| {
            list.delegate_mut().set_rows(count, id, listed);
            list.rows_changed(cx);
            list.keep_selected(selected, cx);
        });
        cx.notify();
    }

    /// The selected file, if any.
    fn selected_file(&self) -> Option<&ListedFile> {
        self.listing.files.get((self.selection)()?)
    }

    /// Selects the next or previous file, wrapping; with none selected, the
    /// first or the last.
    pub(crate) fn select_file(&mut self, forward: bool, cx: &mut Context<Self>) {
        let by = if forward { 1 } else { -1 };
        self.list
            .update(cx, |list, cx| list.select_by(by, true, cx));
    }

    /// Opens file `ix`.
    fn open(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(file) = self.listing.files.get(ix) else {
            return;
        };
        let path = file.path.clone();
        // The workbench lists into this panel as it opens the file.
        let workbench = self.workbench.clone();
        window.defer(cx, move |window, cx| {
            (workbench.update(cx, |workbench, cx| workbench.open_ai_file(path, window, cx))).ok();
        });
    }

    fn key_context(&self) -> KeyContext {
        let mut context = KeyContext::default();
        context.add(KEY_CONTEXT);
        context
    }

    /// `path` as a file row shows it: from the root, if it's under it.
    fn display_path(&self, path: &Path) -> String {
        let relative = (self.root.as_deref()).and_then(|root| path.strip_prefix(root).ok());
        relative.unwrap_or(path).display().to_string()
    }

    /// What shows in place of the rows, if anything.
    fn message(&self) -> Option<String> {
        // A preview's rows stay, decided or not: Apply still makes what's
        // kept, its file operations too.
        if self.listing.preview.is_some() {
            return None;
        }
        let counts = &self.listing.summary.counts;
        (self.listing.files.is_empty()
            || (counts.pending == 0 && counts.accepted == 0 && counts.stale == 0))
            .then(|| tr!("workbench-chat-changes-none").to_string())
    }

    fn header(&self) -> String {
        if let Some(head) = &self.listing.preview {
            return tr!(
                "workbench-chat-changes-preview-header",
                title = head.title.as_str(),
                files = head.files,
                edits = head.edits,
            )
            .to_string();
        }
        let summary = &self.listing.summary;
        tr!(
            "workbench-chat-changes-header",
            files = summary.files,
            hunks = summary.counts.pending,
        )
        .to_string()
    }

    fn row_counts(counts: &Counts) -> String {
        let parts: Vec<String> = [
            ("workbench-chat-changes-count-pending", counts.pending),
            ("workbench-chat-changes-count-accepted", counts.accepted),
            ("workbench-chat-changes-count-rejected", counts.rejected),
            ("workbench-chat-changes-count-stale", counts.stale),
        ]
        .into_iter()
        .filter(|(_, n)| *n > 0)
        .map(|(key, n)| tr!(key, count = n).to_string())
        .collect();
        parts.join(", ")
    }

    fn header_buttons(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let can_revert = self.listing.summary.counts.accepted > 0;
        let button = |id: &'static str, label: Text, command: &'static str, on: bool| {
            div().flex_none().debug_selector(move || id.into()).child(
                Button::new(id, label)
                    .small()
                    .disabled(!on)
                    .on_click(move |_, window, cx| {
                        crate::pane_toolbar::dispatch(command, Source::Mouse, window, cx)
                    }),
            )
        };
        let _ = cx;
        let row = div().flex_none().flex().flex_wrap().items_center().gap_1();
        if self.listing.preview.is_some() {
            // Buttons, not commands: the preview's are its own.
            let button = |id: &'static str, label: Text, apply: bool| {
                let workbench = self.workbench.clone();
                div().flex_none().debug_selector(move || id.into()).child(
                    Button::new(id, label)
                        .small()
                        .on_click(move |_, window, cx| {
                            (workbench.update(cx, |workbench, cx| match apply {
                                true => workbench.apply_refactor_preview(window, cx),
                                false => workbench.cancel_refactor_preview(window, cx),
                            }))
                            .ok();
                        }),
                )
            };
            return row
                .child(button(
                    "ai-changes-apply",
                    text!("workbench-chat-changes-apply"),
                    true,
                ))
                .child(button(
                    "ai-changes-cancel",
                    text!("workbench-chat-changes-cancel"),
                    false,
                ));
        }
        row.child(button(
            "ai-changes-accept-all",
            text!("workbench-chat-changes-accept-all"),
            "ai.changes_accept_all",
            true,
        ))
        .child(button(
            "ai-changes-reject-all",
            text!("workbench-chat-changes-reject-all"),
            "ai.changes_reject_all",
            true,
        ))
        .child(button(
            "ai-changes-revert",
            text!("workbench-chat-changes-revert-turn"),
            "ai.changes_revert",
            can_revert,
        ))
    }
}

impl RowsOwner for AiChangesPanel {
    fn render_list_row(
        &mut self,
        ix: usize,
        state: RowState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ui = fe_ui::ui_theme(cx);
        let selected_bg = if self.focus.contains_focused(window, cx) {
            ui.row_selected
        } else {
            ui.row_selected_inactive
        };
        Some(ix)
            .and_then(|ix| {
                let file = self.listing.files.get(ix)?;
                let shown = self.display_path(&file.path);
                let name = file.path.file_name().unwrap_or_default().to_string_lossy();
                let icon = file_icon_ref(&name);
                let path = icon.path();
                let icon = div()
                    .size(px(14.))
                    .flex_none()
                    .debug_selector(|| format!("ai-changes-icon:{name}:{path}"))
                    .child(icon.element(px(14.), ui.icon));
                let decided = |counts: &Counts| counts.pending == 0 && counts.stale == 0;
                let can_decide = !decided(&file.counts);
                // A whole-only preview's files, and its operations, are
                // decided with it.
                let whole = (self.listing.preview.as_ref()).is_some_and(|head| !head.decidable)
                    || file.operation.is_some();
                let buttons = [
                    ("accept", text!("workbench-chat-changes-accept"), true),
                    ("reject", text!("workbench-chat-changes-reject"), false),
                ]
                .into_iter()
                .map(|(what, label, accept)| {
                    let selector = format!("ai-changes-{what}-{shown}");
                    let id = SharedString::from(selector.clone());
                    let workbench = self.workbench.clone();
                    let path = file.path.clone();
                    div().flex_none().debug_selector(move || selector).child(
                        Button::new(id, label)
                            .small()
                            .disabled(!can_decide && what == "accept")
                            .on_click(move |_, window, cx| {
                                cx.stop_propagation();
                                (workbench.update(cx, |workbench, cx| {
                                    workbench.decide_ai_file(&path, accept, window, cx)
                                }))
                                .ok();
                            }),
                    )
                })
                .filter(|_| !whole);
                let detail = match &file.operation {
                    Some(operation) => operation.clone(),
                    None => format!(
                        "+{} -{}  {}",
                        file.added,
                        file.removed,
                        Self::row_counts(&file.counts)
                    ),
                };
                // A path a preview both edits and renames has two rows.
                let row = match file.operation {
                    Some(_) => format!("ai-changes-operation-{ix}-{shown}"),
                    None => format!("ai-changes-row-{shown}"),
                };
                Some(
                    div()
                        .id(ElementId::Name(row.clone().into()))
                        .debug_selector(move || row)
                        .h(ROW_HEIGHT * 2.)
                        .w_full()
                        .px_3()
                        .flex()
                        .flex_col()
                        .justify_center()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .when(state.selected, |row| row.bg(selected_bg))
                        .hover(move |row| row.bg(ui.row_hover))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(icon)
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .child(shown.clone()),
                                )
                                .children(buttons),
                        )
                        .child(
                            div()
                                .pl(px(22.))
                                .overflow_hidden()
                                .text_ellipsis()
                                .text_color(ui.muted_text)
                                .child(detail),
                        )
                        .into_any_element(),
                )
            })
            .unwrap_or_else(|| div().into_any_element())
    }

    /// Opens file `ix`, if the listing it was confirmed in is still shown.
    fn list_row_confirmed(
        &mut self,
        ix: usize,
        listed: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if listed == self.listed {
            self.open(ix, window, cx);
        }
    }
}

impl AiChangesPanel {
    /// The selected file's hunks, each with a Comment, and under them the
    /// Request changes box and its Send.
    fn render_request(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let ui = fe_ui::ui_theme(cx);
        let hunks: Vec<AnyElement> = (self.selected_hunks().into_iter())
            .map(|(ix, hunk)| {
                let id = ["ai-changes-comment-", self.hunk_name(hunk).as_str()].concat();
                let detail = format!(
                    "{}  +{} -{}",
                    self.hunk_name(hunk),
                    lines(&hunk.new_text),
                    lines(&hunk.old_text)
                );
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .text_color(ui.muted_text)
                            .child(detail),
                    )
                    .child(
                        div()
                            .flex_none()
                            .debug_selector({
                                let id = id.clone();
                                move || id
                            })
                            .child(
                                Button::new(
                                    SharedString::from(id),
                                    text!("workbench-changes-request-comment"),
                                )
                                .small()
                                .on_click(cx.listener(
                                    move |panel, _, window, cx| panel.comment_on(ix, window, cx),
                                )),
                            ),
                    )
                    .into_any_element()
            })
            .collect();
        div()
            .flex_none()
            .px_3()
            .py_2()
            .flex()
            .flex_col()
            .gap_1()
            .border_t_1()
            .border_color(ui.border)
            // Bounded, so the box and Send stay in reach.
            .child(
                div()
                    .id("ai-changes-hunks")
                    .max_h(px(96.))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .children(hunks),
            )
            .child(
                div()
                    .debug_selector(|| "ai-changes-request".into())
                    .h(px(72.))
                    .border_1()
                    .border_color(ui.border)
                    .rounded_md()
                    .overflow_hidden()
                    .child(self.request.clone()),
            )
            .child(
                div().flex_none().debug_selector(|| SEND_ID.into()).child(
                    Button::new(SEND_ID, text!("workbench-changes-request-send"))
                        .small()
                        .on_click(
                            cx.listener(|panel, _, window, cx| panel.send_request(window, cx)),
                        ),
                ),
            )
    }

    /// Has the workbench run `f` once this command's update of the panel
    /// is over: what it does lists into the panel again.
    fn with_workbench(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Workbench, &mut Window, &mut Context<Workbench>) + 'static,
    ) {
        let workbench = self.workbench.clone();
        window.defer(cx, move |window, cx| {
            (workbench.update(cx, |workbench, cx| f(workbench, window, cx))).ok();
        });
    }

    /// The preview's Apply or Cancel button, while a preview shows.
    fn finish_preview(&mut self, apply: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.listing.preview.is_none() {
            return;
        }
        self.with_workbench(window, cx, move |workbench, window, cx| match apply {
            true => workbench.apply_refactor_preview(window, cx),
            false => workbench.cancel_refactor_preview(window, cx),
        });
    }

    /// The selected file row's Accept or Reject button, where the row has
    /// them: not a whole-only preview's, nor a file operation's; Accept
    /// only while something's left to decide.
    fn decide_selected(&mut self, accept: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(file) = self.selected_file() else {
            return;
        };
        let whole = (self.listing.preview.as_ref()).is_some_and(|head| !head.decidable)
            || file.operation.is_some();
        let decided = file.counts.pending == 0 && file.counts.stale == 0;
        if whole || (accept && decided) {
            return;
        }
        let path = file.path.clone();
        self.with_workbench(window, cx, move |workbench, window, cx| {
            workbench.decide_ai_file(&path, accept, window, cx)
        });
    }
}

impl Workbench {
    /// Shows `changeset` in the AI Changes panel, as a chat turn's
    /// proposals are shown: for the tests outside the crate
    /// (`tests/a11y_reach_panels.rs`), which have no turn to make one.
    #[doc(hidden)]
    pub fn show_ai_changeset(
        &mut self,
        changeset: Changeset,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_changeset(changeset, window, cx);
    }

    /// Previews `edits`, asked for in `source`, in the AI Changes panel
    /// under `title`, as a refactor's are previewed, applying nothing more
    /// once applied: for the tests outside the crate, which have no
    /// language server to ask for one.
    #[doc(hidden)]
    pub fn preview_file_edits(
        &mut self,
        title: &str,
        source: BufferId,
        edits: Vec<fe_lsp::FileEdits>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let on_applied: OnApplied = Box::new(|_, _, _, _| {});
        self.preview_or_apply(title, source, edits, on_applied, window, cx)
    }
}

/// The header's and the selected row's buttons, by keyboard (A11Y-16b).
#[kiln::command(context = "ai_changes")]
impl AiChangesPanel {
    /// AI Changes: Apply Preview
    ///
    /// Makes the refactor preview's kept edits, as its Apply button does.
    #[command(id = "ai_changes.apply_preview")]
    fn apply_preview(&mut self, cx: &mut kiln::Cx<Self>) {
        self.finish_preview(true, cx.window, cx.cx);
    }

    /// AI Changes: Cancel Preview
    ///
    /// Drops the refactor preview, as its Cancel button does.
    #[command(id = "ai_changes.cancel_preview")]
    fn cancel_preview(&mut self, cx: &mut kiln::Cx<Self>) {
        self.finish_preview(false, cx.window, cx.cx);
    }

    /// AI Changes: Accept Selected File
    ///
    /// Accepts every pending hunk of the selected file, as its Accept
    /// button does.
    #[command(id = "ai_changes.accept_file")]
    fn accept_file(&mut self, cx: &mut kiln::Cx<Self>) {
        self.decide_selected(true, cx.window, cx.cx);
    }

    /// AI Changes: Reject Selected File
    ///
    /// Rejects every pending hunk of the selected file, as its Reject
    /// button does.
    #[command(id = "ai_changes.reject_file")]
    fn reject_file(&mut self, cx: &mut kiln::Cx<Self>) {
        self.decide_selected(false, cx.window, cx.cx);
    }
}

impl Focusable for AiChangesPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for AiChangesPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = fe_ui::ui_theme(cx);
        let message = self.message();
        let request_shown = self.listing.preview.is_none() && !self.listing.files.is_empty();
        <Self as kiln::ViewCommands>::attach(div(), cx)
            .key_context(self.key_context())
            .debug_selector(|| "sidebar-panel".into())
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .border_l_1()
            .border_color(ui.border)
            .bg(ui.panel_background)
            .text_color(ui.text)
            .text_size(px(12.))
            .child(
                div()
                    .flex_none()
                    .px_3()
                    .py_2()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().text_color(ui.muted_text).child(self.header()))
                    .child(self.header_buttons(cx)),
            )
            .when_some(message, |panel, message| {
                panel.child(
                    div()
                        .flex_none()
                        .px_3()
                        .py_2()
                        .text_color(ui.muted_text)
                        .child(message),
                )
            })
            .child(div().flex_1().min_h_0().child(self.list.clone()))
            .when(request_shown, |panel| panel.child(self.render_request(cx)))
    }
}

/// Replaces the request box's text with `text`, the caret after it.
fn set_request_text(request: &Entity<EditorView>, text: &str, cx: &mut App) {
    request.update(cx, |editor, cx| {
        let len = editor.model().text().len();
        let mut buffer = editor.model_mut().buffer_mut();
        buffer.with_transaction_aside(|buffer| {
            buffer.edit([(0..len, text)], fe_buffer::Origin::User)
        });
        drop(buffer);
        editor.model_mut().set_cursor(text.len());
        cx.notify();
    });
}

/// How many lines `text` has.
fn lines(text: &str) -> usize {
    text.lines().count()
}

impl Workbench {
    /// Shows `changeset`, a turn's proposals, in the AI Changes panel, made
    /// and shown now, in place of any before it: lane 1's newest turn. The
    /// old changeset's proposals stay on their editors, whatever was
    /// pending, and the old turn in lane 1's work while any is.
    pub(crate) fn set_changeset(
        &mut self,
        changeset: Changeset,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_changeset_returning(changeset, None, None, window, cx);
    }

    /// [`Workbench::set_changeset`] for `chat`'s turn: its feedback goes to
    /// that chat only.
    pub(crate) fn set_changeset_for(
        &mut self,
        changeset: Changeset,
        chat: fe_chat::ChatId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_changeset_returning(changeset, None, Some(chat), window, cx);
    }

    /// [`Workbench::set_changeset`], and once another review replaces it or
    /// the panel is cleared, `returned` takes the changeset back as it then
    /// stands: how the API chat keeps its turns' decisions and hunk memos.
    /// A turn kept in lane 1's work goes back when that work lets it go.
    pub(crate) fn set_changeset_returning(
        &mut self,
        changeset: Changeset,
        returned: Option<Returned>,
        owner: Option<fe_chat::ChatId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        LaneStore::set_changeset_for(
            self,
            crate::lanes::chat_lane(),
            changeset,
            returned,
            owner,
            window,
            cx,
        );
    }

    /// Sends `message` as the chat's next message, or the Claude Agent
    /// chat's next prompt; whether the chat took it. The chat's own draft
    /// stays in its composer.
    pub(crate) fn send_chat_instruction(
        &mut self,
        message: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(chat) = self.dock().read(cx).chat().cloned() else {
            return false;
        };
        // Only the chat the turn came from: another chat, or the other
        // agent's, is not where this review's feedback belongs.
        let Some(state) = self.ai_changes.as_ref() else {
            return false;
        };
        let owned = match state.lane {
            Some(lane) if lane != crate::lanes::chat_lane() => chat.read(cx).owns_lane(lane, cx),
            _ => state.chat == Some(chat.read(cx).conversation_id(cx)),
        };
        if !owned {
            return false;
        }
        chat.update(cx, |chat, cx| chat.send_instruction(message, window, cx))
    }

    /// The panel, made and registered in the dock the first time.
    pub(crate) fn ai_changes_panel(&mut self, cx: &mut Context<Self>) -> Entity<AiChangesPanel> {
        if let Some(panel) = self.dock().read(cx).ai_changes().cloned() {
            return panel;
        }
        let workbench = cx.weak_entity();
        let panel = cx.new(|cx| AiChangesPanel::new(workbench, cx));
        self.dock()
            .clone()
            .update(cx, |dock, cx| dock.set_ai_changes(panel.clone(), cx));
        panel
    }

    /// Makes every view of a new-file preview's buffer read-only: its first
    /// tab, a split of it and a peer in another pane alike, so no edit of
    /// the review copy is lost to a decision or a new turn.
    pub(crate) fn protect_ai_previews(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.ai_changes.as_ref() else {
            return;
        };
        let previews: HashSet<BufferId> = state.previews.iter().map(|(_, id)| *id).collect();
        if previews.is_empty() {
            return;
        }
        for editor in self.ai_editors(cx) {
            if previews.contains(&editor.read(cx).model().buffer().id()) {
                editor.update(cx, |editor, cx| editor.set_read_only(true, cx));
            }
        }
    }

    /// The open editors of files: tabs', and diff views' working sides
    /// ([`Workbench::file_editors`]).
    fn ai_editors(&self, cx: &App) -> Vec<Entity<EditorView>> {
        self.file_editors(cx)
    }

    /// Lists the changeset into the panel again, and follows the proposal
    /// events of the open editors, then counts the lanes again
    /// ([`Workbench::sync_lanes`]).
    pub(crate) fn sync_ai_changes(&mut self, cx: &mut Context<Self>) {
        self.list_ai_changes(cx);
        self.sync_lanes(cx);
    }

    /// Lists the changeset into the panel again, and follows the proposal
    /// events of the open editors. Each editor showing a file of the
    /// changeset gets its proposal, and a file reopened after its tab was
    /// closed is followed to its new buffer.
    pub(crate) fn list_ai_changes(&mut self, cx: &mut Context<Self>) {
        if self.reviewing() {
            return self.sync_refactor_preview(cx);
        }
        self.protect_ai_previews(cx);
        let panel = self.ai_changes_panel(cx);
        let root = self.root.clone();
        let editors = self.ai_editors(cx);
        let Some(state) = self.ai_changes.as_mut() else {
            panel.update(cx, |panel, cx| {
                panel.set_hunks(Vec::new(), None, cx);
                panel.set_listing(root, Listing::default(), cx)
            });
            return;
        };
        let generation = state.generation;
        let live: HashSet<EntityId> = editors.iter().map(Entity::entity_id).collect();
        state.editors.retain(|id, _| live.contains(id));
        for editor in &editors {
            state.editors.entry(editor.entity_id()).or_insert_with(|| {
                cx.subscribe(editor, |workbench, editor, event: &ProposalEvent, cx| {
                    // The accept is filed under the checkpoint before
                    // anything is armed again.
                    match event {
                        ProposalEvent::Accepted { hunk, transaction } => {
                            workbench.adopt_ai_accept(&editor, *hunk, Some(*transaction), cx)
                        }
                        ProposalEvent::AcceptedNoChange { hunk } => {
                            workbench.adopt_ai_accept(&editor, *hunk, None, cx)
                        }
                        ProposalEvent::Rejected { .. } => {}
                    }
                    workbench.sync_ai_changes(cx)
                })
            });
        }
        // Each editor with the file it shows, if it has one: tabs without a
        // path stay in step with the editors.
        let shown: Vec<Option<(PathBuf, BufferId)>> = (editors.iter())
            .map(|editor| {
                let model = editor.read(cx).model();
                Some((model.path()?.to_owned(), model.buffer().id()))
            })
            .collect();
        let listing = with_editors(&editors, &mut state.made, cx, |set| {
            let mut conflicts = Vec::new();
            for (path, id) in shown.iter().flatten() {
                let Some((held, _)) = state.changeset.proposal(path) else {
                    // An accepted new file reopened after its tab closed.
                    state.changeset.rebind_new(set, path, *id).ok();
                    continue;
                };
                if held != *id
                    && fe_editor::BufferSet::buffer_mut(set, held).is_none()
                    && let Err(error) =
                        crate::lanes::follow_turn_file(&mut state.changeset, set, path, *id)
                {
                    conflicts.push(error);
                }
            }
            state.changeset.observe(set);
            let entries: Vec<FileEntry> = state.changeset.files(set);
            for entry in &entries {
                state.changeset.arm(set, &entry.path);
            }
            let summary = state.changeset.summary(set);
            let mut listed_hunks = Vec::new();
            let files = entries
                .into_iter()
                .map(|entry| {
                    let read = state.changeset.proposal(&entry.path).and_then(
                        |(buffer, proposal): (BufferId, Rc<RefCell<ProposedChange>>)| {
                            let buffer = fe_editor::BufferSet::buffer_mut(set, buffer)?;
                            let hunks = proposal.borrow().hunks(buffer.current());
                            let text = buffer.current().text();
                            listed_hunks.extend(hunks.iter().map(|hunk| {
                                let row = |offset: usize| text.offset_to_point(offset).row + 1;
                                let last = hunk.range.end.saturating_sub(1).max(hunk.range.start);
                                ListedHunk {
                                    path: entry.path.clone(),
                                    rows: (row(hunk.range.start), row(last)),
                                    status: hunk.status,
                                    // A stale hunk's old text is gone: what the
                                    // user has there now is what is sent, kept
                                    // after the hunk is rejected.
                                    old_text: {
                                        let key = (entry.path.clone(), hunk.id);
                                        // Once stale, always read from the buffer:
                                        // editing the region again, after the
                                        // hunk is rejected too, changes it.
                                        if hunk.status == HunkStatus::Stale
                                            || state.stale.contains_key(&key)
                                        {
                                            let now = text.to_string();
                                            let now = now.get(hunk.range.clone());
                                            let now = now.unwrap_or_default().to_owned();
                                            state.stale.insert(key, now.clone());
                                            now
                                        } else {
                                            hunk.old_text.to_string()
                                        }
                                    },
                                    new_text: hunk.new_text.to_string(),
                                }
                            }));
                            Some((
                                hunks
                                    .iter()
                                    .map(|hunk| lines(&hunk.new_text))
                                    .sum::<usize>(),
                                hunks
                                    .iter()
                                    .map(|hunk| lines(&hunk.old_text))
                                    .sum::<usize>(),
                            ))
                        },
                    );
                    let whole = |text: &str, new: bool| {
                        let status = match (entry.counts.rejected, entry.counts.accepted) {
                            (1.., _) => HunkStatus::Rejected,
                            (_, 1..) => HunkStatus::Accepted,
                            _ => HunkStatus::Pending,
                        };
                        let (old_text, new_text) = match new {
                            true => (String::new(), text.to_owned()),
                            false => (text.to_owned(), String::new()),
                        };
                        ListedHunk {
                            path: entry.path.clone(),
                            rows: (1, lines(text).max(1) as u32),
                            status,
                            old_text,
                            new_text,
                        }
                    };
                    let read = read.or_else(|| {
                        let text = state.changeset.new_file_text(&entry.path)?;
                        listed_hunks.push(whole(text, true));
                        Some((lines(text), 0))
                    });
                    let read = read.or_else(|| {
                        let text = state.changeset.deleted_file_text(&entry.path)?;
                        listed_hunks.push(whole(text, false));
                        Some((0, lines(text)))
                    });
                    if let Some(read) = read {
                        state.lines.insert(entry.path.clone(), read);
                    }
                    let (added, removed) = state.lines.get(&entry.path).copied().unwrap_or((0, 0));
                    ListedFile {
                        path: entry.path,
                        is_new: entry.is_new,
                        counts: entry.counts,
                        added,
                        removed,
                        operation: None,
                    }
                })
                .collect();
            let listing = Listing {
                files,
                summary,
                preview: None,
            };
            (listing, conflicts, listed_hunks)
        });
        let (listing, conflicts, listed_hunks) = listing;
        let attach: Vec<(Entity<EditorView>, Rc<RefCell<ProposedChange>>)> = (editors.iter())
            .zip(&shown)
            .filter_map(|(editor, shown)| {
                let (path, id) = shown.as_ref()?;
                let (held, proposal) = state.changeset.proposal(path)?;
                let shown = editor.read(cx).proposals();
                let missing = !shown.iter().any(|shown| Rc::ptr_eq(shown, &proposal));
                (held == *id && missing).then(|| (editor.clone(), proposal))
            })
            .collect();
        panel.update(cx, |panel, cx| {
            panel.set_hunks(listed_hunks, Some(generation), cx);
            panel.set_listing(root, listing, cx)
        });
        // A reopened file whose text is not the one the turn proposed to is
        // not followed: it keeps no proposal, and says so once per sync.
        if !conflicts.is_empty() && state.told != conflicts.len() {
            state.told = conflicts.len();
            Self::ai_conflicts(conflicts, cx);
        }
        for (editor, proposal) in attach {
            editor.update(cx, |editor, cx| {
                let mut proposals = editor.proposals().to_vec();
                proposals.push(proposal);
                editor.set_proposals(proposals, cx);
            });
        }
    }

    /// Files the accept `editor` made under the changeset's checkpoint, so
    /// Revert Turn covers it.
    fn adopt_ai_accept(
        &mut self,
        editor: &Entity<EditorView>,
        hunk: HunkId,
        transaction: Option<TransactionId>,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = editor.read(cx).model().path().map(Path::to_owned) else {
            return;
        };
        let editors = self.ai_editors(cx);
        let Some(state) = self.ai_changes.as_mut() else {
            return;
        };
        with_editors(&editors, &mut state.made, cx, |set| {
            state.changeset.adopt_accept(set, &path, hunk, transaction)
        });
    }

    /// Opens the buffers made for new files in the active pane, closes the
    /// tabs of those removed, and has every editor drawn again after a
    /// decision changed their text or proposals.
    fn land_ai_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let editors = self.ai_editors(cx);
        let (made, mut removed): (Vec<_>, Vec<_>) = match self.ai_changes.as_mut() {
            Some(state) => (
                std::mem::take(&mut state.made.buffers),
                std::mem::take(&mut state.made.removed),
            ),
            None => return,
        };
        if let Some(state) = self.ai_changes.as_mut() {
            // Previews of files no longer pending go: a file accepted gets
            // its own tab, one rejected has none.
            let pending: Vec<PathBuf> = with_editors(&editors, &mut state.made, cx, |set| {
                (state.changeset.files(set).into_iter())
                    .filter(|entry| entry.is_new && entry.counts.pending > 0)
                    .map(|entry| entry.path)
                    .collect()
            });
            state.previews.retain(|(path, buffer)| {
                let keep = pending.contains(path);
                if !keep {
                    removed.push(*buffer);
                }
                keep
            });
        }
        let pane = self.pane().clone();
        for (path, buffer) in made {
            pane.update(cx, |pane, cx| {
                pane.add(fe_editor::EditorModel::new(buffer, Some(path)), cx)
            });
        }
        if !removed.is_empty() {
            for pane in self
                .pane_group(cx)
                .panes()
                .into_iter()
                .cloned()
                .collect::<Vec<_>>()
            {
                pane.update(cx, |pane, cx| pane.discard_buffers(&removed, window, cx));
            }
        }
        for editor in self.ai_editors(cx) {
            editor.update(cx, |_, cx| cx.notify());
        }
        cx.refresh_windows();
        self.sync_problems(cx);
        self.sync_ai_changes(cx);
    }

    /// Tells of the files `errors` name, in a toast.
    fn ai_conflicts(errors: impl IntoIterator<Item = ChangesetError>, cx: &mut App) {
        let errors: Vec<String> = errors.into_iter().map(|error| error.to_string()).collect();
        if !errors.is_empty() {
            toast::show(cx, Toast::info(errors.join("\n")));
        }
    }

    /// Accepts or rejects every pending hunk of `path`.
    pub(crate) fn decide_ai_file(
        &mut self,
        path: &Path,
        accept: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.reviewing() {
            return self.decide_refactor_file(path, accept, cx);
        }
        if accept && let Some(state) = &self.ai_changes {
            let proposals = state.changeset.proposal(path).into_iter().collect();
            self.open_lane_tabs_to_accept(proposals, cx);
        }
        let editors = self.ai_editors(cx);
        let Some(state) = self.ai_changes.as_mut() else {
            return;
        };
        let result = with_editors(&editors, &mut state.made, cx, |set| match accept {
            true => state.changeset.accept_file(set, path).map(drop),
            false => state.changeset.reject_file(set, path),
        });
        Self::ai_conflicts(result.err(), cx);
        self.land_ai_changes(window, cx);
    }

    /// Does an AI changes command's op.
    pub(crate) fn run_ai_changes_op(
        &mut self,
        op: AiChangesOp,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match op {
            AiChangesOp::NextFile | AiChangesOp::PreviousFile => {
                let forward = op == AiChangesOp::NextFile;
                let panel = self.ai_changes_panel(cx);
                panel.update(cx, |panel, cx| panel.select_file(forward, cx));
            }
            AiChangesOp::AcceptAll | AiChangesOp::RejectAll if self.reviewing() => {
                self.decide_refactor_all(op == AiChangesOp::AcceptAll, cx)
            }
            AiChangesOp::AcceptAll | AiChangesOp::RejectAll => {
                if op == AiChangesOp::AcceptAll
                    && let Some(state) = &self.ai_changes
                {
                    let proposals = (state.changeset.proposals())
                        .map(|(_, buffer, proposal)| (buffer, proposal.clone()))
                        .collect();
                    self.open_lane_tabs_to_accept(proposals, cx);
                }
                let editors = self.ai_editors(cx);
                let Some(state) = self.ai_changes.as_mut() else {
                    return;
                };
                let errors = with_editors(&editors, &mut state.made, cx, |set| match op {
                    AiChangesOp::AcceptAll => (state.changeset.accept_all(set).into_iter())
                        .filter_map(|(_, result)| result.err())
                        .collect::<Vec<_>>(),
                    _ => (state.changeset.reject_all(set).into_iter())
                        .filter_map(|(_, result)| result.err())
                        .collect(),
                });
                Self::ai_conflicts(errors, cx);
                self.land_ai_changes(window, cx);
            }
            AiChangesOp::Revert => self.revert_ai_turn(Vec::new(), window, cx),
        }
    }

    /// Reverts what the turn accepted. A file edited since is restored only
    /// after asking, naming the files; the answer holds for those files of
    /// this changeset and no others, as their buffers were when asked, so a
    /// turn that replaced it meanwhile, or a file edited or reopened since
    /// the question, asks again.
    fn revert_ai_turn(
        &mut self,
        confirmed: Vec<(PathBuf, Option<(BufferId, Version)>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // What a revert edits has a tab first, as an accept's has.
        let editors = self.ai_editors(cx);
        let accepted: Vec<BufferId> = match self.ai_changes.as_mut() {
            Some(state) => with_editors(&editors, &mut state.made, cx, |set| {
                (state.changeset.files(set).into_iter())
                    .filter(|entry| entry.counts.accepted > 0)
                    .filter_map(|entry| Some(state.changeset.proposal(&entry.path)?.0))
                    .collect()
            }),
            None => return,
        };
        self.open_lane_tabs(accepted, cx);
        let editors = self.ai_editors(cx);
        let Some(state) = self.ai_changes.as_mut() else {
            return;
        };
        let generation = state.generation;
        let outcomes = with_editors(&editors, &mut state.made, cx, |set| {
            let accepted = state.changeset.summary(set).counts.accepted;
            (accepted > 0).then(|| state.changeset.revert(set))
        });
        self.land_ai_changes(window, cx);
        let edited: Vec<PathBuf> = outcomes
            .into_iter()
            .flatten()
            .filter_map(|outcome| match outcome {
                RevertOutcome::NeedsConfirm { path } => Some(path),
                _ => None,
            })
            .collect();
        if edited.is_empty() {
            return;
        }
        let marks = self.buffer_marks(&edited, cx);
        if marks.iter().all(|mark| confirmed.contains(mark)) {
            if let Some(state) = self.ai_changes.as_mut() {
                with_editors(&editors, &mut state.made, cx, |set| {
                    state.changeset.revert_forced(set)
                });
            }
            return self.land_ai_changes(window, cx);
        }
        let root = self.root.clone();
        let names: Vec<String> = (edited.iter())
            .map(|path| {
                let relative = root
                    .as_deref()
                    .and_then(|root| path.strip_prefix(root).ok());
                relative.unwrap_or(path).display().to_string()
            })
            .collect();
        let detail = tr!(
            "workbench-chat-changes-revert-detail",
            files = names.join("\n")
        )
        .to_string();
        let answer = window.prompt(
            PromptLevel::Warning,
            &tr!("workbench-chat-changes-revert-title"),
            Some(&detail),
            &[
                PromptButton::ok(tr!("workbench-chat-changes-revert").to_string()),
                PromptButton::cancel(tr!("workbench-chat-changes-cancel").to_string()),
            ],
            cx,
        );
        cx.spawn_in(window, async move |workbench, cx| {
            if answer.await != Ok(0) {
                return;
            }
            workbench
                .update_in(cx, |workbench, window, cx| {
                    let same = (workbench.ai_changes.as_ref())
                        .is_some_and(|state| state.generation == generation);
                    if same {
                        workbench.revert_ai_turn(marks, window, cx);
                    }
                })
                .ok();
        })
        .detach();
    }

    /// Each of `paths` with the identity and version of the buffer an open
    /// editor shows for it, `None` if none does.
    fn buffer_marks(
        &self,
        paths: &[PathBuf],
        cx: &App,
    ) -> Vec<(PathBuf, Option<(BufferId, Version)>)> {
        let editors = self.ai_editors(cx);
        (paths.iter())
            .map(|path| {
                let mark = editors.iter().find_map(|editor| {
                    let model = editor.read(cx).model();
                    (model.path() == Some(path.as_path()))
                        .then(|| (model.buffer().id(), model.buffer().version()))
                });
                (path.clone(), mark)
            })
            .collect()
    }

    /// Opens `path`, a file of the changeset, in the active pane, shows its
    /// proposal in its editor and moves to its first pending hunk. A new
    /// file not yet accepted is accepted, which makes its buffer in a tab to
    /// review; an accepted one shows its tab.
    pub(crate) fn open_ai_file(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.reviewing() {
            return self.open_review_tab(path, window, cx);
        }
        let Some(state) = self.ai_changes.as_mut() else {
            return;
        };
        state.opening = None;
        if state.changeset.proposal(&path).is_none() {
            if state.changeset.new_file_text(&path).is_some() {
                self.open_ai_new_file(path, window, cx);
            }
            return;
        }
        let pane = self.pane().clone();
        if crate::loader::is_svg(&path) {
            // Text, not the viewer ordinary routing opens for an SVG.
            pane.update(cx, |pane, cx| pane.open_as_text(path.clone(), window, cx));
            if Self::shows_text(&pane, &path, cx) {
                return self.land_ai_file(&pane, &path, window, cx);
            }
            let watched = path.clone();
            let (serial, navigations) = {
                let read = pane.read(cx);
                (read.open_serial(), read.navigations())
            };
            let opening = cx.observe_in(&pane, window, move |workbench, pane, window, cx| {
                let read = pane.read(cx);
                let current = read.open_serial() == serial && read.navigations() == navigations;
                let shown = Self::shows_text(&pane, &watched, cx);
                // Still reading: wait. A read that failed or was dropped
                // shows nothing, and retires the observer all the same.
                if current && !shown && read.is_reading_text(&watched) {
                    return;
                }
                if let Some(state) = workbench.ai_changes.as_mut() {
                    state.opening = None;
                }
                // The user moved on meanwhile: show nothing.
                if current && shown {
                    workbench.land_ai_file(&pane, &watched, window, cx);
                }
            });
            if let Some(state) = self.ai_changes.as_mut() {
                state.opening = Some(opening);
            }
            return;
        }
        pane.update(cx, |pane, cx| pane.open_at(path.clone(), None, window, cx));
        if !pane.read(cx).is_opening(&path) {
            return self.land_ai_file(&pane, &path, window, cx);
        }
        let serial = pane.read(cx).open_serial();
        let watched = path.clone();
        let opening = cx.observe_in(&pane, window, move |workbench, pane, window, cx| {
            let read = pane.read(cx);
            if read.open_serial() == serial && read.is_opening(&watched) {
                return;
            }
            if let Some(state) = workbench.ai_changes.as_mut() {
                state.opening = None;
            }
            if read.open_serial() == serial {
                workbench.land_ai_file(&pane, &watched, window, cx);
            }
        });
        if let Some(state) = self.ai_changes.as_mut() {
            state.opening = Some(opening);
        }
    }

    /// Whether `pane` has an editor tab on `path`.
    fn shows_text(pane: &Entity<Pane>, path: &Path, cx: &App) -> bool {
        (pane.read(cx).tabs().iter())
            .filter_map(|tab| tab.editor())
            .any(|editor| editor.read(cx).model().path() == Some(path))
    }

    /// Reviews the new file `path`: a pending one opens a tab on a copy of
    /// its text, deciding nothing; an accepted one has its tab shown. Either
    /// is shown in whichever pane has it.
    fn open_ai_new_file(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let panes: Vec<Entity<Pane>> = self.pane_group(cx).panes().into_iter().cloned().collect();
        let tab = |panes: &[Entity<Pane>], cx: &App| {
            panes.iter().find_map(|pane| {
                let at = pane.read(cx).tabs().iter().position(|tab| {
                    (tab.editor()).is_some_and(|e| e.read(cx).model().path() == Some(&path))
                })?;
                Some((pane.clone(), at))
            })
        };
        let editors = self.ai_editors(cx);
        let pending = self.ai_changes.as_mut().is_some_and(|state| {
            with_editors(&editors, &mut state.made, cx, |set| {
                (state.changeset.files(set).into_iter())
                    .any(|entry| entry.path == path && entry.counts.pending > 0)
            })
        });
        if pending
            && tab(&panes, cx).is_none()
            && let Some(state) = self.ai_changes.as_mut()
            && let Some(text) = state.changeset.new_file_text(&path)
        {
            // Not yet accepted: its text to look at, read-only, for the
            // decision's own buttons to replace or close.
            let buffer = fe_buffer::Buffer::new(text);
            state.previews.push((path.clone(), buffer.id()));
            let model = fe_editor::EditorModel::new(buffer, Some(path.clone()));
            let pane = self.pane().clone();
            pane.update(cx, |pane, cx| pane.add(model, cx));
            self.protect_ai_previews(cx);
        }
        let accepted = !pending
            && self.ai_changes.as_mut().is_some_and(|state| {
                with_editors(&editors, &mut state.made, cx, |set| {
                    (state.changeset.files(set).into_iter())
                        .any(|entry| entry.path == path && entry.counts.accepted > 0)
                })
            });
        if accepted && tab(&panes, cx).is_none() {
            // Accepted and its tab closed: its saved contents, through the
            // ordinary route. The changeset keeps listing the file.
            let pane = self.pane().clone();
            // Text, as a new file is: an SVG opens as source, not a viewer.
            pane.update(cx, |pane, cx| match crate::loader::is_svg(&path) {
                true => pane.open_as_text(path, window, cx),
                false => pane.open_at(path, None, window, cx),
            });
            return;
        }
        if let Some((pane, at)) = tab(&panes, cx) {
            pane.update(cx, |pane, cx| pane.activate(at, window, cx));
            let editor = pane.read(cx).active_editor().cloned();
            if let Some(editor) = editor {
                window.focus(&editor.focus_handle(cx), cx);
            }
        }
    }

    /// Shows the proposal of `path` in the editor of `pane`'s on it, at its
    /// first pending hunk, focused. A buffer reopened since its tab closed
    /// is followed first.
    fn land_ai_file(
        &mut self,
        pane: &Entity<Pane>,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_ai_changes(cx);
        let Some((buffer, proposal)) =
            (self.ai_changes.as_ref()).and_then(|state| state.changeset.proposal(path))
        else {
            return;
        };
        let (editor, at) = {
            let pane = pane.read(cx);
            let at = (pane.tabs().iter()).position(|tab| {
                (tab.editor()).is_some_and(|editor| editor.read(cx).model().path() == Some(path))
            });
            (at.and_then(|at| pane.tabs()[at].editor().cloned()), at)
        };
        let (Some(editor), Some(at)) = (editor, at) else {
            return;
        };
        // A tab in the background (an SVG viewer replaced where it was) is
        // brought forward.
        pane.update(cx, |pane, cx| pane.activate(at, window, cx));
        if editor.read(cx).model().buffer().id() != buffer {
            return;
        }
        editor.update(cx, |editor, cx| {
            let hunks = proposal.borrow().hunks(editor.model().buffer().current());
            let first = |status| {
                (hunks.iter())
                    .filter(|hunk| hunk.status == status)
                    .map(|hunk| hunk.range.start)
                    .min()
            };
            if let Some(at) = first(HunkStatus::Pending).or_else(|| first(HunkStatus::Stale)) {
                editor.select_and_reveal(at..at, cx);
            }
        });
        window.focus(&editor.focus_handle(cx), cx);
    }
}

#[cfg(test)]
#[path = "ai_changes_request_tests.rs"]
mod request_tests;

#[cfg(test)]
impl AiChangesPanel {
    /// A row as shown: path, lines added and removed, and the counts.
    pub(crate) fn shown_rows(&self) -> Vec<(String, usize, usize, Counts)> {
        (self.listing.files.iter())
            .map(|file| {
                (
                    self.display_path(&file.path),
                    file.added,
                    file.removed,
                    file.counts,
                )
            })
            .collect()
    }

    /// Each row's operation, if it's one.
    pub(crate) fn listed_operations(&self) -> Vec<Option<String>> {
        (self.listing.files.iter())
            .map(|file| file.operation.clone())
            .collect()
    }

    pub(crate) fn header_text(&self) -> String {
        self.header()
    }

    pub(crate) fn message_text(&self) -> Option<String> {
        self.message()
    }

    pub(crate) fn selected(&self) -> Option<usize> {
        (self.selection)()
    }

    pub(crate) fn test_key_context(&self) -> KeyContext {
        self.key_context()
    }
}

#[cfg(test)]
impl Workbench {
    /// Whether a clicked row is still waiting on a read.
    pub(crate) fn ai_opening_pending(&self) -> bool {
        (self.ai_changes.as_ref()).is_some_and(|state| state.opening.is_some())
    }
}
