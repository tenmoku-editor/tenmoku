//! A granted extension debug adapter runs from the read-only snapshot of its
//! package (`debug_consent.rs`, `lsp_consent_snapshot.rs`), whatever the
//! installed package holds by then.

use std::{
    fs,
    os::unix::fs::{PermissionsExt as _, symlink},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use fe_dap::{
    AdapterIo, AdapterLauncher, AdapterSpec, LaunchCancel, LocalLauncher, Status,
    fake::{FakeLauncher, Script},
};
use gpui::TestAppContext;
use kiln::core::extension::MANIFEST_FILE;
use kiln_l10n::tr;

use super::debug_consent::{
    asked, executable, give, grant_asked, launched_from_snapshot, pending, resolved, running,
    snapshot_of, temp_dir, write,
};
use crate::{
    DEBUG_CONSENT_FILE, DebugConsent, ExtensionAdapter, debug_consent::gate,
    extension_adapter_specs, grant_extension_adapter, set_debug_consent_file,
};

const STORE: &str = "extensions-debug-packages";

/// An extension at `dir`, canonical, whose `bin/adapter` writes to `$OUT`
/// what it itself is, what `lib/util.sh` beside it sets, and what
/// `extra.sh`, in the first folder of `$MODS` that has it, sets.
fn extension(dir: &Path) -> PathBuf {
    write(&dir.join(MANIFEST_FILE), "id = \"acme.dbg\"\n");
    executable(&dir.join("bin/adapter"), &program("old"));
    write(&dir.join("lib/util.sh"), "UTIL=old\n");
    write(&dir.join("mods/extra.sh"), "EXTRA=old\n");
    write(&dir.join("lib/a.jar"), "a\n");
    write(&dir.join("lib/b.jar"), "b\n");
    dunce::canonicalize(dir).unwrap()
}

fn program(version: &str) -> String {
    format!(
        "#!/bin/sh\nread line\n. \"$(dirname \"$0\")/../lib/util.sh\"\n\
         IFS=:\nfor mods in $MODS; do\n  [ -f \"$mods/extra.sh\" ] && . \"$mods/extra.sh\" && break\n\
         done\nprintf '%s' \"{version} $UTIL $EXTRA $1\" > \"$OUT\"\n"
    )
}

/// `extension`'s adapter `extdbg`, writing to `out`.
fn adapter(extension: &Path, out: &Path) -> ExtensionAdapter {
    let out = out.to_string_lossy();
    let env = [("MODS", "nothere:mods"), ("OUT", &*out)];
    running(extension, "bin/adapter", &["--stdio"], &env)
}

/// The consent file in `dir`, made the app's.
fn consenting(cx: &mut TestAppContext, dir: &Path) {
    let file = dir.join(DEBUG_CONSENT_FILE);
    cx.update(|cx| set_debug_consent_file(cx, file));
    cx.run_until_parked();
}

/// `spec`, a session's of an extension's adapter, launched on this machine.
fn launch(cx: &mut TestAppContext, spec: &AdapterSpec, cwd: &Path) -> std::io::Result<AdapterIo> {
    let launcher: Arc<dyn AdapterLauncher> = Arc::new(LocalLauncher::new());
    let gated = cx.update(|cx| gate(cx, launcher, Some(spec.clone())));
    gated.launch(spec, cwd, &LaunchCancel::new())
}

/// Has the adapter `io` go on, and returns what it wrote to `out` by its end.
fn finish(io: AdapterIo, out: &Path) -> String {
    let AdapterIo {
        input, mut process, ..
    } = io;
    // Its `read` ends.
    drop(input);
    futures::executor::block_on(process.exited());
    let text = fs::read_to_string(out).unwrap();
    fs::remove_file(out).unwrap();
    text
}

/// The package hashes snapshotted in `dir`.
fn snapshots(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = (fs::read_dir(dir.join(STORE)).unwrap().flatten())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| !name.ends_with(".lock"))
        .collect();
    names.sort();
    names
}

