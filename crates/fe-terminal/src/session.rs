//! A pty running a shell, and the VT grid its output draws.
//!
//! A `PtyLoop` owns the pty on its own thread: it reads the child's output
//! into the shared `Term`, writes queued input, and applies resizes. [`Terminal`] is the handle the app holds.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;

use alacritty_terminal::event::{Event, EventListener, OnResize, WindowSize};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Direction, Point};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::{self, Term, TermMode};
use alacritty_terminal::tty;
#[cfg(unix)]
use std::os::unix::net::UnixStream;

#[cfg(unix)]
use fe_host::{LinkNotice, LinkWatch, PtyStream};
use fe_host::{PtyEnds, PtyHost, PtyIo, PtySize};
#[cfg(unix)]
use rustix_openpty::rustix::termios::Winsize;

use crate::pty_loop::{GridTap, LoopSender, Msg, PtyLoop, lock};
use crate::search::{self, QueryError, TerminalMatch, TerminalQuery};
use crate::shell::{CommandBlock, CommandStatus, ShellState, UNBOUNDED_HISTORY};
use crate::snapshot::{self, Snapshot};
use crate::vi;

/// Hears the child's output as the pty reads it, every byte, before the
/// grid parses it ([`Terminal::spawn_tapped`]): on the pty's thread, so it
/// should be quick.
///
/// On Windows it hears the grid's text instead, a logical line row by row
/// as its rows go above the screen, with a `\n` where it ends, and the
/// screen's last lines as the session ends: ConPTY's bytes are its own
/// rendering of the child's output, which breaks a long line at every row
/// it scrolls (`GRID_TAP`). So there it hears no escapes, a line's trailing
/// blanks are trimmed, and a resize that ConPTY answers by drawing the
/// screen again may repeat its lines.
pub type OutputTap = Arc<dyn Fn(&[u8]) + Send + Sync>;

/// Whether a session's [`OutputTap`] hears the grid's lines rather than
/// the pty's bytes: where the pty is ConPTY.
pub(crate) const GRID_TAP: bool = cfg!(windows);

/// What to run and how much history to keep.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalOptions {
    /// The shell's working directory.
    pub cwd: PathBuf,
    /// The program and its arguments. `None` runs the user's login shell:
    /// `/usr/bin/login -flp $USER` on macOS, the passwd shell elsewhere.
    pub shell: Option<(String, Vec<String>)>,
    /// Lines of scrollback kept above the screen.
    pub scrollback: usize,
    /// What the child's environment adds to the one it inherits, over the
    /// terminal's own variables (`TERM` and the rest).
    pub env: BTreeMap<String, String>,
}

impl TerminalOptions {
    pub const DEFAULT_SCROLLBACK: usize = 10_000;

    /// The login shell in `cwd`, with the default scrollback.
    pub fn new(cwd: impl Into<PathBuf>) -> TerminalOptions {
        TerminalOptions {
            cwd: cwd.into(),
            shell: None,
            scrollback: Self::DEFAULT_SCROLLBACK,
            env: BTreeMap::new(),
        }
    }
}

/// The grid size in cells, and a cell's size in pixels (programs can ask for
/// the window's pixel size).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GridSize {
    pub cols: u16,
    pub rows: u16,
    pub cell_width: u16,
    pub cell_height: u16,
}

impl GridSize {
    fn window_size(self) -> WindowSize {
        WindowSize {
            num_lines: self.rows.max(1),
            num_cols: self.cols.max(2),
            cell_width: self.cell_width,
            cell_height: self.cell_height,
        }
    }
}

/// The grid dimensions `Term` sizes itself by.
struct TermSize {
    cols: usize,
    rows: usize,
}

impl From<GridSize> for TermSize {
    fn from(size: GridSize) -> TermSize {
        let size = size.window_size();
        TermSize {
            cols: usize::from(size.num_cols),
            rows: usize::from(size.num_lines),
        }
    }
}

impl Dimensions for TermSize {
    fn total_lines(&self) -> usize {
        self.rows
    }

    fn screen_lines(&self) -> usize {
        self.rows
    }

    fn columns(&self) -> usize {
        self.cols
    }
}

/// What the session reports to the app, on the channel [`Terminal::spawn`]
/// returns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalEvent {
    /// The grid changed; take a new [`Terminal::snapshot`]. Several changes
    /// may arrive as one.
    Wakeup,
    /// The program set the window title.
    Title(String),
    Bell,
    /// The session ended, with the child's exit code (`None` when a signal
    /// ended it, the code is unknown, or the session stopped on an error or
    /// was dropped). Sent once, after the child's last output is in the grid;
    /// the session is dead after it.
    Exited(Option<i32>),
    /// The program asked to copy this text to the clipboard (OSC 52).
    ClipboardStore(String),
    /// A remote pty's link is lost ([`Terminal::is_reconnecting`]).
    Reconnecting,
    /// A new link took the pty up: its output goes on where it stopped,
    /// unless [`TerminalEvent::Gap`] follows.
    Resumed,
    /// `lost` bytes of the output are gone: the emulator was reset, its
    /// scrollback kept, the loss said ([`Terminal::set_lost_output_line`])
    /// and the pty resized so the program redraws.
    Gap {
        lost: u64,
    },
    /// The pty was lost with its link; no exit status follows.
    LinkEnded,
}

/// How a selection grows from where it starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SelectionKind {
    /// Exactly the cells between the two ends.
    Simple,
    /// Whole words, split on whitespace and shell punctuation.
    Word,
    /// Whole lines.
    Line,
    /// The rectangle of cells between the two ends.
    Block,
}

/// Which half of a cell a selection point is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Side {
    Left,
    Right,
}

impl From<SelectionKind> for SelectionType {
    fn from(kind: SelectionKind) -> SelectionType {
        match kind {
            SelectionKind::Simple => SelectionType::Simple,
            SelectionKind::Word => SelectionType::Semantic,
            SelectionKind::Line => SelectionType::Lines,
            SelectionKind::Block => SelectionType::Block,
        }
    }
}

