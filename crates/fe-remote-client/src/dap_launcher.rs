//! [`RemoteAdapterLauncher`]: fe-dap's [`AdapterLauncher`] for a remote
//! window (D § 5, "Launchers that already exist get remote impls"): a debug
//! adapter runs on the host, and fe-dap speaks to it as it would to a local
//! one. Paths stay the host's, as a language server's do.
//!
//! - **Stdio.** The adapter is started through the window's `ProcessHost`
//!   by [`RemoteLauncher`], so its command is found and run as a language
//!   server's is (the host's `which` and login `PATH`, the spec's own
//!   `PATH`, a relative command under the working directory), and its
//!   stdio is the program's channel.
//! - **[`AdapterTransport::Tcp`].** The port given for [`PORT_PLACEHOLDER`]
//!   is a free one on the host's loopback (see [`free_port`]), the adapter
//!   is started the same way with its stdin closed, and fe-dap gets a
//!   channel from an `Open{Tcp}` to that port, relayed by the host (the
//!   port-forward mechanism, D § 8). The `Open` is retried as
//!   [`fe_dap::LocalLauncher`] retries its connect, with the same limit,
//!   while the adapter's stdout and stderr are drained, until the adapter
//!   listens, exits, or the launch is stopped.
//! - **[`AdapterTransport::Port`].** Nothing is started: the same retried
//!   `Open{Tcp}` reaches the host's adapter on that port, and the handle's
//!   `kill` closes only the channel.
//!
//! Nothing here touches this machine's ports: the channel's bytes are read
//! and written in the caller's threads, as a remote program's pipes are.

use crate::RemoteLauncher;
use crate::remote::{Channel, ChildIn, ChildOut, RemoteHost, open_tcp};
use fe_dap::{
    AdapterIo, AdapterLauncher, AdapterProcess, AdapterSpec, AdapterTransport, CONNECT_TIMEOUT,
    Clock, Connection, ExitInfo, LaunchCancel, PORT_PLACEHOLDER, SystemClock, connect_draining,
    connect_within,
};
use fe_lsp::{ServerIo, ServerLauncher as _, ServerProcess, ServerSpec};
use futures::future::{Either, FutureExt as _};
use futures::{AsyncRead, AsyncWrite};
use kiln_l10n::tr;
use std::future::Future;
use std::io::{self, Read};
use std::ops::RangeInclusive;
use std::path::Path;
use std::pin::{Pin, pin};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

/// Where a TCP adapter's port is picked from on the host: the dynamic
/// ports (RFC 6335).
pub const ADAPTER_PORTS: RangeInclusive<u16> = 49152..=65535;

/// How many ports of [`ADAPTER_PORTS`] are tried before a TCP adapter's
/// launch gives up: each that something accepts on costs a round trip.
const PORT_TRIES: usize = 16;

/// Starts debug adapters on a host and reaches them through its relay.
/// Cheap to clone.
#[derive(Clone)]
pub struct RemoteAdapterLauncher {
    host: RemoteHost,
    /// Starts the adapter's program, as a language server's.
    programs: RemoteLauncher,
    clock: Arc<dyn Clock>,
    /// How long a TCP adapter has to start listening.
    connect_timeout: Duration,
}

impl RemoteAdapterLauncher {
    /// The text a session's transport error has when its adapter's stream
    /// ended with its link lost (see [`LINK_LOST`]).
    pub const LINK_LOST: &'static str = LINK_LOST;

    /// Adapters on `host`, a remote window's, given [`CONNECT_TIMEOUT`] to
    /// listen on real time.
    pub fn new(host: RemoteHost) -> Self {
        Self {
            programs: RemoteLauncher::new(Arc::new(host.clone()), Arc::new(host.clone())),
            host,
            clock: Arc::new(SystemClock),
            connect_timeout: CONNECT_TIMEOUT,
        }
    }

