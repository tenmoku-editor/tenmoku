//! Disconnect hangs up the link while a watch holds the connection: the
//! window's tree watch keeps its own clone of it, so dropping the link's
//! was never enough to end the session.

#![cfg(unix)]

use std::{
    os::unix::net::UnixStream,
    sync::{Arc, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use fe_remote_client::Connection;
use fe_remote_proto::{Config as MuxConfig, Location, Mux, PathBytes, window::INITIAL_WINDOW};
use gpui::TestAppContext;

use super::remote_window::{app, choose, draw, neon, window_on};
use crate::{Dial, PillAction};

/// How long the server gets to end once hung up on: far past a passing run.
const WAIT: Duration = Duration::from_secs(30);

/// A connection to a session of this machine's files served in this
/// process, and the server's thread.
fn session(path: &std::path::Path) -> (Connection, JoinHandle<()>) {
    let hosts = tenmoku_server::Hosts::local();
    let (client, server) = UnixStream::pair().unwrap();
    let config = tenmoku_server::Config {
        hosts: Arc::new(move || hosts.clone()),
        ..Default::default()
    };
    let server = tenmoku_server::socket_link(server).unwrap();
    let thread = thread::spawn(move || {
        let _ = tenmoku_server::serve(server, config);
    });
    let link = tenmoku_server::socket_link(client).unwrap();
    let mux = MuxConfig {
        heartbeat: None,
        window: INITIAL_WINDOW,
        ..MuxConfig::default()
    };
    let location = Location {
        destination: "neon".into(),
        path: PathBytes(path.as_os_str().as_encoded_bytes().to_vec()),
    };
    let (mux, welcome) = Mux::client(link, mux, location, None).unwrap();
    (Connection::over(mux, welcome), thread)
}

#[gpui::test]
fn disconnect_hangs_up_the_link_while_a_watch_holds_it(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    let servers: Arc<Mutex<Vec<JoinHandle<()>>>> = Arc::default();
    app(cx);
    cx.update(|cx| {
        let (servers, root) = (servers.clone(), root.clone());
        crate::set_dialer(
            cx,
            Arc::new(move |_: Dial| {
                let (connection, thread) = session(&root);
                servers.lock().unwrap().push(thread);
                Ok(connection)
            }),
        );
    });
    let (workbench, mut vcx) = window_on(&neon(&root), cx);
    let cx = &mut vcx;
    assert_eq!(servers.lock().unwrap().len(), 1, "one session");
    assert!(!servers.lock().unwrap()[0].is_finished(), "serving");
    // A watch of the folder, held as a window's tree holds its own: the
    // watch's thread keeps a clone of the connection.
    let hosts = workbench.read_with(cx, |workbench, _| workbench.hosts.clone());
    let watch = hosts.watch.watch(&root).unwrap();

    choose(&workbench, PillAction::Disconnect, cx);
    draw(cx);

    let server = servers.lock().unwrap().pop().unwrap();
    let until = Instant::now() + WAIT;
    while !server.is_finished() && Instant::now() < until {
        thread::sleep(Duration::from_millis(10));
    }
    assert!(server.is_finished(), "the server's session ended");
    // The watch ends with it: nothing more is coming, and it isn't left
    // waiting.
    loop {
        match watch.recv_timeout(WAIT) {
            Ok(_) => {}
            Err(error) => {
                assert_eq!(error, std::sync::mpsc::RecvTimeoutError::Disconnected);
                break;
            }
        }
    }
}
