// SPDX-License-Identifier: Apache-2.0

//! The other platforms' default keymap layers kept with the keymap store
//! (`SharedKeymap::platform_defaults`) are read when first asked for, not
//! by `kiln::init` or a resolve of the keymap again, headless: and read
//! then, they're what the app would have on each platform.

use std::{fs, path::Path};

use gpui::{App, TestAppContext};
use kiln::{
    CommandSpec, Config, Contributions, Keys,
    core::{ApiVersion, KeymapLayer, Os, extension::MANIFEST_FILE},
    platform::{
        Capabilities,
        config::{BatchSender, batch_channel, keymap_store},
    },
};

mod notes {
    kiln::commands!(
        notes,
        [
            /// Tidy
            Tidy,
            /// Archive
            Archive,
        ]
    );
}

/// The app's keymap: keys of its own on each platform.
const KEYMAP: &str = "[[bindings]]\n\
    keys = { macos = \"cmd-alt-t\", default = \"ctrl-alt-t\" }\n\
    command = \"notes.tidy\"\n";

const MANIFEST: &str = "\
id = \"acme.tidy\"
name = \"Tidy\"
version = \"1.0.0\"
license = \"MIT\"

[engine]
notes = \"1.0\"

[contributes]
keymaps = [\"keymap.toml\"]
";

/// The extension's keymap: a binding on Linux alone.
const EXTENSION_KEYMAP: &str =
    "[[bindings]]\nkeys = \"f9\"\ncommand = \"notes.tidy\"\nplatform = \"linux\"\n";

/// Sets the app up as on `os`, with the extension under `state`; keeps
/// what sends the extensions' batches, which a dropped sender would end.
fn init(state: &Path, os: Os, cx: &mut TestAppContext) -> BatchSender {
    let extensions = state.join("extensions");
    let (sender, batches) = batch_channel();
    let config = Config::new("com.example.Notes", "Notes")
        .commands(notes::register)
        .keymap("keymap.toml", KEYMAP)
        .extensions(&extensions, "notes", ApiVersion { major: 1, minor: 0 })
        .capabilities(Capabilities::for_os(os))
        .watch_with(batches);
    let diagnostics = cx.update(|cx| kiln::init(cx, config));
    assert_eq!(diagnostics, [], "on {os:?}");
    cx.run_until_parked();
    sender
}

/// Writes the extension, its keymap binding on Linux alone.
fn extension(state: &Path) {
    let extension = state.join("extensions").join("tidy");
    fs::create_dir_all(&extension).unwrap();
    fs::write(extension.join(MANIFEST_FILE), MANIFEST).unwrap();
    fs::write(extension.join("keymap.toml"), EXTENSION_KEYMAP).unwrap();
}

/// Contributes Archive with keys of its own on each platform, which
/// resolves the keymap again.
fn contribute_archive(cx: &mut TestAppContext) {
    cx.update(|cx| {
        let keys = Keys::ByPlatform(vec![
            ("macos".into(), "cmd-alt-a".into()),
            ("default".into(), "ctrl-alt-a".into()),
        ]);
        Contributions::add_command(cx, CommandSpec::new::<notes::Archive>("Archive").keys(keys));
    });
    cx.run_until_parked();
}

/// The platforms whose default layers the app's keymap store holds.
fn held(cx: &mut TestAppContext) -> Vec<Os> {
    cx.update(|cx| keymap_store(cx).unwrap().held_platforms())
}

/// The store's default layers: what the app has on the platform it was
/// set up as.
fn defaults(cx: &mut TestAppContext) -> Vec<KeymapLayer> {
    cx.update(|cx| keymap_store(cx).unwrap().defaults())
}

fn platform_defaults(cx: &App) -> Vec<(Os, Vec<KeymapLayer>)> {
    let store = keymap_store(cx).unwrap();
    store.platform_defaults(cx).expect("kept with its defaults")
}

#[gpui::test]
fn other_platforms_layers_are_not_resolved_at_start(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    extension(state.path());
    let _sender = init(state.path(), Os::MacOs, cx);
    assert_eq!(held(cx), [Os::MacOs]);

    // Nor when the keymap is resolved again.
    contribute_archive(cx);
    assert_eq!(held(cx), [Os::MacOs]);

    // Asked for, they're read and kept.
    cx.update(|cx| platform_defaults(cx));
    assert_eq!(held(cx), Os::ALL);
    contribute_archive(cx);
    assert_eq!(held(cx), [Os::MacOs]);
}

#[gpui::test]
fn other_platforms_layers_match_the_eager_ones(
    cx: &mut TestAppContext,
    macos: &mut TestAppContext,
    linux: &mut TestAppContext,
    windows: &mut TestAppContext,
) {
    let state = tempfile::tempdir().unwrap();
    extension(state.path());
    let _senders = [
        init(state.path(), Os::MacOs, cx),
        init(state.path(), Os::MacOs, macos),
        init(state.path(), Os::Linux, linux),
        init(state.path(), Os::Windows, windows),
    ];
    let mut eager = [
        (Os::MacOs, macos),
        (Os::Linux, linux),
        (Os::Windows, windows),
    ];
    let check = |cx: &mut TestAppContext, eager: &mut [(Os, &mut TestAppContext)]| {
        let lazy = cx.update(|cx| platform_defaults(cx));
        let expected: Vec<(Os, Vec<KeymapLayer>)> = (eager.iter_mut())
            .map(|(os, cx)| (*os, defaults(cx)))
            .collect();
        assert_eq!(lazy, expected);
    };
    check(cx, &mut eager);
    // The extension's binding is among Linux's alone.
    let lazy = cx.update(|cx| platform_defaults(cx));
    let f9 = |layers: &[KeymapLayer]| {
        (layers.iter())
            .flat_map(|layer| &layer.entries)
            .any(|entry| entry.keys.to_string() == "f9")
    };
    let with_f9: Vec<Os> = (lazy.iter())
        .filter(|(_, layers)| f9(layers))
        .map(|(os, _)| *os)
        .collect();
    assert_eq!(with_f9, [Os::Linux]);

    // Read again once the defaults change, with the command contributed.
    contribute_archive(cx);
    for (_, eager) in &mut eager {
        contribute_archive(eager);
    }
    check(cx, &mut eager);
    let archive = |layers: &[KeymapLayer]| {
        (layers.iter())
            .flat_map(|layer| &layer.entries)
            .filter(|entry| entry.command.as_ref().map(|id| id.as_str()) == Some("notes.archive"))
            .map(|entry| entry.keys.to_string())
            .collect::<Vec<_>>()
    };
    let lazy = cx.update(|cx| platform_defaults(cx));
    let keys: Vec<(Os, Vec<String>)> = (lazy.iter())
        .map(|(os, layers)| (*os, archive(layers)))
        .collect();
    assert_eq!(
        keys,
        [
            (Os::MacOs, vec!["cmd-alt-a".to_owned()]),
            (Os::Linux, vec!["ctrl-alt-a".to_owned()]),
            (Os::Windows, vec!["ctrl-alt-a".to_owned()]),
        ]
    );
}
