//! A gate over another host's launcher, a remote window's (T533): a launch
//! an extension's grant matches is refused before it's bound to this
//! machine's snapshot of the package; any other passes; whether a command
//! is there is the host launcher's to say.

use std::{fs, io, path::Path, sync::Arc};

use fe_lsp::{LaunchCancel, ServerIo, ServerLauncher, ServerSpec};
use gpui::TestAppContext;

use super::{Recorder, extension, grant, launch, server};
use crate::lsp_consent::ConsentGate;

/// `acme.zig`'s `zls` as `/bin/sh main.sh`, its script in the package.
fn sh_server(extension: &Path) -> crate::ExtensionServer {
    fs::write(extension.join("main.sh"), "echo granted\n").unwrap();
    let mut sh = server(extension);
    sh.spec = ServerSpec {
        args: vec!["main.sh".into()],
        languages: vec!["zig".into()],
        ..ServerSpec::new("zls", "/bin/sh")
    };
    sh
}

#[gpui::test]
fn a_gate_on_a_host_refuses_a_launch_its_grant_matches(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let sh = sh_server(&extension(dir.path()));
    grant(cx, &sh);
    let recorder = Arc::new(Recorder::default());
    // Here it runs, from the snapshot.
    let here = cx.update(|cx| ConsentGate::new(cx, recorder.clone()));
    assert!(launch(&here, &recorder, &sh.spec).is_some());

    let host = Arc::new(Recorder::default());
    let there = cx.update(|cx| ConsentGate::new(cx, host.clone()).on_host());
    let refused = there
        .launch(&sh.spec, Path::new("/project"), &LaunchCancel::new())
        .err()
        .expect("refused");
    assert_eq!(refused.kind(), io::ErrorKind::PermissionDenied);
    assert!(refused.to_string().contains("zls"), "{refused}");
    // The host's launcher never heard of it, nor of a snapshot's path.
    assert!(host.0.lock().unwrap().is_empty());
}

#[gpui::test]
fn a_gate_on_a_host_passes_a_launch_no_grant_matches(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let sh = sh_server(&extension(dir.path()));
    grant(cx, &sh);
    let host = Arc::new(Recorder::default());
    let there = cx.update(|cx| ConsentGate::new(cx, host.clone()).on_host());
    // The name, with other arguments or another command: as it's given.
    let args = ServerSpec {
        args: vec!["mine.sh".into()],
        ..sh.spec.clone()
    };
    assert_eq!(launch(&there, &host, &args), Some("/bin/sh".into()));
    assert_eq!(host.0.lock().unwrap()[0].args, ["mine.sh"]);
    let command = ServerSpec::new("zls", "/usr/bin/zls");
    assert_eq!(launch(&there, &host, &command), Some("/usr/bin/zls".into()));
}

/// A launcher finding only `found`.
struct Finds(&'static str);

impl ServerLauncher for Finds {
    fn launch(&self, _: &ServerSpec, _: &Path, _: &LaunchCancel) -> io::Result<ServerIo> {
        Err(io::Error::other("not here"))
    }

    fn finds(&self, spec: &ServerSpec, _: &Path) -> bool {
        spec.command == Path::new(self.0)
    }
}

#[gpui::test]
fn a_gates_finds_is_its_launchers(cx: &mut TestAppContext) {
    // Nothing at either path here: the launcher's host has one.
    let found = "/tenmoku-remote-test-host/bin/ruff";
    for gate in [
        cx.update(|cx| ConsentGate::new(cx, Arc::new(Finds(found)))),
        cx.update(|cx| ConsentGate::new(cx, Arc::new(Finds(found))).on_host()),
    ] {
        let root = Path::new("/project");
        assert!(gate.finds(&ServerSpec::new("ruff", found), root));
        let missing = ServerSpec::new("ruff", "/tenmoku-remote-test-host/bin/none");
        assert!(!gate.finds(&missing, root));
    }
}
