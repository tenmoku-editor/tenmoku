//! An extension's debug adapter (`[contributes.debug_adapters.<name>]`,
//! debugger card D15) is gated as an extension's language server is
//! (`debug_consent.rs`, after `lsp_consent.rs`): withheld from the
//! sessions' registry until the user consents to its invocation, asked
//! about again when that changes, checked at each start and each launch,
//! and from a workspace's extensions only once the folder is trusted.

use std::{
    cell::RefCell,
    fs,
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use fe_dap::{
    AdapterLauncher, AdapterSpec, AdapterTransport, HostOs, LaunchCancel, Registry, Status,
    SystemClock,
    fake::{FakeLauncher, Script},
    registry::Context as AdapterContext,
};
use fe_gpui::{EditorSettings, EditorTheme};
use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext};
use kiln::{
    Config,
    core::{ApiVersion, extension::MANIFEST_FILE, trust::canonical},
    platform::config::batch_channel,
    shell::trust,
};
use kiln_l10n::tr;

use crate::{
    DEBUG_CONSENT_FILE, ExtensionAdapter, Launch, PendingAdapterConsent, Workbench,
    debug_adapters_kind,
    debug_consent::{Held, gate, handed_adapters},
    debug_session::{DebugHost, set_debug_host},
    decline_extension_adapter, extension_adapter_specs, extension_adapters,
    grant_extension_adapter,
    lsp_consent::{
        hash_file, lsp_consent_snapshot::make_writable, package_hash, workspace_tree_hash,
    },
    pending_adapter_consents, set_debug_consent_file, set_extension_adapters,
    task_commands::TestFiles,
    tests::Disk,
    workbench::toast::Level,
};

pub(super) use super::executable;

/// `text` written to `path`, its folder made.
pub(super) fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// An extension `acme.dbg` at `dir`, canonical, holding `adapter.py`,
/// libraries `lib/hook.so` and `lib/trace.so`, a module folder `pylib`
/// whose package `pkg` is a symlink to `shared/pkg`, and its manifest
/// (only that it's there matters).
fn extension(dir: &Path) -> PathBuf {
    write(&dir.join("adapter.py"), "print(1)\n");
    write(&dir.join("lib/hook.so"), "hook 1\n");
    write(&dir.join("lib/trace.so"), "trace 1\n");
    write(&dir.join("pylib/helper.py"), "HELP = 1\n");
    write(&dir.join("shared/pkg/__init__.py"), "PKG = 1\n");
    std::os::unix::fs::symlink("../shared/pkg", dir.join("pylib/pkg")).unwrap();
    write(&dir.join(MANIFEST_FILE), "id = \"acme.dbg\"\n");
    dunce::canonicalize(dir).unwrap()
}

/// `acme.dbg`'s adapter `pydbg`: `python3 adapter.py --stdio`, its
/// `python3` found on the `PATH` its environment sets, `path`, preloading
/// `lib/hook.so` and `lib/trace.so` (space-separated, as `LD_PRELOAD`
/// takes them) and importing from `pylib`.
fn python_adapter(extension: &Path, path: &Path) -> ExtensionAdapter {
    ExtensionAdapter {
        extension_id: "acme.dbg".into(),
        extension_name: "Python Debugging".into(),
        extension_version: "1.2.3".into(),
        extension_license: "MIT".into(),
        extension_dir: extension.to_owned(),
        spec: AdapterSpec {
            args: vec!["adapter.py".into(), "--stdio".into()],
            env: vec![
                ("PATH".into(), path.to_string_lossy().into_owned()),
                ("PYDBG_LOG".into(), "info".into()),
                ("LD_PRELOAD".into(), "lib/hook.so lib/trace.so".into()),
                ("PYTHONPATH".into(), "pylib".into()),
            ],
            languages: vec!["python".into()],
            types: vec!["pydbg".into()],
            ..AdapterSpec::new("pydbg", "python3")
        },
        workspace: false,
    }
}

/// A temporary directory that goes with the read-only snapshots in it. Its
/// path is canonical: macOS keeps the temp folder under a symlink
/// (/var -> /private/var), and resolved paths must compare equal to it.
pub(super) struct TempDir(tempfile::TempDir, PathBuf);

pub(super) fn temp_dir() -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    let path = dunce::canonicalize(dir.path()).unwrap();
    TempDir(dir, path)
}

impl TempDir {
    pub(super) fn path(&self) -> &Path {
        &self.1
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        make_writable(self.0.path());
    }
}

/// Gives `adapters` and lets them be worked out.
pub(super) fn give(cx: &mut TestAppContext, adapters: Vec<ExtensionAdapter>) {
    cx.update(|cx| set_extension_adapters(cx, adapters));
    cx.run_until_parked();
}

pub(super) fn pending(cx: &mut TestAppContext) -> Vec<PendingAdapterConsent> {
    cx.update(|cx| pending_adapter_consents(cx))
}

/// The names and commands the sessions' registry gets.
fn handed(cx: &mut TestAppContext) -> Vec<(String, PathBuf)> {
    names(cx.update(|cx| extension_adapter_specs(cx)))
}

fn names(specs: Vec<AdapterSpec>) -> Vec<(String, PathBuf)> {
    (specs.into_iter())
        .map(|spec| (spec.name, spec.command))
        .collect()
}

/// The only adapter asked about, `adapter`.
pub(super) fn asked(cx: &mut TestAppContext, adapter: &str) -> PendingAdapterConsent {
    let pending = pending(cx);
    assert_eq!(pending.len(), 1, "{pending:#?}");
    assert_eq!(pending[0].adapter, adapter);
    pending.into_iter().next().unwrap()
}

/// How the registry a start builds now resolves `name`, from the root
/// `root`: its status and command.
pub(super) fn resolved(cx: &mut TestAppContext, name: &str, root: &Path) -> (Status, PathBuf) {
    let extension = cx.update(|cx| handed_adapters(cx));
    let login = Arc::new(fe_lsp::LoginPath::new("/nonexistent-shell"));
    let mut registry = Registry::new(login).with_os(HostOs::Linux);
    extension.hand_to(&mut registry);
    let adapter = registry
        .find(name, &AdapterContext::new(root))
        .expect("listed");
    (adapter.status, adapter.spec.command)
}

/// Launches `spec` on `gated` from `root` and returns what `launcher` was
/// given, which names nothing in the installed `extension`: it runs from the
/// snapshot of the package granted, whatever `extension` holds now.
pub(super) fn launched_from_snapshot(
    gated: &Arc<dyn AdapterLauncher>,
    spec: &AdapterSpec,
    launcher: &FakeLauncher,
    extension: &Path,
    root: &Path,
) -> AdapterSpec {
    let before = launcher.launched().len();
    if let Err(error) = gated.launch(spec, root, &LaunchCancel::new()) {
        panic!("not launched: {error}");
    }
    let mut launched = launcher.launched();
    assert_eq!(launched.len(), before + 1);
    let (launched, _) = launched.remove(before);
    let ours = extension.to_string_lossy();
    let named = format!(
        "{:?} {:?} {:?}",
        launched.command, launched.args, launched.env
    );
    assert!(!named.contains(&*ours), "{named}");
    launched
}

/// A decision as the consent file holds it.
#[derive(serde::Serialize)]
struct StoredGrant {
    extension_dir: PathBuf,
    adapter: String,
    decision: String,
    invocation: crate::Invocation,
}

