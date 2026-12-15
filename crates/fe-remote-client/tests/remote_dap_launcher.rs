//! `RemoteAdapterLauncher` (D § 5, § 8): fe-dap's launcher over a
//! `RemoteHost`, whose tenmoku-server session runs in this process, so the
//! host's loopback is this machine's. A stdio adapter is the host's
//! program, which relays its stdio to fe-dap's fake adapter by two FIFOs;
//! a TCP adapter is a host program given a free port, where the fake then
//! listens; a port adapter is the fake listening already. Each is reached
//! through the launcher's `AdapterIo` with an `initialize`. Every test runs
//! under a watchdog; none sleeps.

#![cfg(unix)]

mod common;

use async_io::Async;
use fe_dap::fake::{FakeAdapter, Script, connect, serve};
use fe_dap::protocol::{InitializeArguments, Message, RequestMessage, request};
use fe_dap::transport::{FrameReader, FrameWriter};
use fe_dap::{AdapterIo, AdapterLauncher, AdapterSpec, AdapterTransport, LaunchCancel};
use fe_remote_client::{
    ADAPTER_PORTS, Conn, Connection, LinkError, RemoteAdapterLauncher, RemoteHost,
};
use fe_remote_proto::testing::{self, watchdog};
use fe_remote_proto::{
    Config as MuxConfig, ControlOp, Incoming, Link, Mux, OpenTarget, Opened, Status, chan,
};
use futures::{AsyncReadExt as _, AsyncWriteExt as _};
use std::io::{self, BufRead as _, Read as _, Write as _};
use std::net::{Ipv4Addr, TcpListener};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;
use tenmoku_server::Hosts;

/// Each way: every call takes a round trip.
const ONE_WAY: Duration = Duration::from_millis(2);

fn launcher() -> RemoteAdapterLauncher {
    let served = common::Served::new(Hosts::local(), ONE_WAY);
    RemoteAdapterLauncher::new(RemoteHost::new(Conn::new(served.connection)))
}

/// A host that takes the handshake and holds each request unanswered,
/// handing it to the test, with the host's mux to answer it on.
fn withholding() -> (RemoteAdapterLauncher, Arc<Mux>, mpsc::Receiver<Incoming>) {
    let quiet = || MuxConfig {
        heartbeat: None,
        ..MuxConfig::default()
    };
    let (ours, theirs) = Link::pipe().unwrap();
    let (requests, held) = mpsc::channel();
    let (host_tx, host_rx) = mpsc::channel();
    thread::spawn(move || {
        let (mux, _) = Mux::server(theirs, quiet(), testing::accept_any).unwrap();
        let mux = Arc::new(mux);
        host_tx.send(mux.clone()).unwrap();
        while let Some(incoming) = mux.accept() {
            if requests.send(incoming).is_err() {
                return;
            }
        }
    });
    let (mux, welcome) = Mux::client(ours, quiet(), testing::location(), None).unwrap();
    let conn = Conn::new(Connection::over(mux, welcome));
    let launcher = RemoteAdapterLauncher::new(RemoteHost::new(conn));
    (launcher, host_rx.recv().unwrap(), held)
}

/// The port an `Open{Tcp}` asks the host for.
fn tcp_port(open: &Incoming) -> u16 {
    match open.op::<ControlOp>() {
        Ok(ControlOp::Open(OpenTarget::Tcp { host, port })) if host == "127.0.0.1" => port,
        other => panic!("not an Open of a loopback port: {other:?}"),
    }
}

/// A folder of this machine's, which is the host's too.
fn root() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    (dir, root)
}

fn spec(transport: AdapterTransport, command: &str, args: &[&str]) -> AdapterSpec {
    AdapterSpec {
        transport,
        args: args.iter().map(|&arg| arg.to_owned()).collect(),
        ..AdapterSpec::new("remote", command)
    }
}

