//! The workbench's typed commands: one `#[kiln::command]` block on
//! [`Workbench`], in its key context, whose handlers [`Workbench`]'s root
//! element attaches. Each method keeps its command's ID, title and context
//! from the `fe-command` registry it moved from, so keymaps and menus still
//! name it.

use fe_command::ContextPredicate;
use fe_lsp::code_action::CodeActionQuery;
use fe_nav::Related;
use gpui::{App, Context, Window};
use kiln::Cx;
use kiln_l10n::{tr, verbatim};

use kiln_shell::{DockPosition, PaneView as _};

use crate::{
    Axis, Direction, Pane, ReferencesPanel, Workbench,
    ai_changes_panel::{self, AiChangesOp},
    clipboard_picker::PickerCommand,
    dock::{DockOp, Place, ProblemsOp, problems_panel},
    dock_layout,
    encoding_picker::EncodingAction,
    extensions_picker::{self, Purpose},
    git::git_conflicts::{Side, Which},
    help_links,
    nav::NavOp,
    notebook::NotebookOp,
    open::OpenOp,
    persist,
    query_results_view::CopyFormat,
    references_panel, update_check,
    workbench::git_commands::GitCommand,
    workbench::recent_picker::RecentOp,
};

#[path = "close_many.rs"]
mod close_many;

#[path = "markdown_preview.rs"]
pub(crate) mod markdown_preview;

#[cfg(test)]
#[path = "markdown_preview_buttons_tests.rs"]
pub(crate) mod markdown_preview_buttons_tests;

#[cfg(test)]
#[path = "close_many_tests.rs"]
mod close_many_tests;

#[path = "compare_saved.rs"]
mod compare_saved;

#[cfg(test)]
#[path = "compare_saved_tests.rs"]
mod compare_saved_tests;

#[path = "local_history_view.rs"]
pub(crate) mod local_history_view;

#[cfg(test)]
#[path = "local_history_view_tests.rs"]
mod local_history_view_tests;

#[path = "file_timeline.rs"]
mod file_timeline;

#[cfg(test)]
#[path = "file_timeline_tests.rs"]
mod file_timeline_tests;

#[path = "file_timeline_view.rs"]
mod file_timeline_view;

#[cfg(test)]
#[path = "file_timeline_view_tests.rs"]
mod file_timeline_view_tests;

#[cfg(test)]
#[path = "file_timeline_restore_tests.rs"]
mod file_timeline_restore_tests;

#[path = "provenance_column.rs"]
pub(crate) mod provenance_column;

#[cfg(test)]
#[path = "provenance_column_tests.rs"]
mod provenance_column_tests;

#[path = "focus_group.rs"]
mod focus_group;

#[cfg(test)]
#[path = "focus_group_tests.rs"]
mod focus_group_tests;

#[path = "reading_mode.rs"]
pub(crate) mod reading_mode;

#[cfg(test)]
#[path = "reading_mode_tests.rs"]
mod reading_mode_tests;

#[kiln::command(context = "workbench")]
impl Workbench {
    /// Close Tab
    #[command(id = "workbench.close_tab")]
    fn close_tab(&mut self, cx: &mut Cx<Self>) {
        self.on_active_pane(cx, |pane, window, cx| pane.close_active(window, cx));
    }

    /// Close Other Tabs
    #[command(id = "workbench.close_other_tabs")]
    fn close_other_tabs(&mut self, cx: &mut Cx<Self>) {
        self.on_active_pane(cx, |pane, window, cx| {
            pane.close_others(false, window, cx);
        });
    }

    /// Close Saved Editors
    #[command(id = "workbench.close_saved")]
    fn close_saved_editors(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.close_saved(cx.window, cx.cx);
    }

    /// Close Editors in Group
    #[command(id = "workbench.close_group_editors")]
    fn close_group_editors(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.close_editors(false, cx.window, cx.cx);
    }

    /// Close All Editors
    #[command(id = "workbench.close_all_editors")]
    fn close_all_editors(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.close_editors(true, cx.window, cx.cx);
    }

    /// Pin Tab
    #[command(id = "workbench.pin_tab")]
    fn pin_tab(&mut self, cx: &mut Cx<Self>) {
        self.on_active_pane(cx, |pane, _, cx| {
            if let Some(ix) = pane.active() {
                kiln_shell::PaneView::pin_tab(pane, ix, cx);
            }
        });
        self.save_layout_in_full(cx.cx);
    }

    /// Unpin Tab
    #[command(id = "workbench.unpin_tab")]
    fn unpin_tab(&mut self, cx: &mut Cx<Self>) {
        self.on_active_pane(cx, |pane, _, cx| {
            if let Some(ix) = pane.active() {
                kiln_shell::PaneView::unpin_tab(pane, ix, cx);
            }
        });
        self.save_layout_in_full(cx.cx);
    }

    /// Reopen Closed Editor
    #[command(id = "workbench.reopen_closed_editor")]
    fn reopen_closed_editor(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.reopen_closed(cx.window, cx.cx);
    }