impl From<Side> for Direction {
    fn from(side: Side) -> Direction {
        match side {
            Side::Left => Direction::Left,
            Side::Right => Direction::Right,
        }
    }
}

/// Forwards `Term` and event-loop events to the app's channel, and answers
/// the ones the pty needs answered.
#[derive(Clone)]
pub(crate) struct Listener {
    events: async_channel::Sender<TerminalEvent>,
    /// The event loop's input, set once it exists (the `Term` it drives is
    /// built first).
    pty: Arc<OnceLock<LoopSender>>,
    size: Arc<Mutex<WindowSize>>,
    /// The child's exit code, from `ChildExit`, held until the loop has read
    /// the child's last output.
    exit_code: Arc<Mutex<Option<i32>>>,
    exited: Arc<AtomicBool>,
    /// The session's console title, kept to relabel when the prefix is learned.
    title: Arc<Mutex<TitleSlot>>,
}

/// A session's last raw console title and the label sent for it.
struct TitleSlot {
    events: async_channel::Sender<TerminalEvent>,
    raw: Option<String>,
    sent: String,
}

/// Every live session's title slot, for relabelling when [`TITLE_PREFIX`]
/// changes.
static TITLE_SLOTS: Mutex<Vec<std::sync::Weak<Mutex<TitleSlot>>>> = Mutex::new(Vec::new());

fn register_title_slot(slot: &Arc<Mutex<TitleSlot>>) {
    let mut slots = TITLE_SLOTS.lock().unwrap_or_else(|e| e.into_inner());
    slots.retain(|w| w.strong_count() > 0);
    slots.push(Arc::downgrade(slot));
}

/// Reruns every live session's raw title through the current prefix, sending
/// the ones whose label changed. Lock order: slot, then prefix.
fn relabel_titles() {
    let slots: Vec<_> = {
        let slots = TITLE_SLOTS.lock().unwrap_or_else(|e| e.into_inner());
        slots.iter().filter_map(std::sync::Weak::upgrade).collect()
    };
    for slot in slots {
        let mut slot = slot.lock().unwrap_or_else(|e| e.into_inner());
        let Some(raw) = slot.raw.clone() else {
            continue;
        };
        let mut prefix = TITLE_PREFIX
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let label = program_title(raw, &mut prefix);
        if label != slot.sent {
            slot.sent.clone_from(&label);
            let _ = slot.events.try_send(TerminalEvent::Title(label));
        }
    }
}

/// What Windows' console host puts before each title, learned from a
/// session's default one: `Administrator: ` when the app runs elevated, the
/// word localized. One for the process, as elevation is: a session whose
/// program sets a title before its console reports the default still has
/// it dropped.
static TITLE_PREFIX: Mutex<Option<String>> = Mutex::new(None);

impl Listener {
    fn write(&self, text: String) {
        // An empty write would stall alacritty's writer for good.
        if text.is_empty() {
            return;
        }
        if let Some(pty) = self.pty.get() {
            let _ = pty.send(Msg::Input(Cow::Owned(text.into_bytes())));
        }
    }

    fn send(&self, event: TerminalEvent) {
        // Unbounded, so this fails only once the app dropped the receiver.
        let _ = self.events.try_send(event);
    }

    /// Sends `Exited` once, with the code `ChildExit` reported, if any.
    fn exit(&self) {
        if !self.exited.swap(true, Ordering::SeqCst) {
            let code = *self.exit_code.lock().unwrap_or_else(|e| e.into_inner());
            self.send(TerminalEvent::Exited(code));
        }
    }
}

/// The title a session's program set, from `title`, the one its console
/// reports: empty for the console's own default, and without what Windows'
/// console host puts before every title. That prefix ([`TITLE_PREFIX`]) is
/// learned from a default title, and kept in `prefix`.
fn program_title(title: String, prefix: &mut Option<String>) -> String {
    if is_console_default_title(&title) {
        prefix.get_or_insert_with(String::new);
        return String::new();
    }
    if let Some((before, path)) = title.split_once(": ")
        && is_console_default_title(path)
    {
        *prefix = Some(format!("{before}: "));
        return String::new();
    }
    // cmd's `title` puts a space of its own after the prefix, so what
    // follows it is trimmed too.
    match prefix.as_deref() {
        Some(prefix) if !prefix.is_empty() => title
            .strip_prefix(prefix)
            .map_or_else(|| title.clone(), |rest| rest.trim_start().to_owned()),
        _ => title,
    }
}

/// Whether `title` is what Windows' console host titles a session whose
/// program set none: the path of the program's `.exe`, such as
/// `C:\WINDOWS\SYSTEM32\cmd.exe`. Never elsewhere.
fn is_console_default_title(title: &str) -> bool {
    let bytes = title.as_bytes();
    let drive =
        bytes.len() > 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\';
    cfg!(windows) && drive && title.to_ascii_lowercase().ends_with(".exe")
}

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        match event {
            Event::Wakeup => self.send(TerminalEvent::Wakeup),
            Event::Title(title) => {
                let mut slot = self.title.lock().unwrap_or_else(|e| e.into_inner());
                let mut prefix = TITLE_PREFIX.lock().unwrap_or_else(|e| e.into_inner());
                let before = prefix.clone();
                let label = program_title(title.clone(), &mut prefix);
                let learned = *prefix != before;
                drop(prefix);
                slot.raw = Some(title);
                slot.sent.clone_from(&label);
                self.send(TerminalEvent::Title(label));
                drop(slot);
                if learned {
                    relabel_titles();
                }
            }
            Event::ResetTitle => {
                let mut slot = self.title.lock().unwrap_or_else(|e| e.into_inner());
                slot.raw = None;
                slot.sent.clear();
                self.send(TerminalEvent::Title(String::new()));
            }
            Event::Bell => self.send(TerminalEvent::Bell),
            Event::ClipboardStore(_, text) => self.send(TerminalEvent::ClipboardStore(text)),
            Event::PtyWrite(text) => self.write(text),
            Event::TextAreaSizeRequest(format) => {
                let size = *self.size.lock().unwrap_or_else(|e| e.into_inner());
                self.write(format(size));
            }
            // The loop sends `ChildExit`, then reads the child's remaining
            // output, then sends `Exit`; `Exited` waits for the output.
            Event::ChildExit(status) => {
                *self.exit_code.lock().unwrap_or_else(|e| e.into_inner()) = status.code();
            }
            Event::Exit => self.exit(),
            // Clipboard reads and palette queries go unanswered for now: the
            // core has no clipboard or theme.
            Event::ClipboardLoad(..)
            | Event::ColorRequest(..)
            | Event::MouseCursorDirty
            | Event::CursorBlinkingChange => {}
        }
    }
}

