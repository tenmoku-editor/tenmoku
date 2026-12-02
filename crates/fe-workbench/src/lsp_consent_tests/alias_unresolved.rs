//! A name through an absolute alias of the package that doesn't resolve at
//! consent is still bound to the snapshot once the live package grows it, or
//! the launch is refused; the prompt never lists the recorded marker.

use std::{fs, os::unix::fs::symlink, path::Path, sync::Arc};

use fe_lsp::ServerSpec;
use gpui::TestAppContext;

use super::{Recorder, assert_from_snapshot, extension, launch, pending, server, set};
use crate::lsp_consent::ConsentGate;
use crate::{ExtensionServer, grant_extension_server};

/// A `/bin/sh` server in a package with `alias` an absolute symlink to it,
/// naming `alias/<tail>` as an argument and as a flag value, granted after
/// the prompt is inspected. Returns the package, the alias and the server.
fn granted(
    cx: &mut TestAppContext,
    dir: &Path,
    tail: &str,
) -> (std::path::PathBuf, std::path::PathBuf, ExtensionServer) {
    let extension = extension(dir);
    let alias = dir.join("alias");
    symlink(&extension, &alias).unwrap();
    let named = format!("{}/{tail}", alias.display());
    let flag = format!("--cfg={named}");
    let mut sh = server(&extension);
    sh.spec = ServerSpec {
        args: vec!["server.js".into(), named, flag],
        languages: vec!["zig".into()],
        ..ServerSpec::new("zls", "/bin/sh")
    };
    set(cx, vec![sh.clone()]);
    let asked = pending(cx).into_iter().next().expect("asked");
    let (_, detail) = crate::lsp_consent_prompt::consent_prompt_text(&asked);
    // The real script is listed as a file; the marker is not, in any form.
    let script = extension.join("server.js").display().to_string();
    assert!(detail.contains(&script), "{detail}");
    let live_name = format!("{}/{tail}", extension.display());
    assert!(!detail.contains(&live_name), "{detail}");
    for word in ["unresolved", "refused"] {
        assert!(!detail.contains(word), "{word} in {detail}");
    }
    cx.update(|cx| grant_extension_server(cx, &asked)).unwrap();
    cx.run_until_parked();
    (extension, alias, sh)
}

fn check(cx: &mut TestAppContext, tail: &str) {
    let dir = tempfile::tempdir().unwrap();
    let (extension, alias, sh) = granted(cx, dir.path(), tail);
    fs::create_dir_all(extension.join("missing")).unwrap();
    fs::write(extension.join("future-file"), "live\n").unwrap();
    let recorder = Arc::new(Recorder::default());
    let gate = cx.update(|cx| ConsentGate::new(cx, recorder.clone()));
    assert!(launch(&gate, &recorder, &sh.spec).is_some(), "{tail}");
    let spec = recorder.0.lock().unwrap().last().cloned().unwrap();
    assert_from_snapshot(&spec.args[..1], &[]);
    let root = Path::new(&spec.args[0]).parent().unwrap().to_owned();
    let value = spec.args[2]
        .strip_prefix("--cfg=")
        .unwrap_or_else(|| panic!("{:?}", spec.args));
    let (live, alias) = (extension.to_string_lossy(), alias.to_string_lossy());
    for path in [spec.args[1].as_str(), value] {
        assert!(Path::new(path).starts_with(&root), "{path} not in {root:?}");
        assert!(!path.starts_with(live.as_ref()) && !path.starts_with(alias.as_ref()));
        assert!(path.ends_with(tail), "{path}");
    }
}

/// A launch whose alias spelling leaves the package and comes back is
/// refused, not run from the live package.
fn refused(cx: &mut TestAppContext, tail: &str) {
    let dir = tempfile::tempdir().unwrap();
    let (extension, _, sh) = granted(cx, dir.path(), tail);
    fs::create_dir_all(extension.join("missing")).unwrap();
    let recorder = Arc::new(Recorder::default());
    let gate = cx.update(|cx| ConsentGate::new(cx, recorder.clone()));
    assert!(launch(&gate, &recorder, &sh.spec).is_none(), "{tail}");
}

#[gpui::test]
fn an_unresolved_dot_dot_through_an_alias_is_bound_to_the_snapshot(cx: &mut TestAppContext) {
    check(cx, "missing/../server.js");
}

#[gpui::test]
fn a_future_file_through_an_alias_is_bound_to_the_snapshot(cx: &mut TestAppContext) {
    check(cx, "future-file");
}

#[gpui::test]
fn an_unresolved_path_through_a_package_alias_launches_from_the_snapshot(cx: &mut TestAppContext) {
    check(cx, "missing/../server.js");
    check(cx, "future-file");
}

#[gpui::test]
fn an_alias_spelling_that_leaves_and_re_enters_the_package_is_refused(cx: &mut TestAppContext) {
    refused(cx, "../zig/server.js");
    refused(cx, "missing/../../zig/server.js");
    refused(cx, "../zig/future-file");
}
