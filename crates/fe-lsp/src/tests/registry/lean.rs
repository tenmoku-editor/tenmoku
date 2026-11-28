//! `lake serve`, the built-in Lean server, and the `lean-toolchain` marker
//! it roots with (docs/decisions/0gv784tycy-lean-server.md).

use std::fs;
use std::path::{Path, PathBuf};

use fe_buffer::Buffer;
use fe_config::settings::LspSettings;
use lsp_types::notification::PublishDiagnostics;
use lsp_types::{Diagnostic, PublishDiagnosticsParams};
use serde_json::{Value, json};

use super::{open, root, routed, server, strings, uri};
use crate::document::language_id;
use crate::registry::{self, Registry, server_for, server_root};
use crate::tests::{ROOT, capture_logs, logs_from, wait_until};
use crate::{LspEvent, ReadinessMode};

const LEAN: &str = "lean";
const MARKERS: [&str; 3] = ["lean-toolchain", "lakefile.lean", "lakefile.toml"];

fn touch(path: &Path) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, "").unwrap();
}

fn markers() -> Vec<String> {
    registry::builtin_specs()
        .into_iter()
        .find(|s| s.name == LEAN)
        .unwrap()
        .root_markers
}

#[test]
fn lean_gets_lake_serve_by_default() {
    let specs = Registry::default().specs();
    let lean = server_for(&specs, "lean").unwrap();
    assert_eq!(lean.name, LEAN);
    assert_eq!(lean.command.to_str(), Some("lake"));
    assert_eq!(lean.args, strings(&["serve"]));
    assert_eq!(lean.languages, strings(&["lean"]));
    assert_eq!(lean.root_markers, strings(&MARKERS));
    assert_eq!(lean.readiness, ReadinessMode::Progress);
    assert!(lean.install.is_some());
    let claiming: Vec<_> = registry::builtin_specs()
        .into_iter()
        .filter(|s| s.languages.iter().any(|l| l == "lean"))
        .map(|s| s.name)
        .collect();
    assert_eq!(claiming, [LEAN]);
}

#[test]
fn lean_language_id_passes_through_and_the_fake_server_gets_didopen() {
    let path = PathBuf::from(ROOT).join("a.lean");
    assert_eq!(language_id("lean", &path), "lean");

    let (fake, mut manager, _events) = routed();
    manager.update_settings(&LspSettings::default());
    let mut buffer = Buffer::new("def a := 1\n");
    let name = format!("{ROOT}/a.lean");
    open(&mut manager, root(), &mut buffer, &name, "lean").expect("a server takes it");
    fake.wait_for_document(&uri(&name), "didOpen", |r| r.is_some());
    assert_eq!(fake.document(&uri(&name)).unwrap().language_id, "lean");
}

#[test]
fn settings_can_disable_or_override_lean() {
    let mut registry = Registry::default();
    let mut settings = LspSettings::default();
    settings
        .servers
        .insert(LEAN.into(), server(json!({ "enabled": false })));
    registry.set_settings(settings);
    assert!(server_for(&registry.specs(), "lean").is_none());

    let mut settings = LspSettings::default();
    settings.servers.insert(
        LEAN.into(),
        server(json!({ "command": "/opt/lean/bin/lean", "args": ["--server"] })),
    );
    registry.set_settings(settings);
    let specs = registry.specs();
    let lean = server_for(&specs, "lean").unwrap();
    assert_eq!(lean.command.to_str(), Some("/opt/lean/bin/lean"));
    assert_eq!(lean.args, strings(&["--server"]));
    assert_eq!(lean.languages, strings(&["lean"]));
    assert_eq!(lean.root_markers, strings(&MARKERS));
}

#[test]
fn server_root_is_the_nearest_lean_toolchain() {
    let dir = tempfile::tempdir().unwrap();
    let markers = markers();
    let outside = dir.path().join("window");

    let outer = dir.path().join("outer");
    let pkg = outer.join("pkg");
    let file = pkg.join("Pkg/A.lean");
    touch(&file);
    touch(&outer.join("lakefile.lean"));
    touch(&outer.join("lean-toolchain"));
    touch(&pkg.join("lakefile.toml"));
    touch(&pkg.join("lean-toolchain"));
    assert_eq!(server_root(&file, Some(&outside), &markers), pkg);

    // lean-toolchain beats a nearer lakefile.toml: without the package's
    // own toolchain file, the outer one wins. That's the marker order's
    // trade-off, matching the folder elan picks the toolchain from.
    fs::remove_file(pkg.join("lean-toolchain")).unwrap();
    assert_eq!(server_root(&file, Some(&outside), &markers), outer);

    // A loose file with no markers roots at its own folder.
    let loose = dir.path().join("loose/B.lean");
    touch(&loose);
    assert_eq!(
        server_root(&loose, Some(&outside), &markers),
        dir.path().join("loose")
    );

    // The window root still wins.
    assert_eq!(server_root(&file, Some(&outer), &markers), outer);
    assert_eq!(server_root(&file, Some(dir.path()), &markers), dir.path());
}

#[test]
fn file_progress_is_logged_once_and_diagnostics_still_arrive() {
    capture_logs("fe-lsp lean");
    let (fake, mut manager, events) = routed();
    manager.update_settings(&LspSettings::default());
    let mut buffer = Buffer::new("def a := 1\n");
    let name = format!("{ROOT}/a.lean");
    open(&mut manager, root(), &mut buffer, &name, "lean").expect("a server takes it");
    fake.wait_for_document(&uri(&name), "didOpen", |r| r.is_some());

    let processing = |ranges: Value| {
        json!({
            "textDocument": { "uri": uri(&name), "version": 1 },
            "processing": ranges,
        })
    };
    let range = json!({
        "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 10 } },
        "kind": 1,
    });
    for params in [
        processing(json!([range])),
        processing(json!([range, range])),
        processing(json!([])),
    ] {
        fake.notify::<FileProgress>(params);
    }
    fake.notify::<PublishDiagnostics>(PublishDiagnosticsParams {
        uri: uri(&name),
        diagnostics: vec![Diagnostic {
            message: "unknown identifier".into(),
            ..Default::default()
        }],
        version: None,
    });

    let message = events.until("diagnostics", |event| match event {
        LspEvent::Diagnostics { items, .. } => items.first().map(|d| d.message.clone()),
        _ => None,
    });
    assert_eq!(message, "unknown identifier");
    wait_until("the fileProgress line", || {
        logs_from("fe-lsp lean")
            .iter()
            .any(|line| line.contains("$/lean/fileProgress"))
    });
    let lines = logs_from("fe-lsp lean")
        .into_iter()
        .filter(|line| line.contains("$/lean/fileProgress"))
        .count();
    assert_eq!(lines, 1);
}

enum FileProgress {}

impl lsp_types::notification::Notification for FileProgress {
    type Params = Value;
    const METHOD: &'static str = "$/lean/fileProgress";
}