    /// Toggle Zen Mode
    #[command(id = "workbench.toggle_zen_mode")]
    fn toggle_zen_mode_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.toggle_zen_mode(cx.window, cx.cx);
    }

    /// Next Tab
    #[command(id = "workbench.next_tab")]
    fn next_tab(&mut self, cx: &mut Cx<Self>) {
        self.on_active_pane(cx, |pane, window, cx| pane.cycle(false, window, cx));
    }

    /// Previous Tab
    #[command(id = "workbench.previous_tab")]
    fn previous_tab(&mut self, cx: &mut Cx<Self>) {
        self.on_active_pane(cx, |pane, window, cx| pane.cycle(true, window, cx));
    }

    /// Switch Tab
    #[command(id = "workbench.tab_switcher_next")]
    fn tab_switcher_next(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.switch_tab(false, cx.window, cx.cx);
    }

    /// Switch Tab Backward
    #[command(id = "workbench.tab_switcher_previous")]
    fn tab_switcher_previous(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.switch_tab(true, cx.window, cx.cx);
    }

    /// Open Editor at Index 1
    #[command(id = "workbench.open_editor_at_index1")]
    fn open_editor_at_index1(&mut self, cx: &mut Cx<Self>) {
        self.open_editor_at(Some(0), cx);
    }

    /// Open Editor at Index 2
    #[command(id = "workbench.open_editor_at_index2")]
    fn open_editor_at_index2(&mut self, cx: &mut Cx<Self>) {
        self.open_editor_at(Some(1), cx);
    }

    /// Open Editor at Index 3
    #[command(id = "workbench.open_editor_at_index3")]
    fn open_editor_at_index3(&mut self, cx: &mut Cx<Self>) {
        self.open_editor_at(Some(2), cx);
    }

    /// Open Editor at Index 4
    #[command(id = "workbench.open_editor_at_index4")]
    fn open_editor_at_index4(&mut self, cx: &mut Cx<Self>) {
        self.open_editor_at(Some(3), cx);
    }

    /// Open Editor at Index 5
    #[command(id = "workbench.open_editor_at_index5")]
    fn open_editor_at_index5(&mut self, cx: &mut Cx<Self>) {
        self.open_editor_at(Some(4), cx);
    }

    /// Open Editor at Index 6
    #[command(id = "workbench.open_editor_at_index6")]
    fn open_editor_at_index6(&mut self, cx: &mut Cx<Self>) {
        self.open_editor_at(Some(5), cx);
    }

    /// Open Editor at Index 7
    #[command(id = "workbench.open_editor_at_index7")]
    fn open_editor_at_index7(&mut self, cx: &mut Cx<Self>) {
        self.open_editor_at(Some(6), cx);
    }

    /// Open Editor at Index 8
    #[command(id = "workbench.open_editor_at_index8")]
    fn open_editor_at_index8(&mut self, cx: &mut Cx<Self>) {
        self.open_editor_at(Some(7), cx);
    }

    /// Open Editor at Index 9
    #[command(id = "workbench.open_editor_at_index9")]
    fn open_editor_at_index9(&mut self, cx: &mut Cx<Self>) {
        self.open_editor_at(Some(8), cx);
    }

    /// Last Editor in Group
    #[command(id = "workbench.last_editor_in_group")]
    fn last_editor_in_group(&mut self, cx: &mut Cx<Self>) {
        self.open_editor_at(None, cx);
    }

    /// Keep Editor
    #[command(id = "workbench.keep_editor")]
    fn keep_editor(&mut self, cx: &mut Cx<Self>) {
        self.on_active_pane(cx, |pane, _, cx| pane.keep_active(cx));
    }

    /// Split Right
    #[command(id = "pane.split_right")]
    fn split_right(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.split(Direction::Right, cx.window, cx.cx);
    }

    /// Split Down
    #[command(id = "pane.split_down")]
    fn split_down(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.split(Direction::Down, cx.window, cx.cx);
    }

    /// Focus Left Pane
    #[command(id = "pane.focus_left")]
    fn focus_left(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.focus_pane(Direction::Left, cx.window, cx.cx);
    }

    /// Focus Right Pane
    #[command(id = "pane.focus_right")]
    fn focus_right(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.focus_pane(Direction::Right, cx.window, cx.cx);
    }

    /// Focus Pane Above
    #[command(id = "pane.focus_up")]
    fn focus_up(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.focus_pane(Direction::Up, cx.window, cx.cx);
    }

    /// Focus Pane Below
    #[command(id = "pane.focus_down")]
    fn focus_down(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.focus_pane(Direction::Down, cx.window, cx.cx);
    }

    /// Move Tab Left
    #[command(id = "pane.move_tab_left")]
    fn move_tab_left(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.move_tab(Direction::Left, cx.window, cx.cx);
    }

    /// Move Tab Right
    #[command(id = "pane.move_tab_right")]
    fn move_tab_right(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.move_tab(Direction::Right, cx.window, cx.cx);
    }

    /// Reorder Tab Left
    #[command(id = "pane.reorder_tab_left")]
    fn reorder_tab_left(&mut self, cx: &mut Cx<Self>) {
        self.on_active_pane(cx, |pane, window, cx| {
            pane.reorder_active_item(true, window, cx);
        });
    }

    /// Reorder Tab Right
    #[command(id = "pane.reorder_tab_right")]
    fn reorder_tab_right(&mut self, cx: &mut Cx<Self>) {
        self.on_active_pane(cx, |pane, window, cx| {
            pane.reorder_active_item(false, window, cx);
        });
    }

    /// Move Tab Up
    #[command(id = "pane.move_tab_up")]
    fn move_tab_up(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.move_tab(Direction::Up, cx.window, cx.cx);
    }

    /// Move Tab Down
    #[command(id = "pane.move_tab_down")]
    fn move_tab_down(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.move_tab(Direction::Down, cx.window, cx.cx);
    }

    /// Close Pane
    #[command(id = "pane.close")]
    fn close_pane(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.close_active_pane(cx.window, cx.cx);
    }

    /// Git: Compare with Index
    #[command(id = "git.diff_index")]
    fn git_diff_index(&mut self, cx: &mut Cx<Self>) {
        self.run_typed_git(GitCommand::DiffIndex, cx);
    }

    /// Git: Compare with HEAD
    #[command(id = "git.diff_head")]
    fn git_diff_head(&mut self, cx: &mut Cx<Self>) {
        self.run_typed_git(GitCommand::DiffHead, cx);
    }

    /// Compare Active File With…
    #[command(id = "diff.compare_file")]
    fn diff_compare_file(&mut self, cx: &mut Cx<Self>) {
        self.run_typed_git(GitCommand::CompareFile, cx);
    }

    /// Compare Active File with Saved
    #[command(id = "diff.compare_saved", context = "editor")]
    fn diff_compare_saved(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.compare_saved(cx.window, cx.cx);
    }

    /// Compare Folders…
    ///
    /// Two folders picked, left then right, compared (folder_compare.rs).
    /// Not offered in a remote window, whose folders aren't this machine's.
    #[command(id = "diff.compare_folders", context = "workbench && !remote")]
    fn diff_compare_folders(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.pick_folders_to_compare(cx.window, cx.cx);
    }

    /// Local History: Show History
    #[command(id = "history.show_local", context = "editor")]
    fn history_show_local(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.show_local_history(cx.window, cx.cx);
    }

    /// File: Show Timeline
    #[command(id = "timeline.show", context = "editor")]
    fn timeline_show(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.show_timeline(cx.window, cx.cx);
    }

    /// Toggle Edit Provenance
    #[command(id = "editor.toggle_provenance", context = "editor")]
    fn editor_toggle_provenance(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.toggle_provenance(cx.cx);
    }

    /// Local History: Restore This Version
    #[command(id = "history.restore_local", context = "DiffView")]
    fn history_restore_local(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.restore_local_history(cx.window, cx.cx);
    }

    /// File: Restore Timeline Version
    #[command(id = "timeline.restore", context = "DiffView")]
    fn timeline_restore(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.restore_timeline(cx.window, cx.cx);
    }

    /// Go to Next Change
    #[command(id = "git.next_change")]
    fn git_next_change(&mut self, cx: &mut Cx<Self>) {
        self.run_typed_git(GitCommand::NextChange, cx);
    }

    /// Git: Next Conflict
    #[command(id = "git.next_conflict")]
    fn git_next_conflict(&mut self, cx: &mut Cx<Self>) {
        self.in_editor(cx, |this, window, cx| this.go_to_conflict(true, window, cx));
    }

    /// Git: Previous Conflict
    #[command(id = "git.previous_conflict")]
    fn git_previous_conflict(&mut self, cx: &mut Cx<Self>) {
        self.in_editor(cx, |this, window, cx| {
            this.go_to_conflict(false, window, cx)
        });
    }

    /// Git: Accept Current Change
    #[command(id = "git.accept_current")]
    fn git_accept_current(&mut self, cx: &mut Cx<Self>) {
        let row = invocation_row(cx);
        self.in_editor(cx, |this, window, cx| {
            this.accept(Side::Current, Which::At(row), window, cx)
        });
    }

    /// Git: Accept Incoming Change
    #[command(id = "git.accept_incoming")]
    fn git_accept_incoming(&mut self, cx: &mut Cx<Self>) {
        let row = invocation_row(cx);
        self.in_editor(cx, |this, window, cx| {
            this.accept(Side::Incoming, Which::At(row), window, cx)
        });
    }

    /// Git: Accept Both Changes
    #[command(id = "git.accept_both")]
    fn git_accept_both(&mut self, cx: &mut Cx<Self>) {
        let row = invocation_row(cx);
        self.in_editor(cx, |this, window, cx| {
            this.accept(Side::Both, Which::At(row), window, cx)
        });
    }

    /// Git: Compare Conflict Changes
    #[command(id = "git.compare_conflict")]
    fn git_compare_conflict(&mut self, cx: &mut Cx<Self>) {
        let row = invocation_row(cx);
        self.in_editor(cx, |this, window, cx| {
            this.compare_conflict(row, window, cx)
        });
    }

    /// Git: Accept All Current
    #[command(id = "git.accept_all_current")]
    fn git_accept_all_current(&mut self, cx: &mut Cx<Self>) {
        self.in_editor(cx, |this, window, cx| {
            this.accept(Side::Current, Which::All, window, cx)
        });
    }

    /// Git: Accept All Incoming
    #[command(id = "git.accept_all_incoming")]
    fn git_accept_all_incoming(&mut self, cx: &mut Cx<Self>) {
        self.in_editor(cx, |this, window, cx| {
            this.accept(Side::Incoming, Which::All, window, cx)
        });
    }

    /// Git: Accept All Both
    #[command(id = "git.accept_all_both")]
    fn git_accept_all_both(&mut self, cx: &mut Cx<Self>) {
        self.in_editor(cx, |this, window, cx| {
            this.accept(Side::Both, Which::All, window, cx)
        });
    }

    /// Go to Previous Change
    #[command(id = "git.previous_change")]
    fn git_previous_change(&mut self, cx: &mut Cx<Self>) {
        self.run_typed_git(GitCommand::PreviousChange, cx);
    }

    /// Git: Stage File
    #[command(id = "git.stage_file")]
    fn git_stage_file(&mut self, cx: &mut Cx<Self>) {
        self.run_typed_git(GitCommand::StageFile, cx);
    }

    /// Git: Unstage File
    #[command(id = "git.unstage_file")]
    fn git_unstage_file(&mut self, cx: &mut Cx<Self>) {
        self.run_typed_git(GitCommand::UnstageFile, cx);
    }

    /// Git: Discard File Changes
    #[command(id = "git.discard_file")]
    fn git_discard_file(&mut self, cx: &mut Cx<Self>) {
        self.run_typed_git(GitCommand::DiscardFile, cx);
    }

    /// Git: Revert Editor to Index
    #[command(id = "git.reset_buffer")]
    fn git_reset_buffer(&mut self, cx: &mut Cx<Self>) {
        self.run_typed_git(GitCommand::ResetBuffer, cx);
    }

    /// Git: Stage Change
    #[command(id = "git.stage_hunk")]
    fn git_stage_hunk(&mut self, cx: &mut Cx<Self>) {
        self.run_typed_git(GitCommand::StageHunk, cx);
    }

    /// Git: Undo Stage Change
    #[command(id = "git.unstage_hunk")]
    fn git_unstage_hunk(&mut self, cx: &mut Cx<Self>) {
        self.run_typed_git(GitCommand::UnstageHunk, cx);
    }

    /// Git: Revert Change
    #[command(id = "git.revert_hunk")]
    fn git_revert_hunk(&mut self, cx: &mut Cx<Self>) {
        self.run_typed_git(GitCommand::RevertHunk, cx);
    }

    /// Git: Commit Staged
    #[command(id = "git.commit")]
    fn git_commit(&mut self, cx: &mut Cx<Self>) {
        self.run_typed_git(GitCommand::Commit, cx);
    }

    /// Git: Commit Staged (Amend)
    #[command(id = "git.commit_amend")]
    fn git_commit_amend(&mut self, cx: &mut Cx<Self>) {
        self.run_typed_git(GitCommand::CommitAmend, cx);
    }

    /// Git: Draft Commit Message from Diff
    #[command(id = "git.draft_commit_message", context = "workbench && ai")]
    fn git_draft_commit_message(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.draft_commit_message(cx.window, cx.cx);
    }

    /// Git: Toggle Line Blame
    #[command(id = "git.toggle_line_blame")]
    fn git_toggle_line_blame(&mut self, cx: &mut Cx<Self>) {
        self.run_typed_git(GitCommand::ToggleLineBlame, cx);
    }

    /// Git: Toggle Blame Annotations
    #[command(id = "git.toggle_blame_annotations")]
    fn git_toggle_blame_annotations(&mut self, cx: &mut Cx<Self>) {
        self.run_typed_git(GitCommand::ToggleBlameAnnotations, cx);
    }

    /// Git: Show Line Blame
    #[command(id = "git.blame_line")]
    fn git_blame_line(&mut self, cx: &mut Cx<Self>) {
        self.run_typed_git(GitCommand::BlameLine, cx);
    }

    /// Git: Open Line's Commit Change
    #[command(id = "git.open_line_commit")]
    fn git_open_line_commit(&mut self, cx: &mut Cx<Self>) {
        self.run_typed_git(GitCommand::OpenLineCommit, cx);
    }

    /// Git: Switch Branch…
    #[command(id = "git.switch_branch")]
    fn git_switch_branch(&mut self, cx: &mut Cx<Self>) {
        self.run_typed_git(GitCommand::SwitchBranch, cx);
    }

    /// Git: Create Branch…
    #[command(id = "git.create_branch")]
    fn git_create_branch(&mut self, cx: &mut Cx<Self>) {
        self.run_typed_git(GitCommand::CreateBranch, cx);
    }

    /// Git: Branches…
    #[command(id = "git.branches_menu")]
    fn git_branches_menu(&mut self, cx: &mut Cx<Self>) {
        self.run_typed_git(GitCommand::BranchesMenu, cx);
    }

    /// Git: File History
    #[command(id = "git.file_history")]
    fn git_file_history(&mut self, cx: &mut Cx<Self>) {
        self.run_typed_git(GitCommand::FileHistory, cx);
    }

    /// Git: Log
    #[command(id = "git.log")]
    fn git_log(&mut self, cx: &mut Cx<Self>) {
        self.run_typed_git(GitCommand::Log, cx);
    }

    /// Git: Log (All Branches)
    #[command(id = "git.log_all")]
    fn git_log_all(&mut self, cx: &mut Cx<Self>) {
        self.run_typed_git(GitCommand::LogAll, cx);
    }

    /// Git: Stash
    #[command(id = "git.stash")]
    fn git_stash(&mut self, cx: &mut Cx<Self>) {
        self.run_typed_git(GitCommand::Stash, cx);
    }

    /// Git: Stash (Include Untracked)
    #[command(id = "git.stash_include_untracked")]
    fn git_stash_include_untracked(&mut self, cx: &mut Cx<Self>) {
        self.run_typed_git(GitCommand::StashIncludeUntracked, cx);
    }

    /// Git: Pop Stash…
    #[command(id = "git.stash_pop")]
    fn git_stash_pop(&mut self, cx: &mut Cx<Self>) {
        self.run_typed_git(GitCommand::StashPop, cx);
    }

    /// Git: Apply Stash…
    #[command(id = "git.stash_apply")]
    fn git_stash_apply(&mut self, cx: &mut Cx<Self>) {
        self.run_typed_git(GitCommand::StashApply, cx);
    }

    /// Git: Fetch
    #[command(id = "git.fetch")]
    fn git_fetch(&mut self, cx: &mut Cx<Self>) {
        self.run_typed_git(GitCommand::Fetch, cx);
    }

    /// Git: Pull
    #[command(id = "git.pull")]
    fn git_pull(&mut self, cx: &mut Cx<Self>) {
        self.run_typed_git(GitCommand::Pull, cx);
    }

    /// Git: Push
    #[command(id = "git.push")]
    fn git_push(&mut self, cx: &mut Cx<Self>) {
        self.run_typed_git(GitCommand::Push, cx);
    }

    /// Git: Push (Force with Lease)
    #[command(id = "git.push_force_with_lease")]
    fn git_push_force_with_lease(&mut self, cx: &mut Cx<Self>) {
        self.run_typed_git(GitCommand::PushForceWithLease, cx);
    }

    /// Git: Update Project
    #[command(id = "git.update_project")]
    fn git_update_project(&mut self, cx: &mut Cx<Self>) {
        self.run_typed_git(GitCommand::UpdateProject, cx);
    }

    /// Check for Updates…
    #[command(id = "app.check_for_updates")]
    fn check_for_updates(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        update_check::run(&self.toasts, cx.cx);
    }

    /// Set Up Tenmoku…
    #[command(id = "app.set_up")]
    fn set_up(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        crate::setup_launch::set_up(self, cx.window, cx.cx);
    }

    /// What's New
    #[command(id = "app.show_whats_new")]
    fn show_whats_new(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.open_whats_new(cx.window, cx.cx);
    }

    /// Help: Documentation
    #[command(id = "help.open_documentation")]
    fn open_documentation(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        cx.cx.open_url(help_links::documentation());
    }

    /// Help: Keyboard shortcuts
    #[command(id = "help.open_keyboard_shortcuts")]
    fn open_help_keyboard_shortcuts(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.open_keyboard_shortcuts(cx.window, cx.cx);
    }

    /// Help: Report an issue…
    #[command(id = "help.report_issue")]
    fn report_issue(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        let version = crate::whats_new::running_version(cx.cx);
        cx.cx.open_url(&help_links::report_issue(&version));
    }

    /// Install 'tenmoku' Command in PATH
    #[command(id = "app.install_shell_command")]
    fn install_shell_command(&mut self, cx: &mut Cx<Self>) {
        crate::workbench::run_shell_command(true, cx.cx);
    }

    /// Uninstall 'tenmoku' Command from PATH
    #[command(id = "app.uninstall_shell_command")]
    fn uninstall_shell_command(&mut self, cx: &mut Cx<Self>) {
        crate::workbench::run_shell_command(false, cx.cx);
    }

    /// Grow Pane Width
    #[command(id = "pane.grow_width")]
    fn grow_pane_width(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.resize_active_pane(Axis::Horizontal, true, cx);
    }

    /// Shrink Pane Width
    #[command(id = "pane.shrink_width")]
    fn shrink_pane_width(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.resize_active_pane(Axis::Horizontal, false, cx);
    }

    /// Grow Pane Height
    #[command(id = "pane.grow_height")]
    fn grow_pane_height(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.resize_active_pane(Axis::Vertical, true, cx);
    }

    /// Shrink Pane Height
    #[command(id = "pane.shrink_height")]
    fn shrink_pane_height(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.resize_active_pane(Axis::Vertical, false, cx);
    }

    /// Equalize Panes
    #[command(id = "pane.equalize")]
    fn equalize(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.equalize_panes(cx);
    }

    /// Toggle Maximized Pane
    #[command(id = "pane.toggle_maximize")]
    fn toggle_maximize(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        // The active pane, drawn alone until it's toggled back, the panes
        // change or another is active ([`kiln_shell::Workspace::toggle_zoom`]).
        (self.workspace().clone()).update(cx.cx, |workspace, cx| workspace.toggle_zoom(cx));
        cx.cx.notify();
    }

    /// Exchange with Next Pane
    #[command(id = "pane.exchange")]
    fn exchange(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        // Vim's <C-w>x: the pane that takes the active one's place is
        // active, so focus stays where it was on screen.
        let Cx { window, cx } = cx;
        let workspace = self.workspace().clone();
        if let Some(other) = workspace.update(*cx, |workspace, cx| workspace.exchange(window, cx)) {
            self.activate(other, window, cx);
        }
    }

    /// Move to New Window
    #[command(id = "pane.move_to_new_window")]
    fn move_to_new_window(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        // A window on the same folder, with the active tab's file open at
        // its caret; the tab closes here ([`Pane::move_active_to_new_window`]).
        let root = self.root().map(std::path::Path::to_owned);
        let Cx { window, cx } = cx;
        self.pane().clone().update(*cx, |pane, cx| {
            pane.move_active_to_new_window(root, window, cx)
        });
    }

    /// Focus Next Pane
    #[command(id = "pane.focus_next")]
    fn focus_next(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.focus_next_pane(true, cx.window, cx.cx);
    }

    /// Focus Previous Pane
    #[command(id = "pane.focus_previous")]
    fn focus_previous(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.focus_next_pane(false, cx.window, cx.cx);
    }

    /// Focus First Editor Group
    #[command(id = "pane.focus_group1")]
    fn focus_group1(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.focus_group(1, cx.window, cx.cx);
    }

    /// Focus Second Editor Group
    #[command(id = "pane.focus_group2")]
    fn focus_group2(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.focus_group(2, cx.window, cx.cx);
    }

    /// Focus Third Editor Group
    #[command(id = "pane.focus_group3")]
    fn focus_group3(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.focus_group(3, cx.window, cx.cx);
    }

    /// Focus Fourth Editor Group
    #[command(id = "pane.focus_group4")]
    fn focus_group4(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.focus_group(4, cx.window, cx.cx);
    }

    /// Focus Left of Dock
    #[command(id = "dock.focus_left")]
    fn focus_left_of_dock(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.focus_from_dock(Direction::Left, cx.window, cx.cx);
    }

    /// Focus Right of Dock
    #[command(id = "dock.focus_right")]
    fn focus_right_of_dock(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.focus_from_dock(Direction::Right, cx.window, cx.cx);
    }

    /// Focus Above Dock
    #[command(id = "dock.focus_up")]
    fn focus_above_dock(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.focus_from_dock(Direction::Up, cx.window, cx.cx);
    }

    /// Focus Below Dock
    #[command(id = "dock.focus_down")]
    fn focus_below_dock(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.focus_from_dock(Direction::Down, cx.window, cx.cx);
    }

    /// Focus Active Editor
    #[command(id = "dock.focus_editor")]
    fn focus_editor_from_dock_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.focus_editor_from_dock(cx.window, cx.cx);
    }

    /// Grow Dock
    #[command(id = "dock.grow")]
    fn grow_dock(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.resize_focused_dock(dock_layout::STEP, cx.window, cx.cx);
    }

    /// Shrink Dock
    #[command(id = "dock.shrink")]
    fn shrink_dock(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.resize_focused_dock(-dock_layout::STEP, cx.window, cx.cx);
    }

    /// Split Panel Right
    #[command(id = "dock.split_panel_right")]
    fn split_panel_right_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.split_panel_right(cx.window, cx.cx);
    }

    /// Move Tool Window to Next Group
    #[command(id = "dock.move_panel_to_next_group")]
    fn move_panel_to_next_group(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.move_panel_to_group(1, cx.window, cx.cx);
    }

    /// Move Tool Window to Previous Group
    #[command(id = "dock.move_panel_to_previous_group")]
    fn move_panel_to_previous_group(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.move_panel_to_group(-1, cx.window, cx.cx);
    }

    /// Join Panel Groups
    #[command(id = "dock.join_panel_groups")]
    fn join_panel_groups_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.join_panel_groups(cx.window, cx.cx);
    }

    /// Focus Next Panel Group
    #[command(id = "dock.focus_next_panel_group")]
    fn focus_next_panel_group_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.focus_next_panel_group(cx.window, cx.cx);
    }

    /// Move Tool Window to Sidebar
    #[command(id = "dock.move_tool_window_to_sidebar")]
    fn move_tool_window_to_sidebar(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.move_tool_window_to(Place::Sidebar, cx.window, cx.cx);
    }

    /// Move Tool Window to Bottom Panel
    #[command(id = "dock.move_tool_window_to_bottom_panel")]
    fn move_tool_window_to_bottom_panel(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.move_tool_window_to(Place::Bottom, cx.window, cx.cx);
    }

    /// Move Terminal to Bottom
    #[command(id = "terminal.move_to_bottom")]
    fn move_terminal_to_bottom(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.move_terminal(DockPosition::Bottom, cx.cx);
    }

    /// Move Terminal to Left
    #[command(id = "terminal.move_to_left")]
    fn move_terminal_to_left(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.move_terminal(DockPosition::Left, cx.cx);
    }

    /// Move Terminal to Right
    #[command(id = "terminal.move_to_right")]
    fn move_terminal_to_right(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.move_terminal(DockPosition::Right, cx.cx);
    }

    /// Move Sidebar to Left
    #[command(id = "dock.move_sidebar_left")]
    fn move_sidebar_left(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.move_sidebar(DockPosition::Left, cx.cx);
    }

    /// Move Sidebar to Right
    #[command(id = "dock.move_sidebar_right")]
    fn move_sidebar_right(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.move_sidebar(DockPosition::Right, cx.cx);
    }

    /// Show Project
    #[command(id = "dock.show_project")]
    fn show_project(&mut self, cx: &mut Cx<Self>) {
        self.dock_command(DockOp::ShowProject, cx);
    }

    /// Toggle Dock
    #[command(id = "dock.toggle")]
    fn toggle_dock(&mut self, cx: &mut Cx<Self>) {
        self.dock_command(DockOp::Toggle, cx);
    }

    /// Find in Files
    #[command(id = "search.show")]
    fn find_in_files(&mut self, cx: &mut Cx<Self>) {
        self.dock_command(DockOp::ShowSearch, cx);
    }

    /// Replace in Files…
    ///
    /// The search panel does it itself while focused.
    #[command(id = "search.show_replace")]
    pub(crate) fn replace_in_files(&mut self, cx: &mut Cx<Self>) {
        self.dock_command(DockOp::ShowReplace, cx);
    }

    /// Replace All in Files
    ///
    /// The search panel does it itself while focused.
    #[command(id = "search.replace_all")]
    pub(crate) fn replace_all_in_files(&mut self, cx: &mut Cx<Self>) {
        self.dock_command(DockOp::ReplaceAll, cx);
    }

    /// Search: Ask the Codebase…
    ///
    /// Ranks the project's code for a question typed in a picker
    /// (ask_picker.rs). Not offered in a remote window: the index reads this
    /// machine's disk.
    #[command(id = "search.ask_codebase", context = "workbench && !remote")]
    fn ask_codebase_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.show_ask("", cx.window, cx.cx);
    }

    /// Show Changes
    #[command(id = "git.show_changes")]
    fn show_changes(&mut self, cx: &mut Cx<Self>) {
        self.dock_command(DockOp::ShowChanges, cx);
    }

    /// Refresh Changes
    #[command(id = "git.refresh")]
    fn refresh_changes(&mut self, cx: &mut Cx<Self>) {
        self.dock_command(DockOp::RefreshChanges, cx);
    }

    /// Show Outline
    #[command(id = "outline.show")]
    fn show_outline(&mut self, cx: &mut Cx<Self>) {
        self.dock_command(DockOp::ShowOutline, cx);
    }

    /// Reveal Active File in Project
    #[command(id = "project_panel.reveal_active")]
    fn reveal_active_file(&mut self, cx: &mut Cx<Self>) {
        self.in_context(crate::KEY_CONTEXT, cx, |this, _, cx| this.reveal_active(cx));
    }

    /// New…
    #[command(id = "project_panel.new_menu")]
    fn project_new_menu(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.show_new_menu(cx.window, cx.cx);
    }

    /// Find All References
    #[command(id = "nav.find_references")]
    fn find_all_references(&mut self, cx: &mut Cx<Self>) {
        self.in_context(crate::KEY_CONTEXT, cx, Self::find_references);
    }

    /// Select Previous Reference
    ///
    /// The References panel does it itself while focused.
    #[command(id = "references_panel.select_prev", context = "ReferencesPanel")]
    pub(crate) fn select_previous_reference(&mut self, cx: &mut Cx<Self>) {
        self.references_command(cx, |panel, _, cx| panel.select_by(-1, cx));
    }

    /// Select Next Reference
    ///
    /// The References panel does it itself while focused.
    #[command(id = "references_panel.select_next", context = "ReferencesPanel")]
    pub(crate) fn select_next_reference(&mut self, cx: &mut Cx<Self>) {
        self.references_command(cx, |panel, _, cx| panel.select_by(1, cx));
    }

    /// Select First Reference
    ///
    /// The References panel does it itself while focused.
    #[command(id = "references_panel.select_first", context = "ReferencesPanel")]
    pub(crate) fn select_first_reference(&mut self, cx: &mut Cx<Self>) {
        self.references_command(cx, |panel, _, cx| panel.select_end(false, cx));
    }

    /// Select Last Reference
    ///
    /// The References panel does it itself while focused.
    #[command(id = "references_panel.select_last", context = "ReferencesPanel")]
    pub(crate) fn select_last_reference(&mut self, cx: &mut Cx<Self>) {
        self.references_command(cx, |panel, _, cx| panel.select_end(true, cx));
    }

    /// Open Reference
    ///
    /// The References panel does it itself while focused.
    #[command(id = "references_panel.open", context = "ReferencesPanel")]
    pub(crate) fn open_reference(&mut self, cx: &mut Cx<Self>) {
        self.references_command(cx, ReferencesPanel::open_selected);
    }

    /// Show Problems
    #[command(id = "problems.show")]
    fn show_problems(&mut self, cx: &mut Cx<Self>) {
        self.dock_command(DockOp::Problems(ProblemsOp::Show), cx);
    }

    /// Show Runs
    #[command(id = "runs.show")]
    fn show_runs(&mut self, cx: &mut Cx<Self>) {
        self.dock_command(DockOp::ShowRuns, cx);
    }

    /// Select Next Problem
    #[command(id = "problems.select_next", context = "problems_panel")]
    fn select_next_problem(&mut self, cx: &mut Cx<Self>) {
        self.problems_command(ProblemsOp::SelectNext, cx);
    }

    /// Select Previous Problem
    #[command(id = "problems.select_previous", context = "problems_panel")]
    fn select_previous_problem(&mut self, cx: &mut Cx<Self>) {
        self.problems_command(ProblemsOp::SelectPrevious, cx);
    }

    /// Select First Problem
    #[command(id = "problems.select_first", context = "problems_panel")]
    fn select_first_problem(&mut self, cx: &mut Cx<Self>) {
        self.problems_command(ProblemsOp::SelectFirst, cx);
    }

    /// Select Last Problem
    #[command(id = "problems.select_last", context = "problems_panel")]
    fn select_last_problem(&mut self, cx: &mut Cx<Self>) {
        self.problems_command(ProblemsOp::SelectLast, cx);
    }

    /// Open Problem
    #[command(id = "problems.open", context = "problems_panel")]
    fn open_problem_command(&mut self, cx: &mut Cx<Self>) {
        self.problems_command(ProblemsOp::Open, cx);
    }

    /// Show AI Changes
    #[command(id = "ai.show_changes", context = "workbench && ai")]
    fn show_ai_changes(&mut self, cx: &mut Cx<Self>) {
        self.in_context(crate::KEY_CONTEXT, cx, |this, window, cx| {
            this.ai_changes_panel(cx);
            this.run_dock_op(DockOp::ShowAiChanges, window, cx)
        });
    }

    /// Review Latest Chat Changes
    ///
    /// Loads every file edit the open chat's latest reply proposes into the
    /// AI Changes panel, as the reply's Review Changes button does.
    #[command(id = "chat.review_latest_changes", context = "workbench && ai")]
    fn review_latest_chat_changes(&mut self, cx: &mut Cx<Self>) {
        self.in_context(crate::KEY_CONTEXT, cx, |this, window, cx| {
            if let Some(chat) = this.dock().read(cx).chat().cloned() {
                // The panel reads the workbench, which is being updated.
                window.defer(cx, move |window, cx| {
                    chat.update(cx, |chat, cx| chat.review_latest(window, cx))
                });
            }
        });
    }

    /// Accept All AI Changes
    #[command(id = "ai.changes_accept_all")]
    fn ai_changes_accept_all(&mut self, cx: &mut Cx<Self>) {
        self.ai_changes_command(AiChangesOp::AcceptAll, crate::KEY_CONTEXT, cx);
    }

    /// Reject All AI Changes
    #[command(id = "ai.changes_reject_all")]
    fn ai_changes_reject_all(&mut self, cx: &mut Cx<Self>) {
        self.ai_changes_command(AiChangesOp::RejectAll, crate::KEY_CONTEXT, cx);
    }

    /// Revert AI Turn
    #[command(id = "ai.changes_revert", context = "workbench && ai")]
    fn ai_changes_revert(&mut self, cx: &mut Cx<Self>) {
        self.ai_changes_command(AiChangesOp::Revert, crate::KEY_CONTEXT, cx);
    }

    /// Select Next AI Changed File
    #[command(id = "ai.changes_next_file", context = "ai_changes")]
    fn ai_changes_next_file(&mut self, cx: &mut Cx<Self>) {
        self.ai_changes_command(AiChangesOp::NextFile, ai_changes_panel::KEY_CONTEXT, cx);
    }

    /// Select Previous AI Changed File
    #[command(id = "ai.changes_previous_file", context = "ai_changes")]
    fn ai_changes_previous_file(&mut self, cx: &mut Cx<Self>) {
        self.ai_changes_command(AiChangesOp::PreviousFile, ai_changes_panel::KEY_CONTEXT, cx);
    }

    /// Go to Next Problem
    #[command(id = "diagnostics.next")]
    fn go_to_next_problem(&mut self, cx: &mut Cx<Self>) {
        self.problems_command(ProblemsOp::Next, cx);
    }

    /// Go to Previous Problem
    #[command(id = "diagnostics.previous")]
    fn go_to_previous_problem(&mut self, cx: &mut Cx<Self>) {
        self.problems_command(ProblemsOp::Previous, cx);
    }

    /// Toggle Status Bar
    #[command(id = "view.toggle_status_bar")]
    fn toggle_status_bar(&mut self, cx: &mut Cx<Self>) {
        self.set_status_bar_visible(!self.status_bar_visible(), cx.cx);
        persist::save_status_bar(self.status_bar_visible(), cx.cx);
    }

    /// Go to File
    #[command(id = "quick_open.toggle")]
    fn toggle_quick_open_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.toggle_quick_open(cx.window, cx.cx);
    }

    /// Go to Line/Column…
    #[command(id = "go_to_line.toggle")]
    fn toggle_go_to_line_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.toggle_go_to_line(cx.window, cx.cx);
    }

    /// Dismiss Notifications
    #[command(id = "toast.dismiss_all")]
    fn dismiss_notifications(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.toasts
            .update(cx.cx, |toasts, cx| toasts.dismiss_all(cx));
    }

    /// Show Notifications
    #[command(id = "notifications.show")]
    fn show_notifications(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        let window = &mut *cx.window;
        (self.inbox).update(cx.cx, |inbox, cx| inbox.toggle(window, cx));
        cx.cx.notify();
    }

    /// Toggle Notification Focus Mode
    #[command(id = "notifications.toggle_focus")]
    fn toggle_notification_focus(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        (self.toasts).update(cx.cx, |toasts, cx| toasts.toggle_focus_mode(cx));
    }

    /// Toast: Focus
    #[command(id = "toast.focus")]
    fn focus_toast(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        let window = &mut *cx.window;
        (self.toasts).update(cx.cx, |toasts, cx| toasts.focus_newest(window, cx));
    }

    /// Next Notification Button
    #[command(id = "toast.next_button", context = "toast", palette = false)]
    fn next_toast_button(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        let window = &mut *cx.window;
        (self.toasts).update(cx.cx, |toasts, cx| toasts.move_focus(false, window, cx));
    }

    /// Previous Notification Button
    #[command(id = "toast.previous_button", context = "toast", palette = false)]
    fn previous_toast_button(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        let window = &mut *cx.window;
        (self.toasts).update(cx.cx, |toasts, cx| toasts.move_focus(true, window, cx));
    }

    /// Dismiss Notification
    #[command(id = "toast.dismiss", context = "toast", palette = false)]
    fn dismiss_focused_toast(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        let window = &mut *cx.window;
        (self.toasts).update(cx.cx, |toasts, cx| toasts.dismiss_focused(window, cx));
    }

    /// Show Config Problems
    #[command(id = "workbench.show_config_problems")]
    fn show_config_problems_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.show_config_problems(cx.window, cx.cx);
    }

    /// Breadcrumbs: Pick from Folder
    #[command(id = "workbench.pick_breadcrumb_path")]
    fn pick_breadcrumb_path(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        let Cx { window, cx } = cx;
        (self.pane().clone()).update(*cx, |pane, cx| pane.pick_breadcrumb_path(window, cx));
    }

    /// Breadcrumbs: Pick Symbol
    #[command(id = "workbench.pick_breadcrumb_symbol")]
    fn pick_breadcrumb_symbol(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        let Cx { window, cx } = cx;
        (self.pane().clone()).update(*cx, |pane, cx| pane.pick_breadcrumb_symbol(window, cx));
    }

    /// Toggle Breadcrumbs
    #[command(id = "view.toggle_breadcrumbs")]
    fn toggle_breadcrumbs_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.toggle_breadcrumbs(cx.cx);
    }

    /// Change Language Mode…
    #[command(id = "language.select")]
    fn select_language_mode(&mut self, cx: &mut Cx<Self>) {
        self.select_language(cx.window, cx.cx);
    }

    /// Insert Snippet
    #[command(id = "workbench.insert_snippet")]
    fn insert_snippet_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.insert_snippet(cx.window, cx.cx);
    }

    /// Configure User Snippets
    #[command(id = "workbench.configure_snippets")]
    fn configure_snippets_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.configure_snippets(cx.window, cx.cx);
    }

    /// Change File Encoding
    #[command(id = "workbench.change_encoding")]
    fn change_encoding_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.change_encoding(cx.window, cx.cx);
    }

    /// Change End of Line Sequence…
    #[command(id = "workbench.change_line_ending")]
    fn change_line_ending_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.change_line_ending(cx.window, cx.cx);
    }

    /// Reopen Editor with Encoding…
    #[command(id = "workbench.reopen_with_encoding")]
    fn reopen_with_encoding_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.pick_encoding_for_active(EncodingAction::Reopen, cx.window, cx.cx);
    }

    /// Save with Encoding…
    #[command(id = "workbench.save_with_encoding")]
    fn save_with_encoding_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.pick_encoding_for_active(EncodingAction::Save, cx.window, cx.cx);
    }

    /// Change Color Theme…
    #[command(id = "theme.select")]
    fn select_color_theme(&mut self, cx: &mut Cx<Self>) {
        self.select_theme(cx.window, cx.cx);
    }

    /// Extensions: Show Installed
    #[command(id = "workbench.show_extensions")]
    fn show_extensions_command(&mut self, cx: &mut Cx<Self>) {
        self.show_extensions(cx.window, cx.cx);
    }

    /// Extensions: Revoke Plugin Grants
    #[command(id = "workbench.revoke_plugin_grants")]
    fn revoke_plugin_grants(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.pick_plugin(Purpose::RevokeGrants, cx.window, cx.cx);
    }

    /// Extensions: Uninstall Plugin
    #[command(id = "workbench.uninstall_plugin")]
    fn uninstall_plugin(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.pick_plugin(Purpose::Uninstall, cx.window, cx.cx);
    }

    /// Extensions: Clear Plugin Data
    #[command(id = "workbench.clear_plugin_data")]
    fn clear_plugin_data(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.pick_plugin(Purpose::ClearData, cx.window, cx.cx);
    }

    /// Extensions: Install from File or Folder…
    #[command(id = "workbench.install_extension")]
    fn install_extension_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.install_extension(cx.window, cx.cx);
    }

    /// Extensions: Install Plugin from Registry…
    #[command(id = "workbench.install_plugin_from_registry")]
    fn install_plugin_from_registry_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.pick_registry_plugin(cx.window, cx.cx);
    }

    /// Extensions: Install Folder for Development…
    #[command(id = "workbench.link_extension_folder")]
    fn link_extension_folder_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.link_extension_folder(cx.window, cx.cx);
    }

    /// Extensions: Show Plugin Log
    #[command(id = "workbench.show_plugin_log")]
    fn show_plugin_log_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.pick_plugin(Purpose::ShowLog, cx.window, cx.cx);
    }

    /// Go to Definition
    #[command(id = "nav.goto_definition")]
    fn go_to_definition(&mut self, cx: &mut Cx<Self>) {
        // Over a language server's link, as a cmd-click there is, the link
        // opens instead.
        let source = kiln::current_invocation(cx.cx).map(|invocation| invocation.source);
        if self.open_link_for_definition(source, cx.window, cx.cx) {
            return self.ran(cx);
        }
        self.nav_command(NavOp::GotoDefinition, cx);
    }

    /// Peek Definition
    #[command(id = "editor.peek_definition", context = "editor")]
    fn peek_definition(&mut self, cx: &mut Cx<Self>) {
        self.in_editor(cx, |this, window, cx| {
            this.run_nav_op(NavOp::PeekDefinition, window, cx)
        });
    }

    /// Peek References
    #[command(id = "editor.peek_references", context = "editor")]
    fn peek_references_command(&mut self, cx: &mut Cx<Self>) {
        self.in_editor(cx, Self::peek_references);
    }

    /// CSV: Toggle Aligned Columns
    ///
    /// Turns the active csv or tsv editor's aligned columns and pinned
    /// header off, or back on (`csv_table.rs`).
    #[command(id = "csv.toggle_table_mode", context = "editor && csv")]
    fn csv_toggle_table_mode(&mut self, cx: &mut Cx<Self>) {
        self.in_editor(cx, |this, _, cx| this.toggle_csv_table_mode(cx));
    }

    /// Log: Toggle Log Mode
    ///
    /// Turns the active editor's log mode off, or on, whatever its file
    /// (`log_mode.rs`).
    #[command(id = "log.toggle_log_mode", context = "editor")]
    fn log_toggle_log_mode(&mut self, cx: &mut Cx<Self>) {
        self.in_editor(cx, |this, _, cx| this.toggle_log_mode(cx));
    }

    /// Notebook: Run Cell
    ///
    /// The cell holding the caret, or with args `row`, as its header's Run
    /// Cell sends it, the cell at that row, in the file's kernel.
    #[command(id = "notebook.run_cell", context = "editor && notebook")]
    fn notebook_run_cell(&mut self, cx: &mut Cx<Self>) {
        let row = invocation_row(cx);
        self.in_editor(cx, |this, _, cx| {
            this.notebook(NotebookOp::RunCell, row, cx)
        });
    }

    /// Notebook: Run Cell and Advance
    ///
    /// Runs the caret's cell and moves the caret to the next cell's first row;
    /// at the last cell, to a new `# %%` cell added after it.
    #[command(id = "notebook.run_cell_and_advance", context = "editor && notebook")]
    fn notebook_run_cell_and_advance(&mut self, cx: &mut Cx<Self>) {
        let row = invocation_row(cx);
        self.in_editor(cx, |this, _, cx| {
            this.notebook(NotebookOp::RunCellAndAdvance, row, cx)
        });
    }

    /// Notebook: Run Cell and Below
    ///
    /// The caret's cell (or `row`'s) and every code cell after it, queued.
    #[command(id = "notebook.run_below", context = "editor && notebook")]
    fn notebook_run_below(&mut self, cx: &mut Cx<Self>) {
        let row = invocation_row(cx);
        self.in_editor(cx, |this, _, cx| {
            this.notebook(NotebookOp::RunBelow, row, cx)
        });
    }

    /// Notebook: Run All Cells
    #[command(id = "notebook.run_all", context = "editor && notebook")]
    fn notebook_run_all(&mut self, cx: &mut Cx<Self>) {
        let row = invocation_row(cx);
        self.in_editor(cx, |this, _, cx| this.notebook(NotebookOp::RunAll, row, cx));
    }

    /// Notebook: Interrupt Kernel
    ///
    /// Ends the running cell with a `KeyboardInterrupt`.
    #[command(id = "notebook.interrupt", context = "editor && notebook")]
    fn notebook_interrupt(&mut self, cx: &mut Cx<Self>) {
        let row = invocation_row(cx);
        self.in_editor(cx, |this, _, cx| {
            this.notebook(NotebookOp::Interrupt, row, cx)
        });
    }

    /// Notebook: Restart Kernel
    ///
    /// Stops the file's kernel, its outputs kept but stale: the next run
    /// starts a new one, with nothing defined.
    #[command(id = "notebook.restart_kernel", context = "editor && notebook")]
    fn notebook_restart_kernel(&mut self, cx: &mut Cx<Self>) {
        let row = invocation_row(cx);
        self.in_editor(cx, |this, _, cx| {
            this.notebook(NotebookOp::RestartKernel, row, cx)
        });
    }

    /// Notebook: Clear All Outputs
    #[command(id = "notebook.clear_outputs", context = "editor && notebook")]
    fn notebook_clear_outputs(&mut self, cx: &mut Cx<Self>) {
        let row = invocation_row(cx);
        self.in_editor(cx, |this, _, cx| {
            this.notebook(NotebookOp::ClearOutputs, row, cx)
        });
    }

    /// Notebook: Clear Cell Output
    ///
    /// The caret's cell's (or `row`'s).
    #[command(id = "notebook.clear_cell_output", context = "editor && notebook")]
    fn notebook_clear_cell_output(&mut self, cx: &mut Cx<Self>) {
        let row = invocation_row(cx);
        self.in_editor(cx, |this, _, cx| {
            this.notebook(NotebookOp::ClearCellOutput, row, cx)
        });
    }

    /// Notebook: Show All Output
    ///
    /// Shows every row of the caret's cell's (or `row`'s) output, past the
    /// first 30.
    #[command(id = "notebook.show_all_output", context = "editor && notebook")]
    fn notebook_show_all_output(&mut self, cx: &mut Cx<Self>) {
        let row = invocation_row(cx);
        self.in_editor(cx, |this, _, cx| {
            this.notebook(NotebookOp::ShowAllOutput, row, cx)
        });
    }

    /// Notebook: Trust Folder to Run Cells
    ///
    /// Asks whether to trust the folder that keeps the active file's cells
    /// from running: the file's own, or where its kernel runs.
    #[command(id = "notebook.trust_folder", context = "editor && notebook")]
    fn notebook_trust_folder_command(&mut self, cx: &mut Cx<Self>) {
        self.in_editor(cx, Self::notebook_trust_folder);
    }

    /// Toggle Reading Mode
    ///
    /// In a hex or image viewer, it says why it doesn't apply there.
    #[command(
        id = "editor.toggle_reading_mode",
        context = "editor || ImageViewer || HexViewer"
    )]
    fn toggle_reading_mode_command(&mut self, cx: &mut Cx<Self>) {
        let peek = ContextPredicate::identifier(crate::peek::KEY_CONTEXT);
        let in_peek = kiln::current_invocation(cx.cx)
            .is_some_and(|invocation| peek.eval(&invocation.context));
        let context = verbatim!("editor || ImageViewer || HexViewer");
        self.in_context(context, cx, move |this, window, cx| {
            this.toggle_reading_mode(in_peek, window, cx)
        });
    }

    /// Close Peek
    #[command(id = "peek.close", context = "peek || peek_shown")]
    fn close_peek_command(&mut self, cx: &mut Cx<Self>) {
        self.in_context(verbatim!("peek || peek_shown"), cx, Self::close_peek);
    }

    /// Open Peeked Definition
    #[command(id = "peek.open", context = "peek")]
    fn open_from_peek_command(&mut self, cx: &mut Cx<Self>) {
        self.in_context(crate::peek::KEY_CONTEXT, cx, Self::open_from_peek);
    }

    /// Apply Inlay Hint
    ///
    /// Applies the edits of the inlay hint at or nearest the caret on its
    /// line, as a double-click on the hint does.
    #[command(id = "editor.apply_inlay_hint", context = "editor")]
    fn apply_inlay_hint(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.in_editor(cx, |this, _, cx| {
            if let Some(editor) = this.active_editor(cx).cloned() {
                editor.update(cx, |editor, cx| editor.apply_inlay_hint_at_caret(cx));
            }
        });
    }

    /// Open Link
    #[command(id = "editor.open_link", context = "editor")]
    fn open_link(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.in_editor(cx, |this, window, cx| this.open_link_at_caret(window, cx));
    }

    /// Go to Declaration
    #[command(id = "nav.goto_declaration")]
    fn go_to_declaration(&mut self, cx: &mut Cx<Self>) {
        self.nav_command(NavOp::Related(Related::Declaration), cx);
    }

    /// Go to Type Definition
    #[command(id = "nav.goto_type_definition")]
    fn go_to_type_definition(&mut self, cx: &mut Cx<Self>) {
        self.nav_command(NavOp::Related(Related::TypeDefinition), cx);
    }

    /// Go to Implementations
    #[command(id = "nav.goto_implementation")]
    fn go_to_implementation(&mut self, cx: &mut Cx<Self>) {
        self.nav_command(NavOp::Related(Related::Implementation), cx);
    }

    /// Show Call Hierarchy
    #[command(id = "nav.show_call_hierarchy")]
    fn show_call_hierarchy_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.show_call_hierarchy(cx.window, cx.cx);
    }

    /// Show Type Hierarchy
    #[command(id = "nav.show_type_hierarchy")]
    fn show_type_hierarchy_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.show_type_hierarchy(cx.window, cx.cx);
    }

    /// Show Lean Goals
    #[command(id = "lean.show_goals")]
    fn show_lean_goals_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.show_lean_goals(cx.window, cx.cx);
    }

    /// Toggle Undo Tree
    #[command(id = "undo_tree.toggle")]
    fn toggle_undo_tree_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.toggle_undo_tree(cx.window, cx.cx);
    }

    /// Show Undo Tree
    #[command(id = "undo_tree.show")]
    fn show_undo_tree_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.show_undo_tree(cx.window, cx.cx);
    }

    // The Databases panel's (databases_panel.rs). Not offered in a remote
    // window: hidden from its palette, and run there they show a notice.

    /// Database: Show Databases
    #[command(id = "database.show", context = "workbench && !remote")]
    fn show_databases_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.show_databases(cx.window, cx.cx);
    }

    /// Database: Add SQLite Database…
    #[command(id = "database.add_sqlite", context = "workbench && !remote")]
    fn add_sqlite_database_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.add_sqlite_database(cx.window, cx.cx);
    }

    /// Database: Remove Connection
    #[command(id = "database.remove", context = "workbench && !remote")]
    fn remove_database_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.remove_database(cx.cx);
    }

    /// Database: Rename Connection…
    #[command(id = "database.rename", context = "workbench && !remote")]
    fn rename_database_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.rename_database(cx.window, cx.cx);
    }

    /// Database: Refresh
    #[command(id = "database.refresh", context = "workbench && !remote")]
    fn refresh_database_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.refresh_database(cx.cx);
    }

    /// Database: Copy Name
    #[command(id = "database.copy_name", context = "workbench && !remote")]
    fn copy_database_name_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.copy_database_name(cx.cx);
    }

    /// Database: Open Table
    ///
    /// Shows every row of the table or view selected in the Databases
    /// panel, in a results grid below (`sql_run.rs`).
    #[command(id = "database.open_table", context = "workbench && !remote")]
    fn open_database_table_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.open_database_table(cx.window, cx.cx);
    }

    /// Database: Toggle Read-Only
    ///
    /// Makes the connection selected in the Databases panel, or the active
    /// SQL file's, refuse statements that write, or lets them run again.
    #[command(id = "database.toggle_read_only", context = "workbench && !remote")]
    fn toggle_database_read_only_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.toggle_database_read_only(cx.window, cx.cx);
    }

    /// Database: Toggle Production
    ///
    /// Marks the connection selected in the Databases panel, or the active
    /// SQL file's, as production, where statements that write ask first, or
    /// unmarks it.
    #[command(id = "database.toggle_production", context = "workbench && !remote")]
    fn toggle_database_production_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.toggle_database_production(cx.window, cx.cx);
    }

    // Running SQL from a `.sql` editor (sql_run.rs).

    /// Database: Run Statement
    ///
    /// Runs the statement at the caret, or the selection's statements,
    /// against the file's connection, with the results in a grid below the
    /// editor. Asks for a connection first if the file has none.
    #[command(id = "sql.run", context = "editor && sql && !remote")]
    fn run_sql_command(&mut self, cx: &mut Cx<Self>) {
        self.in_editor(cx, Self::run_sql);
    }

    /// Database: Choose Connection for This File…
    ///
    /// Picks the saved connection the active `.sql` file's statements run
    /// against, or adds a SQLite database for it.
    #[command(id = "sql.choose_connection", context = "editor && sql && !remote")]
    fn choose_sql_connection_command(&mut self, cx: &mut Cx<Self>) {
        self.in_editor(cx, |this, window, cx| {
            this.choose_sql_connection(crate::sql_run::Then::Nothing, window, cx)
        });
    }

    /// Database: Cancel Query
    ///
    /// Stops the statement running in the active results view, or in the
    /// active editor's.
    #[command(id = "sql.cancel", context = "workbench && !remote")]
    fn cancel_sql_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.cancel_sql(cx.cx);
    }

    // Query History (sql_history.rs).

    /// Database: Query History…
    ///
    /// Lists the statements run, newest first. Enter puts the selected one
    /// at the caret of the SQL editor; Alt-Enter runs it too.
    #[command(id = "sql.history", context = "workbench && !remote")]
    fn query_history_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.show_query_history(cx.window, cx.cx);
    }

    /// Database: Clear Query History
    ///
    /// Asks, then forgets every statement run.
    #[command(id = "sql.clear_history", context = "workbench && !remote")]
    fn clear_query_history_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.clear_query_history(cx.window, cx.cx);
    }

    // Clipboard history (clipboard_picker.rs).

    /// Clipboard: Paste from History…
    ///
    /// Lists what was copied, cut or yanked, pinned entries first, then
    /// newest first. Enter pastes the selected one into the editor it was
    /// opened from; with none, puts it on the clipboard.
    #[command(id = "clipboard.show_history")]
    fn show_clipboard_history_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.show_clipboard_history(cx.window, cx.cx);
    }

    /// Clipboard: Clear History
    ///
    /// Forgets every entry; with pinned ones, asks first whether they go too.
    #[command(id = "clipboard.clear_history")]
    fn clear_clipboard_history_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.clear_clipboard_history(cx.window, cx.cx);
    }

    /// Clipboard: Paste as Plain Text
    ///
    /// The picker's (clipboard_picker.rs): nothing unless it shows.
    #[command(
        id = "clipboard.paste_plain",
        context = "picker && clipboard_history",
        palette = false
    )]
    fn clipboard_paste_plain(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.clipboard_picker_command(PickerCommand::PastePlain, cx.window, cx.cx);
    }

    /// Clipboard: Pin or Unpin Entry
    ///
    /// The picker's (clipboard_picker.rs): nothing unless it shows.
    #[command(
        id = "clipboard.toggle_pin",
        context = "picker && clipboard_history",
        palette = false
    )]
    fn clipboard_toggle_pin(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.clipboard_picker_command(PickerCommand::TogglePin, cx.window, cx.cx);
    }

    /// Clipboard: Remove Entry
    ///
    /// The picker's (clipboard_picker.rs): nothing unless it shows.
    #[command(
        id = "clipboard.remove_entry",
        context = "picker && clipboard_history",
        palette = false
    )]
    fn clipboard_remove_entry(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.clipboard_picker_command(PickerCommand::Remove, cx.window, cx.cx);
    }

    // A results view's (query_results_view.rs).

    /// Results: Copy Loaded Rows as TSV
    ///
    /// Copies the loaded rows of the active results view, or of the active
    /// editor's, under their column names, tab-separated.
    #[command(id = "results.copy_rows_tsv", context = "workbench && !remote")]
    fn copy_result_rows_tsv_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        if let Some(view) = self.shown_results(cx.cx) {
            view.update(cx.cx, |view, cx| view.copy_rows(CopyFormat::Tsv, cx));
        }
    }

    /// Results: Copy Loaded Rows as CSV
    ///
    /// Copies the loaded rows of the active results view, or of the active
    /// editor's, under their column names, as CSV.
    #[command(id = "results.copy_rows_csv", context = "workbench && !remote")]
    fn copy_result_rows_csv_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        if let Some(view) = self.shown_results(cx.cx) {
            view.update(cx.cx, |view, cx| view.copy_rows(CopyFormat::Csv, cx));
        }
    }

    /// Results: Copy Loaded Rows as JSON
    ///
    /// Copies the loaded rows of the active results view, or of the active
    /// editor's, as a JSON array of objects keyed by column name.
    #[command(id = "results.copy_rows_json", context = "workbench && !remote")]
    fn copy_result_rows_json_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        if let Some(view) = self.shown_results(cx.cx) {
            view.update(cx.cx, |view, cx| view.copy_rows(CopyFormat::Json, cx));
        }
    }

    /// Results: Export Results…
    ///
    /// Runs the query of the active results view, or of the active editor's,
    /// again and writes every row to a CSV or JSON file.
    #[command(id = "results.export", context = "workbench && !remote")]
    fn export_results_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        if let Some(view) = self.shown_results(cx.cx) {
            view.update(cx.cx, |view, view_cx| view.export(cx.window, view_cx));
        }
    }

    /// Toggle Incoming and Outgoing Calls
    #[command(id = "hierarchy.toggle_direction")]
    fn toggle_hierarchy_direction_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.toggle_hierarchy_direction(cx.window, cx.cx);
    }

    /// Go to Symbol in File…
    #[command(id = "nav.document_symbols")]
    fn document_symbols(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.toggle_document_symbols(cx.window, cx.cx);
    }

    /// Go to Symbol in Workspace…
    #[command(id = "nav.workspace_symbols")]
    fn workspace_symbols(&mut self, cx: &mut Cx<Self>) {
        self.nav_command(NavOp::WorkspaceSymbols, cx);
    }

    /// Go Back
    #[command(id = "nav.back")]
    fn go_back(&mut self, cx: &mut Cx<Self>) {
        self.nav_command(NavOp::Back, cx);
    }

    /// Go Forward
    #[command(id = "nav.forward")]
    fn go_forward(&mut self, cx: &mut Cx<Self>) {
        self.nav_command(NavOp::Forward, cx);
    }

    /// Open Recent…
    #[command(id = "workbench.open_recent")]
    fn open_recent(&mut self, cx: &mut Cx<Self>) {
        self.recent_command(RecentOp::Open, cx);
    }

    /// Clear Recently Opened
    #[command(id = "workbench.clear_recent")]
    fn clear_recent(&mut self, cx: &mut Cx<Self>) {
        self.recent_command(RecentOp::Clear, cx);
    }

    /// Open Recent in New Window
    #[command(id = "recent.open_in_new_window", context = "picker", palette = false)]
    fn open_recent_in_new_window(&mut self, cx: &mut Cx<Self>) {
        self.recent_command(RecentOp::OpenInNewWindow, cx);
    }

    /// Harpoon: Add File
    #[command(id = "workbench.harpoon_add")]
    fn harpoon_add_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.harpoon_add(cx.cx);
    }

    /// Harpoon: Show List
    #[command(id = "workbench.harpoon_toggle_list")]
    fn harpoon_toggle_list_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.harpoon_toggle_list(cx.window, cx.cx);
    }

    /// Harpoon: Remove File
    #[command(id = "workbench.harpoon_remove_current")]
    fn harpoon_remove_current_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.harpoon_remove_current(cx.cx);
    }

    /// Harpoon: Jump to File 1
    #[command(id = "workbench.harpoon_jump1")]
    fn harpoon_jump1(&mut self, cx: &mut Cx<Self>) {
        self.harpoon_jump_command(1, cx);
    }

    /// Harpoon: Jump to File 2
    #[command(id = "workbench.harpoon_jump2")]
    fn harpoon_jump2(&mut self, cx: &mut Cx<Self>) {
        self.harpoon_jump_command(2, cx);
    }

    /// Harpoon: Jump to File 3
    #[command(id = "workbench.harpoon_jump3")]
    fn harpoon_jump3(&mut self, cx: &mut Cx<Self>) {
        self.harpoon_jump_command(3, cx);
    }

    /// Harpoon: Jump to File 4
    #[command(id = "workbench.harpoon_jump4")]
    fn harpoon_jump4(&mut self, cx: &mut Cx<Self>) {
        self.harpoon_jump_command(4, cx);
    }

    /// Harpoon: Jump to File 5
    #[command(id = "workbench.harpoon_jump5")]
    fn harpoon_jump5(&mut self, cx: &mut Cx<Self>) {
        self.harpoon_jump_command(5, cx);
    }

    /// Harpoon: Jump to File 6
    #[command(id = "workbench.harpoon_jump6")]
    fn harpoon_jump6(&mut self, cx: &mut Cx<Self>) {
        self.harpoon_jump_command(6, cx);
    }

    /// Harpoon: Jump to File 7
    #[command(id = "workbench.harpoon_jump7")]
    fn harpoon_jump7(&mut self, cx: &mut Cx<Self>) {
        self.harpoon_jump_command(7, cx);
    }

    /// Harpoon: Jump to File 8
    #[command(id = "workbench.harpoon_jump8")]
    fn harpoon_jump8(&mut self, cx: &mut Cx<Self>) {
        self.harpoon_jump_command(8, cx);
    }

    /// Harpoon: Jump to File 9
    #[command(id = "workbench.harpoon_jump9")]
    fn harpoon_jump9(&mut self, cx: &mut Cx<Self>) {
        self.harpoon_jump_command(9, cx);
    }

    /// Tasks: Run Task…
    #[command(id = "tasks.run")]
    fn run_task_command(&mut self, cx: &mut Cx<Self>) {
        self.pick_task(cx.window, cx.cx);
    }

    /// Tasks: Rerun Last Task
    #[command(id = "tasks.rerun_last")]
    fn rerun_last_task_command(&mut self, cx: &mut Cx<Self>) {
        self.rerun_last_task(cx.window, cx.cx);
    }

    /// Tasks: Run Build Task
    #[command(id = "tasks.run_build")]
    fn run_build_task_command(&mut self, cx: &mut Cx<Self>) {
        self.run_build_task(cx.window, cx.cx);
    }

    /// Debug: Start Debugging
    ///
    /// With args `configuration`, a launch configuration's name, as the
    /// title bar's run widget's Debug button sends it, starts that one
    /// afresh; without, it continues a stopped session or shows the
    /// configuration picker.
    #[command(id = "debug.start")]
    fn debug_start_command(&mut self, cx: &mut Cx<Self>) {
        let configuration = kiln::current_invocation(cx.cx).and_then(|invocation| {
            let name = invocation.args.get("configuration")?.as_str()?;
            Some(name.to_owned())
        });
        match configuration {
            Some(name) => self.start_debugging(name, cx.window, cx.cx),
            None => self.debug_start(cx.window, cx.cx),
        }
    }

    /// Debug: Stop
    #[command(id = "debug.stop")]
    fn debug_stop_command(&mut self, cx: &mut Cx<Self>) {
        self.debug_stop(cx.cx);
    }

    /// Debug: Rerun Last Session
    #[command(id = "debug.rerun_last")]
    fn debug_rerun_last_command(&mut self, cx: &mut Cx<Self>) {
        self.debug_rerun_last(cx.window, cx.cx);
    }

    /// Debug: Show Adapter Log
    #[command(id = "debug.show_log")]
    fn debug_show_log_command(&mut self, cx: &mut Cx<Self>) {
        self.debug_show_log(cx.window, cx.cx);
    }

    /// Debug: Continue
    #[command(id = "debug.continue")]
    fn debug_continue_command(&mut self, cx: &mut Cx<Self>) {
        self.debug_resume(fe_dap::Resume::Continue, cx.cx);
    }

    /// Debug: Pause
    #[command(id = "debug.pause")]
    fn debug_pause_command(&mut self, cx: &mut Cx<Self>) {
        self.debug_pause(cx.cx);
    }

    /// Debug: Step Over
    #[command(id = "debug.step_over")]
    fn debug_step_over_command(&mut self, cx: &mut Cx<Self>) {
        self.debug_resume(fe_dap::Resume::Next, cx.cx);
    }

    /// Debug: Step Into
    #[command(id = "debug.step_into")]
    fn debug_step_into_command(&mut self, cx: &mut Cx<Self>) {
        self.debug_resume(fe_dap::Resume::StepIn, cx.cx);
    }

    /// Debug: Step Out
    #[command(id = "debug.step_out")]
    fn debug_step_out_command(&mut self, cx: &mut Cx<Self>) {
        self.debug_resume(fe_dap::Resume::StepOut, cx.cx);
    }

    /// Debug: Restart
    #[command(id = "debug.restart")]
    fn debug_restart_command(&mut self, cx: &mut Cx<Self>) {
        self.debug_restart(cx.cx);
    }

    /// Debug: Run to Cursor
    #[command(id = "debug.run_to_cursor")]
    fn debug_run_to_cursor_command(&mut self, cx: &mut Cx<Self>) {
        self.debug_run_to_cursor(cx.cx);
    }

    /// Debug: Start with Arguments…
    #[command(id = "debug.start_with_args")]
    fn debug_start_with_args_command(&mut self, cx: &mut Cx<Self>) {
        self.debug_start_with_args(cx.window, cx.cx);
    }

    /// Debug: Show Session…
    #[command(id = "debug.show_session")]
    fn debug_show_session_command(&mut self, cx: &mut Cx<Self>) {
        self.debug_show_session(cx.window, cx.cx);
    }

    /// Debug: Toggle Breakpoint
    #[command(id = "debug.toggle_breakpoint")]
    fn debug_toggle_breakpoint_command(&mut self, cx: &mut Cx<Self>) {
        self.debug_toggle_breakpoint(cx.cx);
    }

    /// Debug: Enable or Disable Breakpoint
    #[command(id = "debug.toggle_breakpoint_enabled")]
    fn debug_toggle_breakpoint_enabled_command(&mut self, cx: &mut Cx<Self>) {
        self.debug_toggle_breakpoint_enabled(cx.cx);
    }

    /// Debug: Remove All Breakpoints
    #[command(id = "debug.remove_all_breakpoints")]
    fn debug_remove_all_breakpoints_command(&mut self, cx: &mut Cx<Self>) {
        self.debug_remove_all_breakpoints(cx.cx);
    }

    // Bookmarks (bookmarks.rs). Not offered in a remote window; run there,
    // with no root, or on a file outside it, they say only files in the
    // project folder can be bookmarked. Next and Previous say there's no
    // bookmark to go to; Go to Bookmark… (bookmarks_picker.rs) says to open
    // a folder.

    /// Bookmarks: Toggle Bookmark
    #[command(id = "bookmarks.toggle", context = "workbench && !remote")]
    fn toggle_bookmark_command(&mut self, cx: &mut Cx<Self>) {
        self.toggle_bookmark(cx.cx);
    }

    /// Bookmarks: Add Named Bookmark…
    #[command(id = "bookmarks.add_named", context = "workbench && !remote")]
    fn add_named_bookmark_command(&mut self, cx: &mut Cx<Self>) {
        self.add_named_bookmark(cx.window, cx.cx);
    }

    /// Bookmarks: Clear Bookmarks in File
    #[command(id = "bookmarks.clear_file", context = "workbench && !remote")]
    fn clear_file_bookmarks_command(&mut self, cx: &mut Cx<Self>) {
        self.clear_file_bookmarks(cx.cx);
    }

    /// Bookmarks: Clear All Bookmarks
    #[command(id = "bookmarks.clear_all", context = "workbench && !remote")]
    fn clear_all_bookmarks_command(&mut self, cx: &mut Cx<Self>) {
        self.clear_all_bookmarks(cx.window, cx.cx);
    }

    /// Bookmarks: Next Bookmark
    #[command(id = "bookmarks.next", context = "workbench && !remote")]
    fn next_bookmark_command(&mut self, cx: &mut Cx<Self>) {
        self.go_to_next_bookmark(true, cx.window, cx.cx);
    }

    /// Bookmarks: Previous Bookmark
    #[command(id = "bookmarks.previous", context = "workbench && !remote")]
    fn previous_bookmark_command(&mut self, cx: &mut Cx<Self>) {
        self.go_to_next_bookmark(false, cx.window, cx.cx);
    }

    /// Bookmarks: Go to Bookmark…
    #[command(id = "bookmarks.list", context = "workbench && !remote")]
    fn list_bookmarks_command(&mut self, cx: &mut Cx<Self>) {
        self.show_bookmarks_picker(cx.window, cx.cx);
    }

    /// Debug: Select Caller Frame
    #[command(id = "debug.frame_up")]
    fn debug_frame_up_command(&mut self, cx: &mut Cx<Self>) {
        self.debug_move_frame(1, cx.window, cx.cx);
    }

    /// Debug: Select Callee Frame
    #[command(id = "debug.frame_down")]
    fn debug_frame_down_command(&mut self, cx: &mut Cx<Self>) {
        self.debug_move_frame(-1, cx.window, cx.cx);
    }

    /// Debug: Toggle Debug Tool Window
    #[command(id = "debug.show_panels")]
    fn debug_show_panels_command(&mut self, cx: &mut Cx<Self>) {
        self.toggle_debug_panel(cx.window, cx.cx);
    }

    /// Debug: Evaluate Selection
    #[command(id = "debug.evaluate")]
    fn debug_evaluate_command(&mut self, cx: &mut Cx<Self>) {
        self.debug_show_value(true, cx.cx);
    }

    /// Debug: Show Value at Cursor
    #[command(id = "debug.hover")]
    fn debug_hover_command(&mut self, cx: &mut Cx<Self>) {
        self.debug_show_value(false, cx.cx);
    }

    /// Debug: Toggle Debug Console
    #[command(id = "debug.show_console")]
    fn debug_show_console_command(&mut self, cx: &mut Cx<Self>) {
        self.toggle_debug_console(cx.window, cx.cx);
    }

    /// Debug: Debug Test at Cursor
    ///
    /// The test `tests.run_at_cursor` would run, resolved the same way,
    /// debugged (`debug_test.rs`). With args `row`, as the test lens's
    /// Debug item sends it, the test at that row, wherever the caret is.
    #[command(id = "debug.test_at_cursor")]
    fn debug_test_at_cursor_command(&mut self, cx: &mut Cx<Self>) {
        let row = (kiln::current_invocation(cx.cx))
            .and_then(|invocation| invocation.args.get("row")?.as_u64())
            .and_then(|row| u32::try_from(row).ok());
        self.debug_test(row, cx.window, cx.cx);
    }

    /// Quickfix: Next Item
    #[command(id = "quickfix.next")]
    fn quickfix_next(&mut self, cx: &mut Cx<Self>) {
        let action = fe_vim::QuickfixAction::Next(1);
        self.run_typed_quickfix(action, false, cx.window, cx.cx);
    }

    /// Quickfix: Previous Item
    #[command(id = "quickfix.previous")]
    fn quickfix_previous(&mut self, cx: &mut Cx<Self>) {
        let action = fe_vim::QuickfixAction::Previous(1);
        self.run_typed_quickfix(action, false, cx.window, cx.cx);
    }

    /// Quickfix: First Item
    #[command(id = "quickfix.first")]
    fn quickfix_first(&mut self, cx: &mut Cx<Self>) {
        let action = fe_vim::QuickfixAction::First;
        self.run_typed_quickfix(action, false, cx.window, cx.cx);
    }

    /// Quickfix: Last Item
    #[command(id = "quickfix.last")]
    fn quickfix_last(&mut self, cx: &mut Cx<Self>) {
        let action = fe_vim::QuickfixAction::Last;
        self.run_typed_quickfix(action, false, cx.window, cx.cx);
    }

    /// Quickfix: Show List
    #[command(id = "quickfix.show")]
    fn quickfix_show(&mut self, cx: &mut Cx<Self>) {
        self.show_quickfix_panel(false, None, cx.window, cx.cx);
    }

    /// Quickfix: Toggle List
    #[command(id = "quickfix.toggle")]
    fn quickfix_toggle(&mut self, cx: &mut Cx<Self>) {
        self.toggle_quickfix_panel(false, cx.window, cx.cx);
    }

    /// Location List: Show List
    #[command(id = "location.show")]
    fn location_show(&mut self, cx: &mut Cx<Self>) {
        self.show_quickfix_panel(true, None, cx.window, cx.cx);
    }

    /// Location List: Toggle List
    #[command(id = "location.toggle")]
    fn location_toggle(&mut self, cx: &mut Cx<Self>) {
        self.toggle_quickfix_panel(true, cx.window, cx.cx);
    }

    /// Location List: Next Item
    #[command(id = "location.next")]
    fn location_next(&mut self, cx: &mut Cx<Self>) {
        let action = fe_vim::QuickfixAction::Next(1);
        self.run_typed_quickfix(action, true, cx.window, cx.cx);
    }

    /// Location List: Previous Item
    #[command(id = "location.previous")]
    fn location_previous(&mut self, cx: &mut Cx<Self>) {
        let action = fe_vim::QuickfixAction::Previous(1);
        self.run_typed_quickfix(action, true, cx.window, cx.cx);
    }

    /// Spelling: Suggest Corrections…
    #[command(id = "spell.suggest", context = "editor")]
    fn spell_suggest_command(&mut self, cx: &mut Cx<Self>) {
        self.in_context("editor", cx, |this, window, cx| {
            this.suggest_spelling(window, cx)
        });
    }

    /// Spelling: Add Word to Dictionary
    #[command(id = "spell.add_word", context = "editor")]
    fn spell_add_word_command(&mut self, cx: &mut Cx<Self>) {
        self.in_context("editor", cx, |this, _, cx| this.add_word_at_caret(cx));
    }

    /// Spelling: Ignore Word
    #[command(id = "spell.ignore_word", context = "editor")]
    fn spell_ignore_word_command(&mut self, cx: &mut Cx<Self>) {
        self.in_context("editor", cx, |this, _, cx| this.ignore_word_at_caret(cx));
    }

    /// Spelling: Toggle Spell Check
    #[command(id = "spell.toggle")]
    fn spell_toggle_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.toggle_spell_check(cx.cx);
    }

    /// Spelling: Next Misspelling
    #[command(id = "spell.next", context = "editor")]
    fn spell_next_command(&mut self, cx: &mut Cx<Self>) {
        self.in_context("editor", cx, |this, _, cx| this.go_to_misspelling(true, cx));
    }

    /// Spelling: Previous Misspelling
    #[command(id = "spell.previous", context = "editor")]
    fn spell_previous_command(&mut self, cx: &mut Cx<Self>) {
        self.in_context("editor", cx, |this, _, cx| {
            this.go_to_misspelling(false, cx)
        });
    }

    /// Emmet: Expand Abbreviation
    #[command(id = "emmet.expand_abbreviation", context = "editor")]
    fn emmet_expand_abbreviation_command(&mut self, cx: &mut Cx<Self>) {
        self.in_context("editor", cx, |this, _, cx| {
            if let Some(editor) = this.active_editor(cx).cloned() {
                let settings = crate::emmet::settings_of(Some(cx.entity_id()), cx);
                crate::emmet::expand(&editor, &settings, cx);
            }
        });
    }

    /// Emmet: Wrap with Abbreviation…
    #[command(id = "emmet.wrap_with_abbreviation", context = "editor")]
    fn emmet_wrap_with_abbreviation_command(&mut self, cx: &mut Cx<Self>) {
        self.in_context("editor", cx, |this, window, cx| this.emmet_wrap(window, cx));
    }

    /// Emmet: Expand Abbreviation or Tab
    #[command(id = "emmet.expand_or_tab", context = "editor && emmet")]
    fn emmet_expand_or_tab_command(&mut self, cx: &mut Cx<Self>) {
        let invocation = kiln::current_invocation(cx.cx);
        self.in_context("editor", cx, |this, window, cx| {
            if let Some(editor) = this.active_editor(cx).cloned() {
                let settings = crate::emmet::settings_of(Some(cx.entity_id()), cx);
                crate::emmet::expand_or_tab(&editor, &settings, invocation, window, cx);
            }
        });
    }

    /// Restart Language Server
    #[command(id = "lsp.restart")]
    fn restart_language_server(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        // The memory report's Restart lens names its server's instance.
        let named = kiln::current_invocation(cx.cx).and_then(|invocation| {
            let server = invocation.args.get("server")?.as_str()?;
            let instance = invocation.args.get("instance")?.as_u64()?;
            let generation = invocation.args.get("generation")?.as_u64()?;
            Some((server.to_owned(), (generation, instance)))
        });
        match named {
            Some((server, instance)) => self.restart_server_instance(&server, instance, cx.cx),
            None => self.run_server_op(false, cx.window, cx.cx),
        }
    }

    /// Show Memory Usage
    #[command(id = "memory.show")]
    fn show_memory_usage_command(&mut self, cx: &mut Cx<Self>) {
        self.show_memory_usage(cx.window, cx.cx);
    }

    /// Language Server Log
    #[command(id = "lsp.show_log")]
    fn show_language_server_log(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.run_server_op(true, cx.window, cx.cx);
    }

    /// Rename Symbol…
    #[command(id = "lsp.rename", context = "editor")]
    fn rename_symbol_command(&mut self, cx: &mut Cx<Self>) {
        self.in_editor(cx, |this, window, cx| this.rename_symbol(window, cx));
    }

    /// Inline Edit with AI
    #[command(id = "ai.inline_edit", context = "editor && ai")]
    fn inline_edit_command(&mut self, cx: &mut Cx<Self>) {
        self.in_editor(cx, |this, window, cx| this.inline_edit(window, cx));
    }

    /// Send Inline Edit
    #[command(id = "inline_edit.submit", context = "inline_edit", palette = false)]
    fn inline_edit_submit_command(&mut self, cx: &mut Cx<Self>) {
        self.in_context(crate::inline_edit::KEY_CONTEXT, cx, |this, window, cx| {
            this.inline_edit_submit(window, cx)
        });
    }

    /// Cancel Inline Edit
    #[command(id = "inline_edit.cancel", context = "inline_edit", palette = false)]
    fn inline_edit_cancel_command(&mut self, cx: &mut Cx<Self>) {
        self.in_context(crate::inline_edit::KEY_CONTEXT, cx, |this, window, cx| {
            this.inline_edit_cancel(window, cx)
        });
    }

    /// Code Actions…
    #[command(id = "lsp.code_actions", context = "editor")]
    fn code_actions(&mut self, cx: &mut Cx<Self>) {
        self.in_editor(cx, |this, window, cx| {
            this.show_code_actions(CodeActionQuery::default(), false, window, cx)
        });
    }

    /// Organize Imports
    #[command(id = "lsp.organize_imports", context = "editor")]
    fn organize_imports(&mut self, cx: &mut Cx<Self>) {
        self.code_actions_of("source.organizeImports", true, cx);
    }

    /// Fix All
    #[command(id = "lsp.fix_all", context = "editor")]
    fn fix_all(&mut self, cx: &mut Cx<Self>) {
        self.code_actions_of("source.fixAll", true, cx);
    }

    /// Refactor…
    #[command(id = "lsp.refactor", context = "editor")]
    fn refactor(&mut self, cx: &mut Cx<Self>) {
        self.code_actions_of("refactor", false, cx);
    }

    /// Source Action…
    #[command(id = "lsp.source_action", context = "editor")]
    fn source_action(&mut self, cx: &mut Cx<Self>) {
        self.code_actions_of("source", false, cx);
    }

    /// Code Lens: Run…
    ///
    /// A click on a lens runs it with its `lens`; with none, as from the
    /// palette, it lists the lenses over the caret's row to pick one from.
    #[command(id = "lsp.run_lens", context = "editor")]
    fn run_code_lens(&mut self, cx: &mut Cx<Self>) {
        let id = kiln::current_invocation(cx.cx)
            .and_then(|invocation| invocation.args.get("lens")?.as_u64());
        self.in_editor(cx, |this, window, cx| match id {
            Some(id) => this.run_lens(id, cx),
            None => this.pick_lens(window, cx),
        });
    }

    /// Format Document
    #[command(id = "lsp.format_document", context = "editor")]
    fn format_document(&mut self, cx: &mut Cx<Self>) {
        self.in_editor(cx, |this, window, cx| this.format_active(false, window, cx));
    }

    /// Format Selection
    #[command(id = "lsp.format_selection", context = "editor")]
    fn format_selection(&mut self, cx: &mut Cx<Self>) {
        self.in_editor(cx, |this, window, cx| this.format_active(true, window, cx));
    }

    /// Markdown: Open Preview
    #[command(id = "markdown.show_preview", context = "editor")]
    fn show_markdown_preview(&mut self, cx: &mut Cx<Self>) {
        self.in_editor(cx, |this, window, cx| {
            this.open_markdown_preview(false, window, cx)
        });
    }

    /// Markdown: Open Preview to the Side
    #[command(id = "markdown.show_preview_to_side", context = "editor")]
    fn show_markdown_preview_to_side(&mut self, cx: &mut Cx<Self>) {
        self.in_editor(cx, |this, window, cx| {
            this.open_markdown_preview(true, window, cx)
        });
    }

    /// Markdown: Toggle Preview
    #[command(id = "markdown.toggle_preview", context = "editor || markdown_preview")]
    fn toggle_markdown_preview_command(&mut self, cx: &mut Cx<Self>) {
        self.in_context(
            verbatim!("editor || markdown_preview"),
            cx,
            |this, window, cx| this.toggle_markdown_preview(window, cx),
        );
    }

    /// CSV: Toggle Table
    ///
    /// Shows the active csv or tsv file's table in its editor's place, in
    /// the same tab, or its text again (`csv_table_view.rs`).
    #[command(id = "csv.toggle_table", context = "(editor && csv) || csv_table")]
    fn toggle_csv_table_command(&mut self, cx: &mut Cx<Self>) {
        self.in_context(
            verbatim!("(editor && csv) || csv_table"),
            cx,
            |this, window, cx| this.toggle_csv_table(window, cx),
        );
    }

    /// Open as Text
    #[command(id = "image.open_as_text", context = "ImageViewer && svg")]
    fn open_as_text_command(&mut self, cx: &mut Cx<Self>) {
        self.in_context(verbatim!("ImageViewer && svg"), cx, |this, window, cx| {
            let pane = this.pane().clone();
            let path = svg_tab(&pane, true, cx);
            if let Some(path) = path {
                pane.update(cx, |pane, cx| pane.open_as_text(path, window, cx));
            }
        });
    }

    /// Open as Image
    #[command(id = "image.open_as_image", context = "editor")]
    fn open_as_image_command(&mut self, cx: &mut Cx<Self>) {
        self.in_context("editor", cx, |this, window, cx| {
            let pane = this.pane().clone();
            let path = svg_tab(&pane, false, cx);
            if let Some(path) = path {
                pane.update(cx, |pane, cx| pane.open_as_image(&path, window, cx));
            }
        });
    }

    /// Open as Hex
    ///
    /// The active editor, large file's viewer or image viewer replaced by a
    /// hex viewer of its file. (The large file's viewer sets the `editor` key
    /// context too.)
    #[command(id = "hex.open_as_hex", context = "editor || ImageViewer || PdfNotice")]
    fn open_as_hex_command(&mut self, cx: &mut Cx<Self>) {
        self.in_context(
            verbatim!("editor || ImageViewer || PdfNotice"),
            cx,
            |this, window, cx| {
                let pane = this.pane().clone();
                let path = hex_tab(&pane, false, cx);
                if let Some(path) = path {
                    pane.update(cx, |pane, cx| pane.open_as_hex(&path, window, cx));
                }
            },
        );
    }

    /// Open in Default App
    ///
    /// The active PDF notice's file, opened by the OS's handler for it.
    #[command(id = "pdf.open_in_default_app", context = "PdfNotice")]
    fn open_pdf_in_default_app_command(&mut self, cx: &mut Cx<Self>) {
        self.in_context(fe_gpui::PDF_NOTICE_CONTEXT, cx, |this, _, cx| {
            let pane = this.pane().clone();
            let path = pdf_tab(&pane, cx);
            if let Some(path) = path {
                match cx.try_global::<OpenSeam>().copied() {
                    Some(OpenSeam(open)) => open(&path, cx),
                    None => cx.open_with_system(&path),
                }
            }
        });
    }

    /// Open as Text
    ///
    /// The active hex viewer replaced by an editor of its file, or by the
    /// text viewer for a file too large to edit.
    #[command(id = "hex.open_as_text", context = "HexViewer")]
    fn open_hex_as_text_command(&mut self, cx: &mut Cx<Self>) {
        self.in_context(fe_gpui::HEX_VIEWER_CONTEXT, cx, |this, window, cx| {
            let pane = this.pane().clone();
            let path = hex_tab(&pane, true, cx);
            if let Some(path) = path {
                pane.update(cx, |pane, cx| pane.open_as_text(path, window, cx));
            }
        });
    }

    /// Open Folder…
    #[command(id = "workbench.open_folder")]
    fn open_folder(&mut self, cx: &mut Cx<Self>) {
        self.open_command(OpenOp::Folder, cx);
    }

    /// Open Remote…
    ///
    /// Opens the Open Remote sheet over this window: connects to an ssh
    /// host, then opens a folder on it, in this window if it's empty, else
    /// in a new one.
    #[command(id = "remote.open")]
    fn open_remote_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        // Open Remote is unix-only; elsewhere the command does nothing.
        #[cfg(any(unix, test))]
        {
            let workbench = cx.cx.entity();
            // The sheet reads the workbench, which this update holds.
            cx.window.defer(cx.cx, move |window, cx| {
                crate::remote_connect::open_connect_sheet(&workbench, window, cx);
            });
        }
    }

    /// Close Folder
    ///
    /// Closes every tab, asking about unsaved ones as Close All Editors
    /// does, then leaves the window with no folder. Nothing with none open.
    #[command(id = "workbench.close_folder")]
    fn close_folder_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.close_folder(cx.window, cx.cx);
    }

    /// Open File…
    #[command(id = "workbench.open_file")]
    fn open_file(&mut self, cx: &mut Cx<Self>) {
        self.open_command(OpenOp::File, cx);
    }

    /// Open Path
    ///
    /// Opens the file at args `path`, an absolute path, with the caret on
    /// its 0-based `row` and `column` if given
    /// ([`crate::plugin_access::OpenPathArgs`]): what a plugin's
    /// `workbench.open_path` runs once its grants are checked. It needs
    /// args, so the palette leaves it out.
    #[command(id = "workbench.open_path", palette = false)]
    fn open_path(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        let Some(invocation) = kiln::current_invocation(cx.cx) else {
            return;
        };
        let args =
            serde_json::from_value::<crate::plugin_access::OpenPathArgs>(invocation.args.clone());
        let args = match args {
            Ok(args) if std::path::Path::new(&args.path).is_absolute() => args,
            Ok(args) => {
                return log::warn!("{}: {:?} isn't absolute", invocation.command, args.path);
            }
            Err(error) => return log::warn!("{}: {error}", invocation.command),
        };
        let line = args.row.map(|row| row.saturating_add(1));
        let col = args.column.map(|column| column.saturating_add(1));
        let path = args.path.into();
        self.open_document_at(path, line, col, cx.window, cx.cx)
            .detach();
    }

    /// Open Settings (JSON)
    #[command(id = "workbench.open_settings")]
    fn open_settings_command(&mut self, cx: &mut Cx<Self>) {
        self.open_command(OpenOp::Settings, cx);
    }

    /// Open Settings (UI)
    #[command(id = "workbench.open_settings_ui")]
    fn open_settings_ui_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.open_settings_ui(cx.window, cx.cx);
    }

    /// Open Keyboard Shortcuts
    #[command(id = "workbench.open_keyboard_shortcuts")]
    fn open_keyboard_shortcuts_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.open_keyboard_shortcuts(cx.window, cx.cx);
    }

    /// Open Keyboard Shortcuts (JSON)
    #[command(id = "workbench.open_keyboard_shortcuts_json")]
    fn open_keyboard_shortcuts_json_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.open_keymap_file(cx.window, cx.cx);
    }

    /// New Window
    #[command(id = "window.new")]
    fn new_window(&mut self, cx: &mut Cx<Self>) {
        self.open_command(OpenOp::NewWindow, cx);
    }

    /// Open Folder in New Window…
    #[command(id = "workbench.open_folder_in_new_window")]
    fn open_folder_in_new_window(&mut self, cx: &mut Cx<Self>) {
        self.open_command(OpenOp::FolderInNewWindow, cx);
    }

    /// New File
    #[command(id = "workbench.new_file")]
    fn new_file_command(&mut self, cx: &mut Cx<Self>) {
        self.open_command(OpenOp::NewFile, cx);
    }

    /// Save As…
    #[command(id = "workbench.save_as")]
    fn save_as(&mut self, cx: &mut Cx<Self>) {
        self.open_command(OpenOp::SaveAs, cx);
    }

    /// Trust This Folder
    #[command(id = "workbench.trust_folder")]
    fn trust_folder(&mut self, cx: &mut Cx<Self>) {
        self.trust_command(true, cx);
    }

    /// Untrust This Folder
    #[command(id = "workbench.untrust_folder")]
    fn untrust_folder(&mut self, cx: &mut Cx<Self>) {
        self.trust_command(false, cx);
    }

    /// Manage Folder Trust…
    #[command(id = "workbench.manage_trust")]
    fn manage_trust_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.manage_trust(cx.window, cx.cx);
    }

    /// Vim: Cancel Filter
    #[command(id = "workbench.cancel_vim_filter")]
    fn cancel_vim_filter_command(&mut self, cx: &mut Cx<Self>) {
        self.cancel_vim_filter(cx.window, cx.cx);
    }

    /// Toggle Terminal
    #[command(id = "terminal.toggle")]
    fn toggle_terminal_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.toggle_terminal(cx.window, cx.cx);
    }

    /// New Terminal
    #[command(id = "terminal.new")]
    fn new_terminal_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.new_terminal(cx.window, cx.cx);
    }

    /// New Terminal with Profile…
    ///
    /// Starts a terminal from the profile its `profile` argument names, or
    /// asks which.
    #[command(id = "terminal.new_with_profile")]
    fn new_terminal_with_profile_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        let profile = kiln::current_invocation(cx.cx)
            .and_then(|invocation| Some(invocation.args.get("profile")?.as_str()?.to_owned()));
        self.new_terminal_with_profile(profile, cx.window, cx.cx);
    }

    /// New Agent Terminal
    #[command(id = "agent.new_terminal", context = "workbench && ai")]
    fn new_agent_terminal_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.new_agent_terminal(cx.window, cx.cx);
    }

    /// Review Lane
    ///
    /// Of the lane its `lane` argument numbers, else the active terminal's,
    /// else the first worktree lane waiting for review, else working.
    #[command(id = "agent.review_lane", context = "workbench && ai")]
    fn review_agent_lane_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.review_lane_command(cx.window, cx.cx);
    }

    /// Update Lane
    ///
    /// Brings your saved files into the lane's worktree; the lane is chosen
    /// as Review Lane chooses it.
    #[command(id = "agent.update_lane", context = "workbench && ai")]
    fn update_agent_lane_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.update_lane_command(cx.cx);
    }

    /// Kill Terminal
    #[command(id = "terminal.close")]
    fn close_terminal_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.close_terminal(cx.window, cx.cx);
    }

    /// Rename Terminal
    #[command(id = "terminal.rename")]
    fn rename_terminal_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.rename_terminal(cx.window, cx.cx);
    }

    /// Next Terminal
    #[command(id = "terminal.next")]
    fn next_terminal(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.cycle_terminal(1, cx.window, cx.cx);
    }

    /// Previous Terminal
    #[command(id = "terminal.previous")]
    fn previous_terminal(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.cycle_terminal(-1, cx.window, cx.cx);
    }

    /// Terminal: Find
    #[command(id = "terminal.find")]
    fn find_in_terminal_command(&mut self, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.find_in_terminal(cx.window, cx.cx);
    }

    /// Terminal: Previous Prompt
    #[command(id = "terminal.previous_prompt", context = "terminal")]
    fn previous_prompt(&mut self, cx: &mut Cx<Self>) {
        self.in_context(fe_terminal_view::KEY_CONTEXT, cx, |this, _, cx| {
            this.scroll_terminal_to_prompt(false, cx)
        });
    }

    /// Terminal: Next Prompt
    #[command(id = "terminal.next_prompt", context = "terminal")]
    fn next_prompt(&mut self, cx: &mut Cx<Self>) {
        self.in_context(fe_terminal_view::KEY_CONTEXT, cx, |this, _, cx| {
            this.scroll_terminal_to_prompt(true, cx)
        });
    }

    /// Terminal: Vi Copy Mode
    #[command(id = "terminal.vi_mode", context = "terminal")]
    fn terminal_vi_mode(&mut self, cx: &mut Cx<Self>) {
        self.in_context(fe_terminal_view::KEY_CONTEXT, cx, |this, window, cx| {
            this.toggle_terminal_vi_mode(window, cx)
        });
    }
}