    /// Giving a TCP adapter `timeout` to start listening (the user's
    /// `debug.timeouts.connect`).
    pub fn with_connect_timeout(self, timeout: Duration) -> Self {
        Self {
            connect_timeout: timeout,
            ..self
        }
    }

    /// Measuring its connection retries on `clock`.
    pub fn with_clock(self, clock: Arc<dyn Clock>) -> Self {
        Self { clock, ..self }
    }

    /// Starts `spec`'s command with `args` in `cwd` on the host, blocking
    /// on it, unless `cancel` fires first: then the program, should it
    /// start, is ended at once.
    fn start(
        &self,
        spec: &AdapterSpec,
        args: Vec<String>,
        cwd: &Path,
        cancel: &LaunchCancel,
    ) -> io::Result<ServerIo> {
        let mut program = ServerSpec::new(spec.name.clone(), spec.command.clone());
        program.args = args;
        program.env = spec.env.clone();
        // fe-lsp's launch has a cancel of its own, which fe-dap's fires.
        let stop = fe_lsp::LaunchCancel::new();
        let launching = blocking::unblock({
            let (programs, cwd, stop) = (self.programs.clone(), cwd.to_owned(), stop.clone());
            move || programs.launch(&program, &cwd, &stop)
        });
        let started = futures::executor::block_on(async {
            let mut launching = pin!(launching);
            match futures::future::select(launching.as_mut(), pin!(cancel.cancelled())).await {
                Either::Left((started, _)) => started,
                // It returns at once, having started nothing it keeps.
                Either::Right(_) => {
                    stop.cancel();
                    launching.await
                }
            }
        });
        match started {
            // Started just as it was stopped: dropping it ends it.
            Ok(_) if cancel.is_cancelled() => Err(cancelled(spec)),
            Ok(io) => Ok(io),
            Err(_) if cancel.is_cancelled() => Err(cancelled(spec)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Err(io::Error::new(
                io::ErrorKind::NotFound,
                tr!(
                    "dap-adapter-not-found",
                    name = spec.command.display().to_string()
                )
                .to_string(),
            )),
            Err(error) => Err(error),
        }
    }

    /// A port on the host's loopback that nothing accepted a connection on
    /// a moment ago (see [`free_port`]). The search runs on a thread of its
    /// own, and a cancel returns at once: the search then stops after the
    /// probe in flight, which runs to its end there and whose channel, if
    /// it brings one, is dropped.
    fn free_port(&self, spec: &AdapterSpec, cancel: &LaunchCancel) -> io::Result<u16> {
        let searching = blocking::unblock({
            let (host, stop) = (self.host.clone(), cancel.clone());
            move || {
                let pick = || rand::random_range(ADAPTER_PORTS);
                free_port(&host, PORT_TRIES, pick, || stop.is_cancelled())
            }
        });
        let found = futures::executor::block_on(async {
            match futures::future::select(searching, pin!(cancel.cancelled())).await {
                Either::Left((found, _)) => Some(found),
                Either::Right(_) => None,
            }
        });
        match found {
            Some(found) if !cancel.is_cancelled() => found,
            _ => Err(cancelled(spec)),
        }
    }

    /// One `Open{Tcp}` to the host's loopback `port`, on a thread of its
    /// own: the channel, if something there accepted the connection.
    ///
    /// Dropped before it ends, the `Open` still runs to its end on that
    /// thread, and the channel it brings is dropped there, which ends the
    /// host's connection too (as a forward's stop does).
    fn open(&self, port: u16) -> impl Future<Output = io::Result<Arc<Channel>>> + use<> {
        let conn = self.host.conn().clone();
        blocking::unblock(move || {
            let (stream, attempt) = open_tcp(&conn, port)?.wait(&conn)?;
            Ok(Channel::relayed(stream, &attempt))
        })
    }

    /// Starts a TCP adapter on a free host port and connects to it.
    fn launch_tcp(
        &self,
        spec: &AdapterSpec,
        cwd: &Path,
        cancel: &LaunchCancel,
    ) -> io::Result<AdapterIo> {
        if !spec.args.iter().any(|arg| arg.contains(PORT_PLACEHOLDER)) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                tr!("dap-launch-no-port", name = spec.name.as_str()).to_string(),
            ));
        }
        let port = self.free_port(spec, cancel)?;
        let args = (spec.args.iter())
            .map(|arg| arg.replace(PORT_PLACEHOLDER, &port.to_string()))
            .collect();
        let ServerIo {
            input,
            output,
            stderr,
            process,
        } = self.start(spec, args, cwd, cancel)?;
        // Its stdin closes, as a local TCP adapter's is null.
        drop(input);
        let mut process = HostAdapter(process);
        let connect = connect_within(
            &*self.clock,
            self.connect_timeout,
            cancel,
            spec,
            port,
            || process.has_exited(),
            || self.open(port),
        );
        let connected = futures::executor::block_on(connect_draining(
            connect,
            Some(output),
            stderr,
            &spec.name,
        ));
        let (channel, stdout, stderr) = match connected {
            Ok(connected) => connected,
            Err(error) => {
                // Its tree on the host, even when the adapter itself has
                // exited: what it started may not have.
                process.kill();
                return Err(error);
            }
        };
        let (input, output) = halves(channel);
        Ok(AdapterIo {
            input,
            output,
            stderr,
            stdout,
            port: Some(port),
            process: Box::new(process),
        })
    }

    /// Connects to the host's adapter on its loopback `port`, retrying as
    /// it may still be starting.
    fn connect_to(
        &self,
        spec: &AdapterSpec,
        port: u16,
        cancel: &LaunchCancel,
    ) -> io::Result<AdapterIo> {
        let channel = futures::executor::block_on(connect_within(
            &*self.clock,
            self.connect_timeout,
            cancel,
            spec,
            port,
            || false,
            || self.open(port),
        ))?;
        let process = Connection::new({
            let channel = channel.clone();
            move || channel.close()
        });
        let (input, output) = halves(channel);
        Ok(AdapterIo {
            input,
            output: Box::pin(process.watch(output)),
            stderr: None,
            stdout: None,
            port: Some(port),
            process: Box::new(process),
        })
    }
}