/// This machine's ptys: the [`PtyHost`] whose pty [`Terminal::spawn`]
/// opens, as it opened its own before there was a host (D § 5). Its
/// [`PtyIo`] is [`PtyEnds::Native`], which only a [`Terminal`] can drive.
#[derive(Clone, Copy, Debug, Default)]
pub struct LocalPty;

/// What a session keeps of its pty's user end until its loop stops: on
/// Unix the end itself ([`LocalPty::open`]); a ConPTY has none.
#[cfg(unix)]
type UserEnd = std::os::fd::OwnedFd;
#[cfg(windows)]
type UserEnd = ();

/// A pty [`LocalPty`] opened, in its [`PtyEnds::Native`].
struct LocalOpened {
    pty: tty::Pty,
    user: UserEnd,
}

impl PtyHost for LocalPty {
    fn open(
        &self,
        shell: Option<(String, Vec<String>)>,
        cwd: &Path,
        env: HashMap<String, String>,
        size: PtySize,
    ) -> io::Result<PtyIo> {
        // alacritty's spawn ignores a failed `chdir`, which would run the shell
        // in the app's own directory.
        if !std::fs::metadata(cwd)?.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::NotADirectory,
                format!("{} is not a directory", cwd.display()),
            ));
        }
        // A directory the user cannot enter fails the same way. `access` asks
        // the OS without changing this process's cwd.
        #[cfg(unix)]
        rustix::fs::access(cwd, rustix::fs::Access::EXEC_OK)
            .map_err(|errno| io::Error::from_raw_os_error(errno.raw_os_error()))?;
        // Windows has no search permission to check: listing the directory
        // fails the same way for one the user cannot enter.
        #[cfg(windows)]
        std::fs::read_dir(cwd)?;
        let window_size = WindowSize {
            num_lines: size.rows,
            num_cols: size.cols,
            cell_width: size.cell_width,
            cell_height: size.cell_height,
        };
        let tty_options = tty::Options {
            shell: shell.map(|(program, args)| tty::Shell::new(program, args)),
            working_directory: Some(cwd.to_owned()),
            drain_on_exit: true,
            env,
            // Arguments are passed through as the C runtime parses them.
            #[cfg(windows)]
            escape_args: true,
        };
        // The pty is opened here rather than by `tty::new` so this side keeps a
        // handle on its user end until the event loop stops. Otherwise, on
        // Linux, a child that exits at once hangs up the pty before the loop
        // reads its output: the loop skips a readable event flagged HUP, and
        // its drain on exit drops bytes it read when the next read is EIO.
        #[cfg(unix)]
        let (pty, pid, user) = {
            let winsize = Winsize {
                ws_row: window_size.num_lines,
                ws_col: window_size.num_cols,
                ws_xpixel: window_size.num_cols.saturating_mul(window_size.cell_width),
                ws_ypixel: window_size
                    .num_lines
                    .saturating_mul(window_size.cell_height),
            };
            let pair = rustix_openpty::openpty(None, Some(&winsize))?;
            let user = pair.user.try_clone()?;
            let pty = tty::from_fd(&tty_options, 0, pair.controller, pair.user)?;
            let pid = pty.child().id();
            (pty, pid, user)
        };
        // A ConPTY has no user end to hold: alacritty opens it, and its output
        // pipe stays readable after the child exits until the pty is closed.
        #[cfg(windows)]
        let (pty, pid, user) = {
            let pty = tty::new(&tty_options, window_size, 0)?;
            let pid = pty
                .child_watcher()
                .pid()
                .map_or(0, std::num::NonZeroU32::get);
            (pty, pid, ())
        };
        Ok(PtyIo {
            pid,
            ends: PtyEnds::Native(Box::new(LocalOpened { pty, user })),
        })
    }
}

// The keys `PtyLoop` waits on a pty's data and its child's exit under:
// alacritty's, which its Unix `Pty` registers with and doesn't export.
#[cfg(unix)]
const STREAM_READ_WRITE_TOKEN: usize = 0;
#[cfg(unix)]
const STREAM_CHILD_EVENT_TOKEN: usize = 1;

/// A [`PtyStream`] as the pty loop drives it: alacritty's pty traits over
/// its sockets and control. Dropping it hangs the shell up.
#[cfg(unix)]
struct StreamPty(PtyStream);

#[cfg(unix)]
impl StreamPty {
    fn new(stream: PtyStream) -> io::Result<StreamPty> {
        stream.io.set_nonblocking(true)?;
        stream.exited.set_nonblocking(true)?;
        Ok(StreamPty(stream))
    }
}

#[cfg(unix)]
impl Drop for StreamPty {
    fn drop(&mut self) {
        self.0.control.kill();
    }
}

#[cfg(unix)]
impl tty::EventedReadWrite for StreamPty {
    type Reader = UnixStream;
    type Writer = UnixStream;

    unsafe fn register(
        &mut self,
        poll: &Arc<polling::Poller>,
        mut interest: polling::Event,
        mode: polling::PollMode,
    ) -> io::Result<()> {
        interest.key = STREAM_READ_WRITE_TOKEN;
        let exited = polling::Event::readable(STREAM_CHILD_EVENT_TOKEN);
        // SAFETY: both sockets are deregistered before they're dropped: the
        // loop deregisters the pty as it ends, and owns it until then.
        unsafe {
            poll.add_with_mode(&self.0.io, interest, mode)?;
            poll.add_with_mode(&self.0.exited, exited, polling::PollMode::Level)
        }
    }