impl Workbench {
    /// Runs `run` on the active pane, then redraws it.
    pub(crate) fn on_active_pane(
        &mut self,
        cx: &mut Cx<Self>,
        run: impl FnOnce(&mut Pane, &mut Window, &mut App),
    ) {
        self.ran(cx);
        let Cx { window, cx } = cx;
        self.pane().clone().update(*cx, |pane, cx| {
            run(pane, window, cx);
            cx.notify();
        });
    }

    /// Does the dock op `op`, as a rail click does.
    fn dock_command(&mut self, op: DockOp, cx: &mut Cx<Self>) {
        self.in_context(crate::KEY_CONTEXT, cx, |this, window, cx| {
            this.run_dock_op(op, window, cx)
        });
    }

    /// Runs `run` on the References panel, a panel command's, if the
    /// command was invoked where the panel's context holds: see
    /// [`Workbench::in_context`].
    fn references_command(
        &mut self,
        cx: &mut Cx<Self>,
        run: impl FnOnce(&mut ReferencesPanel, &mut Window, &mut Context<ReferencesPanel>) + 'static,
    ) {
        self.in_context(references_panel::KEY_CONTEXT, cx, |this, window, cx| {
            this.on_references_panel(run, window, cx)
        });
    }

    /// Does the AI changes op `op`, if the command was invoked where
    /// `context` holds: see [`Workbench::in_context`].
    fn ai_changes_command(&mut self, op: AiChangesOp, context: &str, cx: &mut Cx<Self>) {
        self.in_context(context, cx, |this, window, cx| {
            this.run_ai_changes_op(op, window, cx)
        });
    }

