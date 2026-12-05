//! LemMinX, the built-in XML server: the languages it serves, XSLT's
//! `languageId`, its settings and its install hint
//! (docs/decisions/k8wtx096gg-lemminx-server.md).

use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use fe_buffer::Buffer;
use fe_config::settings::LspSettings;
use serde_json::json;

use super::{open, root, routed, server, strings, uri};
use crate::document::language_id;
use crate::fake::{FakeServer, Record, Script};
use crate::registry::{self, Registry, servers_for};
use crate::server::with_settings_in_options;
use crate::tests::{ROOT, initialization_options, manager};
use crate::{ManualClock, ServerStatus};

const LEMMINX: &str = "lemminx";

#[test]
fn lemminx_serves_xml_and_xslt() {
    let specs = Registry::default().specs();
    for (file, language) in [
        ("pom.xml", "xml"),
        ("schema.xsd", "xml"),
        ("icon.svg", "xml"),
        ("service.wsdl", "xml"),
        ("style.xsl", "xslt"),
    ] {
        let servers = servers_for(&specs, language);
        let primary = servers.primary.expect(file);
        assert_eq!(primary.name, LEMMINX, "{file}");
        assert!(!primary.add_on, "{file}");
        assert!(servers.add_ons.is_empty(), "{file}");
    }
    let lemminx = servers_for(&specs, "xml").primary.unwrap();
    assert_eq!(lemminx.command.to_str(), Some("lemminx"));
    assert!(lemminx.args.is_empty());
    assert_eq!(lemminx.languages, strings(&["xml", "xslt"]));
    let claiming: Vec<_> = registry::builtin_specs()
        .into_iter()
        .filter(|s| s.languages.iter().any(|l| l == "xml" || l == "xslt"))
        .map(|s| s.name)
        .collect();
    assert_eq!(claiming, [LEMMINX]);

    // A loose XML file outside any project and with no window root gets
    // it too, rooted at the file's own folder.
    let dir = tempfile::tempdir().unwrap();
    let loose = dir.path().join("notes/loose.xml");
    fs::create_dir_all(loose.parent().unwrap()).unwrap();
    fs::write(&loose, "<a/>\n").unwrap();
    let (fake, mut manager, _events) = routed();
    manager.update_settings(&LspSettings::default());
    let mut buffer = Buffer::new("<a/>\n");
    let name = loose.to_str().unwrap();
    open(&mut manager, None, &mut buffer, name, "xml").expect("a server takes it");
    fake.wait_for_document(&uri(name), "didOpen", |r| r.is_some());
    let launched = fake.launched();
    assert_eq!(launched.len(), 1);
    assert_eq!(launched[0].0.name, LEMMINX);
    assert_eq!(launched[0].1, dir.path().join("notes"));
}

#[test]
fn xslt_opens_as_xsl() {
    assert_eq!(language_id("xslt", Path::new("/p/style.xslt")), "xsl");
    assert_eq!(language_id("xml", Path::new("/p/pom.xml")), "xml");

    let (fake, mut manager, _events) = routed();
    manager.update_settings(&LspSettings::default());
    for (file, language, id) in [("style.xsl", "xslt", "xsl"), ("pom.xml", "xml", "xml")] {
        let mut buffer = Buffer::new("<a/>\n");
        let name = format!("{ROOT}/{file}");
        open(&mut manager, root(), &mut buffer, &name, language).expect("a server takes it");
        fake.wait_for_document(&uri(&name), "didOpen", |r| r.is_some());
        assert_eq!(fake.document(&uri(&name)).unwrap().language_id, id);
    }
    // Both went to the one LemMinX at the root.
    assert_eq!(fake.launches(), 1);
}

