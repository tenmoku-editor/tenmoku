//! [`PtyHost`] over `Open{Pty}` (D § 5): the host's tenmoku-server starts
//! the shell on a pty of its own, and the pty's channel feeds one end of a
//! socketpair. The terminal gets the other end as a [`PtyStream`], which
//! fe-terminal drives on the loop a local pty runs on, so nothing past the
//! socket knows the pty is remote. Keystrokes go as they're typed and echo
//! one round trip later: v1 predicts no echo (D § 11).
//!
//! Three threads serve a pty, none waiting on another:
//!
//! - The channel's, which alone holds the stream: it takes the host's
//!   bodies off the channel, hands their output on, and sends the input
//!   and the resizes. It stops receiving while the output it handed on
//!   waits to be written, which holds the host to the channel's window.
//! - One that writes the output to the socket, in order, and closes the
//!   exit socket once it has written the last of it (fe-host's rule: all
//!   the output before the exit).
//! - One that reads the terminal's input from the socket.
//!
//! The open isn't run again on a lost link, since starting a shell isn't
//! a read (D § 7), and the pty belongs to its link: a lost link ends it,
//! with no exit status, until sessions resume ptys (phase 9, T1991).

use super::RemoteHost;
use super::conn::{Failed, Retry};
use super::fs::{ended, mux_failed, request};
use super::{Wakeup, wire};
use fe_host::{PtyControl, PtyEnds, PtyHost, PtyIo, PtySize, PtyStream};
use fe_remote_proto::{
    ControlOp, Event, Mux, OpenTarget, Opened, PTY_BYTES, PtyIn, PtyOpen, PtyOut, Status, Stream,
    chan,
};
use std::collections::HashMap;
use std::future::Future as _;
use std::io::{self, Read as _, Write as _};
use std::os::unix::net::UnixStream;
use std::os::unix::process::ExitStatusExt as _;
use std::path::Path;
use std::pin::pin;
use std::process::ExitStatus;
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError};
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll, Waker};
use std::thread;

/// The output bodies handed on and not yet written to the socket, past
/// which the channel isn't read.
const OUTPUT_HELD: usize = 8;
/// The terminal's input reads waiting to be sent.
const INPUT_HELD: usize = 4;

impl PtyHost for RemoteHost {
    fn open(
        &self,
        shell: Option<(String, Vec<String>)>,
        cwd: &Path,
        env: HashMap<String, String>,
        size: PtySize,
    ) -> io::Result<PtyIo> {
        let mut env: Vec<(String, String)> = env.into_iter().collect();
        env.sort();
        let open = ControlOp::Open(OpenTarget::Pty(PtyOpen {
            shell,
            cwd: wire::bytes(cwd),
            env,
            size: wire::pty_size(size),
            // The channel belongs to the link until this side resumes it
            // (T902).
            resumable: false,
        }));
        let (stream, pid) = self.conn.run(Retry::Never, |mux| started(mux, &open))?;
        let chan = stream.chan();
        let (io, far_io) = UnixStream::pair()?;
        let (exited, far_exited) = UnixStream::pair()?;
        let shared = Arc::new(Shared::default());
        let (output, output_rx) = mpsc::sync_channel(OUTPUT_HELD);
        let (input_tx, input) = mpsc::sync_channel(INPUT_HELD);

        let writing = Writer {
            io: far_io.try_clone()?,
            exited: far_exited,
            output: output_rx,
            wake: shared.wake.clone(),
        };
        let reading = Reader {
            io: far_io,
            input: input_tx,
            wake: shared.wake.clone(),
        };
        let channel = Channel {
            stream,
            shared: shared.clone(),
            output,
            input,
        };
        // The channel's thread goes last: until it starts, the stream
        // drops with this call's failure, which hangs the shell up.
        spawn(format!("remote-pty-out-{chan}"), move || writing.run())?;
        spawn(format!("remote-pty-in-{chan}"), move || reading.run())?;
        spawn(format!("remote-pty-{chan}"), move || channel.run())?;
        Ok(PtyIo {
            pid,
            ends: PtyEnds::Stream(PtyStream {
                io,
                exited,
                control: Box::new(Control(shared)),
            }),
        })
    }
}

fn spawn(name: String, run: impl FnOnce() + Send + 'static) -> io::Result<()> {
    thread::Builder::new().name(name).spawn(run).map(drop)
}

/// Sends `open` and waits for the channel it makes and the shell's pid,
/// its first body.
fn started(mux: &Mux, open: &ControlOp) -> Result<(Stream, u32), Failed> {
    let mut reply = request(mux, chan::CONTROL, open)?;
    let mut opened = None;
    loop {
        match reply.recv() {
            Some(Event::Data(body)) => {
                opened = Some(reply.decode::<Opened>(&body).map_err(wire::invalid)?);
            }
            Some(Event::End(status)) => break ended(status)?,
            None => return Err(Failed::Lost),
        }
    }
    let Opened { chan } = opened.ok_or_else(|| wire::invalid("an Open that named no channel"))?;
    let mut stream = mux.stream(chan).map_err(mux_failed)?;
    match stream.recv() {
        Some(Event::Data(body)) => match stream.decode::<PtyOut>(&body) {
            Ok(PtyOut::Started { pid }) => Ok((stream, pid)),
            Ok(body) => Err(wire::invalid(format_args!("a pty that began with {body:?}")).into()),
            Err(e) => Err(wire::invalid(e).into()),
        },
        Some(Event::End(Status::Ok)) => {
            Err(wire::invalid("a pty that ended before it began").into())
        }
        Some(Event::End(status)) => Err(ended(status).err().unwrap_or(Failed::Lost)),
        None => Err(Failed::Lost),
    }
}

