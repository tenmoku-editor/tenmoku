//! The consents on what a project's servers run beside their command: its
//! Python environment, and the workspace files, through a workbench on the
//! LSP tests' fakes and its native prompt.

use std::{
    fs,
    path::{Path, PathBuf},
};

use fe_lsp::ServerSpec;
use gpui::TestAppContext;

use super::{PendingProjectConsent, Subject, pending_project_consents, run_files::run_files};
use crate::{CONSENT_FILE, lsp_consent::RunFiles, set_extension_consent_file, tests::lsp::Lsp};

/// Writes `root`'s file `name`.
fn write(root: &Path, name: &str, text: &str) {
    let path = root.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// `name` under `root` as production spells it: one native separator
/// throughout, where `root.join("a/b")` is mixed on Windows.
fn native(root: &Path, name: &str) -> PathBuf {
    name.split('/')
        .fold(root.to_owned(), |path, part| path.join(part))
}

fn write_project(s: &Lsp, text: &str) {
    write(&s.root, ".tenmoku/settings.toml", text);
}

fn project_changed(s: &mut Lsp) {
    s.workbench.read_with(&s.cx, |w, _| w.lsp_project_changed());
    s.draw();
}

fn pending(s: &mut Lsp) -> Vec<PendingProjectConsent> {
    s.cx.update(|_, cx| pending_project_consents(cx))
}

/// The environment `s`'s manager was last handed, and whether pyright's on.
fn handed(s: &Lsp) -> (Option<String>, bool) {
    let lsp = s.workbench.read_with(&s.cx, |w, _| w.lsp_handed()).unwrap();
    let on = lsp
        .servers
        .get("pyright")
        .is_none_or(|server| server.enabled);
    (lsp.python_environment, on)
}

fn environment(name: &str) -> String {
    format!("[lsp]\npython_environment = \"{name}\"\n")
}

/// A workbench trusted with `project`, its window active so it asks, its
/// consents kept in `consent` if given.
fn trusted(cx: &mut TestAppContext, project: &str, consent: Option<&Path>) -> Lsp {
    let mut s = Lsp::untrusted(cx);
    s.cx.update(|window, cx| {
        window.activate_window();
        if let Some(consent) = consent {
            set_extension_consent_file(cx, consent.to_owned());
        }
    });
    write_project(&s, project);
    s.set_trust(true);
    s
}

#[gpui::test]
fn a_changed_environment_keeps_the_granted_one_until_allowed(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let consent = state.path().join(CONSENT_FILE);
    let mut s = trusted(cx, &environment("old-env"), Some(&consent));
    assert_eq!(handed(&s), (Some("old-env".into()), true));

    write_project(&s, &environment("new-env"));
    project_changed(&mut s);
    s.until("a prompt", |s| s.cx.has_pending_prompt());
    assert_eq!(handed(&s), (Some("old-env".into()), true));
    let (_, detail) = s.cx.pending_prompt().unwrap();
    let before = detail.find("Python environment: old-env").expect(&detail);
    let now = detail.find("Python environment: new-env").expect(&detail);
    assert!(before < now, "{detail}");
    s.cx.simulate_prompt_answer("Allow");
    s.until("the new one handed", |s| {
        handed(s) == (Some("new-env".into()), true)
    });
    assert_eq!(pending(&mut s), []);

    // A later session reads it from the record.
    let root = s.root.clone();
    s.cx.update(|_, cx| set_extension_consent_file(cx, consent.clone()));
    let mut t = s.another_rooted(&root);
    t.draw();
    assert_eq!(handed(&t), (Some("new-env".into()), true));
    assert_eq!(pending(&mut t), []);
}

#[gpui::test]
fn a_declined_environment_keeps_python_off_until_it_changes(cx: &mut TestAppContext) {
    let mut s = trusted(cx, "", None);
    write_project(&s, &environment("planted"));
    project_changed(&mut s);
    s.until("a prompt", |s| s.cx.has_pending_prompt());
    s.cx.simulate_prompt_answer("Don't Allow");
    s.draw();
    project_changed(&mut s);
    assert!(!s.cx.has_pending_prompt());
    assert_eq!(handed(&s), (None, false));
    s.open("tool.py");
    assert_eq!(s.python.launches(), 0);
    assert!(pending(&mut s)[0].declined);

    // Gone from the file: the user's again, and Python's server back.
    write_project(&s, "");
    project_changed(&mut s);
    s.until("a launch", |s| s.python.launches() == 1);
    assert_eq!(pending(&mut s), []);
}

#[gpui::test]
fn a_file_changed_before_the_first_launch_is_refused_and_asked_about(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let consent = state.path().join(CONSENT_FILE);
    let mut s = Lsp::untrusted(cx);
    s.cx.update(|window, cx| {
        window.activate_window();
        set_extension_consent_file(cx, consent.clone());
    });
    write(&s.root, "tools/ls", "one\n");
    write_project(
        &s,
        "[lsp.servers.rust-analyzer]\ncommand = \"./tools/ls\"\n",
    );
    s.set_trust(true);
    // No settings read in between: only the launch can see it.
    write(&s.root, "tools/ls", "two\n");
    s.open("src/main.rs");
    s.until("a prompt", |s| s.cx.has_pending_prompt());
    assert_eq!(s.fake.launches(), 0);
    let waiting = pending(&mut s);
    let Subject::Files { changed, .. } = &waiting[0].subject else {
        panic!("{waiting:?}");
    };
    let file = native(&s.root, "tools/ls");
    assert_eq!(changed, &[file.to_string_lossy().into_owned()]);
    s.cx.simulate_prompt_answer("Don't Allow");
    s.draw();
    project_changed(&mut s);
    assert!(!s.cx.has_pending_prompt());
    assert!(pending(&mut s)[0].declined);
    assert_eq!(s.fake.launches(), 0);

    // Changed again: asked again, and allowed, it starts, then and later.
    write(&s.root, "tools/ls", "three\n");
    project_changed(&mut s);
    s.until("a prompt", |s| s.cx.has_pending_prompt());
    s.cx.simulate_prompt_answer("Allow");
    s.until("a launch", |s| s.fake.launches() == 1);
    let root = s.root.clone();
    s.cx.update(|_, cx| set_extension_consent_file(cx, consent.clone()));
    let mut t = s.another_rooted(&root);
    t.open("src/lib.rs");
    t.fake.wait_initialized_at(2);
    assert_eq!(pending(&mut t), []);
}

#[gpui::test]
fn a_program_in_the_consented_environment_asks_once_changed(cx: &mut TestAppContext) {
    let mut s = Lsp::untrusted(cx);
    s.cx.update(|window, _| window.activate_window());
    let bin = if cfg!(windows) { "Scripts" } else { "bin" };
    let python = if cfg!(windows) {
        "python.exe"
    } else {
        "python"
    };
    let program = format!(
        "env/{bin}/pyright-langserver{}",
        std::env::consts::EXE_SUFFIX
    );
    write(&s.root, &format!("env/{bin}/{python}"), "");
    write(&s.root, &program, "one\n");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = fs::Permissions::from_mode(0o755);
        fs::set_permissions(s.root.join(&program), mode).unwrap();
    }
    write_project(&s, &environment("env"));
    s.set_trust(true);
    assert_eq!(pending(&mut s), []);

    write(&s.root, &program, "planted\n");
    s.open("tool.py");
    s.until("a prompt", |s| s.cx.has_pending_prompt());
    assert_eq!(s.python.launches(), 0);
    let (_, detail) = s.cx.pending_prompt().unwrap();
    assert!(detail.contains("pyright-langserver"), "{detail}");
    s.cx.simulate_prompt_answer("Allow");
    s.until("a launch", |s| s.python.launches() == 1);
}

