//! Remote windows (docs/decisions/j8wvgszah0-remote-development.md § 6,
//! § 11; docs/designs/remote-development.md § 1, § 3, § 4): a window whose
//! root is an `ssh://` location works through a [`RemoteHost`] on that
//! host's connection, which every window on the host shares.
//!
//! - **The link.** Each host has one [`RemoteLink`] while a window on it
//!   is open: its connection, where the connect is ([`PillState`], which
//!   the window's [`RemotePill`] shows), and the connection log for Show
//!   Log. A window's hosts are the link's from the start
//!   ([`remote_hosts`]): until the first connect finishes, a call to its
//!   files, watch or search waits for it (they run off the UI thread, as
//!   their traits say), and a pty or process start, which may be the UI
//!   thread's, fails at once. A connect that fails, or is cancelled, fails
//!   them. The connection goes once the host's last window closes.
//! - **The connect** runs once a window joins the link ([`attach_remote`]):
//!   the system ssh, its sign-in prompts in that window as git's are
//!   ([`crate::git_askpass`]), installing the server from
//!   `remote.dev_server`, read from user settings, or the release download.
//!   The steps are the pill's Connecting and Installing. A failure is
//!   Disconnected, with a notice of why; the link dropping is Disconnected
//!   too, and its window's calls fail until Reconnect (reconnecting with
//!   resume is T1991, which drives Reconnecting).
//! - **Ways in** ([`open_remote`]): the CLI's and the IPC handoff's
//!   `ssh://` targets, a remote recent, and a window remote at the last
//!   quit. A location some window is on already brings that window up.
//!   Otherwise a window opens on it through the app's opener
//!   ([`set_remote_window_opener`]), in Connecting. A location that turns
//!   out to be a file once the host answers opens in the window on a
//!   folder above it on that host, else in a new window on its folder,
//!   and the window opened for it closes; with the host connected
//!   already, that's asked before any window opens.
//! - **The window** records its location in Open Recent (in place of the
//!   host path its open recorded as a local folder) and in its saved
//!   layout, so the next launch reopens it remote.
//!
//! Remote hosts are unix's ([`fe_remote_client`]): elsewhere a remote
//! location says it can't be opened.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

use fe_host::{HostId, HostSet, ProjectLocation, RemotePath};
use fe_remote_client::{Connection, Failed, State};
use gpui::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, EntityId, Global, Task, WeakEntity,
    Window, WindowHandle,
};
use kiln_l10n::{tr, verbatim};

use crate::{
    Workbench,
    remote_pill::{PillAction, PillState, RemotePill},
};

/// What a connect is given ([`Dialer`]).
pub struct Dial {
    pub host: HostId,
    /// The root of the window the connect is for, which the handshake
    /// names.
    pub path: RemotePath,
    /// Where ssh's sign-in prompts go: the window's, as git's do. The
    /// connect reports Needs sign-in while one waits.
    pub sign_in: Option<fe_remote_client::SignIn>,
    /// `remote.dev_server`, from user settings.
    pub dev_server: Option<PathBuf>,
    /// Told each step, from the connect's threads.
    pub on_state: Arc<dyn Fn(PillState) + Send + Sync>,
}

/// Connects to a host, blocking until connected or failed: ssh
/// ([`ssh_dialer`]), or a test's link.
pub type Dialer = Arc<dyn Fn(Dial) -> Result<Connection, Failed> + Send + Sync>;

struct DialerGlobal(Dialer);

impl Global for DialerGlobal {}

/// Has remote windows connect through `dialer` in place of ssh.
#[doc(hidden)]
pub fn set_dialer(cx: &mut App, dialer: Dialer) {
    cx.set_global(DialerGlobal(dialer));
}

fn dialer(cx: &App) -> Dialer {
    match cx.try_global::<DialerGlobal>() {
        Some(DialerGlobal(dialer)) => dialer.clone(),
        None => ssh_dialer(),
    }
}

/// What opens a window on a remote location: the app's, which gives it
/// its saved layout and settings.
type Opener = Rc<dyn Fn(ProjectLocation, &mut App) -> Option<WindowHandle<Workbench>>>;

struct OpenerGlobal(Opener);

impl Global for OpenerGlobal {}

/// Has [`open_remote`] open a window on a remote location through `open`,
/// which builds it with [`remote_hosts`] and [`attach_remote`].
pub fn set_remote_window_opener(
    cx: &mut App,
    open: impl Fn(ProjectLocation, &mut App) -> Option<WindowHandle<Workbench>> + 'static,
) {
    cx.set_global(OpenerGlobal(Rc::new(open)));
}

/// The step of a connect `state` is, as the pill shows it: `None` for
/// `Connected`, which the connect's end says.
pub fn pill_state_of(state: &State) -> Option<PillState> {
    Some(match state {
        State::Connecting | State::Probing(_) | State::Reinstalling { .. } | State::Starting => {
            PillState::Connecting
        }
        State::SigningIn { .. } => PillState::NeedsSignIn,
        State::Uploading { sent, total } => PillState::Installing {
            percent: percent(*sent, Some(*total)),
        },
        State::Connected => return None,
    })
}

/// `done` of `total` as a whole percentage, if `total` is known.
fn percent(done: u64, total: Option<u64>) -> Option<u8> {
    let total = total.filter(|&total| total > 0)?;
    Some((done.min(total) * 100 / total) as u8)
}

