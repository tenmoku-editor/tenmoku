//! The Lean Goals panel: VS Code's Lean infoview reduced to plain text.
//! `lean.show_goals` shows it in the sidebar, made the first time it runs
//! and on the rail from its first showing. It doesn't take focus, so the
//! caret stays in the editor and the goals follow typing.
//!
//! - **What it asks.** While it shows, it follows the active editor. For a
//!   buffer routed as `lean` ([`routed_language`]) it asks
//!   [`LspManager::lean_goal`] at the newest cursor's head once the caret
//!   and text have been still for [`SETTLE`], and asks again after every
//!   caret move or edit. A newer ask drops the older one's future, which
//!   cancels its request. Hidden, it asks nothing, and drops what's in
//!   flight; shown again, it asks once.
//! - **Which reply.** Each ask has a generation, with the buffer, version
//!   and offset it was made at: a reply is shown only if it answers the
//!   newest ask, whatever order replies come in.
//! - **What it shows.** The goals under a count ("2 goals"), each in the
//!   editor's font, or "No goals"; a term goal under "Expected type"; or a
//!   line saying why there's none. While an ask is out, "Waiting for Lean…"
//!   above what was last shown, so the view doesn't flicker while typing.
//!   Its Copy action puts what it shows on the clipboard.
//!
//! The Workbench tells it what to follow each frame ([`Workbench::follow_lean_goals`]),
//! as it tells the outline.

use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use fe_buffer::{BufferId, Version};
use fe_gpui::EditorView;
use fe_lsp::{LeanGoal, LspError, LspManager};
use fe_ui::{ActiveTheme as _, FamilySlot, FontFamilies, Icon};
use gpui::{
    App, AppContext as _, ClipboardItem, Context, Entity, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Task, WeakEntity, Window, div, px,
};
use kiln_l10n::{tr, verbatim};
use kiln_shell::PaneAction;

use crate::{
    Workbench,
    dock::{DockOp, SidebarPanel},
    lsp::routed_language,
};

/// The panel in the sidebar: on the rail once it has shown; not focused
/// when shown. Its title row says [`LeanGoalsPanel::title`], from the
/// catalogue.
pub(crate) const SIDEBAR: SidebarPanel = SidebarPanel {
    panel: crate::DockPanel::new("lean_goals"),
    name: verbatim!("Lean Goals"),
    icon: Icon::Target,
    show_command: "lean.show_goals",
    show_op: DockOp::ShowLeanGoals,
    order: 100,
    always_on_rail: false,
    focus_on_show: false,
};

/// How long the caret and text stay still before the panel asks.
pub(crate) const SETTLE: Duration = Duration::from_millis(100);

/// The routed language the panel asks about.
const LEAN: &str = "lean";

/// What the panel shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Shown {
    /// The tactic goals, as Lean sent them; none left when empty.
    Goals(Vec<String>),
    /// The expected type of the term at the caret.
    Term(String),
    /// Lean has no goal there, or the ask failed otherwise.
    NoGoal,
    /// The active editor isn't a Lean file, or there's none.
    NotLean,
    /// No Lean server runs for the file.
    NoServer,
}

/// Where the panel asks: the active editor's buffer, its version and the
/// newest cursor's head.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct At {
    buffer: BufferId,
    version: Version,
    offset: usize,
}

/// An ask, which its reply is checked against when it lands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Ask {
    at: At,
    generation: u64,
}

pub(crate) struct LeanGoalsPanel {
    shown: Shown,
    /// An ask is waiting to settle or for its reply.
    waiting: bool,
    /// What was last followed: whether the panel showed, and where it
    /// asks, if the editor is Lean's. `None` before the first follow.
    followed: Option<(bool, Option<At>)>,
    generation: u64,
    /// The newest ask, while its reply hasn't landed.
    asked: Option<Ask>,
    /// The newest ask's settle and request: dropping it cancels both.
    task: Option<Task<()>>,
    this: WeakEntity<Self>,
    focus: FocusHandle,
}

impl LeanGoalsPanel {
    pub(crate) fn new(cx: &mut Context<Self>) -> Self {
        Self {
            shown: Shown::NotLean,
            waiting: false,
            followed: None,
            generation: 0,
            asked: None,
            task: None,
            this: cx.weak_entity(),
            focus: cx.focus_handle(),
        }
    }

    pub(crate) fn title(&self, _: &App) -> SharedString {
        tr!("workbench-lean-goals-title")
    }

    /// Follows `editor`, the active one, while the panel is `visible`,
    /// asking `manager` (if there is one) where its caret is once that has
    /// settled. Nothing happens if neither has changed since the last
    /// follow.
    pub(crate) fn follow(
        &mut self,
        editor: Option<&Entity<EditorView>>,
        visible: bool,
        manager: Option<Arc<Mutex<LspManager>>>,
        cx: &mut Context<Self>,
    ) {
        let at = editor.and_then(|editor| {
            let view = editor.read(cx);
            if routed_language(view).as_deref() != Some(LEAN) {
                return None;
            }
            let model = view.model();
            let buffer = model.buffer();
            Some(At {
                buffer: buffer.id(),
                version: buffer.version(),
                offset: model.primary_selection().head(),
            })
        });
        let followed = Some((visible, at));
        if self.followed == followed {
            return;
        }
        self.followed = followed;
        // What's in flight is for an older ask: dropping it cancels it.
        self.generation += 1;
        self.task = None;
        self.asked = None;
        self.waiting = false;
        cx.notify();
        if !visible {
            return;
        }
        let Some(at) = at else {
            self.shown = Shown::NotLean;
            return;
        };
        let Some(manager) = manager else {
            self.shown = Shown::NoServer;
            return;
        };
        let ask = Ask {
            at,
            generation: self.generation,
        };
        self.asked = Some(ask);
        self.waiting = true;
        self.task = Some(cx.spawn(async move |panel, cx| {
            cx.background_executor().timer(SETTLE).await;
            let asked = lock(&manager).lean_goal(at.buffer, at.version, at.offset);
            let answer = asked.await;
            panel
                .update(cx, |panel, cx| panel.landed(ask, answer, cx))
                .ok();
        }));
    }