/// A record from before files were kept holds none: its server asks once.
#[gpui::test]
fn a_record_without_files_asks_for_what_runs(cx: &mut TestAppContext) {
    let state = tempfile::tempdir().unwrap();
    let consent = state.path().join(CONSENT_FILE);
    let mut s = Lsp::untrusted(cx);
    s.cx.update(|window, _| window.activate_window());
    write(&s.root, "tools/ls", "one\n");
    write_project(
        &s,
        "[lsp.servers.rust-analyzer]\ncommand = \"./tools/ls\"\n",
    );
    let file = fe_config::project_settings_path(&s.root);
    let old = format!(
        "[[project]]\nfile = '{}'\n[[project.server]]\nname = \"rust-analyzer\"\n\
         decision = \"granted\"\n[project.server.invocation]\ncommand = \"./tools/ls\"\n",
        file.display()
    );
    fs::write(&consent, old).unwrap();
    s.cx.update(|_, cx| set_extension_consent_file(cx, consent.clone()));
    s.set_trust(true);
    s.until("a prompt", |s| s.cx.has_pending_prompt());
    assert!(matches!(pending(&mut s)[0].subject, Subject::Files { .. }));
}

/// What `spec` runs at `root`, the workspace, with nothing decided on yet.
fn run(spec: &ServerSpec, root: &Path) -> RunFiles {
    tracking(spec, root, &RunFiles::new())
}

