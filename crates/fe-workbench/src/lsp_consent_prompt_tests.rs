//! The consent prompt: its text, who it asks, and what the answers do.

use std::{fs, io, path::Path, sync::Arc};

use fe_dap::{
    AdapterSpec, LaunchCancel,
    fake::{FakeLauncher, Script},
};
use fe_lsp::ServerSpec;
use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext};
use kiln::core::extension::MANIFEST_FILE;

use crate::{
    DEBUG_CONSENT_FILE, ExtensionAdapter, ExtensionServer, Invocation, Launch,
    PendingAdapterConsent, PendingConsent, Workbench,
    debug_consent::gate,
    extension_adapter_specs, extension_servers,
    lsp_consent_prompt::{adapter_prompt_text, consent_prompt_text},
    pending_adapter_consents, pending_extension_consents, set_debug_consent_file,
    set_extension_adapters, set_extension_servers,
};
use fe_gpui::{EditorSettings, EditorTheme};

fn pending(invocation: Invocation, previous: Option<Invocation>) -> PendingConsent {
    PendingConsent {
        extension_id: "acme.zig".into(),
        extension_name: "Zig".into(),
        extension_version: "1.2.3".into(),
        extension_license: "MIT".into(),
        extension_dir: "/ext/zig".into(),
        server: "zls".into(),
        languages: vec!["zig".into(), "zir".into()],
        invocation,
        previous,
        declined: false,
    }
}

fn invocation(command: &str, args: &[&str]) -> Invocation {
    Invocation {
        command: command.into(),
        args: args.iter().map(|arg| (*arg).to_owned()).collect(),
        env: [("ZLS_LOG".to_owned(), "info".to_owned())].into(),
        script_hashes: Default::default(),
        package_hash: String::new(),
    }
}

#[test]
fn consent_prompt_text_shows_the_effective_invocation() {
    let plain = invocation("/opt/zls/bin/zls", &["--stdio", "--log"]);
    let (question, detail) = consent_prompt_text(&pending(plain.clone(), None));
    assert_eq!(question, "Allow Zig to run a language server?");
    for expected in [
        "acme.zig",
        "1.2.3",
        "MIT",
        "/ext/zig",
        "zls",
        "zig, zir",
        "/opt/zls/bin/zls",
        "--stdio",
        "--log",
        "ZLS_LOG=info",
    ] {
        assert!(detail.contains(expected), "{expected} in {detail}");
    }
    assert!(!detail.contains("can run any code"));
    assert!(!detail.contains("changed what it runs"));

    // An interpreter can run anything its arguments say, and its script is named.
    let mut node = invocation("/usr/bin/node", &["server.js"]);
    node.script_hashes
        .insert("server.js".into(), "abc123 /ext/zig/server.js".into());
    let (_, detail) = consent_prompt_text(&pending(node, None));
    assert!(detail.contains("node can run any code in its arguments."));
    assert!(detail.contains("/ext/zig/server.js"));

    // A change shows what was granted before.
    let old = invocation("/opt/zls/old/zls", &["--stdio"]);
    let (_, detail) = consent_prompt_text(&pending(plain, Some(old)));
    assert!(detail.contains("This extension changed what it runs."));
    assert!(detail.contains("/opt/zls/old/zls"));
    assert!(detail.contains("/opt/zls/bin/zls"));
}

/// An extension directory, canonical.
fn extension(dir: &Path) -> std::path::PathBuf {
    let path = dir.join("zig");
    fs::create_dir_all(&path).unwrap();
    dunce::canonicalize(&path).unwrap()
}

fn server(extension: &Path, args: &[&str]) -> ExtensionServer {
    ExtensionServer {
        extension_id: "acme.zig".into(),
        extension_name: "Zig".into(),
        extension_version: "1.2.3".into(),
        extension_license: "MIT".into(),
        extension_dir: extension.to_owned(),
        spec: ServerSpec {
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
            languages: vec!["zig".into()],
            ..ServerSpec::new("zls", "/opt/zls/bin/zls")
        },
    }
}

