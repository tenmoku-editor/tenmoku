//! The pump's hang-up, whatever the queues hold. The rest of the pty service
//! is tests/pty_service.rs's.

use crate::{Config, serve, socket_link};
use fe_remote_proto::testing::location;
use fe_remote_proto::{
    ControlOp, Event, Mux, OpenTarget, Opened, PTY_BYTES, PathBytes, PtyIn, PtyOpen, PtyOut,
    PtySize, Status, chan,
};
use std::io::Read as _;
use std::os::unix::net::UnixStream;
use std::thread;

#[test]
fn ending_the_channel_hangs_up_a_shell_whose_input_is_full() {
    let dir = tempfile::tempdir().unwrap();
    let said = dir.path().join("said");
    // Reads none of its input, with the pty raw so the input fills it.
    let script = "mkfifo said; stty raw -echo; \
        trap 'kill $!; echo hup > said; exit 0' HUP; sleep 1000 & echo ready; wait";
    let open = PtyOpen {
        shell: Some(("/bin/sh".into(), vec!["-c".into(), script.into()])),
        cwd: PathBytes::from(dir.path()),
        env: Vec::new(),
        size: PtySize {
            rows: 24,
            cols: 80,
            cell_width: 8,
            cell_height: 16,
        },
        resumable: false,
    };
    let (client, server) = UnixStream::pair().unwrap();
    let server = socket_link(server).unwrap();
    thread::spawn(move || serve(server, Config::default()));
    let config = fe_remote_proto::Config {
        heartbeat: None,
        ..fe_remote_proto::Config::default()
    };
    let link = socket_link(client).unwrap();
    let (client, _) = Mux::client(link, config, location(), None).unwrap();
    let mut reply = client
        .request(chan::CONTROL, &ControlOp::Open(OpenTarget::Pty(open)))
        .unwrap();
    let Some(Event::Data(body)) = reply.recv() else {
        panic!("the pty didn't open");
    };
    let opened: Opened = reply.decode(&body).unwrap();
    let mut pty = client.stream(opened.chan).unwrap();
    let mut output = Vec::new();
    while !output.windows(5).any(|w| w == b"ready") {
        match pty.recv() {
            Some(Event::Data(body)) => {
                if let PtyOut::Output(bytes) = pty.decode(&body).unwrap() {
                    output.extend(bytes);
                }
            }
            other => panic!("{other:?} before the shell was ready"),
        }
    }
    // Past the pty's room and the host's hold: the rest waits on the
    // channel, which the host isn't reading, with the End behind it.
    for _ in 0..16 {
        pty.send(&PtyIn::Input(vec![b'x'; PTY_BYTES])).unwrap();
    }

    pty.end(Status::Ok).unwrap();
    // The stream is still held: only its End says the client has gone.
    let mut text = String::new();
    std::fs::File::open(said)
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    assert_eq!(text, "hup\n");
    drop(pty);
}