/// As [`run`], `decided`'s files decided on.
fn tracking(spec: &ServerSpec, root: &Path, decided: &RunFiles) -> RunFiles {
    let tracked = decided.keys().cloned().collect();
    run_files(spec, root, &[root.to_owned()], &tracked)
}

/// The files `command` with `args` runs at a root holding `files`, each
/// named relative to it, `/` separated.
fn found(files: &[&str], command: &str, args: &[&str], env: &[(&str, &str)]) -> Vec<String> {
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    for file in files {
        write(&root, file, "text\n");
    }
    let spec = ServerSpec {
        args: args.iter().map(|&arg| arg.into()).collect(),
        env: env
            .iter()
            .map(|&(name, value)| (name.into(), value.into()))
            .collect(),
        ..ServerSpec::new("server", command)
    };
    run(&spec, &root)
        .keys()
        .map(|path| {
            let path = PathBuf::from(path);
            let path = path.strip_prefix(&root).unwrap().to_string_lossy();
            path.replace('\\', "/")
        })
        .collect()
}

#[test]
fn the_files_run_are_the_program_and_the_scripts() {
    let none: [&str; 0] = [];
    // A relative program, and a script by its extension; not the data.
    assert_eq!(
        found(
            &["tools/ls", "x.toml", "plugin.js"],
            "./tools/ls",
            &["--config", "x.toml", "--plugin=plugin.js", "--stdio"],
            &[],
        ),
        ["plugin.js", "tools/ls"]
    );
    // An interpreter's operand, whatever it looks like; not a later one.
    assert_eq!(
        found(&["serve", "log.txt"], "sh", &["serve", "log.txt"], &[]),
        ["serve"]
    );
    // As Node resolves it, a module it loads first too.
    assert_eq!(
        found(
            &["pre.js", "server.js"],
            "node",
            &["-r", "./pre", "server"],
            &[]
        ),
        ["pre.js", "server.js"]
    );
    // A directory's entry points.
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    write(&root, "app/package.json", "{\"main\": \"lib/main.js\"}");
    write(&root, "app/lib/main.js", "");
    let spec = ServerSpec {
        args: vec!["app".into()],
        ..ServerSpec::new("server", "node")
    };
    let files = run(&spec, &root);
    assert_eq!(files.len(), 2, "{files:?}");
    // Nothing outside the roots.
    let outside = ServerSpec {
        args: vec![root.join("app/lib/main.js").to_string_lossy().into_owned()],
        ..ServerSpec::new("server", "node")
    };
    let elsewhere = tempfile::tempdir().unwrap();
    let elsewhere = dunce::canonicalize(elsewhere.path()).unwrap();
    assert!(run(&outside, &elsewhere).is_empty());
    assert_eq!(found(&[], "node", &["gone.js"], &[]), none);
}