impl std::fmt::Debug for RemoteAdapterLauncher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RemoteAdapterLauncher")
            .field("connect_timeout", &self.connect_timeout)
            .finish_non_exhaustive()
    }
}

impl AdapterLauncher for RemoteAdapterLauncher {
    fn launch(
        &self,
        spec: &AdapterSpec,
        cwd: &Path,
        cancel: &LaunchCancel,
    ) -> io::Result<AdapterIo> {
        if cancel.is_cancelled() {
            return Err(cancelled(spec));
        }
        match spec.transport {
            AdapterTransport::Stdio => {
                let ServerIo {
                    input,
                    output,
                    stderr,
                    process,
                } = self.start(spec, spec.args.clone(), cwd, cancel)?;
                Ok(AdapterIo {
                    input: Box::pin(LinkLostWrite(input, Scope::Stdio)),
                    output: Box::pin(LinkLost(output, Scope::Stdio)),
                    stderr,
                    stdout: None,
                    port: None,
                    process: Box::new(HostAdapter(process)),
                })
            }
            AdapterTransport::Tcp => self.launch_tcp(spec, cwd, cancel),
            AdapterTransport::Port(port) => self.connect_to(spec, port, cancel),
        }
    }
}

/// A port on `host`'s loopback that nothing accepted a connection on a
/// moment ago, for a TCP adapter's [`PORT_PLACEHOLDER`]: each of up to
/// `tries` ports from `pick` is tried with an `Open{Tcp}`, and the first
/// the host can't connect to is taken. One that something accepts on is
/// let go at once. `stopped`, asked before each, ends the search as
/// `Interrupted`.
///
/// The host binds nothing for it, so another program may take the port
/// before the adapter does, as with a local adapter's port
/// ([`fe_dap::LocalLauncher`]): the adapter then can't listen, which shows
/// as an adapter that exited, or a connection that timed out. A lost link
/// fails it.
pub(crate) fn free_port(
    host: &RemoteHost,
    tries: usize,
    mut pick: impl FnMut() -> u16,
    stopped: impl Fn() -> bool,
) -> io::Result<u16> {
    let conn = host.conn();
    for _ in 0..tries {
        if stopped() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let port = pick();
        match open_tcp(conn, port)?.wait(conn) {
            // Something accepts there; the channel dropped ends that.
            Ok(_) => continue,
            Err(failed) if failed.refused() => return Ok(port),
            Err(failed) => return Err(failed.into()),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AddrInUse,
        format!("something accepted connections on each of {tries} ports tried on the host"),
    ))
}