/// A headless workbench in a new window.
fn window(cx: &mut TestAppContext) -> (Entity<Workbench>, VisualTestContext) {
    let launch = Launch {
        root: None,
        file: None,
    };
    let (workbench, vcx) = cx.add_window_view(move |window, cx| {
        let theme = EditorTheme::default_dark(cx);
        Workbench::new(launch, theme, EditorSettings::default(), window, cx)
    });
    let mut vcx = vcx.clone();
    vcx.update(|window, cx| {
        window.focus(&workbench.focus_handle(cx), cx);
        window.activate_window();
    });
    vcx.run_until_parked();
    (workbench, vcx)
}

fn init(cx: &mut TestAppContext) {
    cx.update(|cx| {
        fe_gpui::init(cx);
        crate::init(cx);
    });
}

fn give(cx: &mut TestAppContext, servers: Vec<ExtensionServer>) {
    cx.update(|cx| set_extension_servers(cx, servers));
    cx.run_until_parked();
}

fn handed(cx: &mut TestAppContext) -> usize {
    cx.update(|cx| extension_servers(cx).len())
}

#[gpui::test]
fn a_pending_consent_prompts_the_active_window_once(cx: &mut TestAppContext) {
    init(cx);
    let dir = tempfile::tempdir().unwrap();
    let ext = extension(dir.path());
    let (_first, mut first_cx) = window(cx);
    let (_second, second_cx) = window(cx);
    first_cx.deactivate_window();
    give(cx, vec![server(&ext, &["--stdio"])]);

    // The second window is the active one: it asks.
    let (question, detail) = second_cx.pending_prompt().expect("a prompt");
    assert_eq!(question, "Allow Zig to run a language server?");
    assert!(detail.contains("--stdio"), "{detail}");

    // The first window becoming active doesn't ask for the same server: once
    // it's answered, nothing else is asked (the platform shows one prompt
    // for all windows).
    first_cx.update(|window, _| window.activate_window());
    first_cx.run_until_parked();
    second_cx.simulate_prompt_answer("Don't Allow");
    cx.run_until_parked();
    assert!(!first_cx.has_pending_prompt());
    assert!(!second_cx.has_pending_prompt());
}

#[gpui::test]
fn allow_grants_and_dont_allow_declines(cx: &mut TestAppContext) {
    init(cx);
    let dir = tempfile::tempdir().unwrap();
    let ext = extension(dir.path());
    let (_workbench, mut vcx) = window(cx);

    give(cx, vec![server(&ext, &["--stdio"])]);
    assert_eq!(handed(cx), 0);
    vcx.simulate_prompt_answer("Allow");
    cx.run_until_parked();
    assert_eq!(handed(cx), 1);
    assert!(!vcx.has_pending_prompt());

    // A changed granted server asks again; Don't Allow leaves what ran, out.
    give(cx, vec![server(&ext, &["--stdio", "--verbose"])]);
    assert!(vcx.has_pending_prompt());
    vcx.simulate_prompt_answer("Don't Allow");
    cx.run_until_parked();
    assert_eq!(handed(cx), 0);
    assert!(!vcx.has_pending_prompt());

    // Not asked again for the same invocation, even when the window comes back.
    vcx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    assert!(!vcx.has_pending_prompt());
    assert!(cx.update(|cx| pending_extension_consents(cx))[0].declined);

    // Until it changes.
    give(cx, vec![server(&ext, &["--stdio", "--other"])]);
    assert!(vcx.has_pending_prompt());
}

