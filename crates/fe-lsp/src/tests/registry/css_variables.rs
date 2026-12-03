//! css-variables-language-server, the built-in add-on for the custom
//! properties of stylesheets and the languages that embed CSS
//! (docs/decisions/q5j03ax2af-lsp-add-on-servers.md §2).

use std::time::Duration;

use fe_buffer::Buffer;
use fe_config::settings::{LspSettings, TypescriptServer};
use lsp_types::FileChangeType;
use serde_json::{Value, json};

use super::{Events, configuration, names, open, root, routed, server, strings, uri, wait_until};
use crate::fake::{FakeServer, Record, fake_path};
use crate::registry::{Registry, servers_for};
use crate::{LspEvent, Notice, ServerId};

const NAME: &str = "css-variables-language-server";
const WATCHED: &str = "workspace/didChangeWatchedFiles";
const LANGUAGES: [&str; 10] = [
    "css",
    "scss",
    "less",
    "html",
    "javascript",
    "typescript",
    "tsx",
    "vue",
    "svelte",
    "astro",
];

#[test]
fn is_add_on_beside_css_server_and_beside_ts_server_for_tsx() {
    let specs = Registry::default().specs();
    let spec = specs.iter().find(|spec| spec.name == NAME).unwrap();
    assert_eq!(spec.command.to_str(), Some(NAME));
    assert_eq!(spec.args, strings(&["--stdio"]));
    assert_eq!(spec.languages, strings(&LANGUAGES));
    assert_eq!(spec.root_markers, strings(&["package.json"]));
    assert!(spec.add_on);
    // A missing one is launched and stops, so the host can name its package.
    assert!(!spec.only_if_found);
    assert_eq!(spec.package.as_deref(), Some(NAME));
    assert_eq!(spec.repoll, Some(Duration::from_millis(3000)));

    for language in LANGUAGES {
        let servers = servers_for(&specs, language);
        let add_ons: Vec<&str> = servers.add_ons.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(add_ons, [NAME], "{language}");
    }
    assert!(servers_for(&specs, "rust").add_ons.is_empty());
    // The first add-on leads a language with no main server.
    for language in ["vue", "svelte", "astro"] {
        let servers = servers_for(&specs, language);
        assert!(servers.primary.is_none(), "{language}");
        assert_eq!(servers.lead().unwrap().name, NAME, "{language}");
    }

    for language in ["css", "scss", "less"] {
        let primary = servers_for(&specs, language).primary.unwrap();
        assert_eq!(primary.name, "vscode-css-language-server", "{language}");
    }
    for (choice, main) in [
        (TypescriptServer::TypescriptGo, "typescript-go"),
        (
            TypescriptServer::TypescriptLanguageServer,
            "typescript-language-server",
        ),
    ] {
        let mut registry = Registry::default();
        registry.set_settings(LspSettings {
            typescript_server: choice,
            ..LspSettings::default()
        });
        let specs = registry.specs();
        let servers = servers_for(&specs, "tsx");
        assert_eq!(servers.lead().unwrap().name, main);
        assert_eq!(servers.add_ons[0].name, NAME);
    }

    // Through the manager: each document starts both.
    for (file, language, main) in [
        ("a.css", "css", "vscode-css-language-server"),
        ("a.tsx", "tsx", "typescript-go"),
    ] {
        let (fake, mut manager, _events) = routed();
        manager.update_settings(&LspSettings::default());
        let mut buffer = Buffer::new("\n");
        let path = fake_path(file);
        open(
            &mut manager,
            root(),
            &mut buffer,
            path.to_str().unwrap(),
            language,
        )
        .expect("a server takes it");
        wait_until("both servers", || fake.launches() == 2);
        let launched = fake.launched();
        let mut launched = names(&launched);
        launched.sort_unstable();
        let mut want = [main, NAME];
        want.sort_unstable();
        assert_eq!(launched, want, "{file}");
    }
}