    fn reregister(
        &mut self,
        poll: &Arc<polling::Poller>,
        mut interest: polling::Event,
        mode: polling::PollMode,
    ) -> io::Result<()> {
        interest.key = STREAM_READ_WRITE_TOKEN;
        let exited = polling::Event::readable(STREAM_CHILD_EVENT_TOKEN);
        poll.modify_with_mode(&self.0.io, interest, mode)?;
        poll.modify_with_mode(&self.0.exited, exited, polling::PollMode::Level)
    }

    fn deregister(&mut self, poll: &Arc<polling::Poller>) -> io::Result<()> {
        poll.delete(&self.0.io)?;
        poll.delete(&self.0.exited)
    }

    fn reader(&mut self) -> &mut UnixStream {
        &mut self.0.io
    }

    fn writer(&mut self) -> &mut UnixStream {
        &mut self.0.io
    }
}

#[cfg(unix)]
impl tty::EventedPty for StreamPty {
    fn next_child_event(&mut self) -> Option<tty::ChildEvent> {
        use std::io::Read as _;
        match (&self.0.exited).read(&mut [0]) {
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) =>
            {
                None
            }
            // A byte, the end (the host's side gone), or a socket that fails:
            // the shell is gone either way.
            _ => Some(tty::ChildEvent::Exited(self.0.control.exit_status())),
        }
    }
}

#[cfg(unix)]
impl OnResize for StreamPty {
    fn on_resize(&mut self, size: WindowSize) {
        self.0.control.resize(PtySize {
            rows: size.num_lines,
            cols: size.num_cols,
            cell_width: size.cell_width,
            cell_height: size.cell_height,
        });
    }
}

/// What a session's link notices are heard with.
#[derive(Clone, Default)]
struct Link {
    /// Set from [`LinkNotice::Reconnecting`] until the link is back or gone.
    down: Arc<AtomicBool>,
    /// Set once the host says anything at once
    /// ([`PtyControl::watch_link_now`]): that then says whether the link is
    /// down, and the notices in step with the output, which may be long
    /// behind, only where a gap falls and that the pty ended. A host that
    /// says nothing at once has them say both.
    #[cfg(unix)]
    told_at_once: Arc<AtomicBool>,
    /// Set once the link has been lost, for good.
    was_down: Arc<AtomicBool>,
    /// What a gap in the output says.
    lost_line: Arc<Mutex<String>>,
}

#[cfg(unix)]
impl Link {
    /// The watch for [`PtyControl::watch_link_now`].
    fn watch_now(self, listener: Listener) -> LinkWatch {
        Box::new(move |notice| {
            self.told_at_once.store(true, Ordering::SeqCst);
            self.say(&listener, notice);
        })
    }

    /// Takes up what `notice` says of the link being down.
    fn say(&self, listener: &Listener, notice: LinkNotice) {
        let down = matches!(notice, LinkNotice::Reconnecting);
        let event = match notice {
            LinkNotice::Reconnecting => Some(TerminalEvent::Reconnecting),
            LinkNotice::Resumed => Some(TerminalEvent::Resumed),
            // Said in step with the output.
            LinkNotice::Gap { .. } => return,
            LinkNotice::Ended => None,
        };
        self.down.store(down, Ordering::SeqCst);
        self.was_down.fetch_or(down, Ordering::SeqCst);
        if let Some(event) = event {
            listener.send(event);
        }
    }

    /// The [`LinkWatch`] that turns notices into the session's events.
    fn watch(self, listener: Listener, pty: LoopSender) -> LinkWatch {
        Box::new(move |notice| match notice {
            LinkNotice::Gap { lost } => {
                // The loop resets in step with the output: no more is
                // written until this returns, once the loop has dropped
                // `done` (or has stopped, dropping the message).
                let (done, waited) = std::sync::mpsc::channel();
                let line = lock(&self.lost_line).clone();
                let size = listener.size.clone();
                let _ = pty.send(Msg::Gap { line, size, done });
                let _ = waited.recv();
                listener.send(TerminalEvent::Gap { lost });
            }
            LinkNotice::Ended => {
                self.down.store(false, Ordering::SeqCst);
                listener.send(TerminalEvent::LinkEnded);
            }
            LinkNotice::Reconnecting | LinkNotice::Resumed => {
                if !self.told_at_once.load(Ordering::SeqCst) {
                    self.say(&listener, notice);
                }
            }
        })
    }
}

/// A session's parts before its pty's loop starts.
struct Parts {
    term: Arc<FairMutex<Term<Listener>>>,
    shell: Arc<Mutex<ShellState>>,
    unbounded: term::Config,
    listener: Listener,
    tap: Option<OutputTap>,
    grid: bool,
    pid: u32,
    link: Link,
}