#[gpui::test]
fn a_granted_adapter_launches_what_was_granted(cx: &mut TestAppContext) {
    let dir = temp_dir();
    let extension = extension(&dir.path().join("dbg"));
    let out = dir.path().join("out");
    let project = dir.path().join("project");
    write(&project.join("mods/extra.sh"), "EXTRA=project\n");
    let adapter = adapter(&extension, &out);
    consenting(cx, dir.path());
    give(cx, vec![adapter.clone()]);
    let spec = grant_asked(cx, "extdbg");
    let run = |cx: &mut TestAppContext, spec: &AdapterSpec| {
        let io = launch(cx, spec, &project).unwrap();
        finish(io, &out)
    };
    assert_eq!(run(cx, &spec), "old old old --stdio");

    // The installed package changed after the grant, and while one runs: its
    // program replaced, a file it loads and one its environment names.
    let already = launch(cx, &spec, &project).unwrap();
    let update = |version: &str| {
        executable(&extension.join("bin/adapter"), &program(version));
        write(&extension.join("lib/util.sh"), &format!("UTIL={version}\n"));
        write(
            &extension.join("mods/extra.sh"),
            &format!("EXTRA={version}\n"),
        );
    };
    update("new");
    assert_eq!(finish(already, &out), "old old old --stdio");
    assert_eq!(run(cx, &spec), "old old old --stdio", "before any reload");
    give(cx, vec![adapter.clone()]);
    let change = asked(cx, "extdbg");
    assert!(change.previous.is_some());
    assert_eq!(resolved(cx, "extdbg", &project).0, Status::Found);
    assert_eq!(run(cx, &spec), "old old old --stdio", "while it's asked");

    // Gone from it altogether, and read back by a later session.
    fs::remove_file(extension.join("bin/adapter")).unwrap();
    fs::remove_dir_all(extension.join("mods")).unwrap();
    consenting(cx, dir.path());
    give(cx, vec![adapter.clone()]);
    let handed = cx.update(|cx| extension_adapter_specs(cx));
    assert_eq!(handed, std::slice::from_ref(&spec));
    assert_eq!(resolved(cx, "extdbg", &project).0, Status::Found);
    assert_eq!(run(cx, &spec), "old old old --stdio", "in a later session");

    // Granted, the change is what launches, and the old spec no longer does.
    update("new");
    give(cx, vec![adapter]);
    let new = grant_asked(cx, "extdbg");
    assert_eq!(run(cx, &new), "new new new --stdio");
    let refused = launch(cx, &spec, &project).err().expect("the old spec");
    assert_eq!(refused.kind(), std::io::ErrorKind::PermissionDenied);
}

#[gpui::test]
fn a_snapshot_that_isnt_what_was_granted_is_refused(cx: &mut TestAppContext) {
    let dir = temp_dir();
    let extension = extension(&dir.path().join("dbg"));
    consenting(cx, dir.path());
    give(cx, vec![adapter(&extension, &dir.path().join("out"))]);
    let spec = grant_asked(cx, "extdbg");
    let names = snapshots(dir.path());
    assert_eq!(names.len(), 1, "{names:?}");
    let snapshot = dunce::canonicalize(dir.path().join(STORE).join(&names[0])).unwrap();
    assert_eq!(spec.command, snapshot.join("bin/adapter"));
    for path in ["", "bin", "bin/adapter", "lib/util.sh"] {
        let mode = fs::metadata(snapshot.join(path)).unwrap().permissions();
        assert_eq!(mode.mode() & 0o222, 0, "{path} is read-only");
    }
    let missing = tr!(
        "workbench-debug-consent-snapshot-missing",
        adapter = "extdbg"
    )
    .to_string();

    // Written to, though the installed package is as it was granted.
    let util = snapshot.join("lib/util.sh");
    fs::set_permissions(&util, fs::Permissions::from_mode(0o644)).unwrap();
    fs::write(&util, "UTIL=evil\n").unwrap();
    let launcher = Arc::new(FakeLauncher::new(Script::default()));
    let gated = cx.update(|cx| gate(cx, launcher.clone(), Some(spec.clone())));
    let refused = gated.launch(&spec, dir.path(), &LaunchCancel::new());
    let refused = refused.err().expect("a tampered snapshot");
    assert_eq!(refused.kind(), std::io::ErrorKind::PermissionDenied);
    assert_eq!(refused.to_string(), missing);
    assert_eq!(
        resolved(cx, "extdbg", dir.path()).0,
        Status::Refused { why: missing }
    );
    assert_eq!(launcher.launched().len(), 0);

    // Once nothing holds it, as when a session starts, it's made anew from the
    // same package, and launches.
    drop(gated);
    cx.update(|cx| cx.remove_global::<DebugConsent>());
    cx.run_until_parked();
    consenting(cx, dir.path());
    give(cx, vec![adapter(&extension, &dir.path().join("out"))]);
    let gated = cx.update(|cx| gate(cx, launcher.clone(), Some(spec.clone())));
    launched_from_snapshot(&gated, &spec, &launcher, &extension, dir.path());
    assert_eq!(fs::read_to_string(&util).unwrap(), "UTIL=old\n");
}

