//! `chat.setup`, "Chat: Set Up AI Chat…" (T841).
//!
//! Opens the chat and asks its view for the chooser
//! ([`ChatOnboarding::ask`]), even where a choice is already usable.
//!
//! Declared on its own struct, which no element attaches: [`init`]'s listener
//! runs it on the window's workbench.

use gpui::{App, Entity, Window};
use kiln::{Cx, platform::command_actions::dispatch_window};

use crate::{Workbench, chat_onboarding::ChatOnboarding};

/// The command's owner.
struct ChatSetupCommands;

#[kiln::command(context = "workbench && ai")]
#[allow(dead_code)]
impl ChatSetupCommands {
    /// Chat: Set Up AI Chat…
    ///
    /// Shows the AI chat in the sidebar with the ways to set it up.
    #[command(id = "chat.setup")]
    fn setup(&mut self, _: &mut Cx<Self>) {}
}

/// Runs `chat.setup` in the window it was invoked in.
pub(crate) fn init(cx: &mut App) {
    cx.on_action(|_: &Setup, cx| {
        let Some(handle) = dispatch_window(cx).or_else(|| cx.active_window()) else {
            return;
        };
        // The dispatch has the window out.
        cx.defer(move |cx| {
            handle
                .update(cx, |_, window, cx| {
                    let Some(Some(workbench)) = window.root::<Workbench>() else {
                        return;
                    };
                    set_up(&workbench, window, cx);
                })
                .ok();
        });
    });
}

fn set_up(workbench: &Entity<Workbench>, window: &mut Window, cx: &mut App) {
    // None in a remote window, which shows why instead.
    let panel = workbench.update(cx, |workbench, cx| {
        workbench.open_chat(window, cx);
        workbench.dock().read(cx).chat().cloned()
    });
    let Some(panel) = panel else {
        return;
    };
    let (view, restoring, resuming) = panel.update(cx, |panel, cx| {
        panel.reveal_chat(window, cx);
        (
            panel.shown_view(),
            panel.may_restore(),
            panel.resuming_epoch(),
        )
    });
    let onboarding = ChatOnboarding::of(workbench, cx);
    onboarding.update(cx, |onboarding, cx| {
        onboarding.ask(&view, restoring, resuming, cx)
    });
}

#[cfg(test)]
#[path = "chat_setup_command_tests.rs"]
mod tests;