fn mkfifo(path: &Path) {
    let made = Command::new("mkfifo").arg(path).status();
    assert!(made.unwrap().success());
}

/// Sends `initialize` over `io` and takes the fake's answer to it.
fn initialize(io: &mut AdapterIo) {
    async_io::block_on(async {
        let message = Message::Request(RequestMessage::new::<request::Initialize>(
            1,
            &InitializeArguments {
                adapter_id: "fake".into(),
                ..Default::default()
            },
        ));
        FrameWriter::new(&mut io.input)
            .write(&message)
            .await
            .unwrap();
        let Some(Message::Response(response)) =
            FrameReader::new(&mut io.output).read().await.unwrap()
        else {
            panic!("no initialize response");
        };
        assert!(response.success);
        assert_eq!(response.request_seq, 1);
    });
}

/// Reads `n` bytes of `stream`.
fn read(stream: &mut (impl futures::AsyncRead + Unpin), n: usize) -> String {
    let mut bytes = vec![0; n];
    async_io::block_on(stream.read_exact(&mut bytes)).unwrap();
    String::from_utf8(bytes).unwrap()
}

/// fe-dap's fake adapter, serving a connection accepted on `listener`
/// here: the host's loopback.
fn serve_on(listener: TcpListener) -> thread::JoinHandle<FakeAdapter> {
    thread::spawn(move || {
        let (tcp, _) = listener.accept().unwrap();
        let (input, output) = Async::new(tcp).unwrap().split();
        serve(Script::default(), input, output)
    })
}

/// fe-dap's fake adapter, which the host's program relays its stdio to:
/// the program writes what it reads to the FIFO `to-fake` and copies the
/// FIFO `from-fake` to its stdout, and threads here pass those bytes to the
/// fake and back.
fn relay_to_fake(root: &Path) -> FakeAdapter {
    mkfifo(&root.join("to-fake"));
    mkfifo(&root.join("from-fake"));
    let (
        AdapterIo {
            mut input,
            mut output,
            ..
        },
        fake,
    ) = connect(Script::default());
    let to_fake = root.join("to-fake");
    thread::spawn(move || {
        let mut from = std::fs::File::open(to_fake).unwrap();
        let mut buf = [0; 8192];
        loop {
            let n = from.read(&mut buf).unwrap_or(0);
            let wrote = async_io::block_on(async {
                input.write_all(&buf[..n]).await?;
                input.flush().await
            });
            if n == 0 || wrote.is_err() {
                break;
            }
        }
    });
    let from_fake = root.join("from-fake");
    thread::spawn(move || {
        let mut to = std::fs::File::create(from_fake).unwrap();
        let mut buf = [0; 8192];
        loop {
            let n = async_io::block_on(output.read(&mut buf)).unwrap_or(0);
            if n == 0 || to.write_all(&buf[..n]).is_err() {
                break;
            }
        }
    });
    fake
}

#[test]
fn a_stdio_adapter_is_the_hosts_program_and_fe_dap_speaks_to_its_stdio() {
    let _hung = watchdog();
    let (_dir, root) = root();
    let fake = relay_to_fake(&root);
    // Relative to the working directory, where the program runs.
    let spec = spec(
        AdapterTransport::Stdio,
        "/bin/sh",
        &["-c", "cat from-fake & exec cat > to-fake"],
    );
    let mut io = launcher()
        .launch(&spec, &root, &LaunchCancel::new())
        .unwrap();

    assert_eq!((io.port, io.process.id()), (None, None));
    initialize(&mut io);
    assert_eq!(fake.commands(), ["initialize"]);
    io.process.kill();
    async_io::block_on(io.process.exited());
}