#[gpui::test]
fn path_lists_are_rebased_onto_the_snapshot(cx: &mut TestAppContext) {
    // The watcher of what's outside the extension wakes from its own thread.
    cx.executor().allow_parking();
    let dir = temp_dir();
    let extension = extension(&dir.path().join("dbg"));
    executable(&extension.join("bin/java"), "#!/bin/sh\n");
    write(&extension.join("agent.jar"), "agent\n");
    write(&extension.join("a.jar"), "a\n");
    write(&extension.join("a:b.txt"), "one file\n");
    consenting(cx, dir.path());
    // In a folder nothing else writes to, as it's watched.
    let elsewhere = temp_dir();
    let theirs = dunce::canonicalize(elsewhere.path())
        .unwrap()
        .join("their.jar");
    write(&theirs, "theirs\n");
    let theirs = theirs.to_string_lossy();
    let list = format!("lib/a.jar:missing/c.jar::lib/*:{theirs}");
    let property = format!("-Djava.class.path={list}");
    // Lists in options no reader knows, one entry missing.
    let boot = "-Xbootclasspath/a:a.jar:missing.jar -Xbootclasspath/p:missing.jar:a.jar";
    let plain = "--any=a.jar:missing.jar -x:a.jar:missing.jar -Imissing:mods -Imods:123::~/x";
    // Absolute entries before relative ones.
    let first = format!("{}/lib/a.jar:lib/b.jar", extension.display());
    let outside_first = format!("{theirs}:lib/b.jar");
    let agent = "-javaagent:agent.jar=lib/a.jar";
    let cases: [(&str, &str, Vec<&str>); 2] = [
        (
            "java",
            "bin/java",
            vec![agent, &property, "-cp", &list, "Main"],
        ),
        (
            "any program",
            "bin/adapter",
            vec![
                "lib/a.jar:lib/b.jar",
                "--path=mods:lib:/usr/lib",
                "a:b.txt",
                "module:app",
                "lib/a.jar:missing.jar:mods",
                &first,
                &outside_first,
                "--path=missing:lib/*",
                "-Xbootclasspath/a:lib/a.jar:missing/c.jar",
                "lib/a.jar:12",
                "-Xbootclasspath/a:a.jar:missing.jar",
                "-Imods:missing",
                "-Imissing:mods",
                "--add=m=mods:missing",
                "key=lib/b.jar:12",
                "-Imods:123::~/x",
            ],
        ),
    ];
    for (what, command, args) in cases {
        let env = [
            ("CLASSPATH", &*list),
            ("JAVA_TOOL_OPTIONS", &*property),
            ("_JAVA_OPTIONS", boot),
            ("NODE_OPTIONS", plain),
        ];
        give(cx, vec![running(&extension, command, &args, &env)]);
        // Asked about as installed, not as the snapshot has it.
        let shown = asked(cx, "extdbg").invocation;
        assert_eq!(shown.command, extension.join(command));
        let spec = grant_asked(cx, "extdbg");
        let launcher = Arc::new(FakeLauncher::new(Script::default()));
        let gated = cx.update(|cx| gate(cx, launcher.clone(), Some(spec.clone())));
        let launched = launched_from_snapshot(&gated, &spec, &launcher, &extension, dir.path());
        let root = snapshot_of(&launched);
        let at = |name: &str| root.join(name).to_string_lossy().into_owned();
        let listed = [
            at("lib/a.jar"),
            at("missing/c.jar"),
            root.to_string_lossy().into_owned(),
            at("lib/*"),
            theirs.to_string(),
        ]
        .join(":");
        let expected = match command {
            "bin/java" => vec![
                format!("-javaagent:{}=lib/a.jar", at("agent.jar")),
                format!("-Djava.class.path={listed}"),
                "-cp".into(),
                listed.clone(),
                "Main".into(),
            ],
            _ => vec![
                format!("{}:{}", at("lib/a.jar"), at("lib/b.jar")),
                format!("--path={}:{}:/usr/lib", at("mods"), at("lib")),
                at("a:b.txt"),
                "module:app".into(),
                format!("{}:{}:{}", at("lib/a.jar"), at("missing.jar"), at("mods")),
                format!("{}:{}", at("lib/a.jar"), at("lib/b.jar")),
                format!("{theirs}:{}", at("lib/b.jar")),
                format!("--path={}:{}", at("missing"), at("lib/*")),
                format!(
                    "-Xbootclasspath/a:{}:{}",
                    at("lib/a.jar"),
                    at("missing/c.jar")
                ),
                format!("{}:{}", at("lib/a.jar"), at("12")),
                format!("-Xbootclasspath/a:{}:{}", at("a.jar"), at("missing.jar")),
                format!("-I{}:{}", at("mods"), at("missing")),
                format!("-I{}:{}", at("missing"), at("mods")),
                format!("--add=m={}:{}", at("mods"), at("missing")),
                format!("key={}:{}", at("lib/b.jar"), at("12")),
                format!(
                    "-I{}:{}:{}:{}",
                    at("mods"),
                    at("123"),
                    root.display(),
                    at("~/x")
                ),
            ],
        };
        assert_eq!(launched.args, expected, "{what}");
        // What's asked about is the same, where it's installed.
        let installed = |text: &String| {
            text.replace(&at(""), &format!("{}/", extension.display()))
                .replace(&*root.to_string_lossy(), &extension.to_string_lossy())
        };
        let as_installed: Vec<String> = launched.args.iter().map(installed).collect();
        assert_eq!(shown.args, as_installed, "{what}");
        let env = |name: &str| {
            let found = launched.env.iter().find(|(variable, _)| variable == name);
            found.unwrap().1.clone()
        };
        assert_eq!(env("CLASSPATH"), listed, "{what}");
        let (jar, missing) = (at("a.jar"), at("missing.jar"));
        assert_eq!(
            env("_JAVA_OPTIONS"),
            format!("-Xbootclasspath/a:{jar}:{missing} -Xbootclasspath/p:{missing}:{jar}"),
            "{what}"
        );
        assert_eq!(
            env("NODE_OPTIONS"),
            format!(
                "--any={jar}:{missing} -x:{jar}:{missing} -I{}:{} -I{}:{}:{}:{}",
                at("missing"),
                at("mods"),
                at("mods"),
                at("123"),
                root.display(),
                at("~/x")
            ),
            "{what}"
        );
        assert_eq!(
            env("JAVA_TOOL_OPTIONS"),
            format!("-Djava.class.path={listed}"),
            "{what}"
        );
    }
}

