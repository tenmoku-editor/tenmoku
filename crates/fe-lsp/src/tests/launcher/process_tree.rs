//! `LocalLauncher` starts a server as a kiln-core `ProcessTree`: the server
//! and what it starts are killed together, by a kill or by dropping the
//! process, and on Windows nothing it starts escapes its job.

use std::path::Path;
use std::pin::{Pin, pin};

use futures::future::{Either, select};
use futures::io::BufReader;
use futures::{AsyncBufReadExt, AsyncRead, AsyncReadExt};

use crate::tests::WAIT;
use crate::{LaunchCancel, LocalLauncher, ServerIo, ServerLauncher, ServerSpec};

type Output = BufReader<Pin<Box<dyn AsyncRead + Send>>>;

/// A server that starts a grandchild holding its stdout as the first thing
/// it does, says `held`, and waits.
fn holder(dir: &Path) -> ServerSpec {
    #[cfg(unix)]
    {
        let _ = dir;
        let mut spec = ServerSpec::new("holder", "/bin/sh");
        spec.args = vec!["-c".into(), "sleep 60 &\necho held\nwait\n".into()];
        spec
    }
    #[cfg(windows)]
    {
        let script = dir.join("holder.cmd");
        std::fs::write(
            &script,
            "@echo off\r\nstart \"\" /b ping -n 60 127.0.0.1\r\necho held\r\nping -n 60 127.0.0.1 >nul\r\n",
        )
        .unwrap();
        ServerSpec::new("holder", script)
    }
}

/// Launches `spec` in `dir`, and reads its stdout until it says `held`.
fn launch_held(spec: &ServerSpec, dir: &Path) -> (ServerIo, Output) {
    let mut io = LocalLauncher
        .launch(spec, dir, &LaunchCancel::new())
        .unwrap();
    let output = std::mem::replace(&mut io.output, Box::pin(futures::io::empty()));
    let mut output = BufReader::new(output);
    async_io::block_on(async {
        let mut line = String::new();
        loop {
            line.clear();
            let read = output.read_line(&mut line).await.unwrap();
            assert_ne!(read, 0, "the output ended before `held`");
            if line.contains("held") {
                break;
            }
        }
    });
    (io, output)
}

/// Whether `output` ends within [`WAIT`]: everything holding it is gone.
fn ends(mut output: Output) -> bool {
    async_io::block_on(async {
        let mut rest = Vec::new();
        let read = pin!(output.read_to_end(&mut rest));
        matches!(
            select(read, async_io::Timer::after(WAIT)).await,
            Either::Left(_)
        )
    })
}

#[cfg(unix)]
#[test]
fn a_server_started_through_the_launcher_leads_its_own_group() {
    let dir = tempfile::tempdir().unwrap();
    let (ServerIo { mut process, .. }, _output) = launch_held(&holder(dir.path()), dir.path());
    let pid = i32::try_from(process.pid().unwrap()).unwrap();
    let pid = rustix::process::Pid::from_raw(pid).unwrap();

    assert_eq!(rustix::process::getpgid(Some(pid)).unwrap(), pid);
    assert_ne!(rustix::process::getpgrp(), pid);
    process.kill();
    async_io::block_on(process.exited());
}

#[cfg(unix)]
#[test]
fn killing_the_server_ends_a_grandchild_it_started() {
    let dir = tempfile::tempdir().unwrap();
    let (ServerIo { mut process, .. }, output) = launch_held(&holder(dir.path()), dir.path());

    process.kill();
    let exit = async_io::block_on(process.exited());
    assert_eq!(exit.signal, Some(9), "{exit:?}");
    assert!(
        ends(output),
        "the background sleep still holds the server's stdout after the kill"
    );
}

#[test]
fn dropping_the_server_ends_its_children() {
    let dir = tempfile::tempdir().unwrap();
    let (ServerIo { process, .. }, output) = launch_held(&holder(dir.path()), dir.path());

    drop(process);
    assert!(
        ends(output),
        "the server's child still holds its stdout after the process was dropped"
    );
}

/// The grandchild is the script's first command: a job assigned once the
/// server runs could miss it, so the server is in its job before it runs.
#[cfg(windows)]
#[test]
fn a_child_started_before_the_job_is_assigned_still_dies() {
    let dir = tempfile::tempdir().unwrap();
    let (ServerIo { mut process, .. }, output) = launch_held(&holder(dir.path()), dir.path());

    process.kill();
    async_io::block_on(process.exited());
    assert!(
        ends(output),
        "the server's first child still holds its stdout after the kill"
    );
}