#[test]
fn a_tcp_adapter_gets_a_free_host_port_and_is_reached_through_the_relay() {
    let _hung = watchdog();
    let (_dir, root) = root();
    mkfifo(&root.join("port"));
    // It writes before it listens, and says which port it was given.
    let spec = spec(
        AdapterTransport::Tcp,
        "/bin/sh",
        &[
            "-c",
            r#"printf 'starting\n'; printf '%s\n' "$1" > port; exec sleep 600"#,
            "sh",
            "--port=${port}",
        ],
    );
    let listening = thread::spawn({
        let fifo = root.join("port");
        move || {
            let mut line = String::new();
            io::BufReader::new(std::fs::File::open(fifo).unwrap())
                .read_line(&mut line)
                .unwrap();
            let port: u16 = line
                .trim()
                .strip_prefix("--port=")
                .unwrap()
                .parse()
                .unwrap();
            let fake = serve_on(TcpListener::bind((Ipv4Addr::LOCALHOST, port)).unwrap());
            (port, fake)
        }
    });
    let mut io = launcher()
        .launch(&spec, &root, &LaunchCancel::new())
        .unwrap();
    let (port, fake) = listening.join().unwrap();
    let fake = fake.join().unwrap();

    assert!(ADAPTER_PORTS.contains(&port));
    assert_eq!(io.port, Some(port));
    assert_eq!(read(io.stdout.as_mut().unwrap(), 9), "starting\n");
    initialize(&mut io);
    assert_eq!(fake.commands(), ["initialize"]);
    io.process.kill();
    assert_eq!(async_io::block_on(io.process.exited()).signal, Some(9));
}

#[test]
fn a_tcp_adapter_that_exits_before_it_listens_fails_the_launch() {
    let _hung = watchdog();
    let (_dir, root) = root();
    let spec = spec(
        AdapterTransport::Tcp,
        "/bin/sh",
        &["-c", "exit 3", "sh", "${port}"],
    );
    let error = launcher()
        .launch(&spec, &root, &LaunchCancel::new())
        .err()
        .unwrap();
    assert_eq!(error.kind(), io::ErrorKind::ConnectionRefused);
}

#[test]
fn a_tcp_spec_without_a_port_placeholder_is_refused() {
    let _hung = watchdog();
    let (_dir, root) = root();
    let spec = spec(AdapterTransport::Tcp, "/bin/sh", &["-c", "exit 0"]);
    let error = launcher()
        .launch(&spec, &root, &LaunchCancel::new())
        .err()
        .unwrap();
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
}

#[test]
fn a_port_adapter_is_reached_through_the_relay_and_kill_closes_only_that() {
    let _hung = watchdog();
    let (_dir, root) = root();
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let fake = serve_on(listener);
    // Nothing is started: the command isn't looked at.
    let spec = spec(AdapterTransport::Port(port), "not-a-command", &[]);
    let mut io = launcher()
        .launch(&spec, &root, &LaunchCancel::new())
        .unwrap();
    let fake = fake.join().unwrap();

    assert_eq!((io.port, io.process.id()), (Some(port), None));
    initialize(&mut io);
    assert_eq!(fake.commands(), ["initialize"]);
    io.process.kill();
    // The host's connection closed with the channel: the fake's input
    // ended.
    fake.wait_exit();
    async_io::block_on(io.process.exited());
}

#[test]
fn a_port_adapter_that_closes_its_connection_has_exited() {
    let _hung = watchdog();
    let (_dir, root) = root();
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    // An adapter that says hello and hangs up.
    let adapter = thread::spawn(move || {
        let (mut tcp, _) = listener.accept().unwrap();
        tcp.write_all(b"hello").unwrap();
    });
    let spec = spec(AdapterTransport::Port(port), "not-a-command", &[]);
    let mut io = launcher()
        .launch(&spec, &root, &LaunchCancel::new())
        .unwrap();
    adapter.join().unwrap();

    let mut said = Vec::new();
    async_io::block_on(io.output.read_to_end(&mut said)).unwrap();
    assert_eq!(said, b"hello");
    async_io::block_on(io.process.exited());
}