    /// Shows `answer` if it answers the newest ask.
    fn landed(
        &mut self,
        ask: Ask,
        answer: Result<Option<LeanGoal>, LspError>,
        cx: &mut Context<Self>,
    ) {
        if self.asked != Some(ask) {
            return;
        }
        // The task that landed it ends with this call; the next ask drops
        // it.
        self.asked = None;
        self.waiting = false;
        self.shown = match answer {
            Ok(Some(goal)) => match goal.term {
                Some(term) if goal.goals.is_empty() => Shown::Term(term.goal),
                _ => Shown::Goals(goal.goals),
            },
            Ok(None) => Shown::NoGoal,
            Err(LspError::ServerDown) => Shown::NoServer,
            Err(err) => {
                log::warn!("lean goal: {err}");
                Shown::NoGoal
            }
        };
        cx.notify();
    }

    /// The header and blocks of what it shows: a line, then the goals,
    /// each in the editor's font.
    fn parts(&self) -> (SharedString, Vec<String>) {
        match &self.shown {
            Shown::Goals(goals) if goals.is_empty() => {
                (tr!("workbench-lean-goals-no-goals"), Vec::new())
            }
            Shown::Goals(goals) => (
                tr!("workbench-lean-goals-count", count = goals.len()),
                goals.clone(),
            ),
            Shown::Term(goal) => (
                tr!("workbench-lean-goals-expected-type"),
                vec![goal.clone()],
            ),
            Shown::NoGoal => (tr!("workbench-lean-goals-no-goal"), Vec::new()),
            Shown::NotLean => (tr!("workbench-lean-goals-not-lean"), Vec::new()),
            Shown::NoServer => (tr!("workbench-lean-goals-no-server"), Vec::new()),
        }
    }

    /// What Copy puts on the clipboard: the header, then each block, a
    /// blank line apart.
    pub(crate) fn text(&self) -> String {
        let (header, blocks) = self.parts();
        std::iter::once(header.to_string())
            .chain(blocks)
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    /// The header's actions: Copy.
    pub(crate) fn pane_actions(&self) -> Vec<PaneAction> {
        let this = self.this.clone();
        vec![PaneAction {
            id: "lean-goals-copy",
            icon: Icon::Copy,
            title: tr!("workbench-lean-goals-copy"),
            command: None,
            run: Rc::new(move |_, cx| {
                if let Some(panel) = this.upgrade() {
                    let text = panel.read(cx).text();
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
            }),
            anchored: None,
        }]
    }
}

fn lock(manager: &Mutex<LspManager>) -> std::sync::MutexGuard<'_, LspManager> {
    manager
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Focusable for LeanGoalsPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for LeanGoalsPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = fe_ui::ui_theme(cx);
        let c = cx.theme().colors;
        let code = (cx.try_global::<FontFamilies>().cloned().unwrap_or_default())
            .family(FamilySlot::Code, cx);
        let (header, blocks) = self.parts();
        let waiting = self.waiting.then(|| {
            div()
                .text_color(c.text.faint)
                .child(tr!("workbench-lean-goals-waiting"))
        });
        let blocks = blocks.into_iter().map(|goal| {
            div()
                .p_2()
                .rounded_sm()
                .bg(ui.row_selected_inactive)
                .font_family(code.clone())
                .whitespace_normal()
                .child(goal)
        });
        div()
            .track_focus(&self.focus)
            .key_context("lean_goals_panel")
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
                    .id("lean-goals")
                    .flex_1()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_2()
                    .children(waiting)
                    .child(div().text_color(ui.muted_text).child(header))
                    .children(blocks),
            )
    }
}

impl Workbench {
    /// `lean.show_goals`: shows the Lean Goals panel, made now if it hasn't
    /// been.
    pub(crate) fn show_lean_goals(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dock().read(cx).lean_goals().is_none() {
            let panel = cx.new(LeanGoalsPanel::new);
            self.dock()
                .update(cx, |dock, cx| dock.set_lean_goals(panel.clone(), cx));
        }
        self.run_dock_op(DockOp::ShowLeanGoals, window, cx);
    }

    /// Tells the Lean Goals panel, if it has been made, which editor is
    /// active and whether it shows: called as the workbench renders, so a
    /// caret move, an edit or the dock hiding it reaches it.
    pub(crate) fn follow_lean_goals(&mut self, cx: &mut Context<Self>) {
        let Some(panel) = self.dock().read(cx).lean_goals().cloned() else {
            return;
        };
        let editor = self.active_editor(cx).cloned();
        let visible = self.tool_shown(crate::DockPanel::LeanGoals.id(), cx);
        let manager = self.lsp.manager();
        panel.update(cx, |panel, cx| {
            panel.follow(editor.as_ref(), visible, manager, cx)
        });
    }
}

#[cfg(test)]
impl LeanGoalsPanel {
    /// What it shows.
    pub(crate) fn shown(&self) -> &Shown {
        &self.shown
    }

    /// Whether "Waiting for Lean…" shows.
    pub(crate) fn is_waiting(&self) -> bool {
        self.waiting
    }
}

#[cfg(test)]
#[path = "lean_goals_panel_tests.rs"]
mod lean_goals_panel_tests;
