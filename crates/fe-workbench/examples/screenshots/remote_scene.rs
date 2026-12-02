//! The title bar of a remote window on `ssh://neon/home/me/src/demo`, with
//! the remote pill left of project ▾: Connected, with the heartbeat's
//! round trip, and Reconnecting, in the warning colour (design § 4). Only
//! the title bar is compared; the window's connection is never made
//! ([`fe_workbench::show_remote_state`]).

use std::time::Duration;

use fe_config::{recent::ProjectLocation, themes};
use fe_gpui::EditorSettings;
use fe_workbench::{Launch, PillState, TITLE_BAR_HEIGHT, Workbench};
use gpui::{AppContext as _, VisualTestAppContext};
use kiln_platform::screenshots::{Result, RgbaImage, image::imageops};

use crate::scenes::{SCENE_SIZE, capture_built, goldens, use_theme};

const LOCATION: &str = "ssh://neon/home/me/src/demo";

/// Each scene: its golden and the pill's state.
fn scenes() -> [(&'static str, PillState); 2] {
    [
        (
            "remote_pill_connected",
            PillState::Connected {
                rtt: Some(Duration::from_millis(34)),
                ports: 0,
            },
        ),
        (
            "remote_pill_reconnecting",
            PillState::Reconnecting {
                attempt: 3,
                next_in: Duration::from_secs(8),
            },
        ),
    ]
}

/// Renders each scene, in the default dark theme, and compares its title
/// bar with its golden, or rewrites the golden. Returns whether they all
/// matched.
pub(crate) fn check(cx: &mut VisualTestAppContext) -> Result<bool> {
    let goldens = goldens();
    let palette = use_theme(cx, themes::DEFAULT_DARK)?;
    let location = ProjectLocation::parse(LOCATION)?;
    let mut matched = true;
    for (scene, state) in scenes() {
        let at = location.clone();
        let build = move |theme, window: &mut gpui::Window, cx: &mut gpui::App| {
            let ProjectLocation::Remote { path, .. } = &at else {
                unreachable!("a remote location");
            };
            let launch = Launch {
                root: Some(fe_workbench::root_path(path)),
                file: None,
            };
            // In the same update as the window joins its link, so it's the
            // link shown, not one an earlier scene's window let go.
            let hosts = fe_workbench::remote_hosts(&at, cx);
            fe_workbench::show_remote_state(&at, state, cx);
            let settings = EditorSettings::default();
            let workbench = cx.new(|cx| {
                Workbench::with_location(launch, Some(at), hosts, theme, settings, window, cx)
            });
            fe_workbench::attach_remote(&workbench, window, cx);
            workbench
        };
        let image = capture_built(cx, SCENE_SIZE, &palette, build, None, |_, _, _| {})?;
        matched &= goldens.check(scene, &title_bar(&image))?;
    }
    Ok(matched)
}

/// `image`'s title bar, the window's full width.
fn title_bar(image: &RgbaImage) -> RgbaImage {
    let scale = image.width() as f32 / f32::from(SCENE_SIZE.width);
    let height = (f32::from(TITLE_BAR_HEIGHT) * scale).round() as u32;
    imageops::crop_imm(image, 0, 0, image.width(), height).to_image()
}