#[gpui::test]
fn closing_the_window_leaves_it_pending(cx: &mut TestAppContext) {
    init(cx);
    let dir = tempfile::tempdir().unwrap();
    let ext = extension(dir.path());
    let (_first, mut first_cx) = window(cx);
    give(cx, vec![server(&ext, &["--stdio"])]);
    assert!(first_cx.has_pending_prompt());

    // The window closes with the prompt up: nothing was decided.
    first_cx.update(|window, _| window.remove_window());
    cx.run_until_parked();
    assert_eq!(cx.update(|cx| pending_extension_consents(cx)).len(), 1);
    assert!(!cx.update(|cx| pending_extension_consents(cx))[0].declined);
    assert_eq!(handed(cx), 0);

    // The platform still queues the closed window's prompt: answering it
    // decides nothing.
    let (_second, second_cx) = window(cx);
    second_cx.simulate_prompt_answer("Don't Allow");
    cx.run_until_parked();
    let asked = cx.update(|cx| pending_extension_consents(cx));
    assert_eq!(asked.len(), 1);
    assert!(!asked[0].declined);

    // The next window to be active asks afresh, and its Allow grants.
    assert!(second_cx.has_pending_prompt());
    second_cx.simulate_prompt_answer("Allow");
    cx.run_until_parked();
    assert_eq!(handed(cx), 1);
    assert!(!second_cx.has_pending_prompt());
}

fn pending_adapter(invocation: Invocation, previous: Option<Invocation>) -> PendingAdapterConsent {
    PendingAdapterConsent {
        extension_id: "acme.zig".into(),
        extension_name: "Zig".into(),
        extension_version: "1.2.3".into(),
        extension_license: "MIT".into(),
        extension_dir: "/ext/zig".into(),
        adapter: "zigdbg".into(),
        languages: vec!["zig".into(), "zir".into()],
        invocation,
        previous,
        declined: false,
    }
}

#[test]
fn adapter_prompt_text_shows_the_effective_invocation() {
    let plain = invocation("/opt/zls/bin/zigdbg", &["--stdio", "a\nRuns: b\u{202e}"]);
    let (question, detail) = adapter_prompt_text(&pending_adapter(plain.clone(), None));
    assert_eq!(question, "Allow Zig to run a debug adapter?");
    for expected in [
        "acme.zig",
        "1.2.3",
        "MIT",
        "/ext/zig",
        "Debug adapter: zigdbg",
        "Languages: zig, zir",
        "Runs: /opt/zls/bin/zigdbg",
        "Argument: --stdio",
        // An argument can't start a line of its own, nor reorder one.
        "Argument: a\\nRuns: b\\u{202e}",
        "Environment: ZLS_LOG=info",
        "It runs with your permissions",
    ] {
        assert!(detail.contains(expected), "{expected} in {detail}");
    }
    assert!(!detail.contains("can run any code"), "{detail}");
    assert!(!detail.contains("changed what it runs"), "{detail}");

    // An interpreter's files are named, by the hashes of their contents:
    // not a link on the way to one.
    let mut node = invocation("/usr/bin/node", &["/ext/zig/adapter.js"]);
    node.script_hashes = [
        (
            "/ext/zig/adapter.js".to_owned(),
            format!("{} /ext/zig/real.js", "a1".repeat(32)),
        ),
        (
            "links /ext/zig/adapter.js".to_owned(),
            "/ext/zig/adapter.js => real.js".to_owned(),
        ),
    ]
    .into();
    let (_, detail) = adapter_prompt_text(&pending_adapter(node, None));
    assert!(detail.contains("node can run any code in its arguments."));
    assert!(detail.contains("Script: /ext/zig/real.js"), "{detail}");
    assert_eq!(detail.matches("Script: ").count(), 1, "{detail}");

    // A change shows what was granted before, or that only files changed.
    let old = invocation("/opt/zls/old/zigdbg", &["--stdio"]);
    let (_, detail) = adapter_prompt_text(&pending_adapter(plain.clone(), Some(old)));
    assert!(detail.contains("This extension changed what it runs."));
    assert!(detail.contains("/opt/zls/old/zigdbg"));
    assert!(detail.contains("/opt/zls/bin/zigdbg"));
    let mut repacked = plain.clone();
    repacked.package_hash = "another".into();
    let (_, detail) = adapter_prompt_text(&pending_adapter(plain, Some(repacked)));
    assert!(
        detail.contains("This extension's files changed since you allowed it."),
        "{detail}"
    );
    assert_eq!(detail.matches("Runs: /").count(), 1, "{detail}");
}