impl Parts {
    /// Starts the loop on `pty`, holding `hold` until it stops. `watch` sets
    /// the pty's link up to be heard, before the loop runs.
    fn start<P, H>(
        self,
        pty: P,
        hold: H,
        watch: impl FnOnce(&mut P, Listener, LoopSender, Link),
    ) -> io::Result<Terminal>
    where
        P: tty::EventedPty + OnResize + Send + 'static,
        H: Send + 'static,
    {
        let Parts {
            term,
            shell,
            unbounded,
            listener,
            tap,
            grid,
            pid,
            link,
        } = self;
        let (event_loop, sender) =
            PtyLoop::new(term.clone(), shell.clone(), listener.clone(), pty)?;
        let (tap, grid_tap) = match tap {
            Some(tap) if grid => (None, Some(Arc::new(Mutex::new(GridTap::new(tap))))),
            tap => (tap, None),
        };
        let mut event_loop = event_loop.with_tap(tap).with_grid_tap(grid_tap.clone());
        let _ = listener.pty.set(sender.clone());
        #[cfg(unix)]
        watch(
            event_loop.pty_mut(),
            listener.clone(),
            sender.clone(),
            link.clone(),
        );
        #[cfg(windows)]
        let _ = (&mut event_loop, watch);
        let handle = event_loop.spawn()?;
        // `PtyLoop::spawn` hands the pty back through the join handle, so the
        // pty is dropped (hanging up and waiting for the child) by whichever
        // thread joins it. This thread does, so the app's never waits. If the
        // loop stopped on an error rather than the child's exit, `Exited` is
        // sent here, so the app never waits for it either.
        let reaper = listener.clone();
        let event_loop = std::thread::Builder::new()
            .name("fe-terminal pty".to_owned())
            .spawn(move || {
                drop(handle.join());
                drop(hold);
                reaper.exit();
            })
            .inspect_err(|_| {
                let _ = sender.send(Msg::Shutdown);
            })?;

        let terminal = Terminal {
            term,
            shell,
            unbounded,
            pty: sender,
            size: listener.size,
            pid,
            event_loop: Some(event_loop),
            grid_tap,
            link,
        };
        Ok(terminal)
    }
}

/// A running terminal session. Dropping it hangs up the child.
pub struct Terminal {
    pub(crate) term: Arc<FairMutex<Term<Listener>>>,
    /// What the shell reported. Locked after `term`.
    pub(crate) shell: Arc<Mutex<ShellState>>,
    /// The `Term`'s options with a history too long to fill, set while it
    /// resizes on the alternate screen: the only way to the hidden primary
    /// grid's limit.
    unbounded: term::Config,
    pty: LoopSender,
    size: Arc<Mutex<WindowSize>>,
    pid: u32,
    event_loop: Option<JoinHandle<()>>,
    /// The output tap, where it hears the grid ([`GRID_TAP`]). Locked after
    /// `shell`.
    grid_tap: Option<Arc<Mutex<GridTap>>>,
    link: Link,
}

impl Terminal {
    /// Starts `options`' shell on a new pty of `size`, on this machine
    /// ([`LocalPty`]).
    pub fn spawn(
        options: TerminalOptions,
        size: GridSize,
    ) -> io::Result<(Terminal, async_channel::Receiver<TerminalEvent>)> {
        Self::spawn_tapped(options, size, None)
    }

    /// [`Terminal::spawn`], with `tap` hearing all the child's output from
    /// its first byte, independent of what the grid and its scrollback keep.
    pub fn spawn_tapped(
        options: TerminalOptions,
        size: GridSize,
        tap: Option<OutputTap>,
    ) -> io::Result<(Terminal, async_channel::Receiver<TerminalEvent>)> {
        Self::spawn_on(&LocalPty, options, size, tap)
    }

    /// [`Terminal::spawn_tapped`], on a pty `host` opens: the window's
    /// (D § 5, docs/decisions/j8wvgszah0-remote-development.md).
    pub fn spawn_on(
        host: &dyn PtyHost,
        options: TerminalOptions,
        size: GridSize,
        tap: Option<OutputTap>,
    ) -> io::Result<(Terminal, async_channel::Receiver<TerminalEvent>)> {
        Self::spawn_hearing(host, options, size, tap, GRID_TAP)
    }

    /// [`Terminal::spawn_on`], with what a gap in the output is to say set
    /// before the link is heard, so one as the session starts says it too
    /// ([`Terminal::set_lost_output_line`]).
    pub fn spawn_on_saying(
        host: &dyn PtyHost,
        options: TerminalOptions,
        size: GridSize,
        tap: Option<OutputTap>,
        lost_line: &str,
    ) -> io::Result<(Terminal, async_channel::Receiver<TerminalEvent>)> {
        let link = Link::default();
        lost_line.clone_into(&mut lock(&link.lost_line));
        Self::spawn_linked(host, options, size, tap, GRID_TAP, link)
    }

    /// [`Terminal::spawn_on`], with `tap` hearing the grid's lines if
    /// `grid` ([`GridTap`]), else the pty's bytes.
    pub(crate) fn spawn_hearing(
        host: &dyn PtyHost,
        options: TerminalOptions,
        size: GridSize,
        tap: Option<OutputTap>,
        grid: bool,
    ) -> io::Result<(Terminal, async_channel::Receiver<TerminalEvent>)> {
        Self::spawn_linked(host, options, size, tap, grid, Link::default())
    }

    fn spawn_linked(
        host: &dyn PtyHost,
        options: TerminalOptions,
        size: GridSize,
        tap: Option<OutputTap>,
        grid: bool,
        link: Link,
    ) -> io::Result<(Terminal, async_channel::Receiver<TerminalEvent>)> {
        let (events, receiver) = async_channel::unbounded();
        let window_size = size.window_size();
        let title = Arc::new(Mutex::new(TitleSlot {
            events: events.clone(),
            raw: None,
            sent: String::new(),
        }));
        register_title_slot(&title);
        let listener = Listener {
            events,
            title,
            pty: Arc::new(OnceLock::new()),
            size: Arc::new(Mutex::new(window_size)),
            exit_code: Arc::new(Mutex::new(None)),
            exited: Arc::new(AtomicBool::new(false)),
        };

        // The loop trims history back to the scrollback (`ShellState`).
        let config = term::Config {
            scrolling_history: ShellState::term_history(options.scrollback),
            ..Default::default()
        };
        let unbounded = term::Config {
            scrolling_history: UNBOUNDED_HISTORY,
            ..config.clone()
        };
        let shell = Arc::new(Mutex::new(ShellState::new(options.scrollback)));
        let term = Term::new(config, &TermSize::from(size), listener.clone());
        let term = Arc::new(FairMutex::new(term));

        // The child's environment is set here, never with `tty::setup_env`,
        // which calls `env::set_var` in a multi-threaded process.
        let mut env = HashMap::from([
            ("TERM".to_owned(), "xterm-256color".to_owned()),
            ("COLORTERM".to_owned(), "truecolor".to_owned()),
            ("TERM_PROGRAM".to_owned(), "tenmoku".to_owned()),
        ]);
        env.extend(options.env);
        let pty_size = PtySize {
            rows: window_size.num_lines,
            cols: window_size.num_cols,
            cell_width: window_size.cell_width,
            cell_height: window_size.cell_height,
        };
        let PtyIo { pid, ends } = host.open(options.shell, &options.cwd, env, pty_size)?;
        let parts = Parts {
            term,
            shell,
            unbounded,
            listener,
            tap,
            grid,
            pid,
            link,
        };
        let terminal = match ends {
            PtyEnds::Native(native) => {
                let LocalOpened { pty, user } =
                    *native.downcast::<LocalOpened>().map_err(|_| {
                        io::Error::new(io::ErrorKind::InvalidInput, "a pty another terminal opened")
                    })?;
                parts.start(pty, user, |_, _, _, _| {})?
            }
            #[cfg(unix)]
            PtyEnds::Stream(stream) => parts.start(
                StreamPty::new(stream)?,
                (),
                |pty, listener, sender, link| {
                    let now = link.clone().watch_now(listener.clone());
                    pty.0.control.watch_link_now(now);
                    pty.0.control.watch_link(link.watch(listener, sender));
                },
            )?,
        };
        Ok((terminal, receiver))
    }

