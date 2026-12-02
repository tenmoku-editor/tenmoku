//! A granted server runs by the spelling its package gives each in-package
//! path, not by the canonical target of a symlink.

use std::{fs, os::unix::fs::symlink, path::Path, process::Command, sync::Arc};

use fe_lsp::ServerSpec;
use gpui::TestAppContext;

use super::{Recorder, extension, grant, launch, server};
use crate::lsp_consent::ConsentGate;

/// Runs what `recorder` was last handed, returning its standard output.
fn run(recorder: &Recorder) -> String {
    let spec = recorder
        .0
        .lock()
        .unwrap()
        .last()
        .cloned()
        .expect("launched");
    let out = Command::new(&spec.command)
        .args(&spec.args)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn sh_server(extension: &Path, args: &[&str]) -> crate::ExtensionServer {
    let mut sh = server(extension);
    sh.spec = ServerSpec {
        args: args.iter().map(|arg| (*arg).to_owned()).collect(),
        languages: vec!["zig".into()],
        ..ServerSpec::new("zls", "/bin/sh")
    };
    sh
}

#[gpui::test]
fn a_symlinked_entrypoint_finds_what_is_beside_its_own_path(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let extension = extension(dir.path());
    fs::create_dir_all(extension.join("scripts")).unwrap();
    fs::create_dir_all(extension.join("lib")).unwrap();
    fs::write(extension.join("lib/res.txt"), "found\n").unwrap();
    fs::write(
        extension.join("scripts/main.sh"),
        "cat \"$(dirname \"$0\")/lib/res.txt\"\n",
    )
    .unwrap();
    symlink("scripts/main.sh", extension.join("server.sh")).unwrap();
    let sh = sh_server(&extension, &["server.sh"]);
    grant(cx, &sh);
    let recorder = Arc::new(Recorder::default());
    let gate = cx.update(|cx| ConsentGate::new(cx, recorder.clone()));
    assert!(launch(&gate, &recorder, &sh.spec).is_some());
    assert_eq!(run(&recorder), "found\n");
}

#[gpui::test]
fn a_symlinked_argument_is_bound_by_its_own_spelling(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let extension = extension(dir.path());
    fs::create_dir_all(extension.join("sub")).unwrap();
    fs::write(extension.join("sub/real.txt"), "x\n").unwrap();
    symlink("sub/real.txt", extension.join("data.txt")).unwrap();
    fs::write(
        extension.join("main.sh"),
        "basename \"$1\"; basename \"${2#--cfg=}\"\n",
    )
    .unwrap();
    let sh = sh_server(&extension, &["main.sh", "data.txt", "--cfg=data.txt"]);
    grant(cx, &sh);
    let recorder = Arc::new(Recorder::default());
    let gate = cx.update(|cx| ConsentGate::new(cx, recorder.clone()));
    assert!(launch(&gate, &recorder, &sh.spec).is_some());
    assert_eq!(run(&recorder), "data.txt\ndata.txt\n");
}

#[gpui::test]
fn an_entrypoint_named_through_an_alias_of_the_package_keeps_its_spelling(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let extension = extension(dir.path());
    fs::create_dir_all(extension.join("scripts")).unwrap();
    fs::create_dir_all(extension.join("lib")).unwrap();
    fs::write(extension.join("lib/res.txt"), "found\n").unwrap();
    fs::write(
        extension.join("scripts/main.sh"),
        "cat \"$(dirname \"$0\")/lib/res.txt\"\n",
    )
    .unwrap();
    symlink("scripts/main.sh", extension.join("server.sh")).unwrap();
    let alias = dir.path().join("alias");
    symlink(&extension, &alias).unwrap();
    let entry = alias.join("server.sh").to_string_lossy().into_owned();
    let sh = sh_server(&extension, &[&entry]);
    grant(cx, &sh);
    let recorder = Arc::new(Recorder::default());
    let gate = cx.update(|cx| ConsentGate::new(cx, recorder.clone()));
    assert!(launch(&gate, &recorder, &sh.spec).is_some());
    assert_eq!(run(&recorder), "found\n");
}

#[gpui::test]
fn dot_dot_after_a_symlink_names_what_the_symlink_leads_to(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let extension = extension(dir.path());
    fs::create_dir_all(extension.join("nested/deep")).unwrap();
    fs::write(extension.join("nested/server.sh"), "echo nested\n").unwrap();
    fs::write(extension.join("server.sh"), "echo top\n").unwrap();
    symlink("nested/deep", extension.join("link")).unwrap();
    let sh = sh_server(&extension, &["link/../server.sh"]);
    grant(cx, &sh);
    let recorder = Arc::new(Recorder::default());
    let gate = cx.update(|cx| ConsentGate::new(cx, recorder.clone()));
    assert!(launch(&gate, &recorder, &sh.spec).is_some());
    assert_eq!(run(&recorder), "nested\n");
}

#[gpui::test]
fn dot_dot_after_a_missing_name_is_not_collapsed(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let extension = extension(dir.path());
    fs::write(extension.join("server.sh"), "echo top\n").unwrap();
    let sh = sh_server(&extension, &["missing/../server.sh"]);
    grant(cx, &sh);
    let recorder = Arc::new(Recorder::default());
    let gate = cx.update(|cx| ConsentGate::new(cx, recorder.clone()));
    let _ = launch(&gate, &recorder, &sh.spec);
    let hashed = &super::pending(cx);
    assert!(hashed.is_empty(), "{hashed:?}");
    let spec = recorder.0.lock().unwrap().last().cloned();
    if spec.is_some() {
        assert_ne!(run(&recorder), "top\n");
    }
}

#[gpui::test]
fn directory_arguments_and_late_dot_dot_paths_stay_in_the_snapshot(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let extension = extension(dir.path());
    fs::create_dir_all(extension.join("real")).unwrap();
    symlink("real", extension.join("dirlink")).unwrap();
    let alias = dir.path().join("alias");
    symlink(&extension, &alias).unwrap();
    fs::write(extension.join("server.sh"), "echo \"$1 $2 $3\"\n").unwrap();
    let aliased = alias.join("dirlink").to_string_lossy().into_owned();
    let sh = sh_server(
        &extension,
        &["server.sh", "dirlink", &aliased, "missing/../server.sh"],
    );
    grant(cx, &sh);
    // Becomes traversable after the grant.
    fs::create_dir_all(extension.join("missing")).unwrap();
    let recorder = Arc::new(Recorder::default());
    let gate = cx.update(|cx| ConsentGate::new(cx, recorder.clone()));
    assert!(launch(&gate, &recorder, &sh.spec).is_some());
    let spec = recorder.0.lock().unwrap().last().cloned().unwrap();
    let live = extension.to_string_lossy().into_owned();
    let alias = alias.to_string_lossy().into_owned();
    for arg in &spec.args {
        assert!(!arg.starts_with(&live) && !arg.starts_with(&alias), "{arg}");
    }
    assert!(spec.args[1].ends_with("/dirlink"), "{:?}", spec.args);
    assert!(spec.args[2].ends_with("/dirlink"), "{:?}", spec.args);
    assert!(
        spec.args[3].ends_with("missing/../server.sh"),
        "{:?}",
        spec.args
    );
}

#[gpui::test]
fn a_dot_dot_path_made_traversable_after_the_snapshot_is_still_bound(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let extension = extension(dir.path());
    fs::write(extension.join("server.sh"), "echo granted\n").unwrap();
    let sh = sh_server(
        &extension,
        &["missing/../server.sh", "--cfg=missing/../server.sh"],
    );
    grant(cx, &sh);
    fs::create_dir_all(extension.join("missing")).unwrap();
    fs::write(extension.join("server.sh"), "echo live\n").unwrap();
    let recorder = Arc::new(Recorder::default());
    let gate = cx.update(|cx| ConsentGate::new(cx, recorder.clone()));
    assert!(launch(&gate, &recorder, &sh.spec).is_some());
    let spec = recorder.0.lock().unwrap().last().cloned().unwrap();
    let value = spec.args[1].strip_prefix("--cfg=").expect("still a flag");
    for path in [spec.args[0].as_str(), value] {
        assert!(Path::new(path).is_absolute(), "{:?}", spec.args);
        assert!(!Path::new(path).starts_with(&extension), "{:?}", spec.args);
        assert!(path.ends_with("missing/../server.sh"), "{:?}", spec.args);
    }
    // Run where a relative path would reach the live package.
    let out = Command::new(&spec.command)
        .args(&spec.args)
        .current_dir(&extension)
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout), "");
}