/// The extension in `extension`'s debug adapter `zls`, named as [`server`]'s
/// server is: this very program, which every platform can run, given
/// `adapter.js` and `args`.
fn adapter(extension: &Path, args: &[&str]) -> ExtensionAdapter {
    fs::write(extension.join(MANIFEST_FILE), "id = \"acme.zig\"\n").unwrap();
    let args = ["adapter.js"].iter().chain(args);
    ExtensionAdapter {
        extension_id: "acme.zig".into(),
        extension_name: "Zig".into(),
        extension_version: "1.2.3".into(),
        extension_license: "MIT".into(),
        extension_dir: extension.to_owned(),
        spec: AdapterSpec {
            args: args.map(|arg| (*arg).to_owned()).collect(),
            languages: vec!["zig".into()],
            ..AdapterSpec::new("zls", std::env::current_exe().unwrap())
        },
        workspace: false,
    }
}

fn give_adapters(cx: &mut TestAppContext, adapters: Vec<ExtensionAdapter>) {
    cx.update(|cx| set_extension_adapters(cx, adapters));
    cx.run_until_parked();
}

fn handed_adapters(cx: &mut TestAppContext) -> Vec<AdapterSpec> {
    cx.update(|cx| extension_adapter_specs(cx))
}

/// Starts `spec` through a session's launcher, as it's handed now.
fn launch(cx: &mut TestAppContext, spec: &AdapterSpec, cwd: &Path) -> io::Result<()> {
    let launcher = Arc::new(FakeLauncher::new(Script::default()));
    let gated = cx.update(|cx| gate(cx, launcher, Some(spec.clone())));
    gated.launch(spec, cwd, &LaunchCancel::new()).map(drop)
}

#[gpui::test]
fn a_pending_debug_adapter_is_asked_about(cx: &mut TestAppContext) {
    init(cx);
    let dir = tempfile::tempdir().unwrap();
    let ext = extension(dir.path());
    fs::write(ext.join("adapter.js"), "run(1)\n").unwrap();
    let file = dir.path().join("state").join(DEBUG_CONSENT_FILE);
    cx.update(|cx| set_debug_consent_file(cx, file.clone()));
    let (_first, mut first_cx) = window(cx);
    let (_workbench, mut vcx) = window(cx);

    // The active window asks once, and nothing is handed meanwhile.
    give_adapters(cx, vec![adapter(&ext, &["--stdio"])]);
    let (question, detail) = vcx.pending_prompt().expect("a prompt");
    assert_eq!(question, "Allow Zig to run a debug adapter?");
    assert!(detail.contains("--stdio"), "{detail}");
    first_cx.update(|window, _| window.activate_window());
    first_cx.run_until_parked();
    vcx.update(|window, _| window.activate_window());
    vcx.run_until_parked();
    assert_eq!(handed_adapters(cx), []);

    // Don't Allow holds it, unasked however often the window comes back.
    vcx.simulate_prompt_answer("Don't Allow");
    cx.run_until_parked();
    assert!(!vcx.has_pending_prompt(), "no second window asks");
    vcx.deactivate_window();
    vcx.update(|window, _| window.activate_window());
    vcx.run_until_parked();
    assert!(!vcx.has_pending_prompt());
    assert!(cx.update(|cx| pending_adapter_consents(cx))[0].declined);
    assert_eq!(handed_adapters(cx), []);
    let held = adapter(&ext, &["--stdio"]).spec;
    assert!(launch(cx, &held, dir.path()).is_err());

    // Until it changes: Allow lets it launch, and the decision is kept.
    give_adapters(cx, vec![adapter(&ext, &["--stdio", "--verbose"])]);
    let (_, detail) = vcx.pending_prompt().expect("asked of the change");
    assert!(detail.contains("--verbose"), "{detail}");
    vcx.simulate_prompt_answer("Allow");
    cx.run_until_parked();
    assert!(!vcx.has_pending_prompt());
    assert_eq!(cx.update(|cx| pending_adapter_consents(cx)), []);
    let handed = handed_adapters(cx);
    assert_eq!(handed.len(), 1);
    launch(cx, &handed[0], dir.path()).expect("launched");
    cx.update(|cx| set_debug_consent_file(cx, file));
    cx.run_until_parked();
    assert!(!vcx.has_pending_prompt(), "read back from the file");
    assert_eq!(handed_adapters(cx), handed);

    // Declining a change holds what was launched before, too.
    give_adapters(cx, vec![adapter(&ext, &["--stdio"])]);
    vcx.simulate_prompt_answer("Don't Allow");
    cx.run_until_parked();
    assert_eq!(handed_adapters(cx), []);
    assert!(launch(cx, &handed[0], dir.path()).is_err());
    assert!(!vcx.has_pending_prompt());
}