#[test]
fn a_python_module_s_files_are_the_package_or_module() {
    assert_eq!(
        found(
            &["pkg/__init__.py", "other.py"],
            "python3",
            &["-m", "pkg.cli"],
            &[]
        ),
        ["pkg"]
    );
    assert_eq!(
        found(&["mod.py"], "env", &["python3", "-m", "mod"], &[]),
        ["mod.py"]
    );
    assert_eq!(
        found(
            &["tools/mod.py"],
            "python3",
            &["-Immod"],
            &[("PYTHONPATH", "tools")]
        ),
        ["tools/mod.py"]
    );
}

#[test]
fn a_python_server_s_environment_interpreter_is_run_too() {
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    let (bin, python) = if cfg!(windows) {
        ("Scripts", "python.exe")
    } else {
        ("bin", "python")
    };
    let python = format!("env/{bin}/{python}");
    write(&root, &python, "one\n");
    let spec = ServerSpec {
        languages: vec!["python".into()],
        python_environment: Some("env".into()),
        ..ServerSpec::new("server", "no-such-server")
    };
    let read = || run(&spec, &root);
    let first = read();
    assert!(
        first.contains_key(&*native(&root, &python).to_string_lossy()),
        "{first:?}"
    );
    write(&root, &python, "two\n");
    assert_ne!(read(), first);
}

#[test]
fn a_package_s_content_leaves_out_what_python_compiles() {
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    write(&root, "pkg/__main__.py", "one\n");
    let spec = ServerSpec {
        args: vec!["-m".into(), "pkg".into()],
        ..ServerSpec::new("server", "python3")
    };
    let read = || run(&spec, &root);
    let first = read();
    write(&root, "pkg/__pycache__/__main__.pyc", "compiled");
    assert_eq!(read(), first);
    write(&root, "pkg/helper.py", "two\n");
    assert_ne!(read(), first);
}

#[cfg(unix)]
#[test]
fn a_link_under_the_root_pointed_elsewhere_is_a_change() {
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    let outside = tempfile::tempdir().unwrap();
    for name in ["a", "b"] {
        write(outside.path(), name, "same\n");
    }
    let link = root.join("ls");
    std::os::unix::fs::symlink(outside.path().join("a"), &link).unwrap();
    let spec = ServerSpec::new("server", "./ls");
    let read = || run(&spec, &root);
    let first = read();
    assert_eq!(first.len(), 1);
    fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(outside.path().join("b"), &link).unwrap();
    assert_ne!(read(), first);
}

#[test]
fn an_operand_after_a_flag_s_value_is_run_too() {
    assert_eq!(
        found(
            &["hook.js", "server"],
            "node",
            &["-r", "./hook.js", "server"],
            &[]
        ),
        ["hook.js", "server"]
    );
    // What a flag loads, however it's given and however many.
    assert_eq!(
        found(
            &["one", "two", "three", "server"],
            "node",
            &[
                "-r",
                "./one",
                "--require",
                "./two",
                "--import=./three",
                "server"
            ],
            &[]
        ),
        ["one", "server", "three", "two"]
    );
    // Not what follows the operand's own flags.
    assert_eq!(
        found(
            &["server", "log.txt"],
            "node",
            &["server", "--log", "log.txt"],
            &[]
        ),
        ["server"]
    );
    assert_eq!(
        found(
            &["server", "log.txt"],
            "node",
            &["--trace", "server", "--log", "log.txt"],
            &[]
        ),
        ["server"]
    );
}