#[gpui::test]
fn root_arguments_and_flag_values_are_bound_to_the_snapshot_root(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let extension = extension(dir.path());
    fs::create_dir_all(extension.join("sub")).unwrap();
    fs::write(extension.join("server.sh"), "echo\n").unwrap();
    // Another spelling of the package's directory.
    let alias = dir.path().join("alias");
    symlink(&extension, &alias).unwrap();
    let absolute = extension.to_str().unwrap();
    let roots = [
        ".",
        "./",
        "sub/..",
        absolute,
        &format!("{absolute}/sub/.."),
        alias.to_str().unwrap(),
    ];
    let mut args = vec!["server.sh".to_owned()];
    for root in roots {
        args.push(root.to_owned());
        args.push(format!("--root={root}"));
    }
    let sh = sh_server(
        &extension,
        &args.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    grant(cx, &sh);
    let recorder = Arc::new(Recorder::default());
    let gate = cx.update(|cx| ConsentGate::new(cx, recorder.clone()));
    assert!(launch(&gate, &recorder, &sh.spec).is_some());
    let spec = recorder.0.lock().unwrap().last().cloned().unwrap();
    // The snapshot's root, where the entrypoint was bound.
    let snapshot = Path::new(&spec.args[0]).parent().expect("a path");
    assert!(
        snapshot.is_absolute() && snapshot != extension,
        "{:?}",
        spec.args
    );
    for pair in spec.args[1..].chunks(2) {
        assert_eq!(Path::new(&pair[0]), snapshot, "{:?}", spec.args);
        let value = pair[1].strip_prefix("--root=").expect("still a flag");
        assert_eq!(Path::new(value), snapshot, "{:?}", spec.args);
    }
}

#[gpui::test]
fn dash_values_and_missing_dot_dot_roots_are_bound_in_the_snapshot(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let extension = extension(dir.path());
    fs::write(extension.join("server.sh"), "echo\n").unwrap();
    let sh = sh_server(
        &extension,
        &[
            "server.sh",
            "--cfg=-missing/../server.sh",
            "missing/..",
            "--root=missing/..",
            "--stdio",
        ],
    );
    grant(cx, &sh);
    fs::create_dir_all(extension.join("missing")).unwrap();
    fs::create_dir_all(extension.join("-missing")).unwrap();
    let recorder = Arc::new(Recorder::default());
    let gate = cx.update(|cx| ConsentGate::new(cx, recorder.clone()));
    assert!(launch(&gate, &recorder, &sh.spec).is_some());
    let spec = recorder.0.lock().unwrap().last().cloned().unwrap();
    let snapshot = Path::new(&spec.args[0]).parent().expect("a path");
    let value = |arg: usize, flag: &str| {
        let value = spec.args[arg].strip_prefix(flag).expect("still a flag");
        Path::new(value).to_owned()
    };
    let expected = [
        (value(1, "--cfg="), "-missing/../server.sh"),
        (Path::new(&spec.args[2]).to_owned(), "missing/.."),
        (value(3, "--root="), "missing/.."),
    ];
    for (bound, spelled) in expected {
        assert_eq!(bound, snapshot.join(spelled), "{:?}", spec.args);
    }
    // A flag that names nothing is left as it is.
    assert_eq!(spec.args[4], "--stdio");
}

#[gpui::test]
fn a_link_elsewhere_into_the_package_is_bound_to_what_it_leads_to(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let extension = extension(dir.path());
    fs::create_dir_all(extension.join("scripts")).unwrap();
    fs::write(extension.join("scripts/main.sh"), "echo granted\n").unwrap();
    // Not an alias of the package's directory: a link to a file in it.
    let outside = dir.path().join("entry.sh");
    symlink(extension.join("scripts/main.sh"), &outside).unwrap();
    let sh = sh_server(&extension, &[outside.to_str().unwrap()]);
    grant(cx, &sh);
    fs::write(extension.join("scripts/main.sh"), "echo live\n").unwrap();
    let recorder = Arc::new(Recorder::default());
    let gate = cx.update(|cx| ConsentGate::new(cx, recorder.clone()));
    assert!(launch(&gate, &recorder, &sh.spec).is_some());
    assert_eq!(run(&recorder), "granted\n");
}

#[gpui::test]
fn dot_dot_after_links_that_leave_the_snapshot_refuses_the_launch(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let extension = extension(dir.path());
    fs::create_dir_all(extension.join("sub")).unwrap();
    fs::write(extension.join("server.sh"), "echo\n").unwrap();
    // `link` leads to the package's own directory, so `..` after it (or two)
    // climbs out of the snapshot.
    symlink(".", extension.join("link")).unwrap();
    symlink("sub", extension.join("into")).unwrap();
    let launches = |cx: &mut TestAppContext, args: &[&str]| {
        let sh = sh_server(&extension, args);
        grant(cx, &sh);
        let recorder = Arc::new(Recorder::default());
        let gate = cx.update(|cx| ConsentGate::new(cx, recorder.clone()));
        launch(&gate, &recorder, &sh.spec)
    };
    for escaping in [
        "link/link/../../outside",
        "link/../outside",
        "--cfg=link/link/../../outside",
    ] {
        assert_eq!(launches(cx, &["server.sh", escaping]), None, "{escaping}");
    }
    // A `..` after a link that stays inside is still bound.
    let inside = launches(cx, &["server.sh", "into/../missing.sh"]);
    assert!(inside.is_some());
}

#[gpui::test]
fn a_dash_link_followed_by_dot_dot_cannot_bind_outside_the_snapshot(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let extension = extension(dir.path());
    fs::write(extension.join("server.sh"), "echo\n").unwrap();
    symlink(".", extension.join("-link")).unwrap();
    let recorder = Arc::new(Recorder::default());
    let gate = cx.update(|cx| ConsentGate::new(cx, recorder.clone()));
    let first = sh_server(&extension, &["server.sh"]);
    grant(cx, &first);
    assert!(launch(&gate, &recorder, &first.spec).is_some());
    let spec = recorder.0.lock().unwrap().last().cloned().unwrap();
    let snapshot = Path::new(&spec.args[0])
        .parent()
        .expect("a path")
        .to_owned();
    // Made after the grant, beside the snapshot: `-link/..` is its parent.
    fs::write(snapshot.parent().unwrap().join("outside"), "x\n").unwrap();
    let dash = sh_server(&extension, &["server.sh", "-link/../outside"]);
    grant(cx, &dash);
    assert_eq!(launch(&gate, &recorder, &dash.spec), None);
}