    /// Does the problems op `op`, if the command was invoked where its
    /// context holds: the panel's for selecting and opening, the
    /// workbench's for going to a diagnostic. See [`Workbench::in_context`].
    fn problems_command(&mut self, op: ProblemsOp, cx: &mut Cx<Self>) {
        let context = match op {
            ProblemsOp::SelectNext
            | ProblemsOp::SelectPrevious
            | ProblemsOp::SelectFirst
            | ProblemsOp::SelectLast
            | ProblemsOp::Open => problems_panel::KEY_CONTEXT,
            ProblemsOp::Show | ProblemsOp::Next | ProblemsOp::Previous => crate::KEY_CONTEXT,
        };
        self.in_context(context, cx, |this, window, cx| {
            this.run_problems_op(op, window, cx)
        });
    }

    /// Runs the nav command `op`.
    fn nav_command(&mut self, op: NavOp, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.run_nav_op(op, cx.window, cx.cx);
    }

    /// Opens the harpoon list's file in `slot`.
    fn harpoon_jump_command(&mut self, slot: usize, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.harpoon_jump(slot, cx.window, cx.cx);
    }

    /// Runs the recent command `op`.
    fn recent_command(&mut self, op: RecentOp, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.run_recent_op(op, cx.window, cx.cx);
    }

