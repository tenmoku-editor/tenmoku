// A session's shell through a `PtyHost` (D § 5): this machine's, and a
// fake fed through a socketpair, the shape a remote host's takes.
#![cfg(unix)]

use std::collections::HashMap;
use std::io::{self, Read as _, Write as _};
use std::os::unix::net::UnixStream;
use std::os::unix::process::ExitStatusExt as _;
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use fe_host::{PtyControl, PtyEnds, PtyHost, PtyIo, PtySize, PtyStream};
use fe_terminal::{GridSize, LocalPty, Terminal, TerminalEvent, TerminalOptions};

const DEADLINE: Duration = Duration::from_secs(5);

const SIZE: GridSize = GridSize {
    cols: 80,
    rows: 24,
    cell_width: 8,
    cell_height: 16,
};

/// What the fake host heard from the terminal, and of its shell.
#[derive(Debug, PartialEq)]
enum Heard {
    Resized(PtySize),
    Ended(ExitStatus),
}

/// A host whose shell runs on pipes, pumped through a socketpair as a
/// remote host's connection feeds one: output, then the exit.
struct StreamHost {
    heard: mpsc::Sender<Heard>,
}

struct StreamControl {
    pid: i32,
    status: Arc<Mutex<Option<ExitStatus>>>,
    heard: mpsc::Sender<Heard>,
}

impl PtyControl for StreamControl {
    fn resize(&mut self, size: PtySize) {
        let _ = self.heard.send(Heard::Resized(size));
    }

    fn exit_status(&mut self) -> Option<ExitStatus> {
        *self.status.lock().unwrap()
    }

    fn kill(&mut self) {
        if self.status.lock().unwrap().is_none() {
            // SAFETY: a plain signal to the shell, not yet reaped.
            unsafe { libc::kill(self.pid, libc::SIGHUP) };
        }
    }
}

impl PtyHost for StreamHost {
    fn open(
        &self,
        shell: Option<(String, Vec<String>)>,
        cwd: &Path,
        env: HashMap<String, String>,
        _: PtySize,
    ) -> io::Result<PtyIo> {
        let (program, args) = shell.expect("a shell to run");
        let mut child = Command::new(program)
            .args(args)
            .current_dir(cwd)
            .envs(env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let (io, mut far) = UnixStream::pair()?;
        let (exited, far_exited) = UnixStream::pair()?;
        let mut far_input = far.try_clone()?;
        let mut stdin = child.stdin.take().expect("piped stdin");
        let mut stdout = child.stdout.take().expect("piped stdout");
        let status = Arc::new(Mutex::new(None));
        // A plain read/write loop, not io::copy: on Linux std turns a socket-to-pipe
        // copy into splice(), whose next call holds the stdin pipe's lock while it
        // waits for socket data, so the shell can't read what was already written.
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            loop {
                match far_input.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if stdin.write_all(&buf[..n]).is_err() {
                            break;
                        }
                    }
                }
            }
        });
        let pid = child.id();
        std::thread::spawn({
            let (status, heard) = (status.clone(), self.heard.clone());
            move || {
                let _ = io::copy(&mut stdout, &mut far);
                let ended = child.wait().expect("the shell's status");
                *status.lock().unwrap() = Some(ended);
                let _ = heard.send(Heard::Ended(ended));
                let _ = (&far_exited).write_all(b"x");
            }
        });
        let control = StreamControl {
            pid: pid as i32,
            status,
            heard: self.heard.clone(),
        };
        Ok(PtyIo {
            pid,
            ends: PtyEnds::Stream(PtyStream {
                io,
                exited,
                control: Box::new(control),
            }),
        })
    }
}

struct Session {
    terminal: Terminal,
    events: mpsc::Receiver<TerminalEvent>,
}

impl Session {
    /// Runs `/bin/sh -c script` on `host`'s pty.
    fn sh(host: &dyn PtyHost, script: &str) -> Session {
        let options = TerminalOptions {
            shell: Some((
                "/bin/sh".to_owned(),
                vec!["-c".to_owned(), script.to_owned()],
            )),
            ..TerminalOptions::new(std::env::temp_dir())
        };
        let (terminal, events) = Terminal::spawn_on(host, options, SIZE, None).expect("spawn");
        // Forwarded, to wait on with a deadline.
        let (send, forwarded) = mpsc::channel();
        std::thread::spawn(move || {
            while let Ok(event) = events.recv_blocking() {
                if send.send(event).is_err() {
                    break;
                }
            }
        });
        Session {
            terminal,
            events: forwarded,
        }
    }

    /// The exit's code, once the shell's last output is in the grid.
    fn exit_code(&self) -> Option<i32> {
        let start = Instant::now();
        loop {
            let left = DEADLINE.saturating_sub(start.elapsed());
            match self.events.recv_timeout(left).expect("the session's exit") {
                TerminalEvent::Exited(code) => return code,
                _ => continue,
            }
        }
    }

    fn text(&self) -> String {
        self.terminal.snapshot().text()
    }
}

fn stream_host() -> (StreamHost, mpsc::Receiver<Heard>) {
    let (heard, hears) = mpsc::channel();
    (StreamHost { heard }, hears)
}

#[test]
fn a_shell_runs_through_the_local_host() {
    let session = Session::sh(&LocalPty, "printf 'on the local pty\\n'; exit 3");
    assert_eq!(session.exit_code(), Some(3));
    assert!(
        session.text().contains("on the local pty"),
        "{}",
        session.text()
    );
}

#[test]
fn a_shell_runs_through_a_socketpair_fed_pty() {
    let (host, _) = stream_host();
    let session = Session::sh(&host, "printf 'through the socketpair\\n'; exit 4");
    assert_eq!(session.exit_code(), Some(4));
    assert!(
        session.text().contains("through the socketpair"),
        "{}",
        session.text()
    );
}

#[test]
fn input_reaches_a_socketpair_fed_ptys_shell() {
    let (host, _) = stream_host();
    let session = Session::sh(&host, "read line; printf 'got %s\\n' \"$line\"");
    session.terminal.input(&b"hello\n"[..]);
    assert_eq!(session.exit_code(), Some(0));
    assert!(session.text().contains("got hello"), "{}", session.text());
}

#[test]
fn a_resize_reaches_a_socketpair_fed_ptys_host() {
    let (host, hears) = stream_host();
    let session = Session::sh(&host, "exec cat");
    session.terminal.resize(GridSize {
        cols: 100,
        rows: 30,
        ..SIZE
    });
    let heard = hears.recv_timeout(DEADLINE).expect("the resize");
    let size = PtySize {
        rows: 30,
        cols: 100,
        cell_width: 8,
        cell_height: 16,
    };
    assert_eq!(heard, Heard::Resized(size));
}

#[test]
fn dropping_the_terminal_hangs_up_a_socketpair_fed_ptys_shell() {
    let (host, hears) = stream_host();
    drop(Session::sh(&host, "exec cat"));
    let ended = hears.recv_timeout(DEADLINE).expect("the shell's end");
    let Heard::Ended(status) = ended else {
        panic!("heard {ended:?}");
    };
    assert_eq!(status.signal(), Some(libc::SIGHUP));
}