/// A remote path as a window's root and its files' paths are held: its
/// bytes, as paths in a remote window are (D § 6).
pub fn root_path(path: &RemotePath) -> PathBuf {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt as _;
        PathBuf::from(std::ffi::OsStr::from_bytes(path.as_bytes()))
    }
    #[cfg(not(unix))]
    PathBuf::from(path.to_string())
}

/// What runs once a link connects.
type Then = Box<dyn FnOnce(&mut App)>;

/// A host's connection, shared by every window on it.
pub(crate) struct RemoteLink {
    host: HostId,
    /// The root the connect's handshake names: the first window's.
    path: RemotePath,
    state: PillState,
    /// What its windows' hosts call through.
    #[cfg(unix)]
    pending: Arc<pending::Pending>,
    #[cfg(unix)]
    conn: Option<fe_remote_client::Conn>,
    /// The connect's steps and how it ended, until there's a connection,
    /// whose own log Show Log shows then; once that connection has gone,
    /// its log, kept, and how it went.
    log: String,
    /// Counts connects, so the end of one cancelled or overtaken is
    /// dropped.
    attempt: u64,
    dialing: bool,
    /// Nothing has connected it, or tried to.
    fresh: bool,
    /// The windows on it, each with its workbench.
    windows: Vec<(AnyWindowHandle, WeakEntity<Workbench>)>,
    /// The window whose askpass the connect asks through.
    prompting: Option<AnyWindowHandle>,
    /// What runs once it's connected: the checks of roots that may be
    /// files.
    on_connected: Vec<Then>,
    _dial: Option<Task<()>>,
    /// Waits for the link to drop. Dropped, it lets the connection go.
    _lost: Option<Task<()>>,
}

impl RemoteLink {
    fn new(host: HostId, path: RemotePath) -> Self {
        Self {
            host,
            path,
            state: PillState::Connecting,
            #[cfg(unix)]
            pending: Arc::default(),
            #[cfg(unix)]
            conn: None,
            log: String::new(),
            attempt: 0,
            dialing: false,
            fresh: true,
            windows: Vec::new(),
            prompting: None,
            on_connected: Vec::new(),
            _dial: None,
            _lost: None,
        }
    }

    /// The host as typed: what the pill and its words name.
    pub(crate) fn host_label(&self) -> String {
        self.host.destination()
    }

    /// The pill's state, with the heartbeat's latest round trip while
    /// connected.
    pub(crate) fn pill_state(&self) -> PillState {
        match &self.state {
            #[cfg(unix)]
            PillState::Connected { rtt, ports } => PillState::Connected {
                rtt: (self.conn.as_ref())
                    .and_then(|conn| conn.current())
                    .and_then(|connection| connection.mux().rtt())
                    .map(|rtt| rtt.latest)
                    .or(*rtt),
                ports: *ports,
            },
            state => state.clone(),
        }
    }

    /// Puts the pill in `state`: what reconnecting (T1991) and the port
    /// forwards (phase 10) report.
    pub(crate) fn set_state(&mut self, state: PillState, cx: &mut Context<Self>) {
        self.state = state;
        cx.notify();
        cx.refresh_windows();
    }

    /// The connection log: the connection's own once connected (ssh's
    /// stderr and the bootstrap's transcript), else the connect's.
    pub(crate) fn log(&self) -> String {
        #[cfg(unix)]
        if let Some(connection) = self.conn.as_ref().and_then(|conn| conn.current()) {
            let log = connection.log();
            if !log.is_empty() {
                return log;
            }
        }
        self.log.clone()
    }

    fn note(&mut self, line: impl AsRef<str>) {
        self.log.push_str(line.as_ref());
        self.log.push('\n');
    }

    /// The hosts its windows work through.
    fn hosts(&self) -> HostSet {
        #[cfg(unix)]
        {
            pending::host_set(&self.pending)
        }
        #[cfg(not(unix))]
        crate::local_hosts()
    }

    /// Connects, unless it's connected or connecting, with ssh's prompts
    /// in `prompting`.
    fn connect(&mut self, prompting: Option<AnyWindowHandle>, cx: &mut Context<Self>) {
        if self.dialing || self.is_connected() {
            return;
        }
        self.fresh = false;
        self.attempt += 1;
        self.dialing = true;
        self.prompting = prompting;
        self.state = PillState::Connecting;
        self.log.clear();
        #[cfg(unix)]
        self.pending.wait();
        cx.notify();
        cx.refresh_windows();
        let (states, stepped) = async_channel::unbounded();
        let on_state: Arc<dyn Fn(PillState) + Send + Sync> = Arc::new(move |state| {
            states.try_send(state).ok();
        });
        let sign_in = prompting.and_then(|window| {
            let workbench = (self.windows.iter())
                .find(|(w, _)| *w == window)
                .map(|(_, workbench)| workbench.clone())?;
            let prompter = crate::git_askpass::prompter(workbench, window, cx)?;
            Some(fe_remote_client::SignIn {
                helper: prompter.helper,
                dir: prompter.dir,
                answer: signing_in(prompter.answer, on_state.clone()),
            })
        });
        let dev_server = (cx.try_global::<kiln::GlobalSettings<fe_config::Settings>>())
            .and_then(|settings| settings.settings().remote.dev_server.clone());
        let dial = Dial {
            host: self.host.clone(),
            path: self.path.clone(),
            sign_in,
            dev_server,
            on_state,
        };
        let dialer = dialer(cx);
        let connecting = cx.background_spawn(async move { dialer(dial) });
        let attempt = self.attempt;
        self._dial = Some(cx.spawn(async move |link, cx| {
            use futures::FutureExt as _;
            let mut connecting = connecting.fuse();
            let ended = loop {
                futures::select_biased! {
                    ended = connecting => break ended,
                    state = stepped.recv().fuse() => match state {
                        Ok(state) => {
                            let stepped = |link: &mut Self, cx: &mut Context<Self>| link.step(attempt, state, cx);
                            if link.update(cx, stepped).is_err() {
                                return;
                            }
                        }
                        // The connect is over: its end is next.
                        Err(_) => break connecting.await,
                    },
                }
            };
            // The steps it reported first.
            while let Ok(state) = stepped.try_recv() {
                (link.update(cx, |link, cx| link.step(attempt, state, cx))).ok();
            }
            (link.update(cx, |link, cx| link.ended(attempt, ended, cx))).ok();
        }));
    }