/// A script decided on is still read once nothing marks it as one, and one
/// that's gone is a change too.
#[test]
fn a_file_decided_on_stays_tracked() {
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    write(&root, "server", "#!/usr/bin/env python3\nprint(1)\n");
    let spec = ServerSpec {
        args: vec!["server".into()],
        ..ServerSpec::new("server", "no-such-runner")
    };
    let first = run(&spec, &root);
    assert_eq!(first.len(), 1, "{first:?}");
    let key = first.keys().next().unwrap().clone();

    write(&root, "server", "print(2)\n");
    let plain = tracking(&spec, &root, &first);
    assert!(plain.contains_key(&key), "{plain:?}");
    assert_ne!(plain, first);

    fs::remove_file(root.join("server")).unwrap();
    let gone = tracking(&spec, &root, &first);
    assert_eq!(gone.get(&key).map(String::as_str), Some("missing"));
    // Allowed gone, it's still looked for.
    write(&root, "server", "print(3)\n");
    assert_ne!(tracking(&spec, &root, &gone), gone);
}

/// A module's file decided on and gone is a change, whatever is imported
/// instead.
#[test]
fn a_module_gone_is_a_change() {
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    write(&root, "mod.py", "one\n");
    write(&root, "pkg/__init__.py", "one\n");
    for (module, gone) in [("mod", "mod.py"), ("pkg", "pkg")] {
        let spec = ServerSpec {
            args: vec!["-m".into(), module.into()],
            ..ServerSpec::new("server", "python3")
        };
        let first = run(&spec, &root);
        assert_eq!(first.len(), 1, "{first:?}");
        let path = root.join(gone);
        if path.is_dir() {
            fs::remove_dir_all(&path).unwrap();
        } else {
            fs::remove_file(&path).unwrap();
        }
        let now = tracking(&spec, &root, &first);
        let contents: Vec<&str> = now.values().map(String::as_str).collect();
        assert_eq!(contents, ["missing"], "{module}");
    }
}

/// `package.json`'s `main` naming its own folder, or two naming each
/// other's, ends.
#[test]
fn a_main_that_loops_ends() {
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    let main = |name: &str, main: &str| {
        let json = serde_json::json!({ "main": main }).to_string();
        write(&root, &format!("{name}/package.json"), &json);
    };
    main("own", &root.join("own").to_string_lossy());
    main("dot", ".");
    main("a", "../b");
    main("b", "../a");
    write(&root, "b/index.js", "one\n");
    for operand in ["own", "dot", "a"] {
        let spec = ServerSpec {
            args: vec![operand.into()],
            ..ServerSpec::new("server", "node")
        };
        let files = run(&spec, &root);
        assert!(!files.is_empty(), "{operand}");
        if operand == "a" {
            let index = root.join("a/../b").join("index.js");
            let index = index.components().collect::<PathBuf>();
            assert!(files.contains_key(&*index.to_string_lossy()), "{files:?}");
        }
    }
}

#[cfg(unix)]
mod links {
    use std::{fs, os::unix::fs::symlink};

    use fe_lsp::ServerSpec;
    use gpui::TestAppContext;

    use super::{Lsp, pending, run, write, write_project};

    #[test]
    fn a_directory_s_links_under_the_root_are_read() {
        let dir = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(dir.path()).unwrap();
        write(&root, "entry.py", "one\n");
        write(&root, "lib/helper.py", "one\n");
        fs::create_dir(root.join("pkg")).unwrap();
        symlink("../entry.py", root.join("pkg/__main__.py")).unwrap();
        symlink("../lib", root.join("pkg/lib")).unwrap();
        // Loops: to itself, to a folder above, and between two.
        symlink("self", root.join("pkg/self")).unwrap();
        symlink(".", root.join("pkg/here")).unwrap();
        symlink("../pkg", root.join("lib/back")).unwrap();
        for args in [vec!["-m", "pkg"], vec!["pkg"]] {
            let spec = ServerSpec {
                args: args.into_iter().map(Into::into).collect(),
                ..ServerSpec::new("server", "python3")
            };
            let first = run(&spec, &root);
            assert_eq!(run(&spec, &root), first);
            for changed in ["entry.py", "lib/helper.py"] {
                let before = run(&spec, &root);
                write(
                    &root,
                    changed,
                    &format!("{args:?} {changed}\n", args = spec.args),
                );
                assert_ne!(run(&spec, &root), before, "{changed}");
            }
        }
    }

