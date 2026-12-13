//! The `tenmoku` command of a remote terminal (D § 6): a script first on the
//! `PATH` each pty is given, which runs this binary's `--open` ([`run`]).
//! That asks the terminal's session, over a unix socket the pty's
//! environment names, to open the files in the window the terminal is in,
//! and the session asks its client with a request of its own on channel 0
//! (D § 2.2).
//!
//! A session makes its socket as it opens its first pty, under a name of its
//! own in [`ShimConfig::dir`], and takes it away as it ends. The ptys are
//! kept through the reconnect grace and their environments are fixed at
//! spawn, so the socket outlives a link: requests go to the session's
//! current link, and fail at once while it has none. Whatever outlives the
//! session (a tmux server, say) finds no socket rather than another
//! session's. The folder and the socket are this user's alone.
//!
//! The script is first on the `PATH` a shell starts with. A login shell's
//! profile may put folders before it (macOS's `path_helper` does), and then
//! a `tenmoku` in one of them runs instead.

use crate::paths;
use crate::pty::Notify;
use fe_remote_proto::{
    ControlOp, Event, Header, IoError, IoKind, Kind, Mux, OPEN_BYTES, OPEN_FILES, OPEN_REQUESTS,
    OpenFile, OpenFiles, PathBytes, PtyOpen, Status, Stream, WINDOW_ENV, body, chan, encode,
    encoded_len, read_frame,
};
use polling::{Event as Ready, Events, PollMode, Poller};
use std::ffi::{OsStr, OsString};
use std::fs::{self, OpenOptions};
use std::io::{self, ErrorKind, Read as _, Write as _};
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll, Waker};
use std::thread;
use std::time::Duration;

/// The command's name on a terminal's `PATH`.
const COMMAND: &str = "tenmoku";
/// The variable that names a terminal's socket to the command.
pub const SOCKET_ENV: &str = "TENMOKU_REMOTE_SOCKET";
/// A session's socket is named like this, at this length, in
/// [`ShimConfig::dir`].
pub(crate) const SOCKET_NAME: &str = "012def";
/// Where the command is, in [`ShimConfig::dir`]: longer than a socket's
/// name, so it's never taken for one.
const BIN: &str = "bin";
/// How long the command has to send its request, once connected.
const SEND_WAIT: Duration = Duration::from_secs(10);
/// The `PATH` of a pty that would otherwise have none.
const DEFAULT_PATH: &str = "/usr/local/bin:/usr/bin:/bin";

/// How ptys are given the `tenmoku` command.
#[derive(Clone, Debug)]
pub struct ShimConfig {
    /// The `tenmoku-server` the command runs.
    pub exe: PathBuf,
    /// Where the command and the sessions' sockets go. Made, for this user
    /// alone, with the first; its path is short enough to hold a socket's.
    pub dir: PathBuf,
}

impl ShimConfig {
    /// Takes away what a daemon that's gone left in the folder.
    pub(crate) fn clear(&self) {
        match fs::remove_dir_all(&self.dir) {
            Err(e) if e.kind() != ErrorKind::NotFound => {
                log!("can't clear {}: {e}", self.dir.display());
            }
            _ => {}
        }
    }

    /// Makes the folder and the command in it, unless they're there (a temp
    /// cleaner can take them under a daemon that runs for days): the folder
    /// for the `PATH`.
    fn command(&self) -> io::Result<PathBuf> {
        paths::private_dir(&self.dir)?;
        let bin = self.dir.join(BIN);
        paths::private_dir(&bin)?;
        let command = bin.join(COMMAND);
        let script = script(&self.exe);
        if fs::read(&command).is_ok_and(|there| there == script) {
            return Ok(bin);
        }
        let new = bin.join(format!(".{COMMAND}-{:06x}", random()?));
        let mut file = (OpenOptions::new().write(true).create_new(true))
            .mode(0o700)
            .open(&new)?;
        file.write_all(&script)?;
        drop(file);
        fs::rename(&new, &command)?;
        Ok(bin)
    }
}