#[test]
fn settings_reach_lemminx() {
    let fake = FakeServer::new(Script::default());
    let clock = Arc::new(ManualClock::new());
    let (mut manager, events) = manager(fake.launcher(), Some(clock.clone()));
    let mut settings = LspSettings::default();
    let off = json!({ "xml": { "validation": { "enabled": false } } });
    settings
        .servers
        .insert(LEMMINX.into(), server(json!({ "settings": off.clone() })));
    manager.update_settings(&settings);
    let mut buffer = Buffer::new("<a/>\n");
    let name = format!("{ROOT}/a.xml");
    let id = open(&mut manager, root(), &mut buffer, &name, "xml").expect("a server takes it");

    // LemMinX never asks workspace/configuration: it reads them at start
    // from initializationOptions.settings...
    assert_eq!(initialization_options(&fake, 1), json!({ "settings": off }));

    // ...and a change from didChangeConfiguration, with no restart.
    let on = json!({ "xml": { "validation": { "enabled": true } } });
    settings.servers.get_mut(LEMMINX).unwrap().settings = on.as_object().cloned();
    manager.update_settings(&settings);
    let records = fake.wait_for_at(1, "didChangeConfiguration", |records| {
        records
            .iter()
            .any(|r| r.is_notification("workspace/didChangeConfiguration"))
    });
    let sent = records.iter().find_map(|r| match r {
        Record::Notification { method, params } if method == "workspace/didChangeConfiguration" => {
            Some(params["settings"].clone())
        }
        _ => None,
    });
    assert_eq!(sent, Some(on.clone()));
    assert_eq!(fake.launches(), 1);

    // A crash restart starts with the settings as changed, not as launched.
    fake.crash();
    loop {
        match events.status(id) {
            ServerStatus::Restarting(1) => break,
            ServerStatus::Starting | ServerStatus::Ready | ServerStatus::Indexing { .. } => {}
            status => panic!("{status:?}"),
        }
    }
    clock.wait_for_sleep(Duration::from_secs(1));
    clock.advance(Duration::from_secs(1));
    assert_eq!(initialization_options(&fake, 2), json!({ "settings": on }));
    assert_eq!(fake.launches(), 2);

    // Options the user sets keep their own `settings`; others gain them.
    let user = json!({ "settings": { "xml": {} }, "extendedClientCapabilities": {} });
    assert_eq!(
        with_settings_in_options(Some(user.clone()), on.clone()),
        Some(user)
    );
    assert_eq!(
        with_settings_in_options(Some(json!({ "a": 1 })), on.clone()),
        Some(json!({ "a": 1, "settings": on }))
    );
    assert_eq!(
        with_settings_in_options(Some(json!([1])), on.clone()),
        Some(json!([1]))
    );
    assert_eq!(
        with_settings_in_options(None, on.clone()),
        Some(json!({ "settings": on }))
    );
}

#[test]
fn install_names_this_machines_zip() {
    use std::env::consts::{ARCH, OS};
    let spec = registry::builtin_specs()
        .into_iter()
        .find(|s| s.name == LEMMINX)
        .unwrap();
    let install = spec.install.expect("an install hint");
    assert_eq!(install, registry::lemminx_install(OS, ARCH));
    assert!(!install.contains('\n'), "{install}");
    let zip = match (OS, ARCH) {
        ("macos", "aarch64") => Some("lemminx-osx-aarch_64.zip"),
        ("macos", "x86_64") => Some("lemminx-osx-x86_64.zip"),
        ("linux", "aarch64") => Some("lemminx-linux-aarch_64.zip"),
        ("linux", "x86_64") => Some("lemminx-linux-x86_64.zip"),
        ("windows", "x86_64" | "aarch64") => Some("lemminx-win32.zip"),
        _ => None,
    };
    match zip {
        Some(zip) => {
            assert!(install.starts_with(zip), "{install}");
            assert!(
                install.contains("https://github.com/redhat-developer/vscode-xml/releases"),
                "{install}"
            );
        }
        None => assert!(install.contains("uber.jar"), "{install}"),
    }

    // Every platform we ship names its own zip; others the jar.
    for (os, arch, zip) in [
        ("macos", "aarch64", "lemminx-osx-aarch_64.zip"),
        ("macos", "x86_64", "lemminx-osx-x86_64.zip"),
        ("linux", "aarch64", "lemminx-linux-aarch_64.zip"),
        ("linux", "x86_64", "lemminx-linux-x86_64.zip"),
        ("windows", "x86_64", "lemminx-win32.zip"),
        ("windows", "aarch64", "lemminx-win32.zip"),
    ] {
        let install = registry::lemminx_install(os, arch);
        assert!(install.starts_with(zip), "{os} {arch}: {install}");
    }
    assert!(registry::lemminx_install("windows", "x86_64").ends_with("as lemminx.exe"));
    assert!(registry::lemminx_install("freebsd", "x86_64").contains("uber.jar"));
}