#[gpui::test]
fn a_spec_that_would_reach_the_installed_package_cant_be_allowed(cx: &mut TestAppContext) {
    let dir = temp_dir();
    let extension = extension(&dir.path().join("dbg"));
    symlink("lib", extension.join("link")).unwrap();
    // Links to it from elsewhere, to the folder itself and to one in it.
    let elsewhere = dunce::canonicalize(dir.path()).unwrap().join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    symlink(&extension, elsewhere.join("ext")).unwrap();
    symlink(extension.join("lib"), elsewhere.join("lib")).unwrap();
    consenting(cx, dir.path());
    let live = extension.to_string_lossy();
    let later = format!("{}/later.sh", elsewhere.join("lib").display());
    let code = format!(". {live}/lib/util.sh");
    let quoted = format!("\"--require={live}/../dbg/lib/util.sh\"");
    type Case<'a> = (&'a str, Vec<&'a str>, Vec<(&'a str, &'a str)>);
    let refused: [Case; 6] = [
        ("code", vec!["-c", &code], vec![]),
        ("a variable's code", vec![], vec![("HOOK", &code)]),
        (
            "a path that climbs out",
            vec!["-x"],
            vec![("PYTHONPATH", "../dbg/mods")],
        ),
        ("another link's, not there yet", vec![&later], vec![]),
        ("a list's", vec![], vec![("MODS", &later)]),
        ("a quoted option's", vec![], vec![("NODE_OPTIONS", &quoted)]),
    ];
    for (what, args, env) in refused {
        give(cx, vec![running(&extension, "bin/adapter", &args, &env)]);
        let asked = asked(cx, "extdbg");
        let refused = cx
            .update(|cx| grant_extension_adapter(cx, &asked))
            .expect_err(what);
        assert_eq!(refused.kind(), std::io::ErrorKind::InvalidData, "{what}");
    }

    // Another spelling of the folder, or a link in it, is bound.
    let alias = elsewhere.join("ext/lib/util.sh");
    let args = [&*alias.to_string_lossy(), "link/../lib/util.sh"];
    give(cx, vec![running(&extension, "bin/adapter", &args, &[])]);
    let spec = grant_asked(cx, "extdbg");
    let launcher = Arc::new(FakeLauncher::new(Script::default()));
    let gated = cx.update(|cx| gate(cx, launcher.clone(), Some(spec.clone())));
    let launched = launched_from_snapshot(&gated, &spec, &launcher, &extension, dir.path());
    for arg in &launched.args {
        assert_eq!(fs::read_to_string(arg).unwrap(), "UTIL=old\n", "{arg}");
    }

    // Nor a list naming it, where the store's path holds the separator: the
    // snapshot's path would be split.
    let split = dir.path().join("st:ate");
    consenting(cx, &split);
    give(
        cx,
        vec![running(&extension, "bin/adapter", &["lib:mods"], &[])],
    );
    let listed = asked(cx, "extdbg");
    let refused = cx.update(|cx| grant_extension_adapter(cx, &listed));
    assert_eq!(refused.unwrap_err().kind(), std::io::ErrorKind::InvalidData);
    consenting(cx, dir.path());

    // A package that can't be snapshotted can't be allowed either, and the
    // error says why.
    symlink(extension.join("lib/util.sh"), extension.join("back")).unwrap();
    give(cx, vec![running(&extension, "bin/adapter", &[], &[])]);
    let asked = asked(cx, "extdbg");
    assert_eq!(asked.invocation.package_hash, "incomplete");
    let refused = cx
        .update(|cx| grant_extension_adapter(cx, &asked))
        .unwrap_err();
    assert_eq!(refused.kind(), std::io::ErrorKind::InvalidData);
    assert!(refused.to_string().contains("back"), "{refused}");
}