    fn is_connected(&self) -> bool {
        matches!(self.state, PillState::Connected { .. })
    }

    /// A step of connect `attempt`, if it's still the one running.
    fn step(&mut self, attempt: u64, state: PillState, cx: &mut Context<Self>) {
        if attempt != self.attempt || !self.dialing {
            return;
        }
        if self.state != state {
            self.note(format!("{state:?}"));
            self.state = state;
            cx.notify();
            cx.refresh_windows();
        }
    }

    /// Connect `attempt` ended: connected, or why not.
    fn ended(&mut self, attempt: u64, ended: Result<Connection, Failed>, cx: &mut Context<Self>) {
        if attempt != self.attempt || !self.dialing {
            // Cancelled meanwhile: the connection goes as it drops.
            if let Ok(connection) = ended {
                cx.background_spawn(async move { connection.close() })
                    .detach();
            }
            return;
        }
        self.dialing = false;
        match ended {
            Ok(connection) => self.connected(connection, cx),
            Err(failed) => {
                let error = failed.error.to_string();
                self.log = failed.log;
                self.note(&error);
                log::warn!("can't connect to {}: {error}", self.host);
                self.disconnected(cx);
                let title = tr!("workbench-remote-cant-connect", host = self.host_label());
                Workbench::notify(cx, log::Level::Error, title.to_string(), Some(error));
            }
        }
        cx.notify();
        cx.refresh_windows();
    }

    #[cfg(unix)]
    fn connected(&mut self, connection: Connection, cx: &mut Context<Self>) {
        use fe_remote_client::{Conn, RemoteHost};
        let conn = match self.conn.take() {
            Some(conn) => {
                conn.reconnected(connection);
                conn
            }
            None => Conn::new(connection),
        };
        self.pending.ready(RemoteHost::new(conn.clone()));
        // The connection's log has the connect's transcript from here.
        self.log.clear();
        let current = conn.current();
        self.conn = Some(conn);
        self.state = PillState::Connected {
            rtt: None,
            ports: 0,
        };
        // The link dropping: until T1991 resumes the session, the window
        // is disconnected.
        let attempt = self.attempt;
        self._lost = current.map(|connection| {
            cx.spawn(async move |link, cx| {
                let lost = connection.mux().lost_async().await;
                drop(connection);
                (link.update(cx, |link, cx| {
                    if link.attempt == attempt && link.is_connected() {
                        link.note(format!(verbatim!("the link was lost: {:?}"), lost));
                        link.disconnected(cx);
                    }
                }))
                .ok();
            })
        });
        for then in std::mem::take(&mut self.on_connected) {
            cx.defer(then);
        }
    }

    #[cfg(not(unix))]
    fn connected(&mut self, connection: Connection, _: &mut Context<Self>) {
        connection.close();
    }

    /// No connection, and none being made: its windows' calls fail.
    fn disconnected(&mut self, cx: &mut Context<Self>) {
        self.dialing = false;
        self.state = PillState::Disconnected;
        self._lost = None;
        self.on_connected.clear();
        #[cfg(unix)]
        {
            if let Some(conn) = &self.conn {
                // Its log, ssh's stderr and the bootstrap's, is what's
                // wanted now: keep it past the connection.
                if let Some(connection) = conn.current() {
                    let kept = connection.log();
                    let notes = std::mem::replace(&mut self.log, kept);
                    self.log.push_str(&notes);
                }
                conn.disconnected();
            }
            self.pending.failed();
        }
        cx.notify();
        cx.refresh_windows();
    }

    /// Stops the connect in progress, or hangs up.
    pub(crate) fn disconnect(&mut self, cx: &mut Context<Self>) {
        self.attempt += 1;
        self.note("disconnected");
        self.disconnected(cx);
    }

    /// Runs `then` once connected: at once if it is.
    fn when_connected(&mut self, then: impl FnOnce(&mut App) + 'static, cx: &mut Context<Self>) {
        if self.is_connected() {
            cx.defer(then);
        } else {
            self.on_connected.push(Box::new(then));
        }
    }

    /// The host's files, once connected.
    #[cfg(unix)]
    fn ready_host(&self) -> Option<fe_remote_client::RemoteHost> {
        self.is_connected()
            .then(|| self.pending.ready_host())
            .flatten()
    }
}

/// The links, by host, while a window is on each.
#[derive(Default)]
struct Links(HashMap<HostId, Entity<RemoteLink>>);

impl Global for Links {}

/// Each remote window's pill, by its workbench.
#[derive(Default)]
struct Pills(HashMap<EntityId, Entity<RemotePill>>);

impl Global for Pills {}