fn script(exe: &Path) -> Vec<u8> {
    let mut script = b"#!/bin/sh\nexec '".to_vec();
    for &byte in exe.as_os_str().as_bytes() {
        match byte {
            b'\'' => script.extend(br"'\''"),
            byte => script.push(byte),
        }
    }
    script.extend(b"' --open \"$@\"\n");
    script
}

/// Six hex digits' worth of the system's random source.
fn random() -> io::Result<u32> {
    let bytes = crate::server::random()?;
    Ok(u32::from_be_bytes([0, bytes[0], bytes[1], bytes[2]]))
}

/// A session's requests from its terminals.
pub(crate) struct Shim {
    config: Option<ShimConfig>,
    state: Mutex<State>,
    /// The link that serves the session now, by the daemon's number for it.
    link: Link,
}

type Link = Arc<Mutex<Option<(u64, Arc<Mux>)>>>;

enum State {
    /// No pty has been opened, or none got a socket.
    Idle,
    Listening {
        socket: PathBuf,
        inode: Option<u64>,
        poll: Arc<Poller>,
        stopped: Arc<AtomicBool>,
    },
    /// The session has ended.
    Off,
}

impl Shim {
    pub(crate) fn new(config: Option<ShimConfig>) -> Shim {
        Shim {
            config,
            state: Mutex::new(State::Idle),
            link: Link::default(),
        }
    }

    /// Requests go to `mux`, link `conn`'s, from now on.
    pub(crate) fn attach(&self, conn: u64, mux: &Arc<Mux>) {
        *self.link.lock().unwrap_or_else(|e| e.into_inner()) = Some((conn, mux.clone()));
    }