    /// The child's process id.
    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// Whether the pty's link is down: a remote pty between
    /// [`TerminalEvent::Reconnecting`] and its return. Known as soon as the
    /// host says, before the event is read.
    pub fn is_reconnecting(&self) -> bool {
        self.link.down.load(Ordering::SeqCst)
    }

    /// Whether the pty's link has been lost at any time since it opened.
    pub fn link_was_lost(&self) -> bool {
        self.link.was_down.load(Ordering::SeqCst)
    }

    /// What a gap in a remote pty's output says, on a dim line of its own
    /// ([`TerminalEvent::Gap`]): nothing while empty.
    pub fn set_lost_output_line(&self, line: &str) {
        line.clone_into(&mut lock(&self.link.lost_line));
    }

    /// Writes `bytes` to the pty, as typed or pasted, and scrolls to the
    /// bottom. Empty input does nothing.
    pub fn input(&self, bytes: impl Into<Cow<'static, [u8]>>) {
        let bytes = bytes.into();
        // An empty write would stall alacritty's writer for good.
        if bytes.is_empty() {
            return;
        }
        self.scroll_to_bottom();
        let _ = self.pty.send(Msg::Input(bytes));
    }

    /// Writes `bytes` to the pty without moving the view: for what the
    /// program asked for rather than what the user typed, such as mouse
    /// reports. Empty input does nothing, and all of it while the link is
    /// down ([`Terminal::is_reconnecting`]): a report would be stale.
    pub fn input_in_place(&self, bytes: impl Into<Cow<'static, [u8]>>) {
        let bytes = bytes.into();
        // An empty write would stall alacritty's writer for good.
        if bytes.is_empty() || self.is_reconnecting() {
            return;
        }
        let _ = self.pty.send(Msg::Input(bytes));
    }

    /// Resizes the grid and tells the child (SIGWINCH). Prompt marks follow
    /// their lines as a column change reflows them.
    pub fn resize(&self, size: GridSize) {
        let window_size = size.window_size();
        *self.size.lock().unwrap_or_else(|e| e.into_inner()) = window_size;
        let mut term = self.term.lock();
        let mut shell = lock(&self.shell);
        let mut grid_tap = self.grid_tap.as_deref().map(lock);
        let offset = term.grid().display_offset();
        let size = TermSize::from(size);
        // Rows, then columns, as alacritty does them, but one at a time: a
        // row change may drop blank rows at the bottom, and the marks follow
        // each. The history's limit is lifted for each, so a reflow keeps
        // every row: trimming it back counts the rows that go.
        let rows_first = TermSize {
            cols: term.columns(),
            rows: size.rows,
        };
        for step in [rows_first, size] {
            if (step.cols, step.rows) == (term.columns(), term.screen_lines()) {
                continue;
            }
            let anchors = shell.before_resize(&term);
            if let Some(grid_tap) = &mut grid_tap {
                grid_tap.before_resize(&term);
            }
            if term.mode().contains(TermMode::ALT_SCREEN) {
                // Until the primary grid shows again and is trimmed.
                term.set_options(self.unbounded.clone());
            } else {
                term.grid_mut().update_history(UNBOUNDED_HISTORY);
            }
            term.resize(step);
            // Before the shell state trims what the reflow put in history.
            if let Some(grid_tap) = &mut grid_tap {
                grid_tap.after_resize(&term);
            }
            shell.after_resize(&mut term, anchors);
        }
        shell.view_moved(offset, &term);
        // Trimming history back may have taken the vi cursor's text.
        vi::keep_in_view(&mut term);
        drop((grid_tap, shell, term));
        let _ = self.pty.send(Msg::Resize(window_size));
    }

    /// The working directory the shell last reported with OSC 7, if any
    /// (docs/terminal-shell-integration.md). It may not exist here: a shell
    /// over ssh reports the remote one.
    pub fn cwd(&self) -> Option<PathBuf> {
        lock(&self.shell).cwd()
    }

    /// Where the shell's foreground command is, as its OSC 133 marks last
    /// said (docs/terminal-shell-integration.md): idle until one is marked.
    pub fn command_status(&self) -> CommandStatus {
        lock(&self.shell).command()
    }

    /// Scrolls the view to the previous or next prompt (`forward`) the shell
    /// marked with OSC 133;A, putting its row at the top of the view as far
    /// as history allows. Back goes from the prompt last scrolled to, or
    /// with none from the shell's current one; forward from the one last
    /// scrolled to, and past the last to the bottom (with none, it does
    /// nothing). The view returning to
    /// the bottom forgets the prompt. Whether there was a prompt to go to.
    pub fn scroll_to_prompt(&self, forward: bool) -> bool {
        let mut term = self.term.lock();
        lock(&self.shell).scroll_to_prompt(&mut term, forward)
    }