/// `host`'s link, made for a window on `path` if there's none.
fn link_for(host: &HostId, path: &RemotePath, cx: &mut App) -> Entity<RemoteLink> {
    if let Some(link) = cx.default_global::<Links>().0.get(host) {
        return link.clone();
    }
    let link = cx.new(|_| RemoteLink::new(host.clone(), path.clone()));
    cx.default_global::<Links>()
        .0
        .insert(host.clone(), link.clone());
    link
}

/// `host`'s link, if a window is on it.
pub(crate) fn link_of(host: &HostId, cx: &App) -> Option<Entity<RemoteLink>> {
    cx.try_global::<Links>()?.0.get(host).cloned()
}

/// The hosts a window on the remote `location` works through: its host's
/// link's, shared by every window on it. Local hosts for a local one.
pub fn remote_hosts(location: &ProjectLocation, cx: &mut App) -> HostSet {
    match location {
        ProjectLocation::Remote { host, path } => link_for(host, path, cx).read(cx).hosts(),
        ProjectLocation::Local(_) => crate::local_hosts(),
    }
}

/// Starts connecting the link of the remote `location`'s host, with no
/// window to ask sign-ins in: for tests, which connect before a window's
/// background reads, run on the test thread, would wait on it.
#[cfg(test)]
pub(crate) fn connect_remote(location: &ProjectLocation, cx: &mut App) -> Entity<RemoteLink> {
    let ProjectLocation::Remote { host, path } = location else {
        panic!("{location} isn't remote");
    };
    let link = link_for(host, path, cx);
    link.update(cx, |link, cx| link.connect(None, cx));
    link
}

/// Joins `workbench`, a window on a remote location in `window`, to its
/// host's link: the pill shows in its title bar, its location goes in Open
/// Recent and its saved layout, and the link connects if it hasn't, with
/// ssh's prompts here. Once the host answers, a root that's a file opens
/// in a window on a folder instead. The link lets its connection go as
/// its last window goes. Nothing for a local window.
pub fn attach_remote(workbench: &Entity<Workbench>, window: &mut Window, cx: &mut App) {
    let Some(ProjectLocation::Remote { host, path }) = workbench.read(cx).location().cloned()
    else {
        return;
    };
    let location = ProjectLocation::Remote {
        host: host.clone(),
        path: path.clone(),
    };
    let link = link_for(&host, &path, cx);
    let handle = window.window_handle();
    let weak = workbench.downgrade();
    let id = workbench.entity_id();
    let pill = cx.new(|cx| RemotePill::new(link.clone(), weak.clone(), cx));
    cx.default_global::<Pills>().0.insert(id, pill.clone());
    // Where no unified title bar draws it (Linux), the row with the menu
    // bar does.
    let drawn = (pill.downgrade(), weak.clone());
    kiln_shell::window_frame::set_top_row_leading(
        window,
        Some(Rc::new(move |_, cx| {
            use gpui::{IntoElement as _, ParentElement as _, Styled as _};
            let (pill, workbench) = &drawn;
            let unified = workbench
                .upgrade()
                .is_some_and(|w| w.read(cx).own_title_bar);
            match pill.upgrade().filter(|_| !unified) {
                Some(pill) => gpui::div().pl_2().child(pill).into_any_element(),
                None => gpui::Empty.into_any_element(),
            }
        })),
        cx,
    );
    workbench.update(cx, |workbench, cx| workbench.record_remote_root(cx));
    crate::workbench::recent_picker::record_location(location.clone(), cx);
    let released = link.downgrade();
    cx.observe_release(workbench, move |_, cx| {
        cx.default_global::<Pills>().0.remove(&id);
        let Some(link) = released.upgrade() else {
            return;
        };
        let last = link.update(cx, |link, cx| {
            link.windows.retain(|(w, _)| *w != handle);
            if link.windows.is_empty() {
                link.disconnect(cx);
                return true;
            }
            false
        });
        if last {
            let host = link.read(cx).host.clone();
            let links = cx.default_global::<Links>();
            if links.0.get(&host) == Some(&link) {
                links.0.remove(&host);
            }
        }
    })
    .detach();
    link.update(cx, |link, cx| {
        link.windows.push((handle, weak.clone()));
        if link.fresh {
            link.connect(Some(handle), cx);
        }
        let check = location.clone();
        link.when_connected(move |cx| check_root(weak, handle, check, cx), cx);
    });
}

/// The pill entity of `workbench`'s window, if it's remote.
pub(crate) fn pill_entity(workbench: EntityId, cx: &App) -> Option<Entity<RemotePill>> {
    cx.try_global::<Pills>()?.0.get(&workbench).cloned()
}

/// Puts the link of the remote `location`'s host in `state` without
/// connecting it, for a window that shows it: the screenshots' pills. Its
/// windows' calls fail at once, nothing being connected.
#[doc(hidden)]
pub fn show_remote_state(location: &ProjectLocation, state: PillState, cx: &mut App) {
    let ProjectLocation::Remote { host, path } = location else {
        return;
    };
    let link = link_for(host, path, cx);
    link.update(cx, |link, cx| {
        link.fresh = false;
        #[cfg(unix)]
        link.pending.failed();
        link.set_state(state, cx);
    });
}