#[test]
fn a_cancelled_launch_starts_nothing() {
    let _hung = watchdog();
    let (_dir, root) = root();
    let cancel = LaunchCancel::new();
    cancel.cancel();
    let spec = spec(AdapterTransport::Stdio, "/bin/sh", &["-c", "touch started"]);
    let error = launcher().launch(&spec, &root, &cancel).err().unwrap();
    assert_eq!(error.kind(), io::ErrorKind::Interrupted);
    assert!(!root.join("started").exists());
}

#[test]
fn a_cancel_returns_while_the_host_holds_a_port_probes_answer() {
    let _hung = watchdog();
    let (_dir, root) = root();
    let (launcher, _host, held) = withholding();
    let cancel = LaunchCancel::new();
    let spec = spec(
        AdapterTransport::Tcp,
        "/bin/sh",
        &["-c", "", "sh", "${port}"],
    );
    let launching = thread::spawn({
        let cancel = cancel.clone();
        move || launcher.launch(&spec, &root, &cancel)
    });
    // The search's first probe, held unanswered.
    let probe = held.recv().unwrap();
    assert!(ADAPTER_PORTS.contains(&tcp_port(&probe)));

    cancel.cancel();
    let error = launching.join().unwrap().err().unwrap();
    assert_eq!(error.kind(), io::ErrorKind::Interrupted);
    // Only now does the host answer: the port was free.
    let _ = probe.stream.end(Status::Error(fe_remote_proto::IoError {
        kind: fe_remote_proto::IoKind::Other,
        message: "refused".into(),
    }));
}

#[test]
fn a_port_adapters_relay_ended_cancelled_by_the_host_has_exited() {
    let _hung = watchdog();
    let (_dir, root) = root();
    let (launcher, host, held) = withholding();
    let spec = spec(AdapterTransport::Port(4711), "not-a-command", &[]);
    let launching = thread::spawn(move || launcher.launch(&spec, &root, &LaunchCancel::new()));
    let open = held.recv().unwrap();
    assert_eq!(tcp_port(&open), 4711);
    let relayed = host.stream(chan::FIRST_DYNAMIC).unwrap();
    open.stream
        .send(&Opened {
            chan: chan::FIRST_DYNAMIC,
        })
        .unwrap();
    open.stream.end(Status::Ok).unwrap();
    let mut io = launching.join().unwrap().unwrap();

    // The host's relay dropped the connection.
    relayed.end(Status::Cancelled).unwrap();
    let mut buf = [0; 16];
    let read = async_io::block_on(io.output.read(&mut buf));
    assert_eq!(read.err().unwrap().kind(), io::ErrorKind::ConnectionReset);
    async_io::block_on(io.process.exited());
}

#[test]
fn a_relayed_adapter_connection_fails_with_its_link_and_waits_for_no_resume() {
    let _hung = watchdog();
    let (_dir, root) = root();
    let (launcher, host, held) = withholding();
    let spec = spec(AdapterTransport::Port(4711), "not-a-command", &[]);
    let launching = thread::spawn(move || launcher.launch(&spec, &root, &LaunchCancel::new()));
    let open = held.recv().unwrap();
    let relayed = host.stream(chan::FIRST_DYNAMIC).unwrap();
    open.stream
        .send(&Opened {
            chan: chan::FIRST_DYNAMIC,
        })
        .unwrap();
    open.stream.end(Status::Ok).unwrap();
    let mut io = launching.join().unwrap().unwrap();
    relayed.send_bytes(b"hi").unwrap();
    assert_eq!(read(&mut io.output, 2), "hi");

    host.hang_up();
    let lost = |error: io::Error| matches!(LinkError::of(&error), Some(LinkError::Lost(_)));
    let mut buf = [0; 16];
    let read = async_io::block_on(io.output.read(&mut buf));
    assert!(lost(read.err().unwrap()));
    let wrote = async_io::block_on(async {
        io.input.write_all(b"more").await?;
        io.input.flush().await
    });
    assert!(lost(wrote.err().unwrap()));
}