    /// Scrolls the view by `lines`: negative moves back into history, positive
    /// toward the bottom.
    pub fn scroll(&self, lines: i32) {
        let mut term = self.term.lock();
        let offset = term.grid().display_offset();
        term.scroll_display(Scroll::Delta(lines.saturating_neg()));
        lock(&self.shell).view_moved(offset, &term);
    }

    /// Scrolls the view to the bottom, forgetting the prompt
    /// [`Terminal::scroll_to_prompt`] went to.
    pub fn scroll_to_bottom(&self) {
        let mut term = self.term.lock();
        if term.grid().display_offset() != 0 {
            term.scroll_display(Scroll::Bottom);
        }
        lock(&self.shell).forget();
    }

    /// A copy of the visible grid.
    pub fn snapshot(&self) -> Snapshot {
        snapshot::take(&self.term.lock())
    }

    /// The command blocks the shell marked with OSC 133 that have a row in
    /// view, oldest first, their rows relative to the view's top row
    /// (docs/terminal-shell-integration.md): none on the alternate screen.
    pub fn command_blocks(&self) -> Vec<CommandBlock> {
        let term = self.term.lock();
        lock(&self.shell).command_blocks(&term)
    }

    /// [`Terminal::snapshot`] and [`Terminal::command_blocks`] of the same
    /// moment, so the blocks' rows are the snapshot's.
    pub fn snapshot_with_blocks(&self) -> (Snapshot, Vec<CommandBlock>) {
        let term = self.term.lock();
        let blocks = lock(&self.shell).command_blocks(&term);
        (snapshot::take(&term), blocks)
    }

    /// The command line of block `id` ([`CommandBlock::id`]), from OSC
    /// 133;B to C: `None` once the block is gone, before its command runs,
    /// if the shell doesn't mark both, or on the alternate screen.
    pub fn command_text(&self, id: u64) -> Option<String> {
        let term = self.term.lock();
        lock(&self.shell).command_text(&term, id)
    }

    /// The command lines of the blocks that finished since block `after`
    /// ([`CommandBlock::id`]; `None` for all), oldest first, with their ids.
    pub fn finished_commands(&self, after: Option<u64>) -> Vec<(u64, String)> {
        lock(&self.shell).finished_commands(after)
    }

    /// What is typed at the live prompt, if the cursor is at the end of it
    /// and no program runs (OSC 133 B to the cursor): `None` on the
    /// alternate screen, in vi mode, or if the shell doesn't mark prompts.
    pub fn typed_command(&self) -> Option<String> {
        let term = self.term.lock();
        if term.mode().contains(alacritty_terminal::term::TermMode::VI) {
            return None;
        }
        lock(&self.shell).typed_command(&term)
    }

    /// The output of block `id` ([`CommandBlock::id`]) so far, from OSC
    /// 133;C to its end, of the rows still in history: `None` once the
    /// block is gone, before its command runs, or on the alternate screen.
    pub fn command_output(&self, id: u64) -> Option<String> {
        let term = self.term.lock();
        lock(&self.shell).command_output(&term, id)
    }

    /// All the output kept, scrollback and screen, top to bottom, wherever
    /// the view is scrolled: a line the grid wrapped is one line, and trailing
    /// blanks are trimmed.
    pub fn output_text(&self) -> String {
        let term = self.term.lock();
        let grid = term.grid();
        let start = Point::new(grid.topmost_line(), Column(0));
        let end = Point::new(grid.bottommost_line(), grid.last_column());
        term.bounds_to_string(start, end)
    }

    /// Starts a selection at viewport cell (`row`, `col`), replacing any other.
    pub fn select(&self, kind: SelectionKind, row: usize, col: usize, side: Side) {
        let mut term = self.term.lock();
        let point = viewport_point(&term, row, col);
        term.selection = Some(Selection::new(kind.into(), point, side.into()));
    }

    /// Moves the selection's moving end to viewport cell (`row`, `col`).
    pub fn extend_selection(&self, row: usize, col: usize, side: Side) {
        let mut term = self.term.lock();
        let point = viewport_point(&term, row, col);
        if let Some(selection) = term.selection.as_mut() {
            selection.update(point, side.into());
        }
    }

    /// Whether anything is selected, even blank cells.
    pub fn has_selection(&self) -> bool {
        (self.term.lock().selection.as_ref()).is_some_and(|selection| !selection.is_empty())
    }

    pub fn clear_selection(&self) {
        self.term.lock().selection = None;
    }

    /// The selected text, or `None` with nothing selected.
    pub fn selected_text(&self) -> Option<String> {
        self.term
            .lock()
            .selection_to_string()
            .filter(|text| !text.is_empty())
    }

    /// Finds `query`'s next match after the selection (or before it, when not
    /// `forward`), else from the cursor, wrapping through the whole history
    /// once. The match becomes the selection, and the view scrolls to its
    /// first line (to the bottom when that's on screen). With no match the
    /// selection and view stay as they were.
    pub fn find(
        &self,
        query: &TerminalQuery,
        forward: bool,
    ) -> Result<Option<TerminalMatch>, QueryError> {
        let mut term = self.term.lock();
        let offset = term.grid().display_offset();
        let found = search::find(&mut term, query, forward);
        lock(&self.shell).view_moved(offset, &term);
        found
    }

    /// `query`'s matches on the visible rows at the current display offset,
    /// top to bottom, at most 1,000: for highlighting them all.
    pub fn find_all_visible(
        &self,
        query: &TerminalQuery,
    ) -> Result<Vec<TerminalMatch>, QueryError> {
        search::find_all_visible(&self.term.lock(), query)
    }
}