/// Opens the remote `location`: see the module docs. A location some
/// window is on brings it up.
pub fn open_remote(location: ProjectLocation, cx: &mut App) {
    let ProjectLocation::Remote { host, path } = &location else {
        return;
    };
    if let Some(window) = window_on(&location, cx) {
        window
            .update(cx, |_, window, _| window.activate_window())
            .ok();
        return;
    }
    if !cfg!(unix) {
        cant_open(
            &location,
            tr!("workbench-remote-unsupported").to_string(),
            cx,
        );
        return;
    }
    #[cfg(unix)]
    if let Some(remote) = link_of(host, cx).and_then(|link| link.read(cx).ready_host()) {
        // Connected: a file is known before a window opens.
        let at = root_path(path);
        let stat = cx.background_spawn(async move {
            use fe_host::FsHost as _;
            remote.stat(&at)
        });
        let location = location.clone();
        cx.spawn(async move |cx| {
            let file = matches!(stat.await, Ok(Some(stat)) if stat.kind == fe_host::FileKind::File);
            cx.update(|cx| match file {
                true => open_file(&location, None, cx),
                // Another open of it may have got there while this one
                // asked: its window, then.
                false => match window_on(&location, cx) {
                    Some(window) => {
                        drop(window.update(cx, |_, window, _| window.activate_window()))
                    }
                    None => drop(open_window(location, cx)),
                },
            });
        })
        .detach();
        return;
    }
    let _ = (host, path);
    open_window(location, cx);
}

/// Opens a window on `location` through the app's opener.
fn open_window(location: ProjectLocation, cx: &mut App) -> Option<WindowHandle<Workbench>> {
    let Some(OpenerGlobal(open)) = cx.try_global::<OpenerGlobal>() else {
        cant_open(&location, tr!("workbench-remote-no-opener").to_string(), cx);
        return None;
    };
    let window = open.clone()(location, cx)?;
    window
        .update(cx, |_, window, _| window.activate_window())
        .ok();
    Some(window)
}

/// Says `location` can't be opened, and why.
fn cant_open(location: &ProjectLocation, why: String, cx: &mut App) {
    let path = location.to_string();
    log::error!("cannot open {path}: {why}");
    let title = tr!("workbench-project-cant-open-folder", path = &path);
    Workbench::notify(cx, log::Level::Error, title.to_string(), Some(why));
}

/// The window on `location`, if one is.
fn window_on(location: &ProjectLocation, cx: &App) -> Option<WindowHandle<Workbench>> {
    (cx.windows().into_iter())
        .filter_map(|window| window.downcast::<Workbench>())
        .find(|window| {
            window
                .read(cx)
                .is_ok_and(|workbench| workbench.location() == Some(location))
        })
}

/// Once its host has answered, a window rooted at a file opens it where a
/// file goes ([`open_file`]) and closes.
#[cfg(unix)]
fn check_root(
    workbench: WeakEntity<Workbench>,
    window: AnyWindowHandle,
    location: ProjectLocation,
    cx: &mut App,
) {
    let ProjectLocation::Remote { host, path } = &location else {
        return;
    };
    let Some(remote) = link_of(host, cx).and_then(|link| link.read(cx).ready_host()) else {
        return;
    };
    let at = root_path(path);
    let stat = cx.background_spawn(async move {
        use fe_host::FsHost as _;
        remote.stat(&at)
    });
    cx.spawn(async move |cx| {
        let Ok(Some(stat)) = stat.await else {
            return;
        };
        if stat.kind != fe_host::FileKind::File {
            return;
        }
        cx.update(|cx| {
            let (Some(_), Some(window)) = (workbench.upgrade(), window.downcast()) else {
                return;
            };
            settle_file_window(&location, window, cx);
        });
    })
    .detach();
}

/// `window`'s location, `location`, is a file: it opens in the window on
/// a folder above it, if there's one other than `window`, and `window`
/// goes, unless something was opened or typed in it while it connected.
/// Otherwise, or if something was, `window` is re-rooted at the file's
/// folder, a window on that folder from then on, and the file opens there
/// if it hasn't elsewhere.
fn settle_file_window(location: &ProjectLocation, window: WindowHandle<Workbench>, cx: &mut App) {
    let ProjectLocation::Remote { host, path } = location else {
        return;
    };
    let Some(folder) = path.parent() else {
        return;
    };
    let untouched =
        kiln_shell::close::window_items(window.into(), cx).is_none_or(|items| items.is_empty());
    let above = folder_window_above(location, Some(window), cx);
    if let Some(above) = above {
        open_in(above, location, cx);
        if untouched {
            window
                .update(cx, |_, window, _| window.remove_window())
                .ok();
            return;
        }
    }
    let folder = ProjectLocation::Remote {
        host: host.clone(),
        path: folder,
    };
    window
        .update(cx, |workbench, window, cx| {
            workbench.set_remote_root(folder, window, cx)
        })
        .ok();
    if above.is_none() {
        open_in(window, location, cx);
    }
}

#[cfg(not(unix))]
fn check_root(_: WeakEntity<Workbench>, _: AnyWindowHandle, _: ProjectLocation, _: &mut App) {}

/// Opens the remote file at `location` in the window on the nearest folder
/// above it on its host, other than `besides`, or else in a new window on
/// its folder.
fn open_file(location: &ProjectLocation, besides: Option<WindowHandle<Workbench>>, cx: &mut App) {
    let ProjectLocation::Remote { host, path } = location else {
        return;
    };
    let window = match folder_window_above(location, besides, cx) {
        Some(window) => Some(window),
        None => {
            let Some(folder) = path.parent() else {
                return;
            };
            open_window(
                ProjectLocation::Remote {
                    host: host.clone(),
                    path: folder,
                },
                cx,
            )
        }
    };
    if let Some(window) = window {
        open_in(window, location, cx);
    }
}