/// The server's default settings.
fn defaults() -> Value {
    json!({
        "lookupFiles": ["**/*.less", "**/*.scss", "**/*.sass", "**/*.css"],
        "blacklistFolders": [
            "**/.cache", "**/.DS_Store", "**/.git", "**/.hg", "**/.next", "**/.svn",
            "**/bower_components", "**/CVS", "**/dist", "**/node_modules", "**/tests",
            "**/tmp", "**/target", "**/build", "**/out", "**/vendor", "**/.worktrees",
        ],
    })
}

/// The `n`th watched-files notification the first launch is sent, as the
/// URIs it names.
fn watched(fake: &FakeServer, n: usize) -> Vec<String> {
    let sent = |records: &[Record]| -> Vec<Value> {
        records
            .iter()
            .filter_map(|record| match record {
                Record::Notification { method, params } if method == WATCHED => {
                    Some(params.clone())
                }
                _ => None,
            })
            .collect()
    };
    let records = fake.wait_for("the watched files", |records| sent(records).len() >= n);
    sent(&records)[n - 1]["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|change| change["uri"].as_str().unwrap().to_owned())
        .collect()
}

fn uris(files: &[&str]) -> Vec<String> {
    files
        .iter()
        .map(|file| uri(fake_path(file).to_str().unwrap()).to_string())
        .collect()
}

fn configured(events: &Events, server: ServerId) {
    events.until("the configuration's Notified", |event| match event {
        LspEvent::Notified {
            server: from,
            what: Notice::Configuration,
        } if from == server => Some(()),
        _ => None,
    });
}

#[test]
fn settings_reach_workspace_configuration_and_watch_follows_them() {
    // Vue has no main server, so the add-on is the only one launched.
    let (fake, mut manager, events) = routed();
    let mut settings = LspSettings::default();
    manager.update_settings(&settings);
    let mut buffer = Buffer::new("<style></style>\n");
    let path = fake_path("a.vue");
    let id = open(
        &mut manager,
        root(),
        &mut buffer,
        path.to_str().unwrap(),
        "vue",
    )
    .expect("the add-on takes it");
    fake.wait_initialized();
    assert_eq!(names(&fake.launched()), [NAME]);
    let answers = configuration(&fake, 1, &[Some("cssVariables")]);
    assert_eq!(answers, json!([defaults()]));

    // The watch reads the same lists: what the scan reads, minus the
    // folders it leaves out.
    let changed = |files: &[&str]| {
        files
            .iter()
            .map(|file| (fake_path(file), FileChangeType::CHANGED))
            .collect::<Vec<_>>()
    };
    let files = [
        "a.css",
        "b.scss",
        "c.less",
        "d.sass",
        "app.ts",
        "node_modules/e.css",
        "target/f.css",
        "build/g.css",
        "out/h.css",
        "vendor/i.css",
        ".worktrees/j.css",
        "dist/k.css",
    ];
    manager.files_changed(changed(&files));
    assert_eq!(watched(&fake, 1), uris(&files[..4]));

    // A user's own lists reach the server, and the watch moves with them
    // without a restart.
    let mine = json!({
        "lookupFiles": ["**/*.scss"],
        "blacklistFolders": ["**/generated"],
    });
    settings.servers.insert(
        NAME.into(),
        server(json!({ "settings": { "cssVariables": mine } })),
    );
    manager.update_settings(&settings);
    configured(&events, id);
    let answers = configuration(&fake, 1, &[Some("cssVariables")]);
    assert_eq!(answers, json!([mine]));
    manager.files_changed(changed(&[
        "a.css",
        "b.scss",
        "generated/l.scss",
        "target/m.scss",
    ]));
    assert_eq!(watched(&fake, 2), uris(&["b.scss", "target/m.scss"]));
    assert_eq!(fake.launches(), 1);
}

#[test]
fn settings_can_turn_the_add_on_off() {
    let mut registry = Registry::default();
    let mut settings = LspSettings::default();
    settings
        .servers
        .insert(NAME.into(), server(json!({ "enabled": false })));
    registry.set_settings(settings);
    let specs = registry.specs();
    assert!(specs.iter().all(|spec| spec.name != NAME));
    let css = servers_for(&specs, "css");
    assert!(css.add_ons.is_empty());
    assert_eq!(css.primary.unwrap().name, "vscode-css-language-server");
}