    /// Runs `run`, an editor command's, if the command was invoked where
    /// the editor's context holds ([`Self::in_context`]).
    fn in_editor(
        &mut self,
        cx: &mut Cx<Self>,
        run: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>),
    ) {
        self.in_context(fe_editor::commands::CONTEXT, cx, run);
    }

    /// Lists the code actions of `kind` at the editor's selection: applies
    /// the one there is, when `direct`.
    fn code_actions_of(&mut self, kind: &str, direct: bool, cx: &mut Cx<Self>) {
        let query = CodeActionQuery {
            only: Some(vec![kind.to_owned()]),
            automatic: false,
        };
        self.in_editor(cx, |this, window, cx| {
            this.show_code_actions(query, direct, window, cx)
        });
    }

    /// Runs `run`, a command's in `context`, if the command was invoked
    /// where `context` holds: see [`invoked_in`].
    fn in_context(
        &mut self,
        context: &str,
        cx: &mut Cx<Self>,
        run: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>),
    ) {
        self.ran(cx);
        if invoked_in(context, cx.cx) {
            run(self, cx.window, cx.cx);
        }
    }

    /// Runs the open command `op`.
    fn open_command(&mut self, op: OpenOp, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.prompt_open(op, cx.window, cx.cx);
    }

    /// Trusts the root, if `trusted`, or untrusts it.
    fn trust_command(&mut self, trusted: bool, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.set_root_trust(trusted, cx.cx);
    }

    /// Opens the extensions picker over the user's plugins, for `purpose`;
    /// with none, says so.
    fn pick_plugin(&mut self, purpose: Purpose, window: &mut Window, cx: &mut Context<Self>) {
        if !extensions_picker::has_user_plugins(cx) {
            let message = tr!("workbench-plugins-none-installed").to_string();
            return Workbench::notify(cx, log::Level::Info, message, None);
        }
        extensions_picker::open_next_for(purpose, cx);
        self.show_extensions(window, cx);
    }

    /// Runs the git or diff `command` for the active editor, as
    /// [`crate::workbench::git_commands`] says.
    fn run_typed_git(&mut self, command: GitCommand, cx: &mut Cx<Self>) {
        self.ran(cx);
        self.run_git_command(command, cx.window, cx.cx);
    }

    /// Notes the command running in `commands_run`, for tests.
    fn ran(&mut self, cx: &Cx<Self>) {
        #[cfg(test)]
        self.commands_run.extend(kiln::current_invocation(cx.cx));
        #[cfg(not(test))]
        let _ = (self, cx);
    }
}