/// The window on the nearest folder above the remote file at `location`,
/// on its host, other than `besides`: a window on a folder, never one on a
/// location that may itself be a file, as `besides` is.
fn folder_window_above(
    location: &ProjectLocation,
    besides: Option<WindowHandle<Workbench>>,
    cx: &App,
) -> Option<WindowHandle<Workbench>> {
    let ProjectLocation::Remote { host, path } = location else {
        return None;
    };
    let file = root_path(path);
    (cx.windows().into_iter())
        .filter_map(|window| window.downcast::<Workbench>())
        .filter(|window| Some(*window) != besides)
        .filter_map(|window| {
            let root = match window.read(cx).ok()?.location()? {
                ProjectLocation::Remote { host: on, path } if on == host => root_path(path),
                _ => return None,
            };
            (file.starts_with(&root) && root != file).then_some((root, window))
        })
        .max_by_key(|(root, _)| root.components().count())
        .map(|(_, window)| window)
}

/// Opens the remote file at `location` in `window`, brought up.
fn open_in(window: WindowHandle<Workbench>, location: &ProjectLocation, cx: &mut App) {
    let ProjectLocation::Remote { path, .. } = location else {
        return;
    };
    let file = root_path(path);
    window
        .update(cx, |workbench, window, cx| {
            window.activate_window();
            workbench.open_document(file, window, cx)
        })
        .ok();
}

/// Runs the pill's menu item `action` for `link`, from `workbench`'s
/// `window`.
pub(crate) fn run_action(
    link: &Entity<RemoteLink>,
    action: PillAction,
    workbench: WeakEntity<Workbench>,
    window: &mut Window,
    cx: &mut App,
) {
    match action {
        PillAction::Cancel | PillAction::Disconnect => {
            link.update(cx, |link, cx| link.disconnect(cx));
        }
        PillAction::Reconnect | PillAction::ReconnectNow => {
            let handle = window.window_handle();
            link.update(cx, |link, cx| link.connect(Some(handle), cx));
            if let Some(workbench) = workbench.upgrade()
                && let Some(location) = workbench.read(cx).location().cloned()
            {
                let weak = workbench.downgrade();
                link.update(cx, |link, cx| {
                    link.when_connected(move |cx| check_root(weak, handle, location, cx), cx)
                });
            }
        }
        PillAction::ShowLog => {
            let (host, log) = {
                let link = link.read(cx);
                (link.host_label(), link.log())
            };
            if let Some(workbench) = workbench.upgrade() {
                workbench.update(cx, |workbench, cx| {
                    show_log(workbench, &host, &log, window, cx)
                });
            }
        }
        PillAction::CloseWindow => close_window(window, cx),
        PillAction::SignIn => {
            if let Some(prompting) = link.read(cx).prompting {
                prompting
                    .update(cx, |_, window, _| window.activate_window())
                    .ok();
            }
        }
        // The Ports tab is phase 10's.
        PillAction::ForwardedPorts(_) => {}
    }
}

/// Closes `window` as `window.close` does (⌘⇧W), through the app's close
/// handlers, which ask about its unsaved items first.
fn close_window(window: &mut Window, cx: &mut App) {
    let invocation = fe_command::Invocation::of(CLOSE_WINDOW).expect("a valid command ID");
    if let Err(error) = kiln::platform::command_actions::dispatch_invocation(invocation, window, cx)
    {
        log::warn!("{error}");
    }
}

/// kiln-platform's Close Window.
const CLOSE_WINDOW: &str = verbatim!("window.close");

/// What a connection log's tab's icon is a file's of that name's.
const LOG_ICON_BY: &str = "connection.log";

/// Why `tenmoku --wait` refuses `target`, a remote location: its tab's
/// close can't be waited on until a remote file opens in a tab of its own
/// (T2260).
pub fn remote_wait_refusal(target: &str) -> gpui::SharedString {
    tr!("workbench-remote-wait", target = target)
}

/// Opens `log`, `host`'s connection log, in a read-only tab, focused, as
/// a plugin's log opens (`plugin_log.rs`).
fn show_log(
    workbench: &mut Workbench,
    host: &str,
    log: &str,
    window: &mut Window,
    cx: &mut Context<Workbench>,
) {
    use gpui::Focusable as _;
    let model = fe_editor::EditorModel::new(fe_buffer::Buffer::from_file_contents(log), None);
    let title = tr!("workbench-remote-log-title", host = host);
    let editor = workbench.pane().update(cx, |pane, cx| {
        let editor = pane.new_editor(model, cx);
        editor.update(cx, |editor, cx| {
            editor.set_read_only(true, cx);
            editor.set_tab_title(title, LOG_ICON_BY, cx);
        });
        pane.add_item(Box::new(editor.clone()), cx);
        editor
    });
    window.focus(&editor.focus_handle(cx), cx);
}

/// `answer`, which asks in a window, reporting Needs sign-in to `on_state`
/// while it waits and Connecting once it's answered, for every window on
/// the host (design § 4). The connect's own askpass reports `SigningIn`
/// too, but nothing once it's answered.
pub(crate) fn signing_in(
    answer: crate::git_askpass::Answer,
    on_state: Arc<dyn Fn(PillState) + Send + Sync>,
) -> crate::git_askpass::Answer {
    Arc::new(move |request, withdrawn| {
        on_state(PillState::NeedsSignIn);
        let answered = answer(request, withdrawn);
        if answered.is_some() {
            on_state(PillState::Connecting);
        }
        answered
    })
}

