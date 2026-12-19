// SPDX-License-Identifier: Apache-2.0

//! The windows a launch restores beside its first one, opened once that one
//! is on screen: each costs a native window, its renderer and a whole
//! workbench, which the first frame shouldn't wait for.

use std::{future::poll_fn, sync::Arc, task::Poll, time::Duration};

use fe_config::Settings;
use fe_gpui::EditorTheme;
use fe_workbench::Workbench;
use gpui::{App, Task, WindowHandle};
use kiln_platform::{Capabilities, WindowSpec, window_options};

use crate::{LaunchWindow, app_id, new_workbench_at, saved_bounds, watch_window};

/// How long to wait for the first window's frame: a locked screen stops
/// frame requests.
const FRAME_WAIT: Duration = Duration::from_secs(1);

/// Opens `windows` behind `first`, once its first frame has been presented,
/// one each main-thread turn. The task is done once they're open: at once
/// when there are none.
pub(crate) fn open_after_first_frame(
    first: WindowHandle<Workbench>,
    windows: Vec<LaunchWindow>,
    settings: Arc<Settings>,
    theme: EditorTheme,
    capabilities: Capabilities,
    cx: &mut App,
) -> Task<()> {
    if windows.is_empty() {
        return Task::ready(());
    }
    let (ready, first_frame) = async_channel::bounded::<()>(1);
    let presented = ready.clone();
    // A closed window drops the sender, and the timer's is left.
    first
        .update(cx, |_, window, _| {
            // Runs as a frame request starts; a task spawned there runs
            // after the request returns, which is after presenting.
            window.on_next_frame(move |_, cx| {
                cx.spawn(async move |_| {
                    presented.try_send(()).ok();
                })
                .detach();
            });
        })
        .ok();
    let timer = cx.background_executor().timer(FRAME_WAIT);
    let fallback = cx.background_executor().spawn(async move {
        timer.await;
        ready.try_send(()).ok();
    });
    cx.spawn(async move |cx| {
        first_frame.recv().await.ok();
        drop(fallback);
        for (root, layout, entry) in windows {
            // The first window keeps drawing between them.
            yield_turn().await;
            cx.update(|cx| {
                let mut options = window_options(
                    &WindowSpec::main(fe_config::APP_NAME).app_id(app_id().reverse_dns),
                    &capabilities,
                    cx,
                );
                if let Some(bounds) = entry.as_ref().and_then(saved_bounds) {
                    options.window_bounds = Some(bounds);
                }
                options.focus = false;
                let theme = theme.clone();
                let opened = cx.open_window(options, |window, cx| {
                    new_workbench_at(root, &settings, theme, layout, entry, window, cx)
                });
                match opened {
                    Ok(window) => watch_window(window, settings.clone(), cx),
                    Err(error) => {
                        log::error!(target: "fastedit", "can't open a saved window: {error}");
                    }
                }
                // Unfocused, it's still ordered in front: the first window
                // goes back over it, and stays key.
                first
                    .update(cx, |_, window, _| window.activate_window())
                    .ok();
            });
        }
    })
}

/// Lets what's queued on the main thread run before going on.
async fn yield_turn() {
    let mut yielded = false;
    poll_fn(|cx| {
        if yielded {
            return Poll::Ready(());
        }
        yielded = true;
        cx.waker().wake_by_ref();
        Poll::Pending
    })
    .await
}

#[cfg(test)]
#[path = "restore_windows_tests.rs"]
mod tests;