#[gpui::test]
fn a_changed_package_asks_about_its_debug_adapter_again(cx: &mut TestAppContext) {
    init(cx);
    let dir = tempfile::tempdir().unwrap();
    let ext = extension(dir.path());
    fs::write(ext.join("adapter.js"), "run(1)\n").unwrap();
    let (_workbench, vcx) = window(cx);
    give_adapters(cx, vec![adapter(&ext, &["--stdio"])]);
    vcx.simulate_prompt_answer("Allow");
    cx.run_until_parked();
    let granted = handed_adapters(cx);
    launch(cx, &granted[0], dir.path()).expect("launched");

    // A file no argument names is added to the package. The start that
    // finds it runs what was granted, from its snapshot (T799), and has the
    // change asked about, with no reload.
    fs::write(ext.join("module.js"), "module(1)\n").unwrap();
    launch(cx, &granted[0], dir.path()).expect("the snapshot launched");
    cx.run_until_parked();
    let (question, detail) = vcx.pending_prompt().expect("asked again");
    assert_eq!(question, "Allow Zig to run a debug adapter?");
    assert!(
        detail.contains("This extension's files changed since you allowed it."),
        "{detail}"
    );
    launch(cx, &granted[0], dir.path()).expect("still the snapshot");
    cx.run_until_parked();

    // It changes once more while the prompt is up: the answer is to what
    // was asked, so that's asked about too. The first grant is replaced, so
    // its spec no longer launches.
    fs::write(ext.join("module.js"), "module(2)\n").unwrap();
    vcx.simulate_prompt_answer("Allow");
    cx.run_until_parked();
    assert!(launch(cx, &granted[0], dir.path()).is_err());
    cx.run_until_parked();
    assert!(vcx.has_pending_prompt(), "asked about the second change");
    vcx.simulate_prompt_answer("Allow");
    cx.run_until_parked();
    assert!(!vcx.has_pending_prompt());
    let renewed = handed_adapters(cx);
    assert_eq!(renewed.len(), 1);
    launch(cx, &renewed[0], dir.path()).expect("launched again");
}

#[gpui::test]
fn a_server_and_a_debug_adapter_of_one_name_are_each_asked_about(cx: &mut TestAppContext) {
    init(cx);
    let dir = tempfile::tempdir().unwrap();
    let ext = extension(dir.path());
    fs::write(ext.join("adapter.js"), "run(1)\n").unwrap();
    let (_first, mut first_cx) = window(cx);
    let (_second, mut second_cx) = window(cx);

    // Made first: its manifest is part of the package the server's consent
    // is to.
    let debug = adapter(&ext, &["--stdio"]);

    // One window asks about the server; the other, then active, about the
    // adapter.
    first_cx.update(|window, _| window.activate_window());
    first_cx.run_until_parked();
    give(cx, vec![server(&ext, &["--stdio"])]);
    assert!(first_cx.has_pending_prompt());
    second_cx.update(|window, _| window.activate_window());
    second_cx.run_until_parked();
    give_adapters(cx, vec![debug]);
    first_cx.simulate_prompt_answer("Allow");
    cx.run_until_parked();
    // The platform queues the windows' prompts in order.
    assert_eq!(handed(cx), 1);
    assert_eq!(handed_adapters(cx), []);
    let (question, _) = second_cx.pending_prompt().expect("the adapter's");
    assert_eq!(question, "Allow Zig to run a debug adapter?");
    second_cx.simulate_prompt_answer("Allow");
    cx.run_until_parked();
    assert_eq!(handed_adapters(cx).len(), 1);
    assert!(!second_cx.has_pending_prompt());

    // One window asks about one, then the other, the server first.
    give_adapters(cx, Vec::new());
    give(cx, vec![server(&ext, &["--stdio", "--verbose"])]);
    give_adapters(cx, vec![adapter(&ext, &["--stdio", "--verbose"])]);
    let (question, _) = second_cx.pending_prompt().expect("the server's");
    assert_eq!(question, "Allow Zig to run a language server?");
    second_cx.simulate_prompt_answer("Allow");
    cx.run_until_parked();
    let (question, _) = second_cx.pending_prompt().expect("the adapter's");
    assert_eq!(question, "Allow Zig to run a debug adapter?");
    second_cx.simulate_prompt_answer("Don't Allow");
    cx.run_until_parked();
    assert_eq!(handed(cx), 1);
    assert_eq!(handed_adapters(cx), []);
    assert!(!second_cx.has_pending_prompt());
}