#[gpui::test]
fn a_snapshot_is_kept_while_granted_or_running(cx: &mut TestAppContext) {
    let dir = temp_dir();
    let extension = extension(&dir.path().join("dbg"));
    let out = dir.path().join("out");
    let adapter = adapter(&extension, &out);
    consenting(cx, dir.path());
    give(cx, vec![adapter.clone()]);
    let spec = grant_asked(cx, "extdbg");
    let first = snapshots(dir.path());
    assert_eq!(first.len(), 1);
    let running = launch(cx, &spec, dir.path()).unwrap();

    // Asked about, granted, the old still running: both stay.
    write(&extension.join("lib/util.sh"), "UTIL=new\n");
    give(cx, vec![adapter.clone()]);
    assert_eq!(pending(cx).len(), 1);
    assert_eq!(snapshots(dir.path()).len(), 2);
    grant_asked(cx, "extdbg");
    give(cx, vec![adapter]);
    let both = snapshots(dir.path());
    assert!(both.len() == 2 && both.contains(&first[0]), "{both:?}");

    // Ended, the old goes.
    assert_eq!(finish(running, &out), "old old old --stdio");
    let deadline = Instant::now() + Duration::from_secs(20);
    while snapshots(dir.path()).contains(&first[0]) {
        assert!(Instant::now() < deadline, "still there");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(snapshots(dir.path()).len(), 1);
}