    /// Link `conn` is lost, unless a newer one has taken over: requests
    /// fail until the next link.
    pub(crate) fn detach(&self, conn: u64) {
        let mut link = self.link.lock().unwrap_or_else(|e| e.into_inner());
        if link.as_ref().is_some_and(|(c, _)| *c == conn) {
            *link = None;
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Puts the command in the environment of the pty `open` asks for. One
    /// that can't be is logged, and the pty goes without.
    pub(crate) fn provide(&self, open: &mut PtyOpen) {
        let Some(config) = &self.config else {
            return;
        };
        match self.environment(config, &open.env) {
            Ok(Some(env)) => {
                (open.env).retain(|(name, _)| env.iter().all(|(set, _)| set != name));
                open.env.extend(env);
            }
            Ok(None) => {}
            Err(e) => log!("no tenmoku command in this terminal: {e}"),
        }
    }

    /// The variables to set over `env`; `None` once the session is over.
    fn environment(
        &self,
        config: &ShimConfig,
        env: &[(String, String)],
    ) -> io::Result<Option<[(String, String); 2]>> {
        let mut st = self.lock();
        if matches!(*st, State::Off) {
            return Ok(None);
        }
        let bin = config.command()?;
        if let State::Idle = *st {
            *st = listen(config, &self.link)?;
        }
        let State::Listening { socket, .. } = &*st else {
            return Ok(None);
        };
        let utf8 = |path: &OsStr| {
            (path.to_str().map(str::to_owned))
                .ok_or_else(|| io::Error::new(ErrorKind::InvalidData, "a path that isn't UTF-8"))
        };
        let set = env.iter().rev().find(|(name, _)| name == "PATH");
        let path = match set {
            Some((_, path)) => path.clone(),
            None => match std::env::var_os("PATH") {
                Some(path) => utf8(&path)?,
                None => DEFAULT_PATH.to_owned(),
            },
        };
        let path = std::env::join_paths(
            std::iter::once(bin.clone())
                .chain(std::env::split_paths(&path).filter(|dir| *dir != bin)),
        )
        .map_err(|e| io::Error::new(ErrorKind::InvalidInput, e))?;
        Ok(Some([
            ("PATH".to_owned(), utf8(&path)?),
            (SOCKET_ENV.to_owned(), utf8(socket.as_os_str())?),
        ]))
    }

    /// The session is over: no more requests are taken.
    pub(crate) fn stop(&self) {
        let was = std::mem::replace(&mut *self.lock(), State::Off);
        if let State::Listening {
            socket,
            inode,
            poll,
            stopped,
        } = was
        {
            stopped.store(true, Ordering::SeqCst);
            let _ = poll.notify();
            if paths::inode(&socket) == inode {
                let _ = fs::remove_file(&socket);
            }
        }
    }
}

impl Drop for Shim {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Binds the session's socket, and takes requests from it on a thread.
fn listen(config: &ShimConfig, link: &Link) -> io::Result<State> {
    let socket = config.dir.join(format!("{:06x}", random()?));
    // Not over a file there: that's another link's.
    let listener = UnixListener::bind(&socket)?;
    let inode = paths::inode(&socket);
    let made = serve(listener, link).inspect_err(|_| {
        let _ = fs::remove_file(&socket);
    });
    let (poll, stopped) = made?;
    Ok(State::Listening {
        socket,
        inode,
        poll,
        stopped,
    })
}

fn serve(listener: UnixListener, link: &Link) -> io::Result<(Arc<Poller>, Arc<AtomicBool>)> {
    listener.set_nonblocking(true)?;
    let poll = Arc::new(Poller::new()?);
    let stopped = Arc::new(AtomicBool::new(false));
    let accepting = Accepting {
        listener,
        poll: poll.clone(),
        stopped: stopped.clone(),
        link: link.clone(),
        open: Arc::default(),
    };
    thread::Builder::new()
        .name("shim-accept".into())
        .spawn(move || {
            if let Err(e) = accepting.run() {
                log!("no more requests are taken from terminals: {e}");
            }
        })?;
    Ok((poll, stopped))
}

struct Accepting {
    listener: UnixListener,
    poll: Arc<Poller>,
    stopped: Arc<AtomicBool>,
    link: Link,
    /// The requests taken and not yet answered.
    open: Arc<Mutex<usize>>,
}

impl Accepting {
    fn run(self) -> io::Result<()> {
        // SAFETY: the listener is deleted from the poller before it drops.
        unsafe {
            (self.poll).add_with_mode(&self.listener, Ready::readable(0), PollMode::Level)?;
        }
        let ran = self.accept();
        let _ = self.poll.delete(&self.listener);
        ran
    }

    fn accept(&self) -> io::Result<()> {
        let mut events = Events::new();
        while !self.stopped.load(Ordering::SeqCst) {
            match self.listener.accept() {
                Ok((caller, _)) => self.take(caller),
                Err(e) if e.kind() == ErrorKind::WouldBlock => {
                    events.clear();
                    match self.poll.wait(&mut events, None) {
                        Err(e) if e.kind() != ErrorKind::Interrupted => return Err(e),
                        _ => {}
                    }
                }
                Err(e) if matches!(e.kind(), ErrorKind::Interrupted) => {}
                Err(e) if matches!(e.kind(), ErrorKind::ConnectionAborted) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    /// Serves `caller` on a thread of its own.
    fn take(&self, caller: UnixStream) {
        let (link, open) = (self.link.clone(), self.open.clone());
        let spawned = thread::Builder::new()
            .name("shim-open".into())
            .spawn(move || {
                let status = match relay(&link, &open, &caller) {
                    Ok(status) => status,
                    Err(e) => Status::Error(IoError::from(&e)),
                };
                answer(&caller, &status);
            });
        if let Err(e) = spawned {
            log!("can't serve a terminal's request: {e}");
        }
    }
}

/// One of the session's [`OPEN_REQUESTS`].
struct Slot(Arc<Mutex<usize>>);

impl Slot {
    fn take(open: &Arc<Mutex<usize>>) -> Option<Slot> {
        let mut taken = open.lock().unwrap_or_else(|e| e.into_inner());
        if *taken == OPEN_REQUESTS {
            return None;
        }
        *taken += 1;
        Some(Slot(open.clone()))
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
    }
}

fn busy() -> Status {
    Status::Error(IoError {
        kind: IoKind::Other,
        message: format!("{OPEN_REQUESTS} tenmoku commands are already waiting"),
    })
}

fn answer(mut caller: &UnixStream, status: &Status) {
    let mut send = |status: &Status| -> io::Result<()> {
        caller.set_nonblocking(false)?;
        caller.set_write_timeout(Some(SEND_WAIT))?;
        caller.write_all(&encode(Kind::End, chan::CONTROL, 0, status)?)
    };
    if let Err(e) = send(status)
        && !matches!(e.kind(), ErrorKind::BrokenPipe | ErrorKind::ConnectionReset)
    {
        log!("can't answer a terminal's request: {e}");
    }
}

/// Reads `caller`'s request, makes it of the client, and gives how it
/// ended: one past [`OPEN_REQUESTS`] fails.
fn relay(link: &Link, open_now: &Arc<Mutex<usize>>, caller: &UnixStream) -> io::Result<Status> {
    caller.set_nonblocking(false)?;
    caller.set_read_timeout(Some(SEND_WAIT))?;
    let invalid = |why: &str| io::Error::new(ErrorKind::InvalidData, why.to_owned());
    let (header, bytes) = read_frame(&mut &*caller)?.ok_or_else(|| invalid("no request"))?;
    let op: ControlOp = match header {
        Header {
            kind: Kind::Request,
            chan: chan::CONTROL,
            ..
        } => body(&header, &bytes)?,
        _ => return Err(invalid("not a request")),
    };
    let ControlOp::OpenFiles(open) = &op else {
        return Err(invalid("not a request to open files"));
    };
    check(open)?;
    let Some(_slot) = Slot::take(open_now) else {
        return Ok(busy());
    };
    // Taken last: a request waits on no link.
    let mux = (link.lock().unwrap_or_else(|e| e.into_inner()))
        .as_ref()
        .map(|(_, mux)| mux.clone())
        .ok_or_else(|| io::Error::new(ErrorKind::NotConnected, "the window is reconnecting"))?;
    let request = mux
        .request(chan::CONTROL, &op)
        .map_err(|e| io::Error::new(ErrorKind::NotConnected, e))?;
    await_end(request, caller)
}

/// Waits for `request`'s end. The caller going cancels it, and its end is
/// still waited for: until then the client has it.
fn await_end(mut request: Stream, caller: &UnixStream) -> io::Result<Status> {
    let poll = Arc::new(Poller::new()?);
    caller.set_nonblocking(true)?;
    // SAFETY: the caller is deleted from the poller below, or before it's
    // last waited on.
    unsafe { poll.add_with_mode(caller, Ready::readable(0), PollMode::Level)? };
    let waker = Waker::from(Arc::new(Notify(poll.clone())));
    let mut cx = Context::from_waker(&waker);
    let mut events = Events::new();
    let mut watching = true;
    let ended = loop {
        match request.poll_recv(&mut cx) {
            Poll::Ready(Some(Event::End(status))) => break Ok(status),
            // An answer is an end alone.
            Poll::Ready(Some(Event::Data(_))) => continue,
            Poll::Ready(None) => break Ok(Status::LinkLost),
            Poll::Pending => {}
        }
        events.clear();
        match poll.wait(&mut events, None) {
            Err(e) if e.kind() != ErrorKind::Interrupted => break Err(e),
            _ => {}
        }
        if watching && !events.is_empty() && gone(caller) {
            request.cancel();
            let _ = poll.delete(caller);
            watching = false;
        }
    };
    if watching {
        let _ = poll.delete(caller);
    }
    ended
}

/// Whether the caller has hung up. It sends nothing after its request.
fn gone(mut caller: &UnixStream) -> bool {
    loop {
        match caller.read(&mut [0; 64]) {
            Ok(0) => return true,
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return e.kind() != ErrorKind::WouldBlock,
        }
    }
}

/// Fails for a request the client won't take.
fn check(open: &OpenFiles) -> io::Result<()> {
    if open.files.len() > OPEN_FILES
        || encoded_len(&ControlOp::OpenFiles(open.clone()))? > OPEN_BYTES
    {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            format!("too many files: at most {OPEN_FILES} open at once"),
        ));
    }
    Ok(())
}

/// Where a `tenmoku` command runs: what its terminal's environment says.
#[derive(Clone, Debug)]
pub struct Caller {
    /// [`SOCKET_ENV`].
    pub socket: PathBuf,
    /// [`WINDOW_ENV`].
    pub window: Option<u64>,
    /// The directory its paths are relative to.
    pub cwd: PathBuf,
}

impl Caller {
    /// This process's; `None` if it isn't in a remote terminal.
    pub fn from_env() -> io::Result<Option<Caller>> {
        let Some(socket) = std::env::var_os(SOCKET_ENV).filter(|socket| !socket.is_empty()) else {
            return Ok(None);
        };
        Ok(Some(Caller {
            socket: socket.into(),
            window: std::env::var(WINDOW_ENV)
                .ok()
                .and_then(|id| id.parse().ok()),
            cwd: logical_cwd()?,
        }))
    }
}

/// The working directory as the shell shows it, `$PWD`, if that is it: in a
/// project under a symlink, paths then stay under the window's root.
fn logical_cwd() -> io::Result<PathBuf> {
    let cwd = std::env::current_dir()?;
    let same = |pwd: &Path| {
        let (Ok(a), Ok(b)) = (fs::metadata(pwd), fs::metadata(&cwd)) else {
            return false;
        };
        (a.dev(), a.ino()) == (b.dev(), b.ino())
    };
    let pwd = std::env::var_os("PWD").map(PathBuf::from);
    let plain = |pwd: &PathBuf| pwd.is_absolute() && !has_parents(pwd) && same(pwd);
    Ok(pwd.filter(plain).unwrap_or(cwd))
}

/// What a command line asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cli {
    Help,
    Version,
    Open { files: Vec<OpenFile>, wait: bool },
}

const USAGE: &str = "\
Usage: tenmoku [--wait] [--] [path[:line[:column]] ...]

Opens each path in the Tenmoku window this terminal is in. A path that
doesn't exist is a new file, which saving creates, and a folder opens in a
window of its own. Lines and columns count from 1. A file really named a:1
opens as itself.

Options:
      --wait     Wait until the files' tabs have closed, then exit
  -h, --help     Print this help
  -V, --version  Print the version
      --         Treat everything after it as a path
";

/// Parses `args`, without the program's name, against `cwd`, as the app's
/// own command line does; `Err` with why it can't.
pub fn parse(args: impl IntoIterator<Item = OsString>, cwd: &Path) -> Result<Cli, String> {
    let mut files = Vec::new();
    let mut wait = false;
    let mut literal = false;
    for arg in args {
        let text = arg.to_string_lossy();
        match &*text {
            _ if literal => files.push(file(&arg, cwd)),
            "--" => literal = true,
            "-h" | "--help" => return Ok(Cli::Help),
            "-V" | "--version" => return Ok(Cli::Version),
            "--wait" => wait = true,
            // A lone `-` is no flag, here a file of that name.
            flag if flag.starts_with('-') && flag.len() > 1 => {
                return Err(format!("unknown flag {flag}"));
            }
            uri if uri.starts_with("ssh://") => {
                return Err(format!("{uri}: open it from Tenmoku's own machine"));
            }
            _ => files.push(file(&arg, cwd)),
        }
    }
    Ok(Cli::Open { files, wait })
}

/// `arg` as a path and position. The whole string wins if it exists, then
/// the string less its last `:number` (a file `a:1` at `a:1:2`). Otherwise
/// up to two such suffixes are the position, of a file that may be new.
fn file(arg: &OsStr, cwd: &Path) -> OpenFile {
    let at = |path: &OsStr, line, column| {
        let path = absolute(path, cwd);
        OpenFile {
            folder: path.is_dir(),
            path: PathBytes::from(&*path),
            line,
            column,
        }
    };
    let exists = |path: &OsStr| cwd.join(path).symlink_metadata().is_ok();
    if exists(arg) {
        return at(arg, None, None);
    }
    let Some((rest, last)) = number_suffix(arg) else {
        return at(arg, None, None);
    };
    match number_suffix(rest).filter(|_| !exists(rest)) {
        Some((path, line)) => at(path, Some(line), Some(last)),
        None => at(rest, Some(last), None),
    }
}

/// `arg` split at a final `:number`, where there's something before it. The
/// number is 1 or more, 0 clamping up and one too big to hold down.
fn number_suffix(arg: &OsStr) -> Option<(&OsStr, u32)> {
    let bytes = arg.as_bytes();
    let colon = bytes.iter().rposition(|byte| *byte == b':')?;
    let digits = std::str::from_utf8(&bytes[colon + 1..]).ok()?;
    if colon == 0 || digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let number = digits.parse().unwrap_or(u32::MAX).max(1);
    Some((OsStr::from_bytes(&bytes[..colon]), number))
}

fn has_parents(path: &Path) -> bool {
    path.components().any(|part| part == Component::ParentDir)
}

/// `path` against `cwd`, with no `.` or `..` left in it: a tab is known by
/// its path, and the client can't look at this host's folders. Symlinks stay
/// as given, but for those a `..` climbs out of.
fn absolute(path: &OsStr, cwd: &Path) -> PathBuf {
    let joined = cwd.join(path);
    // Also drops `.`s and doubled and trailing slashes.
    let joined = std::path::absolute(&joined).unwrap_or(joined);
    if !has_parents(&joined) {
        return joined;
    }
    let mut out = PathBuf::new();
    for part in joined.components() {
        if part == Component::ParentDir {
            if let Ok(real) = fs::canonicalize(&out) {
                out = real;
            }
            out.pop();
        } else {
            out.push(part);
        }
    }
    out
}

/// Asks `caller`'s session to open `files`, and waits for the answer; `Err`
/// with why they aren't open.
pub fn open(caller: &Caller, files: Vec<OpenFile>, wait: bool) -> Result<(), String> {
    let request = OpenFiles {
        window: caller.window,
        files,
        wait,
    };
    check(&request).map_err(|e| e.to_string())?;
    let mut socket = UnixStream::connect(&caller.socket).map_err(|e| {
        format!("the Tenmoku window this terminal was opened in isn't connected ({e})")
    })?;
    let ask = || -> io::Result<Status> {
        let request = ControlOp::OpenFiles(request);
        socket.write_all(&encode(Kind::Request, chan::CONTROL, 0, &request)?)?;
        match read_frame(&mut socket)? {
            Some((header, bytes)) if header.kind == Kind::End => Ok(body(&header, &bytes)?),
            _ => Ok(Status::LinkLost),
        }
    };
    match ask().map_err(|e| e.to_string())? {
        Status::Ok => Ok(()),
        Status::Cancelled => Err("Tenmoku cancelled it".into()),
        Status::LinkLost => Err("the connection to Tenmoku was lost".into()),
        Status::Error(e) => Err(e.message),
    }
}

/// `tenmoku-server --open <args>`: what the `tenmoku` command runs.
pub fn run(args: impl IntoIterator<Item = OsString>) -> ExitCode {
    let failed = |why: &str, code: u8| {
        eprintln!("{COMMAND}: {why}");
        ExitCode::from(code)
    };
    let caller = match Caller::from_env() {
        Ok(Some(caller)) => caller,
        Ok(None) => return failed("this isn't a terminal of a Tenmoku remote window", 1),
        Err(e) => return failed(&format!("no working directory: {e}"), 1),
    };
    match parse(args, &caller.cwd) {
        Ok(Cli::Help) => print!("{USAGE}"),
        Ok(Cli::Version) => println!("{COMMAND} {}", fe_remote_proto::BUILD),
        Ok(Cli::Open { files, wait }) => {
            if let Err(why) = open(&caller, files, wait) {
                return failed(&why, 1);
            }
        }
        Err(why) => {
            eprintln!("{COMMAND}: {why}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStringExt as _;

    fn opened(args: &[&str], cwd: &Path) -> Vec<(PathBuf, Option<u32>, Option<u32>)> {
        match parse(args.iter().map(OsString::from), cwd) {
            Ok(Cli::Open { files, .. }) => (files.into_iter())
                .map(|f| (f.path.to_path_buf(), f.line, f.column))
                .collect(),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_position_is_split_off_unless_the_whole_name_exists() {
        let dir = tempfile::tempdir().unwrap();
        let cwd = fs::canonicalize(dir.path()).unwrap();
        fs::write(cwd.join("a:1"), "").unwrap();
        let args = [
            "new.rs",
            "new.rs:3",
            "new.rs:3:4",
            "a:1",
            "a:1:2",
            ":7",
            "x:y",
        ];
        assert_eq!(
            opened(&args, &cwd),
            [
                (cwd.join("new.rs"), None, None),
                (cwd.join("new.rs"), Some(3), None),
                (cwd.join("new.rs"), Some(3), Some(4)),
                (cwd.join("a:1"), None, None),
                (cwd.join("a:1"), Some(2), None),
                (cwd.join(":7"), None, None),
                (cwd.join("x:y"), None, None),
            ]
        );
    }

    #[test]
    fn a_path_has_no_dots_and_climbs_out_of_the_folder_a_symlink_names() {
        let dir = tempfile::tempdir().unwrap();
        let cwd = fs::canonicalize(dir.path()).unwrap();
        fs::create_dir_all(cwd.join("real/inner")).unwrap();
        std::os::unix::fs::symlink(cwd.join("real/inner"), cwd.join("link")).unwrap();
        let paths: Vec<_> = opened(&["./a", "link/b", "link/../c", "gone/../d", "/../e"], &cwd)
            .into_iter()
            .map(|(path, ..)| path)
            .collect();
        assert_eq!(
            paths,
            [
                cwd.join("a"),
                cwd.join("link/b"),
                cwd.join("real/c"),
                cwd.join("d"),
                PathBuf::from("/e"),
            ]
        );
    }

    #[test]
    fn what_follows_a_double_dash_is_a_path_and_an_unknown_flag_is_an_error() {
        let cwd = Path::new("/nowhere");
        assert_eq!(
            opened(&["--", "--wait"], cwd),
            [(cwd.join("--wait"), None, None)]
        );
        assert_eq!(
            parse(["--waits".into()], cwd),
            Err("unknown flag --waits".into())
        );
        let not_utf8 = OsString::from_vec(b"\xff.rs:2".to_vec());
        let Ok(Cli::Open { files, .. }) = parse([not_utf8], cwd) else {
            panic!("a name that isn't UTF-8 opens");
        };
        assert_eq!(files[0].path.as_bytes(), b"/nowhere/\xff.rs");
    }

    #[test]
    fn a_quote_in_the_servers_path_is_quoted_in_the_script() {
        let script = script(Path::new("/it's/tenmoku-server"));
        assert_eq!(
            String::from_utf8(script).unwrap(),
            "#!/bin/sh\nexec '/it'\\''s/tenmoku-server' --open \"$@\"\n"
        );
    }
}