/// The system ssh's connect ([`Dial`]): `ssh -T` to the host, the server
/// installed from `remote.dev_server` or the release download (D § 1,
/// § 4), sign-in prompts in the window's askpass.
pub fn ssh_dialer() -> Dialer {
    Arc::new(ssh_dial)
}

#[cfg(unix)]
fn ssh_dial(dial: Dial) -> Result<Connection, Failed> {
    use fe_remote_client::{ConnectError, Connector, Download, ServerSource, SignIn, SshTransport};
    use fe_remote_proto::{BUILD, Location, PathBytes};

    let host = dial.host.destination();
    // ssh takes a port only in its URI form.
    let destination = match dial.host.port() {
        Some(_) => format!("{}{host}", fe_host::SSH_SCHEME),
        None => host.clone(),
    };
    let ssh = SshTransport::new(destination).map_err(|error| Failed {
        error: ConnectError::Spawn {
            what: format!(verbatim!("ssh {}"), host),
            error,
        },
        log: String::new(),
    })?;
    let cache = fe_config::paths::app_paths()
        .cache_dir()
        .map_or_else(std::env::temp_dir, Path::to_path_buf);
    let on_state = dial.on_state.clone();
    let release = Download::new(BUILD, cache).release(move |_, fetching| {
        let percent = match fetching {
            fe_remote_client::Fetching::Downloading { received, total } => {
                percent(*received, *total)
            }
            fe_remote_client::Fetching::Verifying => None,
        };
        on_state(PillState::Installing { percent });
    });
    let on_state = dial.on_state.clone();
    let connector = Connector {
        transport: Arc::new(ssh),
        host: host.clone(),
        location: Location {
            destination: host,
            path: PathBytes(dial.path.as_bytes().to_vec()),
        },
        source: ServerSource::for_build(BUILD, dial.dev_server, release),
        mux: fe_remote_proto::Config::default(),
        // The window's prompt, through the connect's askpass, which
        // reports SigningIn while it waits. Without one, a prompt is
        // cancelled.
        sign_in: dial.sign_in.unwrap_or_else(|| SignIn {
            helper: vec!["false".into()],
            dir: std::env::temp_dir(),
            answer: Arc::new(|_, _| None),
        }),
    };
    connector.connect(move |state| {
        if let Some(state) = pill_state_of(state) {
            on_state(state);
        }
    })
}

#[cfg(not(unix))]
fn ssh_dial(dial: Dial) -> Result<Connection, Failed> {
    Err(Failed {
        error: fe_remote_client::ConnectError::Spawn {
            what: format!(verbatim!("ssh {}"), dial.host),
            error: std::io::ErrorKind::Unsupported.into(),
        },
        log: String::new(),
    })
}

/// A remote window's hosts before and after its first connect: a call
/// waits for the connect, then goes to the [`RemoteHost`], or fails if it
/// failed.
#[cfg(unix)]
mod pending {
    use std::{
        collections::HashMap,
        ffi::{OsStr, OsString},
        io,
        path::{Path, PathBuf},
        sync::{Arc, Condvar, Mutex, MutexGuard},
    };

    use fe_host::{
        Created, DirEntry, DiskStamp, FilesStream, FsChange, FsHost, HostSet, ListReply,
        ListRequest, Placed, ProcSpec, ProcessHost, ProcessIo, PtyHost, PtyIo, PtySize,
        SearchFailed, SearchFilter, SearchHost, SearchOptions, SearchQuery, SearchStream, Stat,
        Stream, Subscription, TrashRecord, WatchHost, WriteError, WriteExpect,
    };
    use fe_remote_client::{LinkError, RemoteHost};

    #[derive(Default)]
    enum Slot {
        /// The first connect hasn't ended.
        #[default]
        Waiting,
        Ready(RemoteHost),
        /// It failed, or was cancelled, before the first connection.
        Failed,
    }

    /// Where a link's host is.
    #[derive(Default)]
    pub(super) struct Pending {
        slot: Mutex<Slot>,
        changed: Condvar,
    }

    impl Pending {
        fn lock(&self) -> MutexGuard<'_, Slot> {
            self.slot.lock().unwrap_or_else(|e| e.into_inner())
        }

        /// A connect is starting: calls wait for it, unless there's a host
        /// already, whose connection it replaces.
        pub(super) fn wait(&self) {
            let mut slot = self.lock();
            if matches!(*slot, Slot::Failed) {
                *slot = Slot::Waiting;
            }
        }

        pub(super) fn ready(&self, host: RemoteHost) {
            *self.lock() = Slot::Ready(host);
            self.changed.notify_all();
        }

        /// The connect failed: the calls waiting fail, as do those after,
        /// unless there's a host, whose connection says so itself.
        pub(super) fn failed(&self) {
            let mut slot = self.lock();
            if matches!(*slot, Slot::Waiting) {
                *slot = Slot::Failed;
            }
            self.changed.notify_all();
        }

        pub(super) fn ready_host(&self) -> Option<RemoteHost> {
            match &*self.lock() {
                Slot::Ready(host) => Some(host.clone()),
                _ => None,
            }
        }

        /// The host, waiting for the connect if it hasn't ended.
        fn host(&self) -> io::Result<RemoteHost> {
            let mut slot = self.lock();
            loop {
                match &*slot {
                    Slot::Ready(host) => return Ok(host.clone()),
                    Slot::Failed => return Err(LinkError::Disconnected.into()),
                    Slot::Waiting => {
                        slot = (self.changed.wait(slot)).unwrap_or_else(|e| e.into_inner());
                    }
                }
            }
        }