/// The `row` of the running command's args table, if it was given one.
fn invocation_row(cx: &Cx<Workbench>) -> Option<u32> {
    let invocation = kiln::current_invocation(cx.cx)?;
    let row = invocation.args.get("row")?.as_u64()?;
    u32::try_from(row).ok()
}

/// Whether the typed command running was invoked where `context`, a
/// [`ContextPredicate`], holds, as its `fe-command` registry checked,
/// warning if not: kiln runs a typed command's handler wherever it's
/// dispatched, so a menu pick or a `RunCommand` with the project panel or
/// terminal focused would act on the active editor, or on a panel. A run
/// with no invocation, as a raw action, whose key binding checked its
/// context, applies. For the workbench's handlers and a panel's of the
/// commands it does itself.
pub(crate) fn invoked_in(context: &str, cx: &App) -> bool {
    let context = ContextPredicate::parse(context).expect("a command's context parses");
    match kiln::current_invocation(cx) {
        Some(invocation) if !context.eval(&invocation.context) => {
            log::warn!(
                "{} doesn't apply here: not in {context}",
                invocation.command
            );
            false
        }
        _ => true,
    }
}

/// The path of `pane`'s active tab if it's a hex viewer (`hex`), or else an
/// editor, a large file's viewer or an image viewer: `hex.open_as_text`
/// and `hex.open_as_hex` do nothing on any other tab.
fn hex_tab(
    pane: &gpui::Entity<crate::Pane>,
    hex: bool,
    cx: &gpui::App,
) -> Option<std::path::PathBuf> {
    let pane = pane.read(cx);
    let tab = pane.tabs().get(pane.active()?)?;
    let shown = match hex {
        true => tab.hex_viewer().is_some(),
        false => {
            tab.editor().is_some()
                || tab.viewer().is_some()
                || tab.image_viewer().is_some()
                || tab.pdf_notice().is_some()
        }
    };
    shown.then(|| tab.path.clone()).flatten()
}