    /// Trusts a workbench whose rust-analyzer runs `command` with `args`
    /// at a root `prepare` fills, then writes `text` to `changed`, with no
    /// settings read in between: the launch is refused, and stays refused
    /// once declined.
    fn refused_once_changed(
        cx: &mut TestAppContext,
        prepare: impl Fn(&std::path::Path),
        command: &str,
        args: &str,
        changed: &str,
        text: &str,
    ) {
        let mut s = Lsp::untrusted(cx);
        s.cx.update(|window, _| window.activate_window());
        prepare(&s.root);
        write_project(
            &s,
            &format!("[lsp.servers.rust-analyzer]\ncommand = \"{command}\"\nargs = {args}\n"),
        );
        s.set_trust(true);
        assert_eq!(pending(&mut s), []);
        write(&s.root, changed, text);
        s.open("src/main.rs");
        s.until("a prompt", |s| s.cx.has_pending_prompt());
        assert_eq!(s.fake.launches(), 0);
        s.cx.simulate_prompt_answer("Don't Allow");
        s.draw();
        super::project_changed(&mut s);
        s.open("src/lib.rs");
        assert!(pending(&mut s)[0].declined);
        assert_eq!(s.fake.launches(), 0);
    }

    fn linked_entry(root: &std::path::Path) {
        write(root, "entry.py", "one\n");
        fs::create_dir(root.join("pkg")).unwrap();
        symlink("../entry.py", root.join("pkg/__main__.py")).unwrap();
    }

    #[gpui::test]
    fn a_module_s_linked_entry_changed_is_refused(cx: &mut TestAppContext) {
        let args = "[\"-m\", \"pkg\"]";
        refused_once_changed(cx, linked_entry, "python3", args, "entry.py", "two\n");
    }

    #[gpui::test]
    fn a_directory_s_linked_entry_changed_is_refused(cx: &mut TestAppContext) {
        let args = "[\"pkg\"]";
        refused_once_changed(cx, linked_entry, "python3", args, "entry.py", "two\n");
    }

    /// A package whose cache folder and a package of its own both link to
    /// one folder: leaving the cache out still reads it through the other.
    fn aliased_by_a_cache(root: &std::path::Path) {
        write(root, "code/__main__.py", "one\n");
        fs::create_dir(root.join("pkg")).unwrap();
        symlink("../code", root.join("pkg/__pycache__")).unwrap();
        symlink("../code", root.join("pkg/server")).unwrap();
    }

    #[gpui::test]
    fn a_folder_a_cache_link_shares_changed_is_refused(cx: &mut TestAppContext) {
        let args = "[\"-B\", \"-m\", \"pkg.server\"]";
        let changed = "code/__main__.py";
        refused_once_changed(cx, aliased_by_a_cache, "python3", args, changed, "two\n");
    }

    #[gpui::test]
    fn a_script_losing_its_shebang_is_refused(cx: &mut TestAppContext) {
        let prepare = |root: &std::path::Path| {
            write(root, "tools/runner", "#!/bin/sh\npython3 \"$1\"\n");
            write(root, "server", "#!/usr/bin/env python3\nprint(1)\n");
        };
        refused_once_changed(
            cx,
            prepare,
            "./tools/runner",
            "[\"server\"]",
            "server",
            "print(2)\n",
        );
    }
}