/// What an adapter's stream ends with when its link to the host fails: the
/// text of the I/O error a session reads, which a window that knows the
/// host's name turns into "the connection to <host> was lost" (D § 7,
/// *Debug adapter*: DAP has no resync, so a gap in the stream, or a relay
/// that dropped, ends the session). A stream that resumed with no gap goes
/// on.
const LINK_LOST: &str = "the connection to the host was lost";

/// An adapter's output, whose read errors are the link's loss: a gap in
/// its stream (unwatched, the read fails and so does every one after it),
/// a link that won't come back, or a relay the host dropped.
struct LinkLost(Reader, Scope);

impl AsyncRead for LinkLost {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut [u8],
    ) -> Poll<io::Result<usize>> {
        self.0
            .as_mut()
            .poll_read(cx, buf)
            .map_err(|e| link_lost(e, self.1))
    }
}

/// An adapter's input, whose write errors are the link's loss as the
/// output's are: whichever direction fails first ends the session, and it
/// says the same.
struct LinkLostWrite(Writer, Scope);

/// Which of a stream's errors are the link's loss.
#[derive(Clone, Copy)]
enum Scope {
    /// A relayed connection: it doesn't resume, so any failure is its drop.
    Relay,
    /// An adapter's stdio on the host: only a gap in the stream (an unwatched
    /// resume that lost bytes, which reads as `InvalidData`) is the link's;
    /// a pipe the adapter closed (`BrokenPipe` as it exits) is the adapter's,
    /// and the session reports that as its exit.
    Stdio,
}

fn link_lost(error: io::Error, scope: Scope) -> io::Error {
    if matches!(scope, Scope::Stdio) && error.kind() != io::ErrorKind::InvalidData {
        return error;
    }
    // A lost link's own error already says so, typed (and its text starts
    // with LINK_LOST).
    if crate::LinkError::of(&error).is_some() {
        return error;
    }
    log::debug!("a debug adapter's stream failed: {:?}", error.kind());
    io::Error::new(io::ErrorKind::ConnectionReset, LINK_LOST)
}

impl AsyncWrite for LinkLostWrite {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.0
            .as_mut()
            .poll_write(cx, buf)
            .map_err(|e| link_lost(e, self.1))
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.0
            .as_mut()
            .poll_flush(cx)
            .map_err(|e| link_lost(e, self.1))
    }

    fn poll_close(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.0
            .as_mut()
            .poll_close(cx)
            .map_err(|e| link_lost(e, self.1))
    }
}

type Writer = Pin<Box<dyn AsyncWrite + Send>>;
type Reader = Pin<Box<dyn AsyncRead + Send>>;

/// The writer and reader of a relayed connection's channel.
fn halves(channel: Arc<Channel>) -> (Writer, Reader) {
    let input = blocking::Unblock::new(ChildIn(channel.clone()));
    let output = blocking::Unblock::new(Relayed(ChildOut::new(channel)));
    (
        Box::pin(LinkLostWrite(Box::pin(input), Scope::Relay)),
        Box::pin(LinkLost(Box::pin(output), Scope::Relay)),
    )
}

/// A relayed connection's reader. The host ends the channel `Cancelled`
/// when its relay drops the connection (a write to the adapter failed,
/// say), which the channel's reader gives as `Interrupted`, the error a
/// caller retries: here it's the connection's reset, its end, so a
/// [`Connection::watch`] sees the adapter gone.
struct Relayed(ChildOut);

