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
//!
//! Last, the Open Remote sheet over the demo workbench (design § 2), over a
//! fake dialer and host: the Host step with its completion list open,
//! Connecting while it uploads the server, the Folder step, and a connect
//! ssh failed. The band of the window holding the sheet is compared.

use std::{
    fs, io,
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    sync::Arc,
    thread,
    time::Duration,
};

use fe_config::{recent::ProjectLocation, themes};
use fe_gpui::{EditorPalette, EditorSettings};
use fe_host::{DirEntry, DiskStamp, FileKind, FsHost, Stat, WriteError, WriteExpect};
use fe_remote_client::{ConnectError, Connection, Failed, State};
use fe_remote_proto::{Config as MuxConfig, Location, Mux, PathBytes, window::INITIAL_WINDOW};
use fe_workbench::{
    ConnectStep, Dial, Launch, PillState, PortRow, PortSource, TITLE_BAR_HEIGHT, Workbench,
};
use gpui::{AppContext as _, VisualTestAppContext};
use kiln_platform::screenshots::{Result, RgbaImage, image::imageops};

use crate::scenes::{SCENE_SIZE, capture_built, capture_driven, goldens, use_theme, write_project};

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
        matched &= goldens.check(scene, &top_band(&image, f32::from(TITLE_BAR_HEIGHT)))?;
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
    matched &= check_sheet(cx, &palette)?;
    Ok(matched)
}

/// The Open Remote sheet's scenes: each golden, what is typed and the keys
/// pressed once the sheet is open, and whether its failed connect is drawn
/// as still under way.
const SHEETS: [(&str, &str, &str, bool); 4] = [
    ("remote_connect_host", "", "down down", false),
    ("remote_connect_uploading", "build-box", "enter", true),
    (
        "remote_connect_folder",
        "ssh://helium/home/me/src",
        "enter",
        false,
    ),
    ("remote_connect_error", "argon", "enter", false),
];

/// The hosts the Host step completes from.
const SSH_CONFIG: &str = "\
Host neon
  HostName neon.example.net
Host helium
  HostName 10.0.0.12
Host build-box
  HostName build.example.net
";

/// Renders the sheet over the demo workbench at each of [`SHEETS`] and
/// compares the window with its golden, or rewrites the golden. Returns
/// whether they all matched.
fn check_sheet(cx: &mut VisualTestAppContext, palette: &EditorPalette) -> Result<bool> {
    let goldens = goldens();
    let parent = tempfile::tempdir()?;
    let root = write_project(parent.path())?;
    let config = parent.path().join("ssh_config");
    fs::write(&config, SSH_CONFIG)?;
    let typed_history = parent.path().join("typed_hosts");
    cx.update(|cx| {
        fe_workbench::set_host_files(cx, config, typed_history);
        fe_workbench::set_dialer(cx, Arc::new(dial));
    });
    let reduced = cx.update(|cx| cx.reduce_motion());
    cx.update(|cx| cx.set_reduce_motion(true));
    let mut matched = true;
    for (scene, typed, keys, under_way) in SHEETS {
        let launch = Launch {
            root: Some(root.clone()),
            file: None,
        };
        let build = move |theme, window: &mut gpui::Window, cx: &mut gpui::App| {
            cx.new(|cx| Workbench::new(launch, theme, EditorSettings::default(), window, cx))
        };
        let drive = |cx: &mut VisualTestAppContext, window, workbench: &_| {
            cx.update_window(window, |_, window, cx| {
                fe_workbench::show_connect_sheet(workbench, window, cx)
            })?;
            cx.run_until_parked();
            cx.simulate_input(window, typed);
            cx.simulate_keystrokes(window, keys);
            cx.run_until_parked();
            if under_way {
                cx.update_window(window, |_, window, cx| {
                    fe_workbench::show_connect_under_way(window, cx)
                })?;
            }
            Ok(())
        };
        let image = capture_driven(cx, SCENE_SIZE, palette, build, Some(&root), drive)?;
        matched &= goldens.check(scene, &top_band(&image, SHEET_BAND))?;
    }
    cx.update(|cx| cx.set_reduce_motion(reduced));
    Ok(matched)
}

/// The sheet scenes' dialer, by host: `helium` connects to [`Folders`],
/// `build-box` gets as far as uploading the server, and any other fails as
/// ssh does.
fn dial(dial: Dial) -> std::result::Result<Connection, Failed> {
    let name = dial.host.destination();
    if name == "helium" {
        return Ok(session());
    }
    if name == "build-box" {
        (dial.on_step)(ConnectStep::State(State::Uploading {
            sent: 60,
            total: 100,
        }));
    }
    Err(Failed {
        error: ConnectError::Ssh {
            line: format!("ssh: Could not resolve hostname {name}"),
            host: name,
        },
        log: String::new(),
    })
}

/// A connection to a tenmoku-server session serving [`Folders`], in this
/// process.
fn session() -> Connection {
    let hosts = tenmoku_server::Hosts {
        fs: Arc::new(Folders),
        ..tenmoku_server::Hosts::local()
    };
    let (client, server) = UnixStream::pair().expect("a socket pair");
    let config = tenmoku_server::Config {
        hosts: Arc::new(move || hosts.clone()),
        ..Default::default()
    };
    let server = tenmoku_server::socket_link(server).expect("the server's link");
    thread::spawn(move || tenmoku_server::serve(server, config));
    let link = tenmoku_server::socket_link(client).expect("the client's link");
    let mux = MuxConfig {
        heartbeat: None,
        window: INITIAL_WINDOW,
        ..MuxConfig::default()
    };
    let location = Location {
        destination: "helium".into(),
        path: PathBytes(b"/home/me/src".to_vec()),
    };
    let (mux, welcome) = Mux::client(link, mux, location, None).expect("a session");
    Connection::over(mux, welcome)
}

/// The Folder step's host: every folder lists the same folders and files.
struct Folders;

impl FsHost for Folders {
    fn list_dir(&self, _: &Path) -> io::Result<Vec<DirEntry>> {
        let entry = |name: &str, kind| DirEntry {
            name: name.into(),
            kind,
        };
        Ok(vec![
            entry("demo", FileKind::Dir),
            entry("notes", FileKind::Dir),
            entry("tenmoku", FileKind::Dir),
            entry("website", FileKind::Dir),
            entry("README.md", FileKind::File),
            entry("todo.txt", FileKind::File),
        ])
    }

    fn read(&self, _: &Path) -> io::Result<(Vec<u8>, DiskStamp)> {
        Err(io::ErrorKind::Unsupported.into())
    }

    fn write_atomic(
        &self,
        _: &Path,
        _: &[u8],
        _: WriteExpect,
    ) -> std::result::Result<DiskStamp, WriteError> {
        Err(WriteError::Io(io::ErrorKind::Unsupported.into()))
    }

    fn stat(&self, _: &Path) -> io::Result<Option<Stat>> {
        Ok(None)
    }

    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
        Ok(path.to_owned())
    }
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

/// `image`'s top `height` logical pixels, the window's full width.
fn top_band(image: &RgbaImage, height: f32) -> RgbaImage {
    let scale = image.width() as f32 / f32::from(SCENE_SIZE.width);
    let height = (height * scale).round() as u32;
    imageops::crop_imm(image, 0, 0, image.width(), height).to_image()
}

/// The height the sheet scenes compare: the title bar and the sheet, and
/// not the notice a failed dial raises at the bottom right.
const SHEET_BAND: f32 = 460.;