        /// The host if connected; never waits, for calls that may come from
        /// the UI thread.
        fn now(&self) -> io::Result<RemoteHost> {
            self.ready_host()
                .ok_or_else(|| LinkError::Disconnected.into())
        }
    }

    /// The hosts that call through `pending`.
    pub(super) fn host_set(pending: &Arc<Pending>) -> HostSet {
        let host = Arc::new(PendingHost(pending.clone()));
        HostSet {
            fs: host.clone(),
            watch: host.clone(),
            search: host.clone(),
            process: host.clone(),
            pty: host,
        }
    }

    pub(super) struct PendingHost(Arc<Pending>);

    impl FsHost for PendingHost {
        fn read(&self, path: &Path) -> io::Result<(Vec<u8>, DiskStamp)> {
            self.0.host()?.read(path)
        }

        fn write_atomic(
            &self,
            path: &Path,
            bytes: &[u8],
            expect: WriteExpect,
        ) -> Result<DiskStamp, WriteError> {
            (self.0.host())
                .map_err(WriteError::Io)?
                .write_atomic(path, bytes, expect)
        }

        fn stat(&self, path: &Path) -> io::Result<Option<Stat>> {
            self.0.host()?.stat(path)
        }

        fn list_dir(&self, path: &Path) -> io::Result<Vec<DirEntry>> {
            self.0.host()?.list_dir(path)
        }

        fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
            self.0.host()?.canonicalize(path)
        }

        fn list_tree(&self, request: &ListRequest) -> ListReply {
            match self.0.host() {
                Ok(host) => host.list_tree(request),
                Err(error) => ListReply {
                    result: Err(error),
                    id: None,
                    lost: None,
                },
            }
        }

        fn create_recorded(
            &self,
            root: &Path,
            dir: &Path,
            name: &str,
            contents: &[u8],
            folder: bool,
        ) -> io::Result<Created> {
            (self.0.host()?).create_recorded(root, dir, name, contents, folder)
        }

        fn rename(&self, root: &Path, from: &Path, new_name: &str) -> io::Result<PathBuf> {
            self.0.host()?.rename(root, from, new_name)
        }

        fn duplicate_recorded(&self, root: &Path, path: &Path) -> io::Result<Placed> {
            self.0.host()?.duplicate_recorded(root, path)
        }

        fn copy_into_recorded(&self, root: &Path, path: &Path, dir: &Path) -> io::Result<Placed> {
            self.0.host()?.copy_into_recorded(root, path, dir)
        }

        fn paste_name(
            &self,
            root: &Path,
            path: &Path,
            dir: &Path,
            planned: &[OsString],
        ) -> io::Result<OsString> {
            self.0.host()?.paste_name(root, path, dir, planned)
        }

        fn move_into(
            &self,
            root: &Path,
            from: &Path,
            dir: &Path,
            name: &OsStr,
        ) -> io::Result<PathBuf> {
            self.0.host()?.move_into(root, from, dir, name)
        }

        fn trash_recorded(&self, root: &Path, paths: &[PathBuf]) -> io::Result<Vec<TrashRecord>> {
            self.0.host()?.trash_recorded(root, paths)
        }

        fn restores_from_trash(&self) -> bool {
            self.0.now().is_ok_and(|host| host.restores_from_trash())
        }

        fn restore(&self, root: &Path, trashed: &mut TrashRecord) -> io::Result<PathBuf> {
            self.0.host()?.restore(root, trashed)
        }

        fn in_trash(&self, trashed: &TrashRecord) -> io::Result<bool> {
            self.0.host()?.in_trash(trashed)
        }

        fn exists(&self, root: &Path, path: &Path) -> io::Result<bool> {
            self.0.host()?.exists(root, path)
        }

        fn truncate(&self, root: &Path, path: &Path) -> io::Result<()> {
            self.0.host()?.truncate(root, path)
        }
    }

    impl WatchHost for PendingHost {
        fn watch(&self, root: &Path) -> io::Result<Subscription<Vec<FsChange>>> {
            self.0.host()?.watch(root)
        }
    }

    impl SearchHost for PendingHost {
        fn search(
            &self,
            root: &Path,
            query: &SearchQuery,
            options: &SearchOptions,
            filter: &SearchFilter,
        ) -> SearchStream {
            match self.0.host() {
                Ok(host) => host.search(root, query, options, filter),
                Err(error) => Stream::ended_with(Err(SearchFailed::Io(error))),
            }
        }

        fn files(&self, root: &Path, filter: &SearchFilter) -> FilesStream {
            match self.0.host() {
                Ok(host) => host.files(root, filter),
                Err(error) => Stream::ended_with(Err(SearchFailed::Io(error))),
            }
        }
    }

    /// Never waits: a terminal opens its pty on the UI thread.
    impl PtyHost for PendingHost {
        fn open(
            &self,
            shell: Option<(String, Vec<String>)>,
            cwd: &Path,
            env: HashMap<String, String>,
            size: PtySize,
        ) -> io::Result<PtyIo> {
            self.0.now()?.open(shell, cwd, env, size)
        }
    }

    /// Never waits, as a pty's open doesn't.
    impl ProcessHost for PendingHost {
        fn spawn(&self, spec: ProcSpec) -> io::Result<ProcessIo> {
            self.0.now()?.spawn(spec)
        }

        fn which(&self, program: &OsStr) -> Option<PathBuf> {
            self.0.now().ok()?.which(program)
        }

        fn login_path(&self) -> Option<OsString> {
            self.0.now().ok()?.login_path()
        }
    }
}