impl Read for Relayed {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.0.read(buf).map_err(|error| match error.kind() {
            io::ErrorKind::Interrupted => {
                io::Error::new(io::ErrorKind::ConnectionReset, error.to_string())
            }
            _ => error,
        })
    }
}

fn cancelled(spec: &AdapterSpec) -> io::Error {
    io::Error::new(
        io::ErrorKind::Interrupted,
        tr!("dap-launch-cancelled", name = spec.name.as_str()).to_string(),
    )
}

/// An adapter's program on the host: [`RemoteLauncher`]'s handle on it,
/// whose kill ends its tree there, and whose drop does unless it has been
/// seen to exit.
struct HostAdapter(Box<dyn ServerProcess>);

impl HostAdapter {
    /// Whether it has been seen to exit, without waiting.
    fn has_exited(&mut self) -> bool {
        self.0.exited().now_or_never().is_some()
    }
}

impl AdapterProcess for HostAdapter {
    /// None: the process isn't on this machine.
    fn id(&self) -> Option<u32> {
        None
    }

    fn exited(&mut self) -> Pin<Box<dyn Future<Output = ExitInfo> + Send + '_>> {
        Box::pin(async move {
            let exit = self.0.exited().await;
            ExitInfo {
                code: exit.code,
                signal: exit.signal,
            }
        })
    }

    fn kill(&mut self) {
        self.0.kill();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::{AsyncReadExt as _, AsyncWriteExt as _};

    /// A reader that fails as an unwatched gap does.
    struct Gap;

    impl AsyncRead for Gap {
        fn poll_read(
            self: Pin<&mut Self>,
            _: &mut Context<'_>,
            _: &mut [u8],
        ) -> Poll<io::Result<usize>> {
            Poll::Ready(Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "lost 9 bytes",
            )))
        }
    }

    /// A writer the host's cancelled relay fails.
    struct Broken;

    impl AsyncWrite for Broken {
        fn poll_write(
            self: Pin<&mut Self>,
            _: &mut Context<'_>,
            _: &[u8],
        ) -> Poll<io::Result<usize>> {
            Poll::Ready(Err(io::ErrorKind::BrokenPipe.into()))
        }
        fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }
        fn poll_close(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }

    #[test]
    fn a_failed_read_is_a_lost_link_and_bytes_and_the_end_pass() {
        let mut ok = LinkLost(
            Box::pin(futures::io::Cursor::new(b"abc".to_vec())),
            Scope::Relay,
        );
        let mut got = Vec::new();
        futures::executor::block_on(ok.read_to_end(&mut got)).unwrap();
        assert_eq!(got, b"abc");

        let mut broken = LinkLostWrite(Box::pin(Broken), Scope::Relay);
        let error = futures::executor::block_on(broken.write(b"x")).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::ConnectionReset);
        assert_eq!(error.to_string(), RemoteAdapterLauncher::LINK_LOST);

        let mut gap = LinkLost(Box::pin(Gap), Scope::Relay);
        let error = futures::executor::block_on(gap.read(&mut [0; 4])).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::ConnectionReset);
        assert_eq!(error.to_string(), RemoteAdapterLauncher::LINK_LOST);
    }

    #[test]
    fn an_adapter_that_exits_mid_write_is_not_a_lost_link() {
        // Its stdin closing is the adapter's exit, not the link's.
        let mut stdin = LinkLostWrite(Box::pin(Broken), Scope::Stdio);
        let error = futures::executor::block_on(stdin.write(b"x")).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::BrokenPipe);
        // A gap in its stdout still is.
        let mut gap = LinkLost(Box::pin(Gap), Scope::Stdio);
        let error = futures::executor::block_on(gap.read(&mut [0; 4])).unwrap_err();
        assert_eq!(error.to_string(), RemoteAdapterLauncher::LINK_LOST);
    }
}
