//! The title bar of a remote window on `ssh://neon/home/me/src/demo`, with
//! the remote pill left of project ▾: Connected, with the heartbeat's
//! round trip, and Reconnecting, in the warning colour (design § 4). Only
//! the title bar is compared; the window's connection is never made
//! ([`fe_workbench::show_remote_state`]).
//!
//! Then the window's Ports tab (design § 6), shown in the bottom panel:
//! with rows (a forward that moved off a port in use, one from
//! `remote.ports`, one a task declares, and a detected port, dimmed), the
//! pill reading `neon · 3`, and empty. The band of the window holding the
//! bottom panel and the status bar is compared; the rows are given
//! ([`fe_workbench::show_remote_ports`]).

use std::time::Duration;

use fe_config::{recent::ProjectLocation, themes};
use fe_gpui::EditorSettings;
use fe_workbench::{Launch, PillState, PortRow, PortSource, TITLE_BAR_HEIGHT, Workbench};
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
    // The Reconnecting pill's spinner turns with the wall clock; Reduce
    // Motion holds it at angle 0, so every run draws the same frame.
    let reduced = cx.update(|cx| cx.reduce_motion());
    cx.update(|cx| cx.set_reduce_motion(true));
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
    cx.update(|cx| cx.set_reduce_motion(reduced));
    for (scene, rows) in ports_scenes() {
        let at = location.clone();
        let state = PillState::Connected {
            rtt: Some(Duration::from_millis(34)),
            ports: rows.iter().filter(|row| row.forwarded()).count(),
        };
        let build = move |theme, window: &mut gpui::Window, cx: &mut gpui::App| {
            let ProjectLocation::Remote { path, .. } = &at else {
                unreachable!("a remote location");
            };
            let launch = Launch {
                root: Some(fe_workbench::root_path(path)),
                file: None,
            };
            let hosts = fe_workbench::remote_hosts(&at, cx);
            fe_workbench::show_remote_state(&at, state, cx);
            fe_workbench::show_remote_ports(&at, rows, cx);
            let settings = EditorSettings::default();
            let workbench = cx.new(|cx| {
                Workbench::with_location(launch, Some(at), hosts, theme, settings, window, cx)
            });
            fe_workbench::attach_remote(&workbench, window, cx);
            workbench
        };
        let image = capture_built(cx, SCENE_SIZE, &palette, build, None, |w, window, cx| {
            w.show_ports(window, cx)
        })?;
        matched &= goldens.check(scene, &bottom_band(&image))?;
    }
    Ok(matched)
}

/// Each Ports tab scene: its golden and the tab's rows.
fn ports_scenes() -> [(&'static str, Vec<PortRow>); 2] {
    let row = |port, local: Option<u16>, process: Option<(&str, u32)>, source| PortRow {
        port,
        local,
        requested: port,
        process: process.map(|(name, _)| name.to_owned()),
        pid: process.map(|(_, pid)| pid),
        source,
    };
    let rows = vec![
        row(
            3000,
            Some(3000),
            Some(("node", 4120)),
            PortSource::Task("dev".into()),
        ),
        row(5173, Some(5174), Some(("node", 4242)), PortSource::Detected),
        row(5432, Some(15432), None, PortSource::Settings),
        row(8080, None, Some(("python3", 5017)), PortSource::Detected),
    ];
    // 5432 asked for 15432, which it got; 5173 asked for 5173.
    let rows = (rows.into_iter())
        .map(|row| match row.port {
            5432 => PortRow {
                requested: 15432,
                ..row
            },
            _ => row,
        })
        .collect();
    [("ports_tab_rows", rows), ("ports_tab_empty", Vec::new())]
}

/// The bottom panel's height as the scene shows it, with the status bar
/// under it: what the Ports tab scenes compare.
const BOTTOM_BAND: f32 = 274.;

/// `image`'s bottom [`BOTTOM_BAND`], the window's full width.
fn bottom_band(image: &RgbaImage) -> RgbaImage {
    let scale = image.width() as f32 / f32::from(SCENE_SIZE.width);
    let height = (BOTTOM_BAND * scale).round() as u32;
    let top = image.height().saturating_sub(height);
    imageops::crop_imm(image, 0, top, image.width(), height).to_image()
}

/// `image`'s title bar, the window's full width.
fn title_bar(image: &RgbaImage) -> RgbaImage {
    let scale = image.width() as f32 / f32::from(SCENE_SIZE.width);
    let height = (f32::from(TITLE_BAR_HEIGHT) * scale).round() as u32;
    imageops::crop_imm(image, 0, 0, image.width(), height).to_image()
}