/// The path of `pane`'s active tab if it's a PDF notice:
/// `pdf.open_in_default_app` does nothing on any other tab.
fn pdf_tab(pane: &gpui::Entity<crate::Pane>, cx: &gpui::App) -> Option<std::path::PathBuf> {
    let pane = pane.read(cx);
    let tab = pane.tabs().get(pane.active()?)?;
    tab.pdf_notice()
        .is_some()
        .then(|| tab.path.clone())
        .flatten()
}

/// What opens a path in the OS's handler for it, if not GPUI's: set by
/// tests, which record the path instead of launching anything.
#[derive(Clone, Copy)]
pub(crate) struct OpenSeam(pub(crate) fn(&std::path::Path, &mut gpui::App));

impl gpui::Global for OpenSeam {}

/// The path of `pane`'s active tab if it's an SVG's viewer (`viewer`) or
/// an SVG's editor: `image.open_as_text` and `image.open_as_image` do
/// nothing on any other tab.
fn svg_tab(
    pane: &gpui::Entity<crate::Pane>,
    viewer: bool,
    cx: &gpui::App,
) -> Option<std::path::PathBuf> {
    let pane = pane.read(cx);
    let tab = pane.tabs().get(pane.active()?)?;
    let shown = if viewer {
        tab.image_viewer().is_some()
    } else {
        tab.editor().is_some()
    };
    let path = tab.path.clone()?;
    (shown && crate::loader::is_svg(&path)).then_some(path)
}