/// The grid point at viewport cell (`row`, `col`), clamped to the viewport.
fn viewport_point<T>(term: &Term<T>, row: usize, col: usize) -> Point {
    let row = row.min(term.screen_lines() - 1);
    let col = col.min(term.columns() - 1);
    term::viewport_to_point(term.grid().display_offset(), Point::new(row, Column(col)))
}

impl Drop for Terminal {
    fn drop(&mut self) {
        // The event loop stops, and the pty thread drops the pty, which sends
        // SIGHUP and reaps the child. Nothing here waits for either.
        let _ = self.pty.send(Msg::Shutdown);
        drop(self.event_loop.take());
    }
}

#[cfg(test)]
mod console_title_tests {
    use super::{is_console_default_title, program_title};

    /// The labels `titles`, in order, come to as one session's.
    fn program_titles(titles: &[&str]) -> Vec<String> {
        let mut prefix = None;
        (titles.iter())
            .map(|title| program_title((*title).to_owned(), &mut prefix))
            .collect()
    }

    #[test]
    #[cfg(windows)]
    fn an_elevated_consoles_prefix_is_learned_and_dropped() {
        let titles = [
            r"Administrator: C:\Windows\SYSTEM32\cmd.exe",
            "Administrator: build",
            // As cmd's `title` sets it, elevated.
            "Administrator:  build: x",
            "other",
        ];
        assert_eq!(program_titles(&titles), ["", "build", "build: x", "other"]);
        // Not elevated, a title keeps its own colon.
        let titles = [r"C:\WINDOWS\system32\cmd.exe", "build: x"];
        assert_eq!(program_titles(&titles), ["", "build: x"]);
    }

    /// A listener with no pty, and its events.
    #[cfg(windows)]
    fn listener() -> (
        super::Listener,
        async_channel::Receiver<super::TerminalEvent>,
    ) {
        use std::sync::atomic::AtomicBool;
        use std::sync::{Arc, Mutex, OnceLock};
        let (events, rx) = async_channel::unbounded();
        let title = Arc::new(Mutex::new(super::TitleSlot {
            events: events.clone(),
            raw: None,
            sent: String::new(),
        }));
        super::register_title_slot(&title);
        let size = alacritty_terminal::event::WindowSize {
            num_lines: 1,
            num_cols: 1,
            cell_width: 1,
            cell_height: 1,
        };
        let listener = super::Listener {
            events,
            pty: Arc::new(OnceLock::new()),
            size: Arc::new(Mutex::new(size)),
            exit_code: Arc::new(Mutex::new(None)),
            exited: Arc::new(AtomicBool::new(false)),
            title,
        };
        (listener, rx)
    }

    #[test]
    #[cfg(windows)]
    fn a_title_before_any_default_loses_the_prefix_once_learned() {
        use alacritty_terminal::event::{Event, EventListener};
        let (a, a_rx) = listener();
        let (b, _b_rx) = listener();
        a.send_event(Event::Title("Administrator:  build".into()));
        b.send_event(Event::Title(
            r"Administrator: C:\Windows\system32\cmd.exe".into(),
        ));
        let mut last = None;
        while let Ok(super::TerminalEvent::Title(t)) = a_rx.try_recv() {
            last = Some(t);
        }
        assert_eq!(last.as_deref(), Some("build"));
    }

    #[test]
    fn titles_are_kept_without_a_console() {
        assert_eq!(program_titles(&["build: x", "y"]), ["build: x", "y"]);
        assert!(!is_console_default_title("Terminal 1"));
    }
}

#[cfg(all(test, unix))]
mod grid_tap_tests {
    use std::sync::{Arc, Mutex, mpsc};
    use std::time::Duration;

    use super::{GridSize, LocalPty, OutputTap, Terminal, TerminalEvent, TerminalOptions};

    fn size(cols: u16, rows: u16) -> GridSize {
        GridSize {
            cols,
            rows,
            cell_width: 8,
            cell_height: 16,
        }
    }

    /// A session hearing the grid ([`super::GridTap`]), resized over and
    /// over as its child writes and exits, hears each line whole and ends:
    /// the exit's last hearing takes the locks in a resize's order.
    #[test]
    fn a_grid_tapped_session_resized_as_it_exits_hears_its_lines_and_ends() {
        // ASCII: a resize while a line with wide chars is written can move
        // the grid's own cursor a cell (the decision file's known limits).
        let long: String = (0..320)
            .map(|block| format!("{:09}|", block * 10))
            .collect();
        let script = format!("printf '%s\\n' first '{long}' last");
        for round in 0..20 {
            let dir = tempfile::tempdir().unwrap();
            let options = TerminalOptions {
                cwd: dir.path().to_owned(),
                shell: Some(("/bin/sh".to_owned(), vec!["-c".to_owned(), script.clone()])),
                scrollback: 0,
                env: Default::default(),
            };
            let heard = Arc::new(Mutex::new(Vec::new()));
            let tap: OutputTap = Arc::new({
                let heard = heard.clone();
                move |bytes: &[u8]| heard.lock().unwrap().extend_from_slice(bytes)
            });
            let (terminal, events) =
                Terminal::spawn_hearing(&LocalPty, options, size(80, 24), Some(tap), true).unwrap();
            let (done, ended) = mpsc::channel();
            std::thread::spawn(move || {
                let sizes = [size(37, 7), size(80, 24), size(113, 30)];
                let code = (0..).find_map(|i| {
                    if let Ok(TerminalEvent::Exited(code)) = events.try_recv() {
                        return Some(code);
                    }
                    terminal.resize(sizes[i % sizes.len()]);
                    None
                });
                let _ = done.send(code.flatten());
            });
            let code = ended
                .recv_timeout(Duration::from_secs(20))
                .unwrap_or_else(|_| panic!("round {round}: resizing and exiting deadlocked"));
            assert_eq!(code, Some(0), "round {round}");
            let heard = String::from_utf8(heard.lock().unwrap().clone()).unwrap();
            let lines: Vec<&str> = heard.lines().collect();
            assert_eq!(lines, ["first", &long, "last"], "round {round}");
        }
    }
}