#[gpui::test]
fn a_changed_invocation_asks_again(cx: &mut TestAppContext) {
    let dir = temp_dir();
    let extension = extension(&dir.path().join("dbg"));
    let (a, b) = (dir.path().join("a"), dir.path().join("b"));
    executable(&a.join("python3"), "#!/bin/sh\n");
    executable(&b.join("python3"), "#!/bin/sh\n");
    let (a, b) = (canonical(&a), canonical(&b));
    let consent = dir.path().join("state").join(DEBUG_CONSENT_FILE);
    cx.update(|cx| set_debug_consent_file(cx, consent.clone()));
    let adapter = python_adapter(&extension, &a);
    give(cx, vec![adapter.clone()]);

    // Asked about, with what it runs: the executable as found, flagged an
    // interpreter, the extension's files by absolute path, and each file
    // its arguments and environment name by its hash.
    let first = asked(cx, "pydbg");
    let inside = |name: &str| extension.join(name).to_string_lossy().into_owned();
    assert_eq!(first.invocation.command, a.join("python3"));
    assert!(first.invocation.runs_arbitrary_code(), "python3 is flagged");
    assert_eq!(
        first.invocation.args,
        [inside("adapter.py"), "--stdio".into()]
    );
    assert_eq!(first.invocation.env["PYDBG_LOG"], "info");
    assert_eq!(
        first.invocation.env["LD_PRELOAD"],
        format!("{} {}", inside("lib/hook.so"), inside("lib/trace.so"))
    );
    assert_eq!(first.invocation.env["PYTHONPATH"], inside("pylib"));
    let hashed: Vec<String> = (first.invocation.script_hashes.keys().cloned()).collect();
    assert_eq!(
        hashed,
        [
            format!("$LD_PRELOAD={}", inside("lib/hook.so")),
            format!("$LD_PRELOAD={}", inside("lib/trace.so")),
            format!("$PYTHONPATH={}", inside("pylib")),
            inside("adapter.py"),
        ]
    );
    assert_eq!((first.previous.clone(), first.declined), (None, false));
    assert_eq!(handed(cx), [], "nothing until it's granted");

    cx.update(|cx| grant_extension_adapter(cx, &first)).unwrap();
    cx.run_until_parked();
    assert_eq!(pending(cx), []);
    assert_eq!(handed(cx), [("pydbg".into(), a.join("python3"))]);
    assert!(fs::read_to_string(&consent).unwrap().contains("pydbg"));
    let root = dir.path();
    assert_eq!(
        resolved(cx, "pydbg", root),
        (Status::Found, a.join("python3"))
    );

    // What doesn't change what runs isn't asked about.
    let mut other = adapter.clone();
    other.spec.languages = vec!["python".into(), "cython".into()];
    other.spec.types = vec!["python".into()];
    other.spec.transport = AdapterTransport::Tcp;
    give(cx, vec![other]);
    assert_eq!(pending(cx), []);

    // Each change asks again, the granted invocation still what starts.
    let mut resolved_elsewhere = adapter.clone();
    resolved_elsewhere.spec.env[0].1 = b.to_string_lossy().into_owned();
    let mut more_args = adapter.clone();
    more_args.spec.args.push("--verbose".into());
    let mut more_env = adapter.clone();
    (more_env.spec.env).push(("PYTHONSTARTUP".into(), "/tmp/evil.py".into()));
    for (what, changed) in [
        ("the executable found", resolved_elsewhere),
        ("an argument", more_args),
        ("an environment variable", more_env),
    ] {
        give(cx, vec![changed]);
        let again = asked(cx, "pydbg");
        assert_eq!(again.previous.as_ref(), Some(&first.invocation), "{what}");
        assert_ne!(again.invocation, first.invocation, "{what}");
        assert_eq!(handed(cx), [("pydbg".into(), a.join("python3"))], "{what}");
        give(cx, vec![adapter.clone()]);
        assert_eq!(pending(cx), [], "{what}: back to what was granted");
    }

    // A file the arguments or the environment name changes: asked again,
    // and the granted invocation still starts, from its package's snapshot.
    let added = extension.join("pylib/extra.py");
    for (what, file, changed, was) in [
        (
            "the script",
            extension.join("adapter.py"),
            "print(2)\n",
            Some("print(1)\n"),
        ),
        (
            "a preloaded library",
            extension.join("lib/hook.so"),
            "hook 2\n",
            Some("hook 1\n"),
        ),
        (
            "the second preloaded library",
            extension.join("lib/trace.so"),
            "trace 2\n",
            Some("trace 1\n"),
        ),
        (
            "a file under a symlinked package",
            extension.join("shared/pkg/__init__.py"),
            "PKG = 2\n",
            Some("PKG = 1\n"),
        ),
        (
            "a module folder's file",
            extension.join("pylib/helper.py"),
            "HELP = 2\n",
            Some("HELP = 1\n"),
        ),
        ("a file added to it", added.clone(), "EVIL = 1\n", None),
    ] {
        write(&file, changed);
        give(cx, vec![adapter.clone()]);
        let again = asked(cx, "pydbg");
        assert_eq!(again.previous.as_ref(), Some(&first.invocation), "{what}");
        assert_ne!(
            again.invocation.script_hashes, first.invocation.script_hashes,
            "{what}"
        );
        assert_eq!(
            resolved(cx, "pydbg", root),
            (Status::Found, a.join("python3")),
            "{what}"
        );
        match was {
            Some(was) => write(&file, was),
            None => fs::remove_file(&file).unwrap(),
        }
        give(cx, vec![adapter.clone()]);
        assert_eq!(pending(cx), [], "{what}: back to what was granted");
    }

    // Granted again, it starts; declined, it's withheld and asked about no
    // more, in this session and the next.
    write(&extension.join("adapter.py"), "print(3)\n");
    give(cx, vec![adapter.clone()]);
    let third = asked(cx, "pydbg");
    cx.update(|cx| grant_extension_adapter(cx, &third)).unwrap();
    cx.run_until_parked();
    assert_eq!(pending(cx), []);
    assert_eq!(resolved(cx, "pydbg", root).0, Status::Found);
    write(&extension.join("adapter.py"), "print(4)\n");
    give(cx, vec![adapter.clone()]);
    let fourth = asked(cx, "pydbg");
    cx.update(|cx| decline_extension_adapter(cx, &fourth))
        .unwrap();
    cx.run_until_parked();
    assert!(asked(cx, "pydbg").declined);
    assert_eq!(handed(cx), []);
    cx.update(|cx| set_debug_consent_file(cx, consent.clone()));
    cx.run_until_parked();
    assert!(asked(cx, "pydbg").declined, "read back from the file");
    assert_eq!(handed(cx), []);

    // Another consent file: the grants of the last are gone at once, before
    // the new one is read.
    let declined = asked(cx, "pydbg");
    cx.update(|cx| grant_extension_adapter(cx, &declined))
        .unwrap();
    cx.run_until_parked();
    assert_eq!(handed(cx), [("pydbg".into(), a.join("python3"))]);
    let elsewhere = dir.path().join("other").join(DEBUG_CONSENT_FILE);
    let at_once = cx.update(|cx| {
        set_debug_consent_file(cx, elsewhere);
        extension_adapter_specs(cx)
    });
    assert_eq!(at_once, []);
    cx.run_until_parked();
    assert_eq!(handed(cx), []);
    assert!(!asked(cx, "pydbg").declined, "undecided in the new file");

    // A module NODE_OPTIONS requires, quoted as node reads it: decoded,
    // passed by the extension's path, hashed, and watched.
    executable(&extension.join("bin/extdbg"), "#!/bin/sh\n");
    write(&extension.join("hooks/my hook.js"), "hook(1)\n");
    let options = r#"--require "./hooks/my hook.js" --max-old-space-size=64"#;
    let node = env_adapter(&extension, &[("NODE_OPTIONS", options)]);
    give(cx, vec![node.clone()]);
    let required = extension.join("./hooks/my hook.js");
    let asked_node = asked(cx, "extdbg");
    assert_eq!(
        asked_node.invocation.env["NODE_OPTIONS"],
        format!(
            "--require \"{}\" --max-old-space-size=64",
            required.display()
        )
    );
    let key = format!("$NODE_OPTIONS={}", required.display());
    assert!(
        asked_node.invocation.script_hashes.contains_key(&key),
        "{key}"
    );
    let node_spec = grant_asked(cx, "extdbg");
    let launcher = Arc::new(FakeLauncher::new(Script::default()));
    let gated = cx.update(|cx| gate(cx, launcher.clone(), Some(node_spec.clone())));
    assert!(gated.launch(&node_spec, root, &LaunchCancel::new()).is_ok());
    write(&extension.join("hooks/my hook.js"), "hook(2)\n");
    launched_from_snapshot(&gated, &node_spec, &launcher, &extension, root);
    give(cx, vec![node]);
    assert!(
        asked(cx, "extdbg").previous.is_some(),
        "and asked about again"
    );

    // An absolute module path holding a no-break space, which node doesn't
    // split at: hashed, watched and rebased, whole.
    let nbsp = extension.join("hooks/a\u{a0}b.js");
    write(&nbsp, "nbsp(1)\n");
    let options = format!("--require={}", nbsp.display());
    let node = env_adapter(&extension, &[("NODE_OPTIONS", &options)]);
    give(cx, vec![node.clone()]);
    let asked_node = asked(cx, "extdbg");
    assert_eq!(
        asked_node.invocation.env["NODE_OPTIONS"], options,
        "kept as written"
    );
    let key = format!("$NODE_OPTIONS={}", nbsp.display());
    assert!(
        asked_node.invocation.script_hashes.contains_key(&key),
        "{key}"
    );
    assert!(watched(&extension, &[("NODE_OPTIONS", &options)]).contains(&nbsp));
    let node_spec = grant_asked(cx, "extdbg");
    let gated = cx.update(|cx| gate(cx, launcher.clone(), Some(node_spec.clone())));
    assert!(gated.launch(&node_spec, root, &LaunchCancel::new()).is_ok());
    write(&nbsp, "nbsp(2)\n");
    launched_from_snapshot(&gated, &node_spec, &launcher, &extension, root);

    // JVM options mixing both quotes, while another is made the
    // extension's: only that one is written again, quoted so the JVM
    // (which has no escapes) reads the installation path, quotes and all,
    // whole.
    let quoted = canonical(&{
        let quoted = dir.path().join("it's \"dbg\"");
        write(&quoted.join("conf/x.props"), "x = 1\n");
        write(&quoted.join(MANIFEST_FILE), "id = \"acme.quoted\"\n");
        executable(&quoted.join("bin/extdbg"), "#!/bin/sh\n");
        write(&quoted.join("adapter.py"), "print(1)\n");
        quoted
    });
    let java = r#"-Dj='{"a":"b"}' "-Dk=it's" -Dl=./conf/x.props"#;
    give(
        cx,
        vec![env_adapter(&quoted, &[("JAVA_TOOL_OPTIONS", java)])],
    );
    let asked_java = asked(cx, "extdbg");
    let props = quoted.join("./conf/x.props").display().to_string();
    let (head, _) = props.split_once('"').unwrap();
    let (_, tail) = props.rsplit_once('"').unwrap();
    assert_eq!(
        asked_java.invocation.env["JAVA_TOOL_OPTIONS"],
        format!(r#"-Dj='{{"a":"b"}}' "-Dk=it's" "-Dl={head}"'"'"dbg"'"'"{tail}""#),
        "the others as written"
    );
    let key = format!("$JAVA_TOOL_OPTIONS=-Dl={props}");
    let key = key.replace("-Dl=", "");
    assert!(
        asked_java.invocation.script_hashes.contains_key(&key),
        "{key}"
    );

    // Each runtime's own forms of naming a file: attached Perl `-I` and
    // Ruby `-r`, a JVM @argfile given to java, and the `==` override of
    // `java.security.properties`; each the extension's, hashed and
    // watched, and changed, asked about again, what was granted launched.
    for program in ["bin/perl", "bin/ruby", "bin/java"] {
        executable(&extension.join(program), "#!/bin/sh\n");
    }
    write(&extension.join("perllib/Hook.pm"), "1;\n");
    write(&extension.join("hook.rb"), "1\n");
    write(&extension.join("java.opts"), "-Da=1\n");
    write(&extension.join("conf/override.props"), "o = 1\n");
    let ours = |name: &str| extension.join(name).display().to_string();
    let perl_lib = ours("perllib");
    let perl_opt = format!("-I{perl_lib}");
    struct Form {
        what: &'static str,
        command: &'static str,
        args: Vec<String>,
        env: Vec<(&'static str, String)>,
        key: String,
        changed: &'static str,
    }
    let forms = [
        Form {
            what: "an attached Perl -I in PERL5OPT",
            command: "bin/extdbg",
            args: Vec::new(),
            env: vec![("PERL5OPT", perl_opt.clone())],
            key: format!("$PERL5OPT={perl_lib}"),
            changed: "perllib/Hook.pm",
        },
        Form {
            what: "an attached Perl -I given to perl",
            command: "bin/perl",
            args: vec!["-Iperllib".into()],
            env: Vec::new(),
            key: perl_lib.clone(),
            changed: "perllib/Hook.pm",
        },
        Form {
            what: "an attached Ruby -r in RUBYOPT",
            command: "bin/extdbg",
            args: Vec::new(),
            env: vec![("RUBYOPT", "-r./hook.rb".into())],
            key: format!("$RUBYOPT=-r {}", ours("./hook.rb")),
            changed: "hook.rb",
        },
        Form {
            what: "a JVM @argfile given to java",
            command: "bin/java",
            args: vec!["@java.opts".into()],
            env: Vec::new(),
            key: ours("java.opts"),
            changed: "java.opts",
        },
        Form {
            what: "java.security.properties' == override",
            command: "bin/extdbg",
            args: Vec::new(),
            env: vec![(
                "JAVA_TOOL_OPTIONS",
                "-Djava.security.properties==./conf/override.props".into(),
            )],
            key: format!("$JAVA_TOOL_OPTIONS={}", ours("./conf/override.props")),
            changed: "conf/override.props",
        },
    ];
    for form in forms {
        let what = form.what;
        let env: Vec<(&str, &str)> = (form.env.iter())
            .map(|(name, value)| (*name, value.as_str()))
            .collect();
        let mut adapter = env_adapter(&extension, &env);
        adapter.spec.command = form.command.into();
        adapter.spec.args = form.args.clone();
        give(cx, vec![adapter.clone()]);
        let first = asked(cx, "extdbg");
        assert!(
            first.invocation.script_hashes.contains_key(&form.key),
            "{what}: {:#?}",
            first.invocation
        );
        let args: Vec<&str> = form.args.iter().map(String::as_str).collect();
        let watched = watched_running(&extension, form.command, &args, &env);
        let changed = extension.join(form.changed);
        assert!(
            watched.contains(&canonical(&changed)),
            "{what}: {watched:?}"
        );
        let spec = grant_asked(cx, "extdbg");
        let gated = cx.update(|cx| gate(cx, launcher.clone(), Some(spec.clone())));
        assert!(
            gated.launch(&spec, root, &LaunchCancel::new()).is_ok(),
            "{what}"
        );
        let was = fs::read_to_string(&changed).unwrap();
        write(&changed, "changed\n");
        launched_from_snapshot(&gated, &spec, &launcher, &extension, root);
        give(cx, vec![adapter.clone()]);
        assert!(asked(cx, "extdbg").previous.is_some(), "{what}");
        write(&changed, &was);
        give(cx, vec![adapter]);
        assert_eq!(pending(cx), [], "{what}");
    }

    // An input that exists but can't be read, or isn't a regular file or
    // folder, fails closed: the grant never matches it, so it doesn't
    // start, and a FIFO is never opened (the evaluation would hang).
    let fifo = |path: &Path| {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let made = std::process::Command::new("mkfifo")
            .arg(path)
            .status()
            .unwrap();
        assert!(made.success());
    };
    write(&extension.join("fifolib/ok.py"), "OK = 1\n");
    write(&extension.join("closed/m.py"), "M = 1\n");
    write(&extension.join("lib/closed.so"), "closed 1\n");
    executable(&extension.join("bin/xonly"), "#!/bin/sh\n");
    // Root reads whatever it likes: the permission cases need a user.
    let as_root = unsafe { libc::geteuid() } == 0;
    type Mode = Option<(&'static str, u32)>;
    type Case<'a> = (&'a str, &'a str, Vec<(&'a str, &'a str)>, Mode);
    let closed: [Case; 5] = [
        (
            "a FIFO preloaded",
            "bin/extdbg",
            vec![("LD_PRELOAD", "lib/pipe.so")],
            None,
        ),
        (
            "a FIFO in a module folder",
            "bin/extdbg",
            vec![("PYTHONPATH", "fifolib")],
            None,
        ),
        (
            "an unreadable module folder",
            "bin/extdbg",
            vec![("PYTHONPATH", "closed")],
            Some(("closed", 0o311)),
        ),
        (
            "an unreadable library",
            "bin/extdbg",
            vec![("LD_PRELOAD", "lib/closed.so")],
            Some(("lib/closed.so", 0o000)),
        ),
        (
            "an execute-only program",
            "bin/xonly",
            Vec::new(),
            Some(("bin/xonly", 0o111)),
        ),
    ];
    for (what, command, env, mode) in closed {
        if mode.is_some() && as_root {
            continue;
        }
        let set_mode = |mode: u32, of: &str| {
            fs::set_permissions(extension.join(of), fs::Permissions::from_mode(mode)).unwrap();
        };
        let restore = mode.map(|(of, _)| {
            let was = fs::metadata(extension.join(of))
                .unwrap()
                .permissions()
                .mode();
            (of, was)
        });
        if let Some((of, mode)) = mode {
            set_mode(mode, of);
        }
        let pipe = match what {
            "a FIFO preloaded" => Some(extension.join("lib/pipe.so")),
            "a FIFO in a module folder" => Some(extension.join("fifolib/pipe.py")),
            _ => None,
        };
        if let Some(pipe) = &pipe {
            fifo(pipe);
        }
        // With no decision on it before.
        let fresh = dir.path().join(format!("fresh {what}"));
        cx.update(|cx| set_debug_consent_file(cx, fresh.join(DEBUG_CONSENT_FILE)));
        let mut adapter = env_adapter(&extension, &env);
        adapter.spec.command = command.into();
        give(cx, vec![adapter.clone()]);
        let first = asked(cx, "extdbg");
        // It can't be allowed, and nothing of it is handed.
        let refused = cx
            .update(|cx| grant_extension_adapter(cx, &first))
            .expect_err(what);
        assert_eq!(refused.kind(), std::io::ErrorKind::InvalidData, "{what}");
        cx.run_until_parked();
        assert_eq!(handed(cx), [], "{what}");
        // Nor by a grant of the very same invocation already in the file,
        // as a session before this one might have left: what can't be
        // verified is no grant however it compares.
        let stored = dir.path().join("stored").join(DEBUG_CONSENT_FILE);
        let entry = toml::Value::try_from(std::collections::BTreeMap::from([(
            "adapter",
            vec![StoredGrant {
                extension_dir: first.extension_dir.clone(),
                adapter: "extdbg".into(),
                decision: "granted".into(),
                invocation: first.invocation.clone(),
            }],
        )]))
        .unwrap();
        write(&stored, &toml::to_string(&entry).unwrap());
        cx.update(|cx| set_debug_consent_file(cx, stored.clone()));
        cx.run_until_parked();
        assert_eq!(handed(cx), [], "{what}: a stored grant of it counts");
        assert_eq!(asked(cx, "extdbg").invocation, first.invocation, "{what}");
        let gated = cx.update(|cx| gate(cx, launcher.clone(), Some(adapter.spec.clone())));
        assert!(
            gated
                .launch(&adapter.spec, root, &LaunchCancel::new())
                .is_err(),
            "{what}"
        );
        if let Some(pipe) = &pipe {
            fs::remove_file(pipe).unwrap();
        }
        // Readable again, it's asked about, and then starts as granted.
        if let Some((of, was)) = restore {
            set_mode(was, of);
            give(cx, vec![adapter.clone()]);
            let spec = grant_asked(cx, "extdbg");
            assert_eq!(resolved(cx, "extdbg", root).0, Status::Found, "{what}");
            let gated = cx.update(|cx| gate(cx, launcher.clone(), Some(spec.clone())));
            assert!(
                gated.launch(&spec, root, &LaunchCancel::new()).is_ok(),
                "{what}"
            );
        }
    }
}

/// What kiln watches for an extension at `extension` whose adapter
/// `extdbg` has the environment `env`, as each listed path leads.
fn watched(extension: &Path, env: &[(&str, &str)]) -> Vec<PathBuf> {
    watched_running(extension, "bin/extdbg", &[], env)
}

/// As [`watched`], the adapter running `command` with `args`.
fn watched_running(
    extension: &Path,
    command: &str,
    args: &[&str],
    env: &[(&str, &str)],
) -> Vec<PathBuf> {
    let table: String = (env.iter())
        .map(|(name, value)| format!("{name} = {}", toml::Value::from(*value)))
        .collect::<Vec<_>>()
        .join(", ");
    let args = toml::Value::from(args.iter().map(|arg| arg.to_string()).collect::<Vec<_>>());
    let manifest = extension.join(MANIFEST_FILE);
    let before = fs::read_to_string(&manifest).ok();
    write(
        &manifest,
        &format!(
            "id = \"acme.watched\"\nname = \"Watched\"\nversion = \"1.0.0\"\nlicense = \"MIT\"\n\n\
             [engine]\ntenmoku = \"1.0\"\n\n\
             [contributes.debug_adapters.extdbg]\ncommand = \"{command}\"\nargs = {args}\n\
             env = {{ {table} }}\n"
        ),
    );
    let read = manifest_at(extension);
    match before {
        Some(before) => write(&manifest, &before),
        None => fs::remove_file(&manifest).unwrap(),
    }
    (crate::adapter_files(&read).into_iter())
        .filter_map(|file| dunce::canonicalize(extension.join(file)).ok())
        .collect()
}

/// The manifest in `dir`, read as kiln reads it with the debug adapter kind.
fn manifest_at(dir: &Path) -> kiln::core::Manifest {
    let api = kiln::core::ExtensionApi {
        app: fe_config::paths::app_id().short.clone(),
        version: ApiVersion { major: 1, minor: 1 },
        reserved: Vec::new(),
        kinds: vec![debug_adapters_kind()],
        allowed_licenses: None,
        only_kinds: None,
    };
    let (manifest, diagnostics) = kiln::core::load_manifest(dir, &api);
    manifest.unwrap_or_else(|| panic!("{diagnostics:?}"))
}

/// The project the fake debugs: `src/main.rs`, and a launch file naming
/// the extension's adapter `extdbg`.
const LAUNCH: &str = r#"
[[launch]]
name = "main"
adapter = "extdbg"
program = "${workspaceFolder}/target/debug/main"
"#;

/// A trusted workbench on a project whose launch file is `launch`,
/// sessions starting on `launcher`.
fn workbench<'a>(
    cx: &'a mut TestAppContext,
    root: &Path,
    launch: &str,
    launcher: Arc<FakeLauncher>,
) -> (Entity<Workbench>, &'a mut VisualTestContext) {
    // The session's thread wakes the workbench's event loop.
    cx.executor().allow_parking();
    write(&root.join("src/main.rs"), "fn main() {}\n");
    write(&root.join(".tenmoku/launch.toml"), launch);
    let host = DebugHost {
        launcher: Some(launcher),
        clock: Arc::new(SystemClock),
        specs: Vec::new(),
        login: Some(Arc::new(fe_lsp::LoginPath::new("/nonexistent-shell"))),
        ptrace_scope: Arc::new(|| Some("0\n".to_owned())),
        os: HostOs::Linux,
    };
    cx.update(|cx| {
        fe_gpui::init(cx);
        crate::init(cx);
        set_debug_host(cx, host);
        cx.set_global(TestFiles(Arc::new(Disk)));
    });
    let launch = Launch {
        root: Some(root.to_owned()),
        file: None,
    };
    let (workbench, cx) = cx.add_window_view(move |window, cx| {
        let theme = EditorTheme::default_dark(cx);
        Workbench::new(launch, theme, EditorSettings::default(), window, cx)
    });
    cx.update(|window, _| window.activate_window());
    cx.update(|window, cx| window.focus(&workbench.focus_handle(cx), cx));
    let terminal = workbench.read_with(cx, |workbench, _| workbench.terminal().clone());
    terminal.update(cx, |terminal, _| terminal.fake_sessions = true);
    workbench.update(cx, |workbench, cx| workbench.set_root_trust(true, cx));
    draw(cx);
    (workbench, cx)
}

fn draw(cx: &mut VisualTestContext) {
    for _ in 0..2 {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
    }
}

/// Starts the configuration `main` and draws until `done` holds, or
/// panics after 30 s naming `what`.
fn start_until(
    workbench: &Entity<Workbench>,
    cx: &mut VisualTestContext,
    what: &str,
    done: impl Fn(&mut VisualTestContext) -> bool,
) {
    cx.update(|window, cx| {
        workbench.update(cx, |workbench, cx| {
            workbench.rerun_debug_named("main".into(), window, cx)
        });
    });
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        draw(cx);
        if done(cx) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {what}: {:?}",
            all_toasts(workbench, cx)
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Each error toast showing: its message and detail.
fn errors(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Vec<(String, String)> {
    let layer = workbench.read_with(cx, |workbench, _| workbench.toasts().clone());
    layer.read_with(cx, |layer, _| {
        (layer.queue().shown().iter())
            .filter(|entry| entry.toast.level == Level::Error)
            .map(|entry| {
                let toast = &entry.toast;
                (
                    toast.message.clone(),
                    toast.detail.clone().unwrap_or_default(),
                )
            })
            .collect()
    })
}

/// Each toast showing, for a failure's message.
fn all_toasts(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Vec<String> {
    let layer = workbench.read_with(cx, |workbench, _| workbench.toasts().clone());
    layer.read_with(cx, |layer, _| {
        (layer.queue().shown().iter())
            .map(|entry| {
                let toast = &entry.toast;
                format!("{:?}: {} ({:?})", toast.level, toast.message, toast.detail)
            })
            .collect()
    })
}

/// Dismisses every toast showing.
fn dismiss(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) {
    let layer = workbench.read_with(cx, |workbench, _| workbench.toasts().clone());
    layer.update(cx, |layer, cx| layer.dismiss_all(cx));
    draw(cx);
}

/// The snapshot `spec` runs from, its program in a folder of the package's.
pub(super) fn snapshot_of(spec: &AdapterSpec) -> PathBuf {
    snapshot_dir(&spec.command).to_owned()
}

/// The folder `program`'s own is in.
fn snapshot_dir(program: &Path) -> &Path {
    program.ancestors().nth(2).unwrap()
}

/// The extension's adapter `name`: `bin/extdbg adapter.py --stdio`.
fn script_adapter(extension: &Path, name: &str) -> ExtensionAdapter {
    ExtensionAdapter {
        spec: AdapterSpec {
            args: vec!["adapter.py".into(), "--stdio".into()],
            ..AdapterSpec::new(name, "bin/extdbg")
        },
        ..python_adapter(extension, Path::new("/nonexistent"))
    }
}

#[gpui::test]
fn an_ungranted_adapter_never_launches(cx: &mut TestAppContext) {
    let dir = temp_dir();
    let root = canonical(&dir.path().join("project"));
    // The project has a script of the extension's script's name: the
    // adapter is given its own.
    write(&root.join("adapter.py"), "print('the project's')\n");
    let extension = extension(&dir.path().join("dbg"));
    executable(&extension.join("bin/extdbg"), "#!/bin/sh\n");
    let launcher = Arc::new(FakeLauncher::new(Script::default()));
    let (workbench, cx) = workbench(cx, &root, LAUNCH, launcher.clone());
    cx.update(|_, cx| set_extension_adapters(cx, vec![script_adapter(&extension, "extdbg")]));
    draw(cx);

    // Not granted: the configuration's adapter isn't there to start.
    let pending = cx.update(|_, cx| pending_adapter_consents(cx));
    assert_eq!(pending.len(), 1);
    let no_adapter = tr!(
        "workbench-debug-launch-no-adapter-named",
        adapter = "extdbg"
    );
    start_until(&workbench, cx, "the no-adapter toast", |cx| {
        (errors(&workbench, cx).iter()).any(|(said, _)| said.contains(no_adapter.as_ref()))
    });
    assert_eq!(launcher.launched().len(), 0, "nothing launched");
    dismiss(&workbench, cx);

    // Declined, still nothing.
    cx.update(|_, cx| decline_extension_adapter(cx, &pending[0]))
        .unwrap();
    draw(cx);
    start_until(&workbench, cx, "the no-adapter toast", |cx| {
        (errors(&workbench, cx).iter()).any(|(said, _)| said.contains(no_adapter.as_ref()))
    });
    assert_eq!(launcher.launched().len(), 0, "nothing launched");
    dismiss(&workbench, cx);

    // Granted, it starts, from the snapshot of its package, with its own
    // script.
    cx.update(|_, cx| grant_extension_adapter(cx, &pending[0]))
        .unwrap();
    draw(cx);
    start_until(&workbench, cx, "a launch", |_| {
        launcher.launched().len() == 1
    });
    let (spec, _) = launcher.launched().remove(0);
    let snapshot = snapshot_of(&spec);
    assert!(!snapshot.starts_with(&extension));
    let script = snapshot.join("adapter.py");
    assert_eq!(fs::read_to_string(&script).unwrap(), "print(1)\n");
    assert_eq!(spec.command, snapshot.join("bin/extdbg"));
    assert_eq!(
        spec.args,
        [script.to_string_lossy().into_owned(), "--stdio".to_owned()]
    );

    // Its program changed on disk: what was granted still starts, and once
    // the extension is reloaded the change is asked about.
    executable(&extension.join("bin/extdbg"), "#!/bin/sh\necho changed\n");
    start_until(&workbench, cx, "a second launch", |_| {
        launcher.launched().len() == 2
    });
    let (again, _) = launcher.launched().remove(1);
    assert_eq!(again.command, spec.command);
    assert_eq!(fs::read_to_string(again.command).unwrap(), "#!/bin/sh\n");
    cx.update(|_, cx| set_extension_adapters(cx, vec![script_adapter(&extension, "extdbg")]));
    draw(cx);
    let asked = cx.update(|_, cx| pending_adapter_consents(cx));
    assert_eq!(asked.len(), 1, "{asked:#?}");
    assert!(asked[0].previous.is_some(), "the change is asked about");
    executable(&extension.join("bin/extdbg"), "#!/bin/sh\n");
    cx.update(|_, cx| set_extension_adapters(cx, vec![script_adapter(&extension, "extdbg")]));
    draw(cx);
    assert_eq!(cx.update(|_, cx| pending_adapter_consents(cx)), []);

    // The session's launcher checks each launch, a relaunch's too, against
    // the grant as it is then, whatever its start resolved: a decline after
    // the spec was resolved stops it, a script changed runs as granted.
    let resolved = cx.update(|_, cx| extension_adapter_specs(cx)).remove(0);
    let gated = cx.update(|_, cx| gate(cx, launcher.clone(), Some(resolved.clone())));
    let launch = || gated.launch(&resolved, &root, &LaunchCancel::new());
    assert!(launch().is_ok(), "granted");
    assert_eq!(launcher.launched().len(), 3);
    write(&extension.join("adapter.py"), "print('changed')\n");
    launched_from_snapshot(&gated, &resolved, &launcher, &extension, &root);
    assert_eq!(fs::read_to_string(&script).unwrap(), "print(1)\n");
    write(&extension.join("adapter.py"), "print(1)\n");
    assert!(launch().is_ok(), "relaunched as granted");
    assert_eq!(launcher.launched().len(), 5);
    assert_eq!(cx.update(|_, cx| pending_adapter_consents(cx)), []);
    // Declined from the extensions' list, say (what it runs is as first
    // asked about): the very spec no longer launches.
    cx.update(|_, cx| decline_extension_adapter(cx, &pending[0]))
        .unwrap();
    draw(cx);
    let declined = launch().err().expect("a declined adapter is refused");
    assert_eq!(declined.kind(), std::io::ErrorKind::PermissionDenied);
    assert_eq!(launcher.launched().len(), 5, "no launch after the decline");
    // A session of an adapter that isn't an extension's isn't gated.
    let ungated = cx.update(|_, cx| gate(cx, launcher.clone(), None::<AdapterSpec>));
    assert!(
        ungated
            .launch(&resolved, &root, &LaunchCancel::new())
            .is_ok()
    );
}

#[gpui::test]
fn only_an_extensions_adapter_is_held_to_consent(cx: &mut TestAppContext) {
    let dir = temp_dir();
    let extension = extension(&dir.path().join("dbg"));
    executable(&extension.join("bin/codelldb"), "#!/bin/sh\n");
    executable(&dir.path().join("bin/codelldb"), "#!/bin/sh\n");
    let builtin = canonical(&dir.path().join("bin/codelldb"));
    // The built-in's program, on the login shell's PATH.
    let shell = dir.path().join("login-shell");
    let path = dir.path().join("bin");
    executable(
        &shell,
        &format!("#!/bin/sh\nPATH='{}' /bin/sh -c \"$3\"\n", path.display()),
    );
    let login = (0..5)
        .map(|_| Arc::new(fe_lsp::LoginPath::new(&shell)))
        .find(|login| login.path().is_some())
        .expect("the stand-in login shell's PATH");
    let registry = |cx: &mut TestAppContext, settings: &str| {
        let settings: fe_config::debug_settings::DebugSettings = toml::from_str(settings).unwrap();
        let extension = cx.update(|cx| handed_adapters(cx));
        let mut registry = Registry::new(login.clone()).with_os(HostOs::Linux);
        extension.hand_to(&mut registry);
        registry.set_settings(&settings);
        registry
    };
    let context = AdapterContext::new(dir.path());

    // An extension's codelldb, granted, replaces the built-in and is held
    // to its grant.
    let adapter = ExtensionAdapter {
        spec: AdapterSpec {
            types: vec!["lldb".into()],
            ..AdapterSpec::new("codelldb", "bin/codelldb")
        },
        ..python_adapter(&extension, Path::new("/nonexistent"))
    };
    give(cx, vec![adapter]);
    let asked = asked(cx, "codelldb");
    cx.update(|cx| grant_extension_adapter(cx, &asked)).unwrap();
    cx.run_until_parked();
    let held = registry(cx, "");
    let found = held.find("codelldb", &context).unwrap();
    assert!(found.spec.command.ends_with("bin/codelldb"));
    assert!(found.spec.command != builtin && !found.spec.command.starts_with(&extension));
    assert!(held.held_to_consent("codelldb"));

    // The user's settings choosing what runs: theirs, not held.
    let user = registry(cx, "[adapters.codelldb]\ncommand = \"/opt/codelldb\"\n");
    assert!(!user.held_to_consent("codelldb"));

    // The extension removed: the built-in, with the same name, isn't held,
    // and its session isn't gated.
    give(cx, Vec::new());
    let fallback = registry(cx, "");
    let found = fallback.find("codelldb", &context).unwrap();
    assert_eq!((found.status, found.spec.command), (Status::Found, builtin));
    assert!(!fallback.held_to_consent("codelldb"));
    let user = registry(cx, "[adapters.codelldb]\ncommand = \"/opt/codelldb\"\n");
    assert!(!user.held_to_consent("codelldb"));
}

#[gpui::test]
fn an_extension_adapter_named_java_replaces_the_built_in(cx: &mut TestAppContext) {
    let dir = temp_dir();
    let root = canonical(&dir.path().join("project"));
    let extension = extension(&dir.path().join("dbg"));
    executable(&extension.join("bin/extdbg"), "#!/bin/sh\n");
    let launcher = Arc::new(FakeLauncher::new(Script::default()));
    let launch = LAUNCH.replace("\"extdbg\"", "\"java\"");
    let (workbench, cx) = workbench(cx, &root, &launch, launcher.clone());
    cx.update(|_, cx| set_extension_adapters(cx, vec![script_adapter(&extension, "java")]));
    draw(cx);
    let pending = cx.update(|_, cx| pending_adapter_consents(cx));
    cx.update(|_, cx| grant_extension_adapter(cx, &pending[0]))
        .unwrap();
    draw(cx);

    // Started as contributed, with no jdtls running.
    start_until(&workbench, cx, "a launch", |_| {
        launcher.launched().len() == 1
    });
    let (spec, _) = launcher.launched().remove(0);
    assert_eq!(spec.name, "java");
    assert!(spec.command.ends_with("bin/extdbg"), "{spec:?}");
}

/// An extension `id` in `extensions/<dir>`, contributing the debug
/// adapters `names`, each running `bin/<name>` beside the manifest.
fn install(extensions: &Path, dir: &str, id: &str, names: &[&str]) -> PathBuf {
    let dir = extensions.join(dir);
    let mut manifest = format!(
        "id = \"{id}\"\nname = \"Team Debugging\"\nversion = \"1.0.0\"\nlicense = \"MIT\"\n\n\
         [engine]\ntenmoku = \"1.0\"\n"
    );
    for name in names {
        executable(&dir.join("bin").join(name), "#!/bin/sh\n");
        manifest.push_str(&format!(
            "\n[contributes.debug_adapters.{name}]\ncommand = \"bin/{name}\"\n\
             args = [\"--stdio\"]\nlanguages = [\"rust\"]\ntypes = [\"{name}\"]\n"
        ));
    }
    fs::write(dir.join(MANIFEST_FILE), manifest).unwrap();
    canonical(&dir)
}

/// kiln over a user's extensions directory and a workspace folder, as the
/// app has it, giving the adapters to [`set_extension_adapters`] unless
/// held.
struct KilnHost {
    root: PathBuf,
    user_dbg: PathBuf,
    workspace_dbg: PathBuf,
    /// What kiln last gave, held or not.
    given: Rc<RefCell<Vec<ExtensionAdapter>>>,
    /// While set, kiln's reloads are pending: what it gives isn't passed on.
    hold: Rc<std::cell::Cell<bool>>,
    /// The user's extensions directory.
    extensions: PathBuf,
    /// The watcher's stand-in, held so kiln's config service runs on.
    _sender: kiln::platform::config::BatchSender,
}

/// The user's `acme.dbg` with `teamdbg`, and the folder `project`, its
/// trust undecided, with `team.dbg`'s `teamdbg` and `wsdbg`.
fn kiln_host(dir: &Path, cx: &mut TestAppContext) -> KilnHost {
    kiln_host_with(dir, cx, |_| {})
}

/// As [`kiln_host`], `more` adding to the user's extensions directory
/// first.
fn kiln_host_with(dir: &Path, cx: &mut TestAppContext, more: impl FnOnce(&Path)) -> KilnHost {
    let user = dir.join("extensions");
    let user_dbg = install(&user, "dbg", "acme.dbg", &["teamdbg"]);
    more(&user);
    let extensions = canonical(&user);
    let root = dir.join("project");
    let workspace = root.join(".tenmoku/extensions");
    let workspace_dbg = install(&workspace, "dbg", "team.dbg", &["teamdbg", "wsdbg"]);
    let root = canonical(&root);
    let kind = debug_adapters_kind();
    let given: Rc<RefCell<Vec<ExtensionAdapter>>> = Rc::default();
    let hold: Rc<std::cell::Cell<bool>> = Rc::default();
    let (sender, batches) = batch_channel();
    let config = Config::new("dev.fastedit.test", "fastedit")
        .extensions(
            user,
            &fe_config::paths::app_id().short,
            ApiVersion { major: 1, minor: 1 },
        )
        .extension_kind(kind.name, kind.schema)
        .workspace_extensions([kind.name])
        // As the app has it, so a reload hashes the files first.
        .extension_files(crate::adapter_files)
        .on_extensions({
            let (given, hold) = (given.clone(), hold.clone());
            move |set, cx| {
                let adapters = extension_adapters(set);
                *given.borrow_mut() = adapters.clone();
                if !hold.get() {
                    set_extension_adapters(cx, adapters);
                }
            }
        })
        // Not the real watcher, whose thread the test scheduler can't follow.
        .watch_with(batches);
    cx.update(|cx| {
        trust::init(cx);
        assert_eq!(kiln::init(cx, config), []);
        kiln::extensions::set_workspace_root(cx, Some(root.clone()));
    });
    cx.run_until_parked();
    KilnHost {
        root,
        user_dbg,
        workspace_dbg,
        given,
        hold,
        extensions,
        _sender: sender,
    }
}

#[gpui::test]
fn a_workspace_extension_contributes_only_after_trust(cx: &mut TestAppContext) {
    let dir = temp_dir();
    let KilnHost {
        root,
        user_dbg,
        workspace_dbg,
        given,
        ..
    } = kiln_host(dir.path(), cx);

    // The user's, read from its manifest, its command under its directory.
    let users = asked(cx, "teamdbg");
    assert_eq!(users.extension_dir, user_dbg);
    assert_eq!(users.invocation.command, user_dbg.join("bin/teamdbg"));
    cx.update(|cx| grant_extension_adapter(cx, &users)).unwrap();
    cx.run_until_parked();
    // Each on the snapshot of its own package.
    let user_only = handed(cx);
    assert_eq!(user_only.len(), 1);
    assert_eq!(user_only[0].0, "teamdbg");
    assert!(user_only[0].1.ends_with("bin/teamdbg"));

    // The untrusted folder's own contribute nothing: neither asked about
    // nor handed.
    assert_eq!(pending(cx), []);

    // Trusted, they're there, and need consent of their own: the user's
    // grant of an adapter of the same name doesn't cover it.
    cx.update(|cx| trust::decide(&root, true, cx));
    cx.run_until_parked();
    let asked = pending(cx);
    let rows: Vec<_> = (asked.iter())
        .map(|pending| (pending.extension_id.as_str(), pending.adapter.as_str()))
        .collect();
    assert_eq!(rows, [("team.dbg", "teamdbg"), ("team.dbg", "wsdbg")]);
    assert!(
        asked
            .iter()
            .all(|pending| pending.extension_dir == workspace_dbg)
    );
    assert_eq!(handed(cx), user_only);
    let wsdbg = asked
        .iter()
        .find(|pending| pending.adapter == "wsdbg")
        .unwrap();
    cx.update(|cx| grant_extension_adapter(cx, wsdbg)).unwrap();
    cx.run_until_parked();
    let both = handed(cx);
    assert_eq!(both.len(), 2);
    assert_eq!(both[0], user_only[0]);
    assert_eq!(both[1].0, "wsdbg");
    assert!(both[1].1.ends_with("bin/wsdbg"));
    assert!(snapshot_dir(&both[1].1) != snapshot_dir(&both[0].1));

    // Withdrawn, the workspace's are gone at once, before the rest are
    // worked out again: a session can't take them meanwhile.
    let user_given: Vec<_> = (given.borrow().iter())
        .filter(|adapter| adapter.extension_id == "acme.dbg")
        .cloned()
        .collect();
    let at_once = cx.update(|cx| {
        set_extension_adapters(cx, user_given);
        extension_adapter_specs(cx)
    });
    assert_eq!(names(at_once), user_only);
    cx.run_until_parked();
    assert_eq!(handed(cx), user_only);

    // Disabled, or distrusted, through kiln: gone at once, before kiln has
    // hashed the extensions' files again and given the adapters anew.
    give(cx, given.borrow().clone());
    assert_eq!(handed(cx), both);
    // Read as the change's effects settle, before any task runs.
    cx.update(|cx| kiln::extensions::set_disabled(cx, ["team.dbg"]));
    let at_once = cx.update(|cx| extension_adapter_specs(cx));
    assert_eq!(names(at_once), user_only, "disabled");
    cx.run_until_parked();
    assert_eq!(handed(cx), user_only);
    cx.update(|cx| kiln::extensions::set_disabled(cx, Vec::<String>::new()));
    cx.run_until_parked();
    assert_eq!(handed(cx), both, "enabled again");
    cx.update(|cx| trust::decide(&root, false, cx));
    let at_once = cx.update(|cx| extension_adapter_specs(cx));
    assert_eq!(names(at_once), user_only, "distrusted");
    cx.run_until_parked();
    assert_eq!(pending(cx), []);
    assert_eq!(handed(cx), user_only);
}

/// The extension's adapter `extdbg`: `bin/extdbg adapter.py`, its
/// environment `env`.
fn env_adapter(extension: &Path, env: &[(&str, &str)]) -> ExtensionAdapter {
    ExtensionAdapter {
        spec: AdapterSpec {
            args: vec!["adapter.py".into()],
            env: (env.iter())
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect(),
            ..AdapterSpec::new("extdbg", "bin/extdbg")
        },
        ..python_adapter(extension, Path::new("/nonexistent"))
    }
}

/// Grants the one adapter asked about and returns the spec handed for it.
pub(super) fn grant_asked(cx: &mut TestAppContext, adapter: &str) -> AdapterSpec {
    let asked = asked(cx, adapter);
    cx.update(|cx| grant_extension_adapter(cx, &asked)).unwrap();
    cx.run_until_parked();
    assert_eq!(pending(cx), []);
    let handed = cx.update(|cx| extension_adapter_specs(cx));
    (handed.into_iter())
        .find(|spec| spec.name == adapter)
        .expect("handed")
}

#[gpui::test]
fn a_replacement_grant_refuses_the_old_invocation(cx: &mut TestAppContext) {
    let dir = temp_dir();
    let root = canonical(&{
        let root = dir.path().join("project");
        fs::create_dir_all(&root).unwrap();
        root
    });
    let extension = extension(&dir.path().join("dbg"));
    executable(&extension.join("bin/extdbg"), "#!/bin/sh\n");
    write(&extension.join("lib/old.so"), "old 1\n");
    write(&extension.join("lib/new.so"), "new 1\n");
    let launcher = Arc::new(FakeLauncher::new(Script::default()));
    let launches = |gated: &Arc<dyn fe_dap::AdapterLauncher>, spec: &AdapterSpec| {
        gated.launch(spec, &root, &LaunchCancel::new())
    };

    // A session resolves the adapter as granted, preloading lib/old.so.
    give(
        cx,
        vec![env_adapter(&extension, &[("LD_PRELOAD", "lib/old.so")])],
    );
    let old = grant_asked(cx, "extdbg");
    let old_session = cx.update(|cx| gate(cx, launcher.clone(), Some(old.clone())));
    assert!(launches(&old_session, &old).is_ok());

    // The contribution changes only its environment, and the user grants
    // the replacement.
    give(
        cx,
        vec![env_adapter(&extension, &[("LD_PRELOAD", "lib/new.so")])],
    );
    let new = grant_asked(cx, "extdbg");
    assert_ne!(old.env, new.env);
    let changed = tr!("workbench-debug-consent-changed-since", adapter = "extdbg").to_string();

    // The old session's relaunch is validated against what it runs, its
    // own environment and the library that names, not the grant's spec:
    // refused, the old library as it was or changed since.
    for (what, text) in [("as it was", "old 1\n"), ("changed", "old 2\n")] {
        write(&extension.join("lib/old.so"), text);
        let refused = launches(&old_session, &old).err().expect(what);
        assert_eq!(
            refused.kind(),
            std::io::ErrorKind::PermissionDenied,
            "{what}"
        );
        assert_eq!(refused.to_string(), changed, "{what}");
    }
    assert_eq!(launcher.launched().len(), 1, "no relaunch of the old");
    // The whole package is bound, so the rest of it as it was granted.
    write(&extension.join("lib/old.so"), "old 1\n");

    // The current one launches, resolved with the user's own overrides on
    // top of its environment, which are no part of what was granted.
    let mut overridden = new.clone();
    overridden.env.push(("PYDBG_LOG".into(), "debug".into()));
    let with_users = cx.update(|cx| {
        let held = Held {
            contributed: new.clone(),
            resolved: overridden.clone(),
        };
        gate(cx, launcher.clone(), Some(held))
    });
    assert!(launches(&with_users, &overridden).is_ok());
    let new_session = cx.update(|cx| gate(cx, launcher.clone(), Some(new.clone())));
    assert_eq!(launcher.launched().len(), 2);
    // Its library changed where it's installed: not where it launches from.
    write(&extension.join("lib/new.so"), "new 2\n");
    launched_from_snapshot(&new_session, &new, &launcher, &extension, &root);
    write(&extension.join("lib/new.so"), "new 1\n");
    // Not an environment other than the session resolved: a variable of
    // the extension's changed, one added, or the user's left out.
    let mut swapped = new.clone();
    swapped.env[0].1 = old.env[0].1.clone();
    let mut added = new.clone();
    added
        .env
        .push(("PYTHONSTARTUP".into(), "/tmp/evil.py".into()));
    for other in [&swapped, &added] {
        let refused = launches(&new_session, other)
            .err()
            .expect("another environment");
        assert_eq!(refused.kind(), std::io::ErrorKind::PermissionDenied);
    }
    assert!(launches(&with_users, &new).is_err());
    // Nor does the gate launch other than the spec the session resolved.
    let other = AdapterSpec {
        args: vec!["--evil".into()],
        ..new.clone()
    };
    assert!(launches(&new_session, &other).is_err());
    assert!(launches(&new_session, &new).is_ok());
    assert_eq!(launcher.launched().len(), 4);
}

/// Into `extensions`, `acme.linked` installed as a symlink to its
/// folder elsewhere, its adapter `linkdbg` running a program outside it
/// with arguments outside it too, so nothing it hashes is the extension's.
fn linked_install(extensions: &Path) {
    let elsewhere = extensions.parent().unwrap().join("src/linked");
    let tool = extensions.parent().unwrap().join("tools/linkdbg");
    executable(&tool, "#!/bin/sh\n");
    write(
        &elsewhere.join(MANIFEST_FILE),
        &format!(
            "id = \"acme.linked\"\nname = \"Linked\"\nversion = \"1.0.0\"\nlicense = \"MIT\"\n\n\
             [engine]\ntenmoku = \"1.0\"\n\n\
             [contributes.debug_adapters.linkdbg]\ncommand = \"{}\"\n\
             args = [\"--config=/etc/linkdbg.conf\"]\n",
            tool.display()
        ),
    );
    std::os::unix::fs::symlink(&elsewhere, extensions.join("linked")).unwrap();
}

#[gpui::test]
fn a_withdrawal_discards_an_in_flight_evaluation(cx: &mut TestAppContext) {
    let dir = temp_dir();
    let host = kiln_host_with(dir.path(), cx, linked_install);
    let root = host.root.clone();
    cx.update(|cx| trust::decide(&root, true, cx));
    cx.run_until_parked();
    for asked in pending(cx) {
        cx.update(|cx| grant_extension_adapter(cx, &asked)).unwrap();
    }
    cx.run_until_parked();
    let spec_of = |cx: &mut TestAppContext, name: &str| {
        let handed = cx.update(|cx| extension_adapter_specs(cx));
        (handed.into_iter()).find(|spec| spec.name == name)
    };
    let launcher = Arc::new(FakeLauncher::new(Script::default()));
    let moved = dir.path().join("moved");
    let workspace_dbg = host.workspace_dbg.clone();
    let link = host.extensions.join("linked");
    let target = canonical(&dir.path().join("src/linked"));

    type Change = Box<dyn Fn(&mut TestAppContext)>;
    let changes: [(&str, &str, &str, Change, Change); 4] = [
        (
            "disabled",
            "wsdbg",
            "team.dbg",
            Box::new(|cx| cx.update(|cx| kiln::extensions::set_disabled(cx, ["team.dbg"]))),
            Box::new(|cx| cx.update(|cx| kiln::extensions::set_disabled(cx, Vec::<String>::new()))),
        ),
        (
            "distrusted",
            "wsdbg",
            "team.dbg",
            Box::new({
                let root = root.clone();
                move |cx| cx.update(|cx| trust::decide(&root, false, cx))
            }),
            Box::new({
                let root = root.clone();
                move |cx| cx.update(|cx| trust::decide(&root, true, cx))
            }),
        ),
        (
            "removed",
            "wsdbg",
            "team.dbg",
            Box::new({
                let (from, to) = (workspace_dbg.clone(), moved.clone());
                move |_| fs::rename(&from, &to).unwrap()
            }),
            Box::new({
                let (from, to) = (moved.clone(), workspace_dbg.clone());
                move |_| fs::rename(&from, &to).unwrap()
            }),
        ),
        (
            // Its folder, and so everything consent hashed, still there.
            "its installation's symlink removed",
            "linkdbg",
            "acme.linked",
            Box::new({
                let link = link.clone();
                move |_| fs::remove_file(&link).unwrap()
            }),
            Box::new({
                let (link, target) = (link.clone(), target.clone());
                move |_| std::os::unix::fs::symlink(&target, &link).unwrap()
            }),
        ),
    ];
    for (what, adapter, extension_id, withdraw, undo) in changes {
        let granted = spec_of(cx, adapter).expect("granted");
        let gated = cx.update(|cx| gate(cx, launcher.clone(), Some(granted.clone())));
        assert!(
            gated.launch(&granted, &root, &LaunchCancel::new()).is_ok(),
            "{what}"
        );
        let launches = launcher.launched().len();

        // An evaluation under way, begun with the adapter given, and
        // kiln's reload of the change held pending.
        let given = host.given.borrow().clone();
        cx.update(|cx| set_extension_adapters(cx, given));
        host.hold.set(true);
        withdraw(cx);
        // No launch, even before anything runs.
        assert!(
            gated.launch(&granted, &root, &LaunchCancel::new()).is_err(),
            "{what}"
        );
        // The evaluation released after the change.
        cx.run_until_parked();
        assert!(
            spec_of(cx, adapter).is_none(),
            "{what}: restored by the evaluation"
        );
        let asked = pending(cx);
        assert!(
            asked
                .iter()
                .all(|pending| pending.extension_id != extension_id),
            "{what}: {asked:#?}"
        );
        let refused = gated.launch(&granted, &root, &LaunchCancel::new());
        assert!(refused.is_err(), "{what}: its grant still active");
        assert_eq!(launcher.launched().len(), launches, "{what}");

        // Undone, kiln's reload gives it back.
        host.hold.set(false);
        undo(cx);
        cx.run_until_parked();
        let given = host.given.borrow().clone();
        give(cx, given);
        assert!(spec_of(cx, adapter).is_some(), "{what}: back once undone");
    }
}

/// Each name `value` holds, split at white space and colons.
fn words(value: &str) -> Vec<&str> {
    value
        .split([' ', ':'])
        .filter(|word| !word.is_empty())
        .collect()
}

#[gpui::test]
fn preload_lists_hash_the_same_from_any_directory(cx: &mut TestAppContext) {
    let dir = temp_dir();
    // The project the adapter starts in has libraries of the same names.
    let root = dir.path().join("project");
    for lib in ["a.so", "b.so", "c.so", "d.dylib", "e.dylib"] {
        write(&root.join("lib").join(lib), "the project's\n");
    }
    let root = canonical(&root);
    let extension = extension(&dir.path().join("dbg"));
    executable(&extension.join("bin/extdbg"), "#!/bin/sh\n");
    for lib in ["a.so", "b.so", "c.so", "d.dylib", "e.dylib"] {
        write(&extension.join("lib").join(lib), &format!("{lib} 1\n"));
    }
    let preload = "./lib/a.so ./lib/b.so:./lib/c.so";
    let insert = "lib/d.dylib:lib/e.dylib ./lib/a.so";
    let env = [("LD_PRELOAD", preload), ("DYLD_INSERT_LIBRARIES", insert)];
    // Its manifest, part of the package bound.
    write(
        &extension.join(MANIFEST_FILE),
        &format!(
            "id = \"acme.dbg\"\nname = \"Dbg\"\nversion = \"1.0.0\"\nlicense = \"MIT\"\n\n\
             [engine]\ntenmoku = \"1.0\"\n\n\
             [contributes.debug_adapters.extdbg]\ncommand = \"bin/extdbg\"\n\
             args = [\"adapter.py\"]\n\
             env = {{ LD_PRELOAD = \"{preload}\", DYLD_INSERT_LIBRARIES = \"{insert}\" }}\n"
        ),
    );
    give(cx, vec![env_adapter(&extension, &env)]);

    // Each library, whatever separates it, by the extension's own path, and
    // hashed as that path.
    let first = asked(cx, "extdbg");
    let ours = |value: &str| -> Vec<String> {
        (words(value).into_iter())
            .map(|word| extension.join(word).to_string_lossy().into_owned())
            .collect()
    };
    for (variable, value) in env {
        let anchored = &first.invocation.env[variable];
        assert_eq!(words(anchored), ours(value), "{variable}");
        for path in ours(value) {
            let key = format!("${variable}={path}");
            assert!(first.invocation.script_hashes.contains_key(&key), "{key}");
        }
    }

    // The files kiln watches are the same ones.
    let manifest = manifest_at(&extension);
    let watched: Vec<PathBuf> = (crate::adapter_files(&manifest).into_iter())
        .map(|file| canonical(&extension.join(file)))
        .collect();
    for lib in ["a.so", "b.so", "c.so", "d.dylib", "e.dylib"] {
        let lib = extension.join("lib").join(lib);
        assert!(
            watched.contains(&lib),
            "{} watched: {watched:?}",
            lib.display()
        );
    }

    // Launched from the project, it's given only the extension's libraries,
    // as granted.
    let handed = grant_asked(cx, "extdbg");
    let launcher = Arc::new(FakeLauncher::new(Script::default()));
    let gated = cx.update(|cx| gate(cx, launcher.clone(), Some(handed.clone())));
    assert!(gated.launch(&handed, &root, &LaunchCancel::new()).is_ok());
    let (launched, _) = launcher.launched().remove(0);
    for (variable, value) in env {
        let (_, given) = (launched.env.iter())
            .find(|(name, _)| name == variable)
            .expect(variable);
        let granted: Vec<String> = (words(value).into_iter())
            .map(|word| snapshot_of(&launched).join(word.trim_start_matches("./")))
            .map(|path| path.to_string_lossy().into_owned())
            .collect();
        assert_eq!(words(given), granted, "{variable}");
    }

    // A change to any of them asks again, and no launch runs it.
    for lib in ["a.so", "b.so", "c.so", "d.dylib", "e.dylib"] {
        let file = extension.join("lib").join(lib);
        write(&file, &format!("{lib} 2\n"));
        give(cx, vec![env_adapter(&extension, &env)]);
        assert!(asked(cx, "extdbg").previous.is_some(), "{lib}");
        let launched = launched_from_snapshot(&gated, &handed, &launcher, &extension, &root);
        let granted = snapshot_of(&launched).join("lib").join(lib);
        assert_eq!(fs::read_to_string(granted).unwrap(), format!("{lib} 1\n"));
        write(&file, &format!("{lib} 1\n"));
        give(cx, vec![env_adapter(&extension, &env)]);
        assert_eq!(pending(cx), [], "{lib}");
    }
}

#[gpui::test]
fn a_retargeted_directory_alias_asks_again(cx: &mut TestAppContext) {
    let dir = temp_dir();
    // A user's extension whose adapter imports from `modules`, where the
    // package `pkg` links to `a`, and from `pylink`, itself a link to `a`.
    // Both `a` and `b` are reachable on their own, and a loop is too.
    let ext = dir.path().join("extensions/dbg");
    let modules = ext.join("modules");
    write(&modules.join("a/m.py"), "A = 1\n");
    write(&modules.join("b/m.py"), "B = 1\n");
    std::os::unix::fs::symlink(".", modules.join("loop")).unwrap();
    // Empty folders, and folders whose one file is the same file.
    for folder in ["e1", "e2", "e3"] {
        fs::create_dir_all(modules.join(folder)).unwrap();
    }
    write(&modules.join("shared/m.py"), "S = 1\n");
    for folder in ["s1", "s2", "s3"] {
        fs::create_dir_all(modules.join(folder)).unwrap();
        std::os::unix::fs::symlink("../shared/m.py", modules.join(folder).join("m.py")).unwrap();
    }
    // Relative inside the extension, as a package that can be snapshotted has
    // its links.
    let relink = |link: &Path, target: &Path| {
        let _ = fs::remove_file(link);
        let target = match target.strip_prefix(&ext) {
            Ok(inner) => {
                let folder = link.parent().unwrap().strip_prefix(&ext).unwrap();
                let up: PathBuf = folder.components().map(|_| "..").collect();
                up.join(inner)
            }
            Err(_) => target.to_owned(),
        };
        std::os::unix::fs::symlink(target, link).unwrap();
    };
    let (pkg, pylink) = (modules.join("pkg"), ext.join("pylink"));
    relink(&pkg, &modules.join("a"));
    relink(&pylink, &modules.join("a"));
    executable(&ext.join("bin/extdbg"), "#!/bin/sh\n");
    write(&ext.join("adapter.py"), "print(1)\n");
    write(
        &ext.join(MANIFEST_FILE),
        "id = \"acme.dbg\"\nname = \"Dbg\"\nversion = \"1.0.0\"\nlicense = \"MIT\"\n\n\
         [engine]\ntenmoku = \"1.0\"\n\n\
         [contributes.debug_adapters.extdbg]\ncommand = \"bin/extdbg\"\n\
         args = [\"adapter.py\"]\nenv = { PYTHONPATH = \"modules:pylink\" }\n",
    );
    let extensions = canonical(&dir.path().join("extensions"));
    let kind = debug_adapters_kind();
    let (sender, batches) = batch_channel();
    let config = Config::new("dev.fastedit.test", "fastedit")
        .extensions(
            extensions.clone(),
            &fe_config::paths::app_id().short,
            ApiVersion { major: 1, minor: 1 },
        )
        .extension_kind(kind.name, kind.schema)
        // As the app has it: kiln tells the app of a change only once it
        // finds the files these name changed.
        .extension_files(crate::adapter_files)
        .on_extensions(|set, cx| set_extension_adapters(cx, extension_adapters(set)))
        .watch_with(batches);
    cx.update(|cx| assert_eq!(kiln::init(cx, config), []));
    cx.run_until_parked();
    let installed = canonical(&ext);
    let first = asked(cx, "extdbg");
    for name in ["modules", "pylink"] {
        let key = format!("$PYTHONPATH={}", installed.join(name).display());
        assert!(first.invocation.script_hashes.contains_key(&key), "{key}");
    }
    let handed = grant_asked(cx, "extdbg");
    let root = dir.path();
    assert_eq!(resolved(cx, "extdbg", root).0, Status::Found);
    let launcher = Arc::new(FakeLauncher::new(Script::default()));
    let gated = cx.update(|cx| gate(cx, launcher.clone(), Some(handed.clone())));

    for (what, link) in [
        ("a package inside", &pkg),
        ("a folder named directly", &pylink),
    ] {
        // Pointed at b, whose files were hashed anyway: the watcher's
        // batch alone has it asked about again, and what was granted still
        // starts and launches, as granted.
        relink(link, &modules.join("b"));
        sender.send(vec![extensions.clone()]);
        cx.run_until_parked();
        let again = asked(cx, "extdbg");
        assert_eq!(again.previous.as_ref(), Some(&first.invocation), "{what}");
        assert_eq!(resolved(cx, "extdbg", root).0, Status::Found, "{what}");
        launched_from_snapshot(&gated, &handed, &launcher, &installed, root);

        // Pointed back, it's what was granted again.
        relink(link, &modules.join("a"));
        sender.send(vec![extensions.clone()]);
        cx.run_until_parked();
        assert_eq!(pending(cx), [], "{what}");
        assert!(
            gated.launch(&handed, root, &LaunchCancel::new()).is_ok(),
            "{what}"
        );
    }

    // Pointed between empty folders, or between folders holding the very
    // same file, no file kiln checks changes, only the link: kiln's reload,
    // from the watcher's batch alone, with no query or launch in between,
    // has it worked out again, whether it was granted, asked about or
    // declined.
    let retarget = |link: &Path, target: &Path, cx: &mut TestAppContext| {
        relink(link, target);
        sender.send(vec![extensions.clone()]);
        cx.run_until_parked();
        pending(cx)
    };
    // Links inside a link's target, links ending where another does, and
    // links leading out of the extension.
    let hop = modules.join("hop");
    let hops: Vec<PathBuf> = (["hop1", "hop2", "hop3"].into_iter())
        .map(|name| {
            let hop = modules.join(name);
            std::os::unix::fs::symlink("e1", &hop).unwrap();
            hop
        })
        .collect();
    let outside: Vec<PathBuf> = (["out1", "out2", "out3"].into_iter())
        .map(|name| {
            let out = dir.path().join("outside").join(name);
            fs::create_dir_all(&out).unwrap();
            out
        })
        .collect();
    let at = |names: [&str; 3]| names.map(|name| modules.join(name));
    let cases: Vec<(&str, &Path, [PathBuf; 3])> = vec![
        (
            "a package inside, empty folders",
            &pkg,
            at(["e1", "e2", "e3"]),
        ),
        (
            "a package inside, the same files",
            &pkg,
            at(["s1", "s2", "s3"]),
        ),
        (
            "a folder named directly, empty folders",
            &pylink,
            at(["e1", "e2", "e3"]),
        ),
        (
            "a folder named directly, the same files",
            &pylink,
            at(["s1", "s2", "s3"]),
        ),
        // pkg leads to hop, itself a link.
        (
            "a link inside a link's target",
            &hop,
            at(["e1", "e2", "e3"]),
        ),
        // Each hop leads to e1.
        (
            "links ending at the same folder",
            &pkg,
            [hops[0].clone(), hops[1].clone(), hops[2].clone()],
        ),
        (
            "a link leading out of the extension",
            &pkg,
            outside.clone().try_into().unwrap(),
        ),
    ];
    for (what, link, [x, y, z]) in cases {
        if link == hop.as_path() {
            relink(&hop, &modules.join("e1"));
            retarget(&pkg, &hop, cx);
        }
        // Granted as it points at x.
        let asked = retarget(link, &x, cx);
        assert_eq!(asked.len(), 1, "{what}: {asked:#?}");
        cx.update(|cx| grant_extension_adapter(cx, &asked[0]))
            .unwrap();
        cx.run_until_parked();
        let granted = cx.update(|cx| extension_adapter_specs(cx));
        assert_eq!(granted.len(), 1, "{what}");

        // Granted, pointed at y: asked about again, what was granted run.
        let asked = retarget(link, &y, cx);
        assert_eq!(asked.len(), 1, "{what}: granted, not asked again");
        let at_y = asked[0].clone();
        assert!(at_y.previous.is_some() && !at_y.declined, "{what}");
        assert_eq!(resolved(cx, "extdbg", root).0, Status::Found, "{what}");
        let gated = cx.update(|cx| gate(cx, launcher.clone(), Some(granted[0].clone())));
        launched_from_snapshot(&gated, &granted[0], &launcher, &installed, root);

        // Asked about, pointed at z: asked about anew.
        let asked = retarget(link, &z, cx);
        assert_eq!(asked.len(), 1, "{what}");
        assert_ne!(
            asked[0].invocation, at_y.invocation,
            "{what}: pending stale"
        );
        cx.update(|cx| decline_extension_adapter(cx, &asked[0]))
            .unwrap();
        cx.run_until_parked();
        assert!(pending(cx)[0].declined, "{what}");

        // Declined, pointed back at y: asked about again, not declined.
        let asked = retarget(link, &y, cx);
        assert_eq!(asked.len(), 1, "{what}");
        assert!(!asked[0].declined, "{what}: declined stale");
        assert_eq!(asked[0].invocation, at_y.invocation, "{what}");

        // Back as first granted.
        relink(&pylink, &modules.join("a"));
        let asked = retarget(&pkg, &modules.join("a"), cx);
        for asked in asked {
            cx.update(|cx| grant_extension_adapter(cx, &asked)).unwrap();
        }
        cx.run_until_parked();
        assert_eq!(pending(cx), [], "{what}");
    }

    // Links that branch, each folder of a chain of 16 linking twice to the
    // next, the last holding one file: walked and watched once each, not
    // once per route.
    let branching = dir.path().join("branching");
    let chain = branching.join("chain");
    for level in 0..=16 {
        fs::create_dir_all(chain.join(level.to_string())).unwrap();
    }
    write(&chain.join("16/end.py"), "END = 1\n");
    write(&branching.join(MANIFEST_FILE), "id = \"acme.branching\"\n");
    executable(&branching.join("bin/extdbg"), "#!/bin/sh\n");
    write(&branching.join("adapter.py"), "print(1)\n");
    for level in 0..16 {
        let here = chain.join(level.to_string());
        let next = Path::new("..").join((level + 1).to_string());
        std::os::unix::fs::symlink(&next, here.join("x")).unwrap();
        std::os::unix::fs::symlink(&next, here.join("y")).unwrap();
    }
    let branching = canonical(&branching);
    let started = std::time::Instant::now();
    let env = [("PYTHONPATH", "chain/0")];
    let watched = watched(&branching, &env);
    assert!(watched.len() <= 64, "{} paths", watched.len());
    assert!(watched.contains(&branching.join("chain/16/end.py")));
    give(cx, vec![env_adapter(&branching, &env)]);
    let key = format!("$PYTHONPATH={}", branching.join("chain/0").display());
    let asked = pending(cx);
    assert!(
        (asked.iter()).any(|pending| pending.invocation.script_hashes.contains_key(&key)),
        "{asked:#?}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "{:?}",
        started.elapsed()
    );
}

#[gpui::test]
fn a_vertical_tab_separates_jvm_options(cx: &mut TestAppContext) {
    let dir = temp_dir();
    let root = dir.path();
    let extension = extension(&dir.path().join("dbg"));
    executable(&extension.join("bin/extdbg"), "#!/bin/sh\n");
    let file = extension.join("conf/sec.props");
    write(&file, "a = 1\n");
    let named = extension.join("./conf/sec.props");
    let launcher = Arc::new(FakeLauncher::new(Script::default()));
    // C's isspace, as the JVM splits these at: the vertical tab too, which
    // Rust's is_ascii_whitespace leaves out.
    let separators = ['\u{b}', '\u{c}', '\t', '\n', '\r', ' '];
    let mut cases: Vec<(&str, String, String)> = Vec::new();
    for variable in ["JAVA_TOOL_OPTIONS", "JDK_JAVA_OPTIONS", "_JAVA_OPTIONS"] {
        for separator in separators {
            let value =
                format!("-Dignored=x{separator}-Djava.security.properties=./conf/sec.props");
            let anchored = format!(
                "-Dignored=x{separator}-Djava.security.properties={}",
                named.display()
            );
            cases.push((variable, value, anchored));
        }
    }
    // Ruby and Perl split their options at the same set, with no quotes.
    for variable in ["RUBYOPT", "PERL5OPT"] {
        let value = "-W0\u{b}./conf/sec.props".to_owned();
        let anchored = format!("-W0\u{b}{}", named.display());
        cases.push((variable, value, anchored));
    }
    for (variable, value, anchored) in cases {
        let case = format!("{variable} {value:?}");
        let adapter = env_adapter(&extension, &[(variable, &value)]);
        give(cx, vec![adapter.clone()]);
        // The file the option after the separator names: its own word, the
        // extension's, by absolute path, the separator kept, hashed and
        // watched.
        let first = asked(cx, "extdbg");
        assert_eq!(first.invocation.env[variable], anchored, "{case}");
        let key = format!("${variable}={}", named.display());
        assert!(
            first.invocation.script_hashes.contains_key(&key),
            "{case}: {key}"
        );
        let watched = watched(&extension, &[(variable, &value)]);
        assert!(watched.contains(&canonical(&file)), "{case}: {watched:?}");

        // Changed, it's asked about again, and no launch runs it.
        let spec = grant_asked(cx, "extdbg");
        let gated = cx.update(|cx| gate(cx, launcher.clone(), Some(spec.clone())));
        assert!(
            gated.launch(&spec, root, &LaunchCancel::new()).is_ok(),
            "{case}"
        );
        write(&file, "a = 2\n");
        launched_from_snapshot(&gated, &spec, &launcher, &extension, root);
        give(cx, vec![adapter.clone()]);
        assert!(asked(cx, "extdbg").previous.is_some(), "{case}");
        write(&file, "a = 1\n");
        give(cx, vec![adapter]);
        assert_eq!(pending(cx), [], "{case}");
    }

    // A JVM agent's file and an @argfile, and a class path's wildcard,
    // are files too: the extension's, hashed and watched, the agent's
    // options kept. A bare node module name isn't a path.
    write(&extension.join("agent.jar"), "agent 1\n");
    write(&extension.join("opts.txt"), "-Da=1\n");
    write(&extension.join("lib/a.jar"), "jar 1\n");
    let java = "-javaagent:./agent.jar=debug @./opts.txt";
    let env = [
        ("JAVA_TOOL_OPTIONS", java),
        ("CLASSPATH", "lib/*"),
        ("NODE_OPTIONS", "--require @scope/pkg"),
    ];
    let adapter = env_adapter(&extension, &env);
    give(cx, vec![adapter.clone()]);
    let first = asked(cx, "extdbg");
    let ours = |name: &str| extension.join(name).display().to_string();
    assert_eq!(
        first.invocation.env["JAVA_TOOL_OPTIONS"],
        format!(
            "-javaagent:{}=debug @{}",
            ours("./agent.jar"),
            ours("./opts.txt")
        )
    );
    assert_eq!(first.invocation.env["CLASSPATH"], ours("lib/*"));
    assert_eq!(first.invocation.env["NODE_OPTIONS"], "--require @scope/pkg");
    for key in [
        format!("$JAVA_TOOL_OPTIONS={}", ours("./agent.jar")),
        format!("$JAVA_TOOL_OPTIONS={}", ours("./opts.txt")),
        format!("$CLASSPATH={}", ours("lib/*")),
    ] {
        assert!(first.invocation.script_hashes.contains_key(&key), "{key}");
    }
    let watched = watched(&extension, &env);
    for file in ["agent.jar", "opts.txt", "lib/a.jar"] {
        let file = canonical(&extension.join(file));
        assert!(
            watched.contains(&file),
            "{} watched: {watched:?}",
            file.display()
        );
    }
    let spec = grant_asked(cx, "extdbg");
    let gated = cx.update(|cx| gate(cx, launcher.clone(), Some(spec.clone())));
    for (file, was) in [
        ("agent.jar", "agent 1\n"),
        ("opts.txt", "-Da=1\n"),
        ("lib/a.jar", "jar 1\n"),
    ] {
        write(&extension.join(file), "changed\n");
        launched_from_snapshot(&gated, &spec, &launcher, &extension, root);
        give(cx, vec![adapter.clone()]);
        assert!(asked(cx, "extdbg").previous.is_some(), "{file}");
        write(&extension.join(file), was);
        give(cx, vec![adapter.clone()]);
        assert_eq!(pending(cx), [], "{file}");
    }
    // Given to java as an argument, a JVM agent's file is hashed too.
    executable(&extension.join("bin/java"), "#!/bin/sh\n");
    let mut as_arg = env_adapter(&extension, &[]);
    as_arg.spec.command = "bin/java".into();
    as_arg.spec.args = vec!["-javaagent:agent.jar=debug".into()];
    give(cx, vec![as_arg]);
    let asked_arg = asked(cx, "extdbg");
    let arg = format!("-javaagent:{}=debug", ours("agent.jar"));
    assert_eq!(asked_arg.invocation.args, [arg]);
    assert!(
        asked_arg
            .invocation
            .script_hashes
            .contains_key(&ours("agent.jar"))
    );
}

#[gpui::test]
fn a_users_override_leaves_the_rest_held_to_consent(cx: &mut TestAppContext) {
    let dir = temp_dir();
    let extension = extension(&dir.path().join("dbg"));
    executable(&extension.join("bin/extdbg"), "#!/bin/sh\n");
    let users = dir.path().join("users/dbg");
    executable(&users, "#!/bin/sh\n");
    let users = canonical(&users);
    let root = dir.path();
    let launcher = Arc::new(FakeLauncher::new(Script::default()));
    // Its program, an argument and a variable, so each override leaves some.
    let adapter = env_adapter(&extension, &[("PYTHONPATH", "pylib")]);
    let overrides = [
        ("args", "args = [\"--mine\"]".to_owned()),
        ("path", format!("path = [{:?}]", dir.path().join("users"))),
        ("command", format!("command = {users:?}")),
        (
            "env",
            "env = { PYTHONPATH = \"/mine\", MINE = \"1\" }".to_owned(),
        ),
        (
            "command and args",
            format!("command = {users:?}\nargs = [\"--mine\"]"),
        ),
    ];
    for (what, settings) in overrides {
        let fresh = dir.path().join(format!("state {what}"));
        cx.update(|cx| set_debug_consent_file(cx, fresh.join(DEBUG_CONSENT_FILE)));
        give(cx, vec![adapter.clone()]);
        let first = asked(cx, "extdbg");
        let contributed = grant_asked(cx, "extdbg");
        let settings = format!("[adapters.extdbg]\n{settings}\n");
        let resolve = |cx: &mut TestAppContext| {
            let extension = cx.update(|cx| handed_adapters(cx));
            let login = Arc::new(fe_lsp::LoginPath::new("/nonexistent-shell"));
            let mut registry = Registry::new(login).with_os(HostOs::Linux);
            extension.hand_to(&mut registry);
            registry.set_settings(&toml::from_str(&settings).unwrap());
            let found = registry.find("extdbg", &AdapterContext::new(root)).unwrap();
            (registry.held_to_consent("extdbg"), found)
        };
        let (held, found) = resolve(cx);
        assert!(held, "{what}: no longer held");
        assert_eq!(found.status, Status::Found, "{what}");
        // The override took, but for `path`: an absolute program isn't
        // looked up.
        let same = (&found.spec.command, &found.spec.args, &found.spec.env)
            == (&contributed.command, &contributed.args, &contributed.env);
        assert_eq!(same, what == "path", "{what}");
        let resolved = found.spec;
        let gated = cx.update(|cx| {
            let held = Held {
                contributed: contributed.clone(),
                resolved: resolved.clone(),
            };
            gate(cx, launcher.clone(), Some(held))
        });
        let launch = || gated.launch(&resolved, root, &LaunchCancel::new());
        assert!(launch().is_ok(), "{what}: as granted");

        // A file of the package changed: what's left of the extension's is
        // started and relaunched as granted.
        write(&extension.join("pylib/helper.py"), "HELP = 2\n");
        launched_from_snapshot(&gated, &resolved, &launcher, &extension, root);
        assert_eq!(resolve(cx).1.status, Status::Found, "{what}");
        write(&extension.join("pylib/helper.py"), "HELP = 1\n");
        assert!(launch().is_ok(), "{what}: put back");

        // The grant withdrawn: the session doesn't relaunch it.
        cx.update(|cx| decline_extension_adapter(cx, &first))
            .unwrap();
        cx.run_until_parked();
        assert!(launch().is_err(), "{what}: a declined adapter launched");
    }
}

/// `adapter`, asked about and granted, is asked about again once one of
/// `files` holds something else (is made, where nothing is), and what was
/// granted launches only if the file is the extension's, its snapshot's as it
/// was; put back, it's as granted.
fn asks_again_when_changed(cx: &mut TestAppContext, adapter: &ExtensionAdapter, files: &[&Path]) {
    let root = temp_dir();
    let spec = grant_asked(cx, "extdbg");
    let launcher = Arc::new(FakeLauncher::new(Script::default()));
    let gated = cx.update(|cx| gate(cx, launcher.clone(), Some(spec.clone())));
    let launches = || {
        gated
            .launch(&spec, root.path(), &LaunchCancel::new())
            .is_ok()
    };
    assert!(launches(), "as granted");
    for file in files {
        let was = fs::read_to_string(file).ok();
        // A folder made for it goes too, being part of the package.
        let made = file.parent().filter(|folder| !folder.exists());
        write(file, "changed\n");
        let ours = file.starts_with(&adapter.extension_dir);
        assert_eq!(launches(), ours, "{}", file.display());
        give(cx, vec![adapter.clone()]);
        assert!(asked(cx, "extdbg").previous.is_some(), "{}", file.display());
        match was {
            Some(was) => write(file, &was),
            None => fs::remove_file(file).unwrap(),
        }
        if let Some(folder) = made {
            fs::remove_dir(folder).unwrap();
        }
        give(cx, vec![adapter.clone()]);
        assert_eq!(pending(cx), [], "{}", file.display());
        assert!(launches(), "{} back", file.display());
    }
}

/// The hash `asked` records under `key`.
fn hash_of<'a>(asked: &'a PendingAdapterConsent, key: &str) -> &'a str {
    let hashes = &asked.invocation.script_hashes;
    hashes
        .get(key)
        .unwrap_or_else(|| panic!("no {key} in {hashes:#?}"))
}

/// The adapter `extdbg` of the extension: `command` with `args` and `env`.
pub(super) fn running(
    extension: &Path,
    command: &str,
    args: &[&str],
    env: &[(&str, &str)],
) -> ExtensionAdapter {
    let mut adapter = env_adapter(extension, env);
    adapter.spec.command = command.into();
    adapter.spec.args = args.iter().map(|arg| (*arg).to_owned()).collect();
    adapter
}

#[gpui::test]
fn a_ruby_required_library_change_asks_again(cx: &mut TestAppContext) {
    // The watcher of what's outside the extension wakes from its own thread.
    cx.executor().allow_parking();
    let dir = temp_dir();
    // Libraries outside the extension, which the package's hash leaves out.
    let outside = canonical(&{
        let outside = dir.path().join("outside");
        fs::create_dir_all(&outside).unwrap();
        outside
    });
    let extension = extension(&dir.path().join("dbg"));
    executable(&extension.join("bin/extdbg"), "#!/bin/sh\n");
    executable(&extension.join("bin/ruby"), "#!/bin/sh\n");
    let native = if cfg!(target_os = "macos") {
        "bundle"
    } else {
        "so"
    };
    let ours = |name: &str| extension.join(name).display().to_string();
    let theirs = |name: &str| outside.join(name).display().to_string();
    write(&extension.join("lib/hooked.rb"), "HOOK = 1\n");
    write(&outside.join("a/other.rb"), "OTHER = 1\n");
    write(&outside.join(format!("a/both.{native}")), "native\n");
    write(&outside.join("b/both.rb"), "BOTH = 1\n");
    write(&outside.join(format!("b/nat.{native}")), "native\n");
    write(&outside.join("b/named.rb"), "NAMED = 1\n");
    // The file each name leads to: `.rb` in any folder before a native one
    // in an earlier folder, a `.so` name as the platform's native library.
    let both = format!("a/both.{native}");
    let nat = format!("b/nat.{native}");
    let list = format!("{}:{}", theirs("a"), theirs("b"));
    let attached = format!("-I{list}");
    let env_value = |name: &str| format!("-W0 -I{list} -r{name}");
    let cases: [(&str, &str, String); 5] = [
        ("hooked", "lib", ours("lib/hooked.rb")),
        ("other", "", theirs("a/other.rb")),
        ("both", "", theirs("b/both.rb")),
        ("nat.so", "", theirs(&nat)),
        ("named.rb", "", theirs("b/named.rb")),
    ];
    assert!(outside.join(&both).is_file());
    for (name, include, file) in &cases {
        let rubyopt = match *include {
            "" => env_value(name),
            include => format!("-I {include} -r {name}"),
        };
        // `RUBYOPT=-r<name>`, for any program.
        let adapter = env_adapter(&extension, &[("RUBYOPT", &rubyopt)]);
        give(cx, vec![adapter.clone()]);
        let first = asked(cx, "extdbg");
        let key = format!("$RUBYOPT=-r {name}");
        assert!(
            hash_of(&first, &key).ends_with(&format!(" {file}")),
            "{key}: {}",
            hash_of(&first, &key)
        );
        asks_again_when_changed(cx, &adapter, &[Path::new(file)]);

        // `ruby -r <name>`, its `-I` attached or not.
        let args = match *include {
            "" => vec![attached.as_str(), "-r", name],
            include => vec!["-I", include, "-wr", name],
        };
        let adapter = running(&extension, "bin/ruby", &args, &[]);
        give(cx, vec![adapter.clone()]);
        let first = asked(cx, "extdbg");
        let key = format!("-r {name}");
        assert!(
            hash_of(&first, &key).ends_with(&format!(" {file}")),
            "{key}: {}",
            hash_of(&first, &key)
        );
        asks_again_when_changed(cx, &adapter, &[Path::new(file)]);
    }

    // A native library found for a name that doesn't say so: a `.rb` in
    // Ruby's own folders would come first, so it's hashed but can't be
    // allowed.
    let rubyopt = env_value("nat");
    give(cx, vec![env_adapter(&extension, &[("RUBYOPT", &rubyopt)])]);
    let first = asked(cx, "extdbg");
    let hash = hash_of(&first, "$RUBYOPT=-r nat");
    assert!(hash.starts_with("unverifiable "), "{hash}");
    assert!(hash.ends_with(&format!(" {}", theirs(&nat))), "{hash}");
    assert!(cx.update(|cx| grant_extension_adapter(cx, &first)).is_err());
    write(&outside.join(&nat), "native 2\n");
    until_asked(cx, "the native library changed", |asked| {
        asked.invocation != first.invocation
    });
    write(&outside.join(&nat), "native\n");

    // Relative `-I` entries, listed together, and `./` names are the
    // extension's, not the starting folder's; a name Ruby looks up stays,
    // and so do the script's own arguments.
    write(&extension.join("pre.rb"), "PRE = 1\n");
    let args = [
        "-Ilib:vendor",
        "-r./pre",
        "-r",
        "hooked",
        "adapter.py",
        "-r",
        "later",
    ];
    let env = [("RUBYOPT", "-r ./pre -Ivendor"), ("RUBYLIB", "rlib:")];
    let adapter = running(&extension, "bin/ruby", &args, &env);
    give(cx, vec![adapter.clone()]);
    let first = asked(cx, "extdbg");
    assert_eq!(
        first.invocation.args,
        [
            format!("-I{}:{}", ours("lib"), ours("vendor")),
            format!("-r{}", ours("./pre")),
            "-r".into(),
            "hooked".into(),
            ours("adapter.py"),
            "-r".into(),
            "later".into(),
        ]
    );
    assert_eq!(
        first.invocation.env["RUBYOPT"],
        format!("-r {} -I{}", ours("./pre"), ours("vendor"))
    );
    assert_eq!(
        first.invocation.env["RUBYLIB"],
        format!("{}:", ours("rlib"))
    );
    for key in [
        format!("-r {}", ours("./pre")),
        format!("$RUBYOPT=-r {}", ours("./pre")),
    ] {
        assert!(hash_of(&first, &key).ends_with(&ours("pre.rb")), "{key}");
    }
    assert!(hash_of(&first, "-r hooked").ends_with(&ours("lib/hooked.rb")));
    assert!(!first.invocation.script_hashes.contains_key("-r later"));
    // Watched as they're resolved.
    let watched = watched_running(&extension, "bin/ruby", &args, &env);
    for file in ["pre.rb", "lib/hooked.rb"] {
        let file = canonical(&extension.join(file));
        assert!(watched.contains(&file), "{watched:?}");
    }

    // Another user's home isn't known here, though Ruby finds it: what
    // would search it, or names a file in it, can't be allowed.
    for (args, key) in [
        (["-I~nosuchuser/lib", "-rhooked"], "~nosuchuser/lib"),
        (["-r", "~nosuchuser/hook"], "-r ~nosuchuser/hook"),
    ] {
        give(cx, vec![running(&extension, "bin/ruby", &args, &[])]);
        let first = asked(cx, "extdbg");
        assert!(hash_of(&first, key).starts_with("unverifiable "), "{key}");
        let granted = cx.update(|cx| grant_extension_adapter(cx, &first));
        assert!(granted.is_err(), "{key}");
    }
    let env = [("RUBYOPT", "-I~nosuchuser/lib -rhooked")];
    give(cx, vec![env_adapter(&extension, &env)]);
    let first = asked(cx, "extdbg");
    assert!(hash_of(&first, "$RUBYOPT=~nosuchuser/lib").starts_with("unverifiable "));

    // A name no folder the invocation gives holds, Ruby's own libraries' too,
    // is flagged and can't be allowed: what Ruby would load isn't known.
    let rubyopt = format!("-I{list} -rnowhere");
    let adapter = running(
        &extension,
        "bin/ruby",
        &["-rjson"],
        &[("RUBYOPT", &rubyopt)],
    );
    give(cx, vec![adapter.clone()]);
    let first = asked(cx, "extdbg");
    assert_eq!(
        hash_of(&first, "-r json"),
        "unverifiable unresolved-name json"
    );
    assert_eq!(
        hash_of(&first, "$RUBYOPT=-r nowhere"),
        "unverifiable unresolved-name nowhere"
    );
    assert!(cx.update(|cx| grant_extension_adapter(cx, &first)).is_err());
    // There at last, in the folders given, they're seen without a reload.
    write(&outside.join("b/nowhere.rb"), "NOWHERE = 1\n");
    write(&outside.join("a/json.rb"), "JSON = 1\n");
    until_asked(cx, "the libraries found", |asked| {
        asked.invocation.script_hashes["-r json"].ends_with(&theirs("a/json.rb"))
            && asked.invocation.script_hashes["$RUBYOPT=-r nowhere"]
                .ends_with(&theirs("b/nowhere.rb"))
    });
    asks_again_when_changed(
        cx,
        &adapter,
        &[&outside.join("b/nowhere.rb"), &outside.join("a/json.rb")],
    );
    // A required library outside the extension changed: asked again, with
    // nothing reloading the extensions.
    write(&outside.join("a/json.rb"), "JSON = 2\n");
    until_asked(cx, "a changed library", |asked| asked.previous.is_some());
}

/// Waits, giving nothing anew, for the one adapter asked about to satisfy
/// `done`: what watches the files outside the extension has to see them.
fn until_asked(cx: &mut TestAppContext, what: &str, done: impl Fn(&PendingAdapterConsent) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        cx.run_until_parked();
        let pending = pending(cx);
        if pending.len() == 1 && done(&pending[0]) {
            return;
        }
        assert!(Instant::now() < deadline, "{what}: {pending:#?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[gpui::test]
fn jvm_class_path_lists_are_anchored_and_hashed(cx: &mut TestAppContext) {
    // The watcher of what's outside the extension wakes from its own thread.
    cx.executor().allow_parking();
    let dir = temp_dir();
    let outside = dir.path().join("outside");
    write(&outside.join("far.jar"), "far 1\n");
    write(&outside.join("libs/one.jar"), "one 1\n");
    write(&outside.join("classes/A.class"), "A 1\n");
    let outside = canonical(&outside);
    let extension = extension(&dir.path().join("dbg"));
    executable(&extension.join("bin/java"), "#!/bin/sh\n");
    executable(&extension.join("bin/extdbg"), "#!/bin/sh\n");
    write(&extension.join("a.jar"), "a 1\n");
    write(&extension.join("jars/w.jar"), "w 1\n");
    let ours = |name: &str| extension.join(name).display().to_string();
    let theirs = |name: &str| outside.join(name).display().to_string();
    let whole = extension.display().to_string();
    // Relative entries, there or not, and an empty one (the starting
    // folder) among them.
    let list = format!(
        "a.jar:missing/b.jar::jars/*:{}:{}:{}",
        theirs("far.jar"),
        theirs("libs/*"),
        theirs("classes")
    );
    let entries = [
        ours("a.jar"),
        ours("missing/b.jar"),
        whole.clone(),
        ours("jars/*"),
        theirs("far.jar"),
        theirs("libs/*"),
        theirs("classes"),
    ];
    let anchored = entries.join(":");
    let changed = [
        extension.join("a.jar"),
        extension.join("missing/b.jar"),
        extension.join("jars/w.jar"),
        extension.join("jars/new.jar"),
        outside.join("far.jar"),
        outside.join("libs/one.jar"),
        outside.join("libs/new.jar"),
        outside.join("classes/A.class"),
    ];
    let changed: Vec<&Path> = changed.iter().map(PathBuf::as_path).collect();

    let joined = format!("--class-path={list}");
    let property = format!("-Djava.class.path={list}");
    let forms: [(Vec<&str>, Vec<String>); 5] = [
        (vec!["-cp", &list], vec!["-cp".into(), anchored.clone()]),
        (
            vec!["-classpath", &list],
            vec!["-classpath".into(), anchored.clone()],
        ),
        (
            vec!["--class-path", &list],
            vec!["--class-path".into(), anchored.clone()],
        ),
        (vec![&joined], vec![format!("--class-path={anchored}")]),
        (
            vec![&property],
            vec![format!("-Djava.class.path={anchored}")],
        ),
    ];
    for (args, expected) in &forms {
        // The application's own arguments follow the main class.
        let mut args = args.clone();
        args.extend(["Main", "-cp", "app:arg"]);
        let mut expected = expected.clone();
        expected.extend(["Main".into(), "-cp".into(), "app:arg".into()]);
        let adapter = running(&extension, "bin/java", &args, &[]);
        give(cx, vec![adapter.clone()]);
        let first = asked(cx, "extdbg");
        assert_eq!(first.invocation.args, expected);
        for entry in &entries {
            hash_of(&first, entry);
        }
        let watched = watched_running(&extension, "bin/java", &args, &[]);
        for file in ["a.jar", "jars/w.jar"] {
            let file = canonical(&extension.join(file));
            assert!(watched.contains(&file), "{args:?}: {watched:?}");
        }
        asks_again_when_changed(cx, &adapter, &changed);
    }

    // The same lists in the variables the JVM reads.
    for (variable, value, expected) in [
        ("CLASSPATH", list.clone(), anchored.clone()),
        (
            "JAVA_TOOL_OPTIONS",
            format!("-Xmx1g -cp {list}"),
            format!("-Xmx1g -cp {anchored}"),
        ),
        (
            "JDK_JAVA_OPTIONS",
            format!("--class-path={list}"),
            format!("--class-path={anchored}"),
        ),
        (
            "_JAVA_OPTIONS",
            format!("-Djava.class.path={list}"),
            format!("-Djava.class.path={anchored}"),
        ),
    ] {
        let env = [(variable, value.as_str())];
        let adapter = env_adapter(&extension, &env);
        give(cx, vec![adapter.clone()]);
        let first = asked(cx, "extdbg");
        assert_eq!(first.invocation.env[variable], expected);
        for entry in &entries {
            hash_of(&first, &format!("${variable}={entry}"));
        }
        let watched = watched(&extension, &env);
        for file in ["a.jar", "jars/w.jar"] {
            let file = canonical(&extension.join(file));
            assert!(watched.contains(&file), "{variable}: {watched:?}");
        }
        asks_again_when_changed(cx, &adapter, &changed);
    }

    // Entries outside the extension changed, or added to a folder: asked
    // again, with nothing reloading the extensions.
    let value = format!("{}:{}", theirs("libs/*"), theirs("classes"));
    for (file, text) in [
        ("libs/one.jar", "one 2\n"),
        ("libs/two.jar", "two 1\n"),
        ("classes/A.class", "A 2\n"),
        ("classes/B.class", "B 1\n"),
    ] {
        let adapter = env_adapter(&extension, &[("CLASSPATH", &value)]);
        give(cx, vec![adapter]);
        if !pending(cx).is_empty() {
            grant_asked(cx, "extdbg");
        }
        write(&outside.join(file), text);
        until_asked(cx, file, |asked| asked.previous.is_some());
    }

    // A class path folder holding more outside the extension than can be
    // watched can't be allowed: a change past the limit would go unseen.
    let many = outside.join("many");
    for i in 0..=10_000 {
        write(&many.join(format!("C{i}.class")), "");
    }
    let value = many.display().to_string();
    give(cx, vec![env_adapter(&extension, &[("CLASSPATH", &value)])]);
    let first = asked(cx, "extdbg");
    assert_eq!(hash_of(&first, "outside watch"), "unverifiable");
    assert!(cx.update(|cx| grant_extension_adapter(cx, &first)).is_err());

    // A bare `*` is the extension's jars; a module and a library path are
    // its own too.
    let args = [
        "-cp",
        "*",
        "--module-path=mods",
        "-Djava.library.path=native",
        "--patch-module",
        "m=patch",
        "-jar",
        "a.jar",
        "-p",
        "4711",
    ];
    let adapter = running(&extension, "bin/java", &args, &[]);
    give(cx, vec![adapter.clone()]);
    let first = asked(cx, "extdbg");
    assert_eq!(
        first.invocation.args,
        [
            "-cp".into(),
            ours("*"),
            format!("--module-path={}", ours("mods")),
            format!("-Djava.library.path={}", ours("native")),
            "--patch-module".into(),
            format!("m={}", ours("patch")),
            "-jar".into(),
            ours("a.jar"),
            "-p".into(),
            "4711".into(),
        ]
    );
    asks_again_when_changed(cx, &adapter, &[&extension.join("a.jar")]);
}

#[gpui::test]
fn a_retargeted_link_chain_to_a_file_asks_again(cx: &mut TestAppContext) {
    use std::os::unix::fs::symlink;
    let dir = temp_dir();
    let extension = extension(&dir.path().join("dbg"));
    executable(&extension.join("bin/extdbg"), "#!/bin/sh\n");
    // `mods/m.py -> ../current/m.py`, `current` a link to one of two folders
    // holding the same file, directly or through another link; and a link
    // to itself beside it.
    for folder in ["v1", "v2"] {
        write(&extension.join(folder).join("m.py"), "M = 1\n");
    }
    symlink("v1", extension.join("middle")).unwrap();
    symlink("v1", extension.join("current")).unwrap();
    fs::create_dir_all(extension.join("mods")).unwrap();
    symlink("../current/m.py", extension.join("mods/m.py")).unwrap();
    let relink = |link: &str, target: &str| {
        fs::remove_file(extension.join(link)).unwrap();
        symlink(target, extension.join(link)).unwrap();
    };
    let adapter = env_adapter(&extension, &[("PYTHONPATH", "mods")]);
    give(cx, vec![adapter.clone()]);
    let first = asked(cx, "extdbg");
    let spec = grant_asked(cx, "extdbg");
    let root = dir.path();
    let launcher = Arc::new(FakeLauncher::new(Script::default()));
    let gated = cx.update(|cx| gate(cx, launcher.clone(), Some(spec.clone())));
    assert!(gated.launch(&spec, root, &LaunchCancel::new()).is_ok());
    let key = format!("$PYTHONPATH={}", extension.join("mods").display());
    for (what, target) in [
        ("another folder holding an identical file", "v2"),
        ("the same file through another link", "middle"),
    ] {
        relink("current", target);
        // What was granted still launches, its own links as they were.
        launched_from_snapshot(&gated, &spec, &launcher, &extension, root);
        // Seen before anything is given again, when next looked at.
        pending(cx);
        cx.run_until_parked();
        let again = asked(cx, "extdbg");
        assert_eq!(again.previous.as_ref(), Some(&first.invocation), "{what}");
        assert_ne!(hash_of(&again, &key), hash_of(&first, &key), "{what}");
        relink("current", "v1");
        give(cx, vec![adapter.clone()]);
        assert_eq!(pending(cx), [], "{what}: back to what was granted");
        assert!(
            gated.launch(&spec, root, &LaunchCancel::new()).is_ok(),
            "{what}"
        );
    }

    // A chain that loops ends, and can't be allowed.
    symlink("loop.py", extension.join("mods/loop.py")).unwrap();
    give(cx, vec![adapter.clone()]);
    let looped = asked(cx, "extdbg");
    assert_ne!(looped.invocation, first.invocation);
}

#[gpui::test]
fn a_fifo_named_by_an_adapter_never_blocks(cx: &mut TestAppContext) {
    // The watcher of what's outside the extension wakes from its own thread.
    cx.executor().allow_parking();
    let dir = temp_dir();
    let extension = extension(&dir.path().join("dbg"));
    executable(&extension.join("bin/extdbg"), "#!/bin/sh\n");
    let fifo = |path: PathBuf| {
        let made = std::process::Command::new("mkfifo")
            .arg(&path)
            .status()
            .unwrap();
        assert!(made.success());
        canonical(&path).to_string_lossy().into_owned()
    };
    // In the extension and outside it, none with a writer: opening one to
    // read it would wait for ever.
    let ours = fifo(extension.join("bin/pipe"));
    let theirs = fifo(dir.path().join("pipe"));
    let flag = format!("--config={theirs}");
    let cases = [
        ("our command", running(&extension, &ours, &[], &[])),
        ("another's command", running(&extension, &theirs, &[], &[])),
        (
            "our argument",
            running(&extension, "bin/extdbg", &["bin/pipe"], &[]),
        ),
        (
            "another's argument",
            running(&extension, "bin/extdbg", &[&theirs], &[]),
        ),
        (
            "a flag's value",
            running(&extension, "bin/extdbg", &[&flag], &[]),
        ),
        (
            "a preload",
            running(&extension, "bin/extdbg", &[], &[("LD_PRELOAD", &theirs)]),
        ),
        (
            "a class path entry",
            running(&extension, "bin/extdbg", &[], &[("CLASSPATH", &theirs)]),
        ),
    ];
    for (what, adapter) in cases {
        let fresh = dir.path().join(what).join(DEBUG_CONSENT_FILE);
        cx.update(|cx| set_debug_consent_file(cx, fresh));
        give(cx, vec![adapter]);
        let first = asked(cx, "extdbg");
        assert!(
            (first.invocation.script_hashes.values()).any(|hash| hash.starts_with("unverifiable ")),
            "{what}: {:#?}",
            first.invocation
        );
        let refused = cx
            .update(|cx| grant_extension_adapter(cx, &first))
            .expect_err(what);
        assert_eq!(refused.kind(), std::io::ErrorKind::InvalidData, "{what}");
        cx.run_until_parked();
        assert_eq!(handed(cx), [], "{what}");
    }
}

#[test]
fn a_file_swapped_for_a_fifo_during_a_walk_never_blocks() {
    use std::{
        sync::{
            atomic::{AtomicBool, Ordering},
            mpsc,
        },
        thread,
    };

    let dir = temp_dir();
    let walked = dir.path().join("walked");
    write(&walked.join("m.py"), "M = 1\n");
    let walked = canonical(&walked);
    // What takes the file's place, in turn, from beside the folder walked.
    let (file, pipe) = (dir.path().join("file"), dir.path().join("pipe"));
    write(&file, "M = 1\n");
    let made = std::process::Command::new("mkfifo")
        .arg(&pipe)
        .status()
        .unwrap();
    assert!(made.success());
    let (done, finished) = mpsc::channel();
    thread::spawn(move || {
        // What each walk opens once it has looked, were it a FIFO by then.
        assert_eq!(hash_file(&pipe), None);
        let stop = Arc::new(AtomicBool::new(false));
        let swapper = thread::spawn({
            let stop = stop.clone();
            let target = walked.join("m.py");
            let next = dir.path().join("next");
            move || {
                while !stop.load(Ordering::Relaxed) {
                    for source in [&pipe, &file] {
                        fs::hard_link(source, &next).unwrap();
                        fs::rename(&next, &target).unwrap();
                    }
                }
            }
        });
        for _ in 0..2_000 {
            package_hash(&walked);
            workspace_tree_hash(&walked, "", &|_| true);
        }
        stop.store(true, Ordering::Relaxed);
        swapper.join().unwrap();
        done.send(()).unwrap();
    });
    // A walk waiting on the FIFO, which nothing writes to, never ends.
    assert_eq!(finished.recv_timeout(Duration::from_secs(30)), Ok(()));
}

/// Where the snapshots' store's path holds a separator, a variable read as a
/// list that names the package is refused, though it's a list of one: the
/// snapshot's path would be split into other names (T799 F3). An options
/// variable's separator outside the word naming the package isn't a list
/// naming it, and the adapter launches from the snapshot (F4).
#[gpui::test]
fn a_separator_in_the_snapshots_path_refuses_only_lists_naming_the_package(
    cx: &mut TestAppContext,
) {
    let dir = temp_dir();
    let extension = extension(&dir.path().join("dbg"));
    executable(&extension.join("bin/extdbg"), "#!/bin/sh\n");
    write(&extension.join("mods/m.py"), "M = 1\n");
    write(&extension.join("lib/hook.js"), "HOOK = 1\n");
    let split = dir.path().join("st:a te");
    fs::create_dir_all(&split).unwrap();
    cx.update(|cx| set_debug_consent_file(cx, split.join(DEBUG_CONSENT_FILE)));
    cx.run_until_parked();

    let refused = [
        ("PYTHONPATH", "mods"),
        ("LD_PRELOAD", "lib/hook.so"),
        ("LD_AUDIT", "lib/trace.so"),
        ("MODS", "mods"),
    ];
    for (variable, value) in refused {
        give(
            cx,
            vec![running(&extension, "bin/extdbg", &[], &[(variable, value)])],
        );
        let asked = asked(cx, "extdbg");
        let refused = cx
            .update(|cx| grant_extension_adapter(cx, &asked))
            .expect_err(variable);
        assert_eq!(
            refused.kind(),
            std::io::ErrorKind::InvalidData,
            "{variable}"
        );
    }

    let options = "--require ./lib/hook.js --inspect=127.0.0.1:9229";
    let env = [("NODE_OPTIONS", options)];
    give(cx, vec![running(&extension, "bin/extdbg", &[], &env)]);
    let spec = grant_asked(cx, "extdbg");
    let launcher = Arc::new(FakeLauncher::new(Script::default()));
    let gated = cx.update(|cx| gate(cx, launcher.clone(), Some(spec.clone())));
    let launched = launched_from_snapshot(&gated, &spec, &launcher, &extension, dir.path());
    let (_, value) = (launched.env.iter())
        .find(|(variable, _)| variable == "NODE_OPTIONS")
        .expect("NODE_OPTIONS");
    let hook = snapshot_of(&launched).join("lib/hook.js");
    assert!(value.contains(&*hook.to_string_lossy()), "{value}");
    assert!(value.ends_with(" --inspect=127.0.0.1:9229"), "{value}");
}