/// `lsp.run_lens` from the keyboard: the lenses over the active editor's
/// caret row, as a picker in the modal layer. Choosing one runs it from the
/// editor, as a click on it does; dismissing it focuses the editor.
mod lens_picker {
    use fe_command::Source;
    use fe_gpui::{EditorView, LensItem, commands::RunCommand};
    use gpui::{
        AnyElement, App, AppContext as _, Context, Entity, Focusable as _, IntoElement as _,
        ParentElement as _, SharedString, WeakEntity, Window, div,
    };
    use kiln_l10n::text;
    use kiln_shell::ModalId;

    use crate::{
        Workbench,
        picker::{Picker, PickerDelegate},
        toolbar_picker::subsequence,
    };

    /// The modal layer's id for the picker.
    pub(crate) const LENS_PICKER: ModalId = ModalId("lens_picker");

    pub(crate) struct LensPicker {
        items: Vec<LensItem>,
        editor: WeakEntity<EditorView>,
        /// The items matching the query, as indices into `items`.
        matches: Vec<usize>,
    }

    impl LensPicker {
        fn focus_editor(&self, window: &mut Window, cx: &mut App) -> Option<Entity<EditorView>> {
            let editor = self.editor.upgrade()?;
            window.focus(&editor.focus_handle(cx), cx);
            Some(editor)
        }
    }

    impl PickerDelegate for LensPicker {
        fn update_matches(&mut self, query: String, cx: &mut Context<Picker<Self>>) {
            let query: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
            self.matches = (self.items.iter().enumerate())
                .filter(|(_, item)| subsequence(&query, &item.title).is_some())
                .map(|(ix, _)| ix)
                .collect();
            cx.notify();
            let picker = cx.entity();
            // `Picker::matches_updated` borrows the picker, which is being
            // updated now.
            cx.defer(move |cx| picker.update(cx, |picker, cx| picker.matches_updated(true, cx)));
        }

        fn match_count(&self) -> usize {
            self.matches.len()
        }

        fn match_id(&self, ix: usize) -> SharedString {
            self.matches[ix].to_string().into()
        }

        fn render_match(&self, ix: usize, _: bool, _: &App) -> AnyElement {
            div()
                .child(self.items[self.matches[ix]].title.clone())
                .into_any_element()
        }

        fn match_label(&self, ix: usize, _: &App) -> SharedString {
            self.items[self.matches[ix]].title.clone()
        }

        /// Focuses the editor and runs the lens there, as a click on it
        /// does. An editor closed by now only dismisses.
        fn confirm(
            &mut self,
            ix: usize,
            window: &mut Window,
            cx: &mut Context<Picker<Self>>,
        ) -> bool {
            let invocation = self.items[self.matches[ix]].invocation.clone();
            let Some(invocation) = invocation else {
                return true;
            };
            if let Some(editor) = self.focus_editor(window, cx) {
                let run = RunCommand(invocation.source(Source::Keyboard));
                editor.focus_handle(cx).dispatch_action(&run, window, cx);
            }
            true
        }

        fn dismissed(&mut self, window: &mut Window, cx: &mut Context<Picker<Self>>) {
            self.focus_editor(window, cx);
        }
    }

    impl Workbench {
        /// Lists the lenses over the active editor's caret row, in place of
        /// any palette. Nothing without an editor, or a lens on its row.
        pub(crate) fn pick_lens(&mut self, window: &mut Window, cx: &mut Context<Self>) {
            let Some(editor) = self.active_editor(cx).cloned() else {
                return;
            };
            let items = editor.read(cx).lens_items_at_caret();
            if items.is_empty() {
                return;
            }
            let delegate = LensPicker {
                matches: (0..items.len()).collect(),
                items,
                editor: editor.downgrade(),
            };
            self.dismiss_palette(window, cx);
            let picker = cx.new(|cx| {
                Picker::new(
                    delegate,
                    text!("command-lsp-run_lens"),
                    fe_ui::ui_theme(cx),
                    cx,
                )
            });
            picker.update(cx, |picker, cx| picker.show(window, cx));
            (self.shell().clone()).update(cx, |shell, cx| {
                shell.show_modal(LENS_PICKER, picker, window, cx)
            });
        }
    }
}