#[gpui::test]
fn a_debug_adapter_that_cannot_be_read_whole_offers_no_allow(cx: &mut TestAppContext) {
    init(cx);
    let dir = tempfile::tempdir().unwrap();
    let ext = extension(dir.path());
    fs::write(ext.join("adapter.js"), "run(1)\n").unwrap();
    let (_workbench, vcx) = window(cx);

    // Ruby looks for a required name further than is known here.
    let mut unreadable = adapter(&ext, &["--stdio"]);
    (unreadable.spec.env).push(("RUBYOPT".into(), "-rsomewhere".into()));
    give_adapters(cx, vec![unreadable.clone()]);
    let (question, detail) = vcx.pending_prompt().expect("a prompt");
    assert_eq!(question, "Zig can't be allowed to run a debug adapter");
    assert!(detail.contains("Not everything it runs can be read"));

    // Its one button is Don't Allow, which its index mustn't make an Allow.
    vcx.simulate_prompt_answer("Don't Allow");
    cx.run_until_parked();
    assert!(!vcx.has_pending_prompt(), "not asked over and over");
    assert!(cx.update(|cx| pending_adapter_consents(cx))[0].declined);
    assert_eq!(handed_adapters(cx), []);

    // Once it can be, it's asked about as any other.
    give_adapters(cx, vec![adapter(&ext, &["--stdio"])]);
    let (question, _) = vcx.pending_prompt().expect("a prompt");
    assert_eq!(question, "Allow Zig to run a debug adapter?");
}

/// The links of one asked about are looked at as its window comes back:
/// while they're being worked out again, what follows the consents doesn't
/// begin that anew, which would never end.
#[cfg(unix)]
#[gpui::test]
fn a_link_moved_while_away_is_asked_about_on_return(cx: &mut TestAppContext) {
    init(cx);
    let dir = tempfile::tempdir().unwrap();
    let ext = extension(dir.path());
    for name in ["a.js", "b.js"] {
        fs::write(ext.join(name), "run(1)\n").unwrap();
    }
    let link = ext.join("adapter.js");
    std::os::unix::fs::symlink("a.js", &link).unwrap();
    let (_workbench, mut vcx) = window(cx);
    give_adapters(cx, vec![adapter(&ext, &["--stdio"])]);
    vcx.simulate_prompt_answer("Allow");
    cx.run_until_parked();
    assert_eq!(handed_adapters(cx).len(), 1);

    vcx.deactivate_window();
    fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink("b.js", &link).unwrap();
    assert!(!vcx.has_pending_prompt());
    vcx.update(|window, _| window.activate_window());
    vcx.run_until_parked();
    assert!(vcx.has_pending_prompt());
    vcx.simulate_prompt_answer("Allow");
    cx.run_until_parked();
    assert!(!vcx.has_pending_prompt());
    let handed = handed_adapters(cx);
    launch(cx, &handed[0], dir.path()).expect("launched");
}