/// What the terminal's [`Control`] and the channel's thread share.
#[derive(Default)]
struct Shared {
    /// The channel's thread's: woken by the stream, by the other two
    /// threads as they make room or bring input, and by the control.
    /// Stopped once the terminal drops the pty.
    wake: Arc<Wakeup>,
    /// The latest size not yet sent.
    resize: Mutex<Option<PtySize>>,
    /// How the shell exited, once the host has said.
    status: Mutex<Option<ExitStatus>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The terminal's side of the pty: resizes, the exit's status, the
/// hang-up.
struct Control(Arc<Shared>);

impl PtyControl for Control {
    fn resize(&mut self, size: PtySize) {
        *lock(&self.0.resize) = Some(size);
        self.0.wake.wake_up();
    }

    fn exit_status(&mut self) -> Option<ExitStatus> {
        *lock(&self.0.status)
    }

    fn kill(&mut self) {
        // The channel's thread drops the stream, which ends this side and
        // cancels the host's: the host hangs the shell up, unless it has
        // exited already and the channel is done.
        self.0.wake.stop();
    }
}

/// The channel's thread.
struct Channel {
    stream: Stream,
    shared: Arc<Shared>,
    output: SyncSender<Vec<u8>>,
    input: Receiver<Vec<u8>>,
}

impl Channel {
    fn run(mut self) {
        let wake = self.shared.wake.clone();
        let waker = Waker::from(wake.clone());
        let mut cx = Context::from_waker(&waker);
        // Output taken off the channel that the writer has no room for.
        let mut held = None;
        // A body waiting for the credit to send.
        let mut sending = None;
        let mut sendable = true;
        let mut reading = true;
        while !wake.stopped() && self.receive(&mut cx, &mut held) {
            if sendable {
                sendable = self.send(&mut cx, &mut sending, &mut reading);
            }
            wake.wait(None);
        }
        // Dropping the stream (and the writer's queue, which closes the
        // exit socket once the output in it is written) ends the pty here
        // and at the host.
    }

    /// Takes the host's bodies while the writer has room for them. False
    /// once the host's side is done: the shell has exited, or the channel
    /// or the terminal has gone.
    fn receive(&mut self, cx: &mut Context<'_>, held: &mut Option<Vec<u8>>) -> bool {
        loop {
            if let Some(bytes) = held.take() {
                match self.output.try_send(bytes) {
                    Ok(()) => {}
                    Err(TrySendError::Full(bytes)) => {
                        *held = Some(bytes);
                        return true;
                    }
                    // The terminal has closed its end.
                    Err(TrySendError::Disconnected(_)) => return false,
                }
            }
            match self.stream.poll_recv(cx) {
                Poll::Ready(Some(Event::Data(body))) => match self.stream.decode::<PtyOut>(&body) {
                    Ok(PtyOut::Output(bytes)) => *held = Some(bytes),
                    Ok(PtyOut::Exited(code)) => {
                        let status = code.map(|code| ExitStatus::from_raw((code & 0xff) << 8));
                        *lock(&self.shared.status) = status;
                        return false;
                    }
                    // Nothing a host of this build sends: the pty is lost.
                    Ok(PtyOut::Started { .. }) | Err(_) => return false,
                },
                // Ended before the exit (a host that failed), or the link
                // is lost: the exit isn't known.
                Poll::Ready(Some(Event::End(_)) | None) => return false,
                Poll::Pending => return true,
            }
        }
    }

    /// Sends the latest resize, then the input, while the credit lasts.
    /// False once nothing more can be sent.
    fn send(
        &mut self,
        cx: &mut Context<'_>,
        sending: &mut Option<PtyIn>,
        reading: &mut bool,
    ) -> bool {
        loop {
            if sending.is_none() {
                *sending = lock(&self.shared.resize)
                    .take()
                    .map(|size| PtyIn::Resize(wire::pty_size(size)));
            }
            if sending.is_none() && *reading {
                match self.input.try_recv() {
                    Ok(bytes) => *sending = Some(PtyIn::Input(bytes)),
                    Err(TryRecvError::Empty) => {}
                    Err(TryRecvError::Disconnected) => *reading = false,
                }
            }
            let Some(body) = sending.as_ref() else {
                return true;
            };
            let sent = pin!(self.stream.send_async(body)).poll(cx);
            match sent {
                Poll::Ready(Ok(())) => *sending = None,
                // The host has hung up, or the link is lost: what it sent
                // before is still received.
                Poll::Ready(Err(_)) => return false,
                Poll::Pending => return true,
            }
        }
    }
}

/// Writes the host's output to the socket, in order. Once the channel's
/// thread lets go of the queue, the last of it has been written, and the
/// exit socket closes: the terminal then reads the exit.
struct Writer {
    io: UnixStream,
    exited: UnixStream,
    output: Receiver<Vec<u8>>,
    wake: Arc<Wakeup>,
}

impl Writer {
    fn run(mut self) {
        while let Ok(bytes) = self.output.recv() {
            self.wake.wake_up();
            if self.io.write_all(&bytes).is_err() {
                // The terminal has closed its end.
                break;
            }
        }
        drop(self.exited);
    }
}

/// Reads the terminal's input off the socket, for the channel's thread to
/// send.
struct Reader {
    io: UnixStream,
    input: SyncSender<Vec<u8>>,
    wake: Arc<Wakeup>,
}

impl Reader {
    fn run(mut self) {
        let mut buf = vec![0; PTY_BYTES];
        loop {
            let n = match self.io.read(&mut buf) {
                // The terminal has closed its end.
                Ok(0) => return,
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => return,
            };
            if self.input.send(buf[..n].to_vec()).is_err() {
                return;
            }
            self.wake.wake_up();
        }
    }
}
