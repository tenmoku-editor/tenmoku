//! The Open Remote sheet (docs/designs/remote-development.md § 2, § 3;
//! docs/design/design-system.md "The Open Remote sheet"): a modal over the
//! current window, 520 px wide, that connects to an ssh host in steps.
//!
//! - **Host**: one field, completing from [`crate::remote_connect_hosts`]'s
//!   suggestions (recent hosts, `~/.ssh/config`, typed history) in a list
//!   under it: ↑ ↓ move, Tab or Enter takes a row, and Enter again
//!   connects. Connect is off while the field is empty; a value that isn't
//!   an ssh host shows "Not an ssh host" under it until it changes. A
//!   connect by typing records the host in the typed history.
//! - **Connecting**: a spinner and one status line through the connect's
//!   steps ([`ConnectStep`]), with the operation in progress's bar while
//!   there's a fraction ([`progress_bar`]), and on a first connect the
//!   footnote saying what's installed. The connect is the host's link's
//!   ([`remote_window::connect_for_sheet`]), ssh's prompts in this window.
//!   Once connected, the sheet goes on to Folder.
//! - **Folder** ([`Folder`]): a path field, starting at the folder of a
//!   pasted `ssh://host/path` or else the host's home folder, over a list
//!   of the field's folder: its folders, then its files dimmed and not
//!   choosable, the field's last segment narrowing them, and hidden ones
//!   only once that segment starts with a `.`. A pause of [`PAUSE`] in the
//!   typing, or Tab, completes the segment from the folder's folders,
//!   listing the folder first if it hasn't been: one request to the host
//!   for each folder, off the UI thread, through the link's connection.
//!   The field's spinner shows for a listing out longer than [`PAUSE`], and
//!   a failed one shows its error in the list's place. → or a double click
//!   enters a folder; ← or Backspace with nothing after the last `/` goes
//!   up. Open opens the field's folder on the link
//!   ([`remote_window::open_from_sheet`]), with no second connect: the
//!   remote window takes this window's place if it's empty, or else opens
//!   beside it.
//!
//! Esc cancels whatever is in flight and closes the sheet, and Back
//! returns a step: from Connecting, it cancels the connect and goes back to
//! Host with the field as it was; from Folder, it goes back to Host too.
//! Cancel closes the connection unless a window uses it. A link no window uses closes with the
//! sheet's leaving it ([`remote_window::leave_from_sheet`]). A connect that
//! fails shows the error step in the status line's place ([`Failure`]): the
//! cause's icon and message, and its actions, the first the default (Enter),
//! Show Log on the left. Retry dials again, Back returns to Host.
//!
//! The sheet shows in the window's modal layer, which shows one modal at a
//! time: a sign-in prompt for the connect takes the layer, and the sheet
//! comes back once it goes. Any other modal replacing it closes it, as Esc
//! would. The window going inactive leaves it up.
//!
//! The completion list's rows are drawn as kiln-ui's [`ListRow`]s in a
//! `uniform_list` of the sheet's own, not a [`fe_ui::List`]: focus stays in
//! the field while the list shows, which a `List`, focusing itself on a
//! click, wouldn't leave it (kiln-shell's `Picker` keeps its rows so for the
//! same reason).
//!
//! The Folder step's rows are a [`fe_ui::List`] ([`FolderRows`]), which
//! takes the clicks and double clicks and keeps the selection; the sheet
//! moves that from the field's keys, and gives focus back to the field
//! whenever a click puts it in the list.

use std::{
    collections::HashMap,
    ops::Range,
    path::{Path, PathBuf},
    time::Duration,
};

use fe_host::{FileKind, FsHost, HostId, ProcSpec, ProcStdio, ProcessHost, RemotePath};
use fe_remote_client::{ConnectError, FetchError, Fetching, State};
use fe_ui::{
    ActiveTheme as _, Button, CODE_SMALL, FamilySlot, FontFamilies, Icon, IconRef, List,
    ListDelegate, ListEvent, ListRow, NavKey, Role, RowState, Spinner, TextField, TextFieldEvent,
    UI_BODY, UI_HEADING, UI_SMALL, file_icon_ref, folder_icon_ref, height, nav_key, node, radius,
    text_field,
};
use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Context, DismissEvent, Entity,
    EntityInputHandler as _, EventEmitter, FocusHandle, Focusable, Global, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, Pixels, Render, ScrollStrategy, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, UniformListScrollHandle,
    WeakEntity, Window, WindowId, div, prelude::FluentBuilder as _, px, uniform_list,
};
use kiln_l10n::{text, tr, verbatim};
use kiln_shell::{ModalEvent, ModalId};

use crate::{
    PillState, Workbench,
    git_askpass::GIT_ASKPASS,
    operations_status::progress_bar,
    remote_connect_hosts::{Source, Suggestion, TypedHistory, parse_host, suggestions},
    remote_window::{self, ConnectStep, RemoteLink, percent},
};

/// The modal layer's id for the sheet.
pub(crate) const REMOTE_CONNECT: ModalId = ModalId("remote_connect");

/// The sheet's width.
pub(crate) const SHEET_WIDTH: Pixels = px(520.);

/// The most completion rows shown before the list scrolls.
const MAX_ROWS: usize = 8;

/// The spinner's side, before the status line.
const SPINNER: Pixels = px(16.);

/// The server glyph's side, in a completion row; a folder's or a file's,
/// in a Folder row.
const GLYPH: Pixels = px(16.);

/// How long the Folder step's typing pauses before the field completes,
/// and how long a listing is out before the field's spinner shows.
pub(crate) const PAUSE: Duration = Duration::from_millis(150);

/// The Folder step's list, in rows: 240 px.
const FOLDER_ROWS: usize = 10;

/// Where the Host field's suggestions are read from, past Open Recent's
/// (`recent_picker`'s file).
#[derive(Clone)]
struct HostFiles {
    /// The ssh config: `~/.ssh/config`.
    ssh_config: Option<PathBuf>,
    /// The typed history ([`TypedHistory::path`]), read and written.
    typed: Option<PathBuf>,
}

impl Global for HostFiles {}

/// Has the sheet read its ssh config from `ssh_config` and keep its typed
/// history in `typed`: a test's, and the screenshots'.
#[doc(hidden)]
pub fn set_host_files(cx: &mut App, ssh_config: PathBuf, typed: PathBuf) {
    cx.set_global(HostFiles {
        ssh_config: Some(ssh_config),
        typed: Some(typed),
    });
}

/// The files the suggestions are read from: under test, none unless set,
/// so no test reads the user's.
fn host_files(cx: &App) -> HostFiles {
    match cx.try_global::<HostFiles>() {
        Some(files) => files.clone(),
        None if cfg!(test) => HostFiles {
            ssh_config: None,
            typed: None,
        },
        None => HostFiles {
            ssh_config: std::env::var_os("HOME")
                .map(|home| PathBuf::from(home).join(".ssh").join("config")),
            typed: TypedHistory::path(),
        },
    }
}

/// Records `host` first in the typed history at `path`: one update at a
/// time, so two windows' connects don't drop each other's.
pub(crate) fn record_typed_host(path: &std::path::Path, host: &str) -> std::io::Result<()> {
    static UPDATING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _updating = UPDATING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut typed = TypedHistory::load(path);
    typed.record(host);
    typed.save(path)
}

/// The sheet open in each window, shown or hidden behind a sign-in
/// prompt: it holds the sheet while the modal layer doesn't.
#[derive(Default)]
struct Sheets(HashMap<WindowId, Entity<ConnectSheet>>);

impl Global for Sheets {}

/// Opens the Open Remote sheet over `workbench`'s window on the Host step,
/// or brings up the one open there.
pub(crate) fn open_connect_sheet(
    workbench: &Entity<Workbench>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<ConnectSheet> {
    let id = window.window_handle().window_id();
    let open = cx.default_global::<Sheets>().0.get(&id).cloned();
    let sheet = match open {
        Some(sheet) => sheet,
        None => {
            let sheet = cx.new(|cx| ConnectSheet::new(workbench, window, cx));
            cx.default_global::<Sheets>().0.insert(id, sheet.clone());
            sheet
        }
    };
    show(&sheet, window, cx);
    sheet
}

/// The screenshots' hook: opens the sheet over `workbench`'s window.
#[doc(hidden)]
pub fn show_connect_sheet(workbench: &Entity<Workbench>, window: &mut Window, cx: &mut App) {
    open_connect_sheet(workbench, window, cx);
}

/// The screenshots' hook: has the window's sheet draw a failed connect as
/// still under way, at the last step its link was told. Their dialer runs
/// on the thread that draws them, so it can't be held at a step.
#[doc(hidden)]
pub fn show_connect_under_way(window: &mut Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    let Some(sheet) = cx.default_global::<Sheets>().0.get(&id).cloned() else {
        return;
    };
    sheet.update(cx, |sheet, cx| {
        if let Step::Connecting(connecting) = &mut sheet.step {
            connecting.failure = None;
            cx.notify();
        }
    });
}

/// Shows `sheet` in its window's modal layer, with focus in its step.
fn show(sheet: &Entity<ConnectSheet>, window: &mut Window, cx: &mut App) {
    let (workbench, closed) =
        sheet.read_with(cx, |sheet, _| (sheet.workbench.upgrade(), sheet.closed));
    let Some(workbench) = workbench.filter(|_| !closed) else {
        return;
    };
    let layer = workbench.read(cx).shell().read(cx).modals().clone();
    let shown = layer.read(cx).modal_view().map(|view| view.entity_id());
    if shown != Some(sheet.entity_id()) {
        let modal = sheet.clone();
        layer.update(cx, |layer, cx| {
            layer.show_modal(REMOTE_CONNECT, modal, window, cx)
        });
    }
    // The layer focuses the sheet's own handle, which the step's element
    // then takes, so that handle never holds focus itself: the layer hides
    // a modal whose handle loses it, as it would moving to a button.
    let focus = sheet.update(cx, |sheet, cx| {
        sheet.hidden = false;
        sheet.step_focus(cx)
    });
    window.focus(&focus, cx);
}

/// The sheet's step.
enum Step {
    Host,
    Connecting(Connecting),
    Folder(Box<Folder>),
}

impl Step {
    /// The connect the step follows: Connecting's, or Folder's, connected.
    fn on(&self) -> Option<&Connecting> {
        match self {
            Step::Host => None,
            Step::Connecting(connecting) => Some(connecting),
            Step::Folder(folder) => Some(&folder.on),
        }
    }
}

/// What a failed connect's error step has an action for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ErrorAction {
    Retry,
    Back,
    ShowLog,
    OpenSettings,
}

impl ErrorAction {
    /// Its label, as tests read it; drawn from [`Self::text`].
    #[cfg(all(test, unix))]
    fn label(self) -> SharedString {
        match self {
            ErrorAction::Retry => tr!("workbench-remote-connect-retry"),
            ErrorAction::Back => tr!("workbench-remote-connect-back"),
            ErrorAction::ShowLog => tr!("workbench-remote-connect-show-log"),
            ErrorAction::OpenSettings => tr!("workbench-remote-connect-open-settings"),
        }
    }

    fn text(self) -> kiln_l10n::Text {
        match self {
            ErrorAction::Retry => text!("workbench-remote-connect-retry"),
            ErrorAction::Back => text!("workbench-remote-connect-back"),
            ErrorAction::ShowLog => text!("workbench-remote-connect-show-log"),
            ErrorAction::OpenSettings => text!("workbench-remote-connect-open-settings"),
        }
    }

    fn id(self) -> &'static str {
        match self {
            ErrorAction::Retry => verbatim!("remote-connect-retry"),
            ErrorAction::Back => verbatim!("remote-connect-back"),
            ErrorAction::ShowLog => verbatim!("remote-connect-show-log"),
            ErrorAction::OpenSettings => verbatim!("remote-connect-open-settings"),
        }
    }
}

/// A failed connect as the error step shows it (design-system.md, the Open
/// Remote sheet's Errors).
#[derive(Clone, Debug)]
struct Failure {
    /// A changed host key: `shield-alert`, not `circle-x`.
    host_key: bool,
    /// The message, up to ssh's own words.
    lead: SharedString,
    /// ssh's own words, in small code.
    code: Option<String>,
    /// The actions, the first the default; Show Log shows on the left.
    actions: Vec<ErrorAction>,
}

impl Failure {
    /// How `error` shows; none for a cancelled connect, which isn't one.
    fn of(error: &ConnectError) -> Option<Failure> {
        use ErrorAction::{Back, OpenSettings, Retry, ShowLog};
        let (lead, code, actions): (SharedString, Option<String>, &[ErrorAction]) = match error {
            ConnectError::Cancelled { .. } => return None,
            ConnectError::Ssh { host, line } => (
                tr!("workbench-remote-error-ssh", host = host.as_str()),
                Some(line.clone()),
                &[Retry, Back, ShowLog],
            ),
            ConnectError::SignIn { host } => (
                tr!("workbench-remote-error-sign-in", host = host.as_str()),
                None,
                &[Retry, Back, ShowLog],
            ),
            ConnectError::HostKeyChanged { host } => (
                tr!("workbench-remote-error-host-key", host = host.as_str()),
                None,
                &[Back, ShowLog],
            ),
            ConnectError::Unsupported { os, arch } => (
                tr!(
                    "workbench-remote-error-unsupported",
                    os = os.as_str(),
                    arch = arch.as_str()
                ),
                None,
                &[Back],
            ),
            ConnectError::NoRelease { asset } => (
                tr!("workbench-remote-error-no-release", asset = asset.name()),
                None,
                &[OpenSettings, Back],
            ),
            ConnectError::Archive { .. } => match FetchError::of(error) {
                Some(FetchError::Download { version, error }) => (
                    tr!(
                        "workbench-remote-error-download",
                        version = version.as_str(),
                        error = error.to_string()
                    ),
                    None,
                    &[Retry, OpenSettings, Back],
                ),
                Some(FetchError::Verify(_)) => (
                    tr!("workbench-remote-error-verify"),
                    None,
                    &[Retry, Back, ShowLog],
                ),
                Some(FetchError::Cache {
                    version,
                    dir,
                    error,
                    ..
                }) => (
                    tr!(
                        "workbench-remote-error-cache",
                        version = version.as_str(),
                        dir = dir.display().to_string(),
                        error = error.to_string()
                    ),
                    None,
                    &[Retry, Back, ShowLog],
                ),
                _ => (
                    tr!("workbench-remote-error-other", message = error.to_string()),
                    None,
                    &[Retry, Back, ShowLog],
                ),
            },
            ConnectError::Install { host, message } => (
                tr!("workbench-remote-error-install", host = host.as_str()),
                Some(message.clone()),
                &[Back, ShowLog],
            ),
            ConnectError::DevServerBuild { theirs, ours } => (
                tr!(
                    "workbench-remote-error-dev-server-build",
                    theirs = theirs.as_str(),
                    ours = ours.as_str()
                ),
                None,
                &[OpenSettings, Back, ShowLog],
            ),
            ConnectError::DevServer { path, error } => (
                tr!(
                    "workbench-remote-error-dev-server",
                    path = path.display().to_string(),
                    error = error.to_string()
                ),
                None,
                &[OpenSettings, Back, ShowLog],
            ),
            ConnectError::StillRefused { host, .. } => (
                tr!("workbench-remote-error-still-refused", host = host.as_str()),
                None,
                &[Back, ShowLog],
            ),
            ConnectError::Handshake { .. } => (
                tr!("workbench-remote-error-other", message = error.to_string()),
                None,
                &[Retry, Back, ShowLog],
            ),
            ConnectError::Spawn { .. }
            | ConnectError::Build { .. }
            | ConnectError::Bootstrap { .. } => (
                tr!("workbench-remote-error-other", message = error.to_string()),
                None,
                &[Back, ShowLog],
            ),
        };
        Some(Failure {
            host_key: matches!(error, ConnectError::HostKeyChanged { .. }),
            lead,
            code,
            actions: actions.to_vec(),
        })
    }
}

/// A connect the sheet follows.
struct Connecting {
    link: Entity<RemoteLink>,
    /// What it dials, for Retry.
    target: Box<(HostId, RemotePath)>,
    /// The folder of a pasted `ssh://host/path`, where Folder starts.
    remembered: Option<String>,
    /// Why it failed, once it has: the error step replaces the status.
    failure: Option<Failure>,
    /// The host as typed, as the lines name it.
    host: String,
    _changed: Subscription,
}

/// An entry of a folder the Folder step listed.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Entry {
    /// Its name, a name that isn't UTF-8 as U+FFFD.
    name: String,
    /// A folder, or a symlink to one, with a UTF-8 name: choosable. A
    /// file isn't.
    folder: bool,
}

/// A folder's entries as the Folder step lists them, folders first, each
/// kind by name whatever its case; or why the host couldn't list it.
type Listing = Result<Vec<Entry>, String>;

/// What the Folder step does with the field once its folder is listed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Complete {
    /// Nothing: the typing that paused deleted.
    List,
    /// Completes the segment inline after a pause: the folders' longest
    /// common start, the part not typed selected, so typing goes on over
    /// it.
    Inline,
    /// Tab: enters the selected row's folder, or the one folder the
    /// segment names and no other starts; else completes the folders'
    /// common start, the caret after it.
    Take,
}

/// The Folder step (design § 2.3): see the module docs.
struct Folder {
    /// The connected link, as Connecting had it.
    on: Connecting,
    /// The folders listed so far, by path (ending in `/`).
    listed: HashMap<String, Listing>,
    /// The listings out, by folder: one request each, however the field
    /// moves among them meanwhile.
    out: HashMap<String, Out>,
    /// What to do once the listing of the folder named lands, if it's
    /// still the field's.
    when_listed: Option<(String, Complete)>,
    /// The change to the field coming is a deletion, an undo or a redo:
    /// its pause only lists.
    deleting: bool,
    /// The value the sheet itself last put in the field, an edit whose
    /// change isn't the user's typing.
    own: Option<String>,
    /// How many listings it has asked the host for.
    requests: usize,
    /// The pause after typing, before completing.
    _pause: Task<()>,
    /// Reads the host's home folder, for the field to start at.
    _home: Task<()>,
}

/// A listing out.
struct Out {
    /// It has been out for longer than [`PAUSE`]: the field's spinner
    /// shows while the field is on its folder.
    slow: bool,
    /// Lands it.
    _listing: Task<()>,
    /// Marks it slow.
    _slow: Task<()>,
}

impl Folder {
    fn new(on: Connecting) -> Self {
        Self {
            on,
            listed: HashMap::new(),
            out: HashMap::new(),
            when_listed: None,
            deleting: false,
            own: None,
            requests: 0,
            _pause: Task::ready(()),
            _home: Task::ready(()),
        }
    }
}

/// The debug selector of the Folder step's row of the entry `name`.
pub(crate) fn entry_selector(name: &str) -> String {
    format!("{ENTRY_SELECTOR}:{name}")
}

const ENTRY_SELECTOR: &str = "remote-connect-entry";

/// The Folder step's rows, as kiln-ui's [`List`] shows them: the entries
/// of the field's folder that its segment shows, folders first and only
/// they selectable. Focus stays in the path field, whose keys move the
/// list's selection.
struct FolderRows {
    /// The folder they're of, ending in `/`.
    dir: String,
    entries: Vec<Entry>,
}

impl FolderRows {
    /// How many of the rows are folders: they come first.
    fn folders(&self) -> usize {
        (self.entries.iter())
            .take_while(|entry| entry.folder)
            .count()
    }
}

impl ListDelegate for FolderRows {
    fn count(&self) -> usize {
        self.entries.len()
    }

    fn render_row(
        &mut self,
        ix: usize,
        state: RowState,
        _: &mut Window,
        cx: &mut Context<List<Self>>,
    ) -> AnyElement {
        let entry = &self.entries[ix];
        let colors = cx.theme().colors;
        let ui = fe_ui::ui_theme(cx);
        let (icon, tint, ink) = match entry.folder {
            true => (folder_icon_ref(false), ui.folder_icon, colors.text.primary),
            false => (
                file_icon_ref(&entry.name),
                colors.text.muted,
                colors.text.muted,
            ),
        };
        // A file isn't choosable: no hover.
        let state = RowState {
            hovered: state.hovered && entry.folder,
            ..state
        };
        let name = entry.name.clone();
        let row = ListRow::new(state)
            .px_2()
            .gap_2()
            .when(entry.folder, |row| row.cursor_pointer())
            .child(icon.element(GLYPH, tint))
            .child(
                div()
                    .font_family(code_family(cx))
                    .text_size(CODE_SMALL.size)
                    .text_color(ink)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(entry.name.clone()),
            );
        div()
            .debug_selector(move || entry_selector(&name))
            .w_full()
            .child(row)
            .into_any_element()
    }

    fn accessible_name(&self, _: &App) -> SharedString {
        tr!("workbench-remote-connect-entries")
    }

    fn row_name(&self, ix: usize, _: &App) -> SharedString {
        self.entries[ix].name.clone().into()
    }

    fn selectable(&self, ix: usize) -> bool {
        self.entries.get(ix).is_some_and(|entry| entry.folder)
    }

    fn row_id(&self, ix: usize) -> gpui::ElementId {
        let path = format!("{}{}", self.dir, self.entries[ix].name);
        (SharedString::from(path), ix).into()
    }
}

/// `value` as its folder, up to and with its last `/`, and the segment
/// after that: none for a path that isn't absolute.
fn split(value: &str) -> Option<(&str, &str)> {
    if !value.starts_with('/') {
        return None;
    }
    let cut = value.rfind('/')? + 1;
    Some((&value[..cut], &value[cut..]))
}

/// Whether the entry `name` shows for `segment`: it starts so, and it's
/// hidden only if the segment is.
fn shows(name: &str, segment: &str) -> bool {
    name.starts_with(segment) && (!name.starts_with('.') || segment.starts_with('.'))
}

/// The longest start `names` share.
fn common_start<'a>(names: &[&'a str]) -> &'a str {
    let Some((first, rest)) = names.split_first() else {
        return "";
    };
    let mut end = first.len();
    for name in rest {
        end = (first.char_indices())
            .zip(name.chars())
            .take_while(|((_, a), b)| a == b)
            .last()
            .map_or(0, |((ix, c), _)| ix + c.len_utf8())
            .min(end);
    }
    &first[..end]
}

/// The folder `dir` above: `/a/b/` for `/a/b/c/`; none for `/`.
fn parent_of(dir: &str) -> Option<&str> {
    let trimmed = dir.strip_suffix('/')?;
    let cut = trimmed.rfind('/')? + 1;
    Some(&dir[..cut])
}

/// Lists `dir` on `host`: one listing, and a stat for each symlink, to
/// tell one to a folder.
fn list(host: &dyn FsHost, dir: &Path) -> Listing {
    let listed = host.list_dir(dir).map_err(|error| error.to_string())?;
    let mut entries: Vec<Entry> = (listed.into_iter())
        .map(|entry| {
            let (name, utf8) = match entry.name.into_string() {
                Ok(name) => (name, true),
                Err(name) => (name.to_string_lossy().into_owned(), false),
            };
            let folder = utf8
                && match entry.kind {
                    FileKind::Dir => true,
                    FileKind::Symlink => matches!(
                        host.stat(&dir.join(&name)),
                        Ok(Some(stat)) if stat.kind == FileKind::Dir
                    ),
                    FileKind::File | FileKind::Other => false,
                };
            Entry { name, folder }
        })
        .collect();
    entries.sort_by(|a, b| {
        (b.folder.cmp(&a.folder))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(entries)
}

/// The home folder of `host`'s user, as its shell has `$HOME`: none if it
/// can't be read or isn't absolute.
fn home_of(host: &dyn ProcessHost) -> Option<String> {
    let spec = ProcSpec {
        program: verbatim!("/bin/sh").into(),
        args: vec![
            verbatim!("-c").into(),
            verbatim!("printf %s \"$HOME\"").into(),
        ],
        env: Vec::new(),
        cwd: PathBuf::from("/"),
        stdio: ProcStdio {
            stdout: fe_host::Pipe::Piped,
            ..ProcStdio::default()
        },
    };
    let output = host.spawn(spec).ok()?.output().ok()?;
    let home = String::from_utf8(output.stdout).ok()?;
    (output.status.success() && home.starts_with('/')).then_some(home)
}

/// The connected `link`'s host, as its files and its programs.
#[cfg(unix)]
fn hosts_of(
    link: &Entity<RemoteLink>,
    cx: &App,
) -> Option<(std::sync::Arc<dyn FsHost>, std::sync::Arc<dyn ProcessHost>)> {
    let host = link.read(cx).ready_host()?;
    Some((std::sync::Arc::new(host.clone()), std::sync::Arc::new(host)))
}

/// No remote host connects here.
#[cfg(not(unix))]
fn hosts_of(
    _: &Entity<RemoteLink>,
    _: &App,
) -> Option<(std::sync::Arc<dyn FsHost>, std::sync::Arc<dyn ProcessHost>)> {
    None
}

/// The status line of the Connecting step, from the link's connect.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Status {
    Connecting,
    SigningIn,
    Checking,
    Downloading {
        version: String,
        asset: &'static str,
        percent: Option<u8>,
    },
    Verifying,
    Installing {
        percent: Option<u8>,
    },
    Reinstalling {
        theirs: String,
    },
    Starting,
    Connected,
}

impl Status {
    /// Where `link`'s connect is: its finer step, but for a sign-in
    /// prompt, which the pill's state says is up while it is; the pill's
    /// state for a dialer that tells no finer steps.
    fn of(link: &RemoteLink) -> Status {
        let pill = link.pill_state();
        match pill {
            PillState::NeedsSignIn => return Status::SigningIn,
            PillState::Connected { .. } => return Status::Connected,
            _ => {}
        }
        match link.connect_step() {
            Some(ConnectStep::State(State::Probing(_))) => Status::Checking,
            Some(ConnectStep::State(State::Uploading { sent, total })) => Status::Installing {
                percent: percent(*sent, Some(*total)),
            },
            Some(ConnectStep::State(State::Reinstalling { theirs })) => Status::Reinstalling {
                theirs: theirs.clone(),
            },
            // Until the connect's end lands, the handshake done.
            Some(ConnectStep::State(State::Starting | State::Connected)) => Status::Starting,
            Some(ConnectStep::Fetching {
                version,
                asset,
                fetching,
            }) => match fetching {
                Fetching::Downloading { received, total } => Status::Downloading {
                    version: version.clone(),
                    asset: asset.name(),
                    percent: percent(*received, *total),
                },
                Fetching::Verifying => Status::Verifying,
            },
            Some(ConnectStep::State(State::Connecting | State::SigningIn { .. })) | None => {
                match pill {
                    PillState::Installing { percent } => Status::Installing { percent },
                    _ => Status::Connecting,
                }
            }
        }
    }

    /// The line, naming `host`.
    fn line(&self, host: &str) -> SharedString {
        match self {
            Status::Connecting => tr!("workbench-remote-connect-connecting", host = host),
            Status::SigningIn => tr!("workbench-remote-connect-signing-in", host = host),
            Status::Checking => tr!("workbench-remote-connect-checking", host = host),
            Status::Downloading {
                version,
                asset,
                percent: None,
            } => tr!(
                "workbench-remote-connect-downloading",
                version = version.as_str(),
                asset = *asset
            ),
            Status::Downloading {
                version,
                asset,
                percent: Some(percent),
            } => tr!(
                "workbench-remote-connect-downloading-percent",
                version = version.as_str(),
                asset = *asset,
                percent = *percent
            ),
            Status::Verifying => tr!("workbench-remote-connect-verifying"),
            Status::Installing { percent: None } => {
                tr!("workbench-remote-connect-installing", host = host)
            }
            Status::Installing {
                percent: Some(percent),
            } => tr!(
                "workbench-remote-connect-installing-percent",
                host = host,
                percent = *percent
            ),
            Status::Reinstalling { theirs } => tr!(
                "workbench-remote-connect-reinstalling",
                host = host,
                theirs = theirs.as_str()
            ),
            Status::Starting => tr!("workbench-remote-connect-starting"),
            Status::Connected => tr!("workbench-remote-connect-connected", host = host),
        }
    }

    /// How far along, for the bar: the download's and the upload's.
    fn fraction(&self) -> Option<f32> {
        match self {
            Status::Downloading { percent, .. } | Status::Installing { percent } => {
                percent.map(|percent| f32::from(percent) / 100.)
            }
            _ => None,
        }
    }
}

/// The Open Remote sheet: see the module docs.
pub(crate) struct ConnectSheet {
    workbench: WeakEntity<Workbench>,
    window: AnyWindowHandle,
    /// The sheet's own handle, which the modal layer watches: focus is
    /// always in one of the step's elements under it.
    focus: FocusHandle,
    /// The Connecting step's body, which takes focus there.
    body: FocusHandle,
    /// The footnote's Learn more.
    learn_more: FocusHandle,
    field: Entity<TextField>,
    /// The Folder step's path field.
    path: Entity<TextField>,
    /// The Folder step's rows, under its field.
    entries: Entity<List<FolderRows>>,
    /// Every suggestion, once read.
    suggestions: Vec<Suggestion>,
    /// The suggestions matching the field, as indices into `suggestions`.
    rows: Vec<usize>,
    selected: Option<usize>,
    scroll: UniformListScrollHandle,
    /// The list shows: the field has changed since a row was taken or
    /// the sheet opened, or ↓ opened it.
    list_open: bool,
    /// The field holds a row taken from the list, not typed.
    taken: bool,
    /// Connect found the field not an ssh host, until it changes.
    not_host: bool,
    step: Step,
    /// Hidden by a sign-in prompt, until it goes.
    hidden: bool,
    closed: bool,
    _subscriptions: Vec<Subscription>,
    _load: Task<()>,
}

impl EventEmitter<DismissEvent> for ConnectSheet {}

impl Focusable for ConnectSheet {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl kiln_shell::ModalView for ConnectSheet {
    /// Another modal took the layer: a sign-in prompt hides the sheet until
    /// it goes, and anything else closes it, as Esc would.
    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let sheet = cx.entity();
        let layer = self.layer(cx);
        window.defer(cx, move |window, cx| {
            let prompt = layer.is_some_and(|layer| layer.read(cx).modal() == Some(GIT_ASKPASS));
            sheet.update(cx, |sheet, cx| match prompt {
                true => sheet.hidden = true,
                false => sheet.close(window, cx),
            });
        });
    }
}

impl ConnectSheet {
    fn new(workbench: &Entity<Workbench>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = cx.new(|cx| {
            TextField::new(window, cx)
                .placeholder(text!("workbench-remote-connect-host-placeholder"))
                .name(tr!("workbench-remote-connect-host"))
        });
        let path =
            cx.new(|cx| TextField::new(window, cx).name(tr!("workbench-remote-connect-folder")));
        let rows = FolderRows {
            dir: String::new(),
            entries: Vec::new(),
        };
        let entries = cx.new(|cx| List::new(rows, cx));
        let entries_focus = entries.focus_handle(cx);
        let mut subscriptions = vec![
            cx.subscribe_in(&field, window, |sheet, _, event, window, cx| match event {
                TextFieldEvent::Changed => sheet.field_changed(cx),
                TextFieldEvent::Submitted => sheet.submitted(window, cx),
                _ => {}
            }),
            cx.subscribe_in(&path, window, |sheet, _, event, window, cx| match event {
                TextFieldEvent::Changed => sheet.path_changed(window, cx),
                TextFieldEvent::Submitted => sheet.path_submitted(window, cx),
                _ => {}
            }),
            // A double click on a folder enters it.
            cx.subscribe_in(&entries, window, |sheet, _, event, window, cx| {
                if let ListEvent::Confirmed(ix) = *event {
                    sheet.enter_row(ix, window, cx);
                }
            }),
            // A click on the rows leaves focus in the field, whose keys
            // move the selection.
            cx.on_focus_in(&entries_focus, window, |sheet, window, cx| {
                window.focus(&sheet.path.focus_handle(cx), cx);
            }),
            cx.observe_window_activation(window, |sheet, window, cx| {
                if window.is_window_active() {
                    sheet.show_again(window, cx);
                }
            }),
            // The window gone: the link goes on for whoever else uses it.
            cx.observe_release(workbench, |sheet, _, cx| {
                sheet.closed = true;
                sheet.leave(false, cx);
            }),
        ];
        let layer = workbench.read(cx).shell().read(cx).modals().clone();
        subscriptions.push(
            cx.subscribe_in(&layer, window, |sheet, _, event, window, cx| {
                if *event == ModalEvent::Dismissed(GIT_ASKPASS) && window.is_window_active() {
                    sheet.show_again(window, cx);
                }
            }),
        );
        let load = Self::load(cx);
        Self {
            workbench: workbench.downgrade(),
            window: window.window_handle(),
            focus: cx.focus_handle(),
            body: cx.focus_handle(),
            learn_more: cx.focus_handle(),
            field,
            path,
            entries,
            suggestions: Vec::new(),
            rows: Vec::new(),
            selected: None,
            scroll: UniformListScrollHandle::new(),
            list_open: false,
            taken: false,
            not_host: false,
            step: Step::Host,
            hidden: false,
            closed: false,
            _subscriptions: subscriptions,
            _load: load,
        }
    }

    /// Reads the suggestions, off the UI thread.
    fn load(cx: &mut Context<Self>) -> Task<()> {
        let recent = crate::workbench::recent_picker::load(cx);
        let files = host_files(cx);
        cx.spawn(async move |sheet, cx| {
            let recent = recent.await;
            let read = cx.background_spawn(async move {
                let typed =
                    (files.typed.as_deref()).map_or_else(TypedHistory::default, TypedHistory::load);
                let config = files.ssh_config.unwrap_or_default();
                suggestions(&recent, &config, &typed)
            });
            let read = read.await;
            (sheet.update(cx, |sheet, cx| {
                sheet.suggestions = read;
                sheet.filter(cx);
            }))
            .ok();
        })
    }

    /// The window's modal layer.
    fn layer(&self, cx: &App) -> Option<Entity<kiln_shell::ModalLayer>> {
        let workbench = self.workbench.upgrade()?;
        Some(workbench.read(cx).shell().read(cx).modals().clone())
    }

    /// Where focus goes in the step showing.
    fn step_focus(&self, cx: &App) -> FocusHandle {
        match self.step {
            Step::Host => self.field.focus_handle(cx),
            Step::Connecting(_) => self.body.clone(),
            Step::Folder(_) => self.path.focus_handle(cx),
        }
    }

    /// Shows the sheet again once nothing else is in the layer: after a
    /// sign-in prompt has gone.
    fn show_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.hidden || self.closed {
            return;
        }
        let sheet = cx.entity();
        let layer = self.layer(cx);
        window.defer(cx, move |window, cx| {
            if layer.is_some_and(|layer| layer.read(cx).modal().is_none()) {
                show(&sheet, window, cx);
            }
        });
    }

    fn field_changed(&mut self, cx: &mut Context<Self>) {
        self.not_host = false;
        self.taken = false;
        self.list_open = true;
        self.filter(cx);
    }

    /// The rows: the suggestions whose host has the field's text in it,
    /// whatever its case; none selected.
    fn filter(&mut self, cx: &mut Context<Self>) {
        let typed = self.field.read(cx).value().trim().to_lowercase();
        self.rows = (self.suggestions.iter().enumerate())
            .filter(|(_, suggestion)| suggestion.host.to_lowercase().contains(&typed))
            .map(|(ix, _)| ix)
            .collect();
        self.selected = None;
        cx.notify();
    }

    /// Whether the completion list shows.
    fn list_shows(&self) -> bool {
        matches!(self.step, Step::Host) && self.list_open && !self.rows.is_empty()
    }

    /// Takes row `ix` into the field, and closes the list.
    fn take(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(suggestion) = self.rows.get(ix).map(|&row| &self.suggestions[row]) else {
            return;
        };
        let host = suggestion.host.clone();
        self.field
            .update(cx, |field, cx| field.set_value(&host, cx));
        self.taken = true;
        self.not_host = false;
        self.list_open = false;
        self.selected = None;
        cx.notify();
    }

    /// Moves the list's selection as `event` asks (kiln-ui's [`nav_key`]):
    /// ↑ ↓, Home, End, Page Up and Page Down. ↓ or ↑ with the list closed
    /// opens it. False for a key the list doesn't take.
    fn navigate(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let key = event.keystroke.key.as_str();
        if !self.list_shows() {
            if !matches!(key, "up" | "down") {
                return false;
            }
            self.list_open = true;
            self.filter(cx);
            return true;
        }
        let Some(NavKey::To(ix)) = nav_key(event, self.selected, self.rows.len(), MAX_ROWS) else {
            return false;
        };
        self.selected = Some(ix);
        self.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
        cx.notify();
        true
    }

    /// Enter: takes the selected row, or else connects.
    fn submitted(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.selected.filter(|_| self.list_shows()) {
            Some(ix) => self.take(ix, cx),
            None => self.connect(window, cx),
        }
    }

    /// Whether Connect is on: the field has text.
    pub(crate) fn can_connect(&self, cx: &App) -> bool {
        !self.field.read(cx).value().trim().is_empty()
    }

    /// Connects to the host in the field, if it is one.
    pub(crate) fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.step, Step::Host) || !self.can_connect(cx) {
            return;
        }
        let value = self.field.read(cx).value().trim().to_owned();
        let parsed = parse_host(&value).ok().and_then(|entered| {
            let host = HostId::ssh(&entered.host).ok()?;
            Some((host, entered))
        });
        let Some((host, entered)) = parsed else {
            self.not_host = true;
            self.list_open = false;
            cx.notify();
            return;
        };
        // The host, not a pasted `ssh://` form's folder, which the Folder
        // step (part 5) takes.
        if !self.taken {
            self.record_typed(&entered.host, cx);
        }
        // The handshake names the folder of an `ssh://` form, where the
        // Folder step starts; `/` otherwise, which it doesn't.
        let remembered = (entered.folder.as_deref())
            .filter(|folder| RemotePath::new(folder.as_bytes()).is_some())
            .map(str::to_owned);
        let path = (remembered.as_deref())
            .and_then(|folder| RemotePath::new(folder.as_bytes()))
            .unwrap_or_else(|| RemotePath::new(*b"/").expect("/ is a remote path"));
        let label = host.destination();
        let link =
            remote_window::connect_for_sheet(&host, &path, self.workbench.clone(), self.window, cx);
        let changed = cx.observe(&link, |sheet, link, cx| sheet.link_changed(&link, cx));
        self.step = Step::Connecting(Connecting {
            link,
            target: Box::new((host, path)),
            remembered,
            failure: None,
            host: label,
            _changed: changed,
        });
        self.list_open = false;
        // A link a window has connected already says nothing more.
        self.folder_if_connected(cx);
        window.focus(&self.step_focus(cx), cx);
        cx.notify();
    }

    /// Records `host` first in the typed history, off the UI thread.
    fn record_typed(&self, host: &str, cx: &mut Context<Self>) {
        let Some(path) = host_files(cx).typed else {
            return;
        };
        let host = host.to_owned();
        cx.background_spawn(async move {
            if let Err(error) = record_typed_host(&path, &host) {
                log::warn!("can't record {host} in {}: {error}", path.display());
            }
        })
        .detach();
    }

    /// The link moved on: a sign-in prompt the user cancelled cancels the
    /// connect and closes the sheet, as Esc does; a connect that connected
    /// goes on to Folder; a connect that ended without connecting shows
    /// why on the error step, or else goes back to Host, focus in the
    /// field, its notice saying why. A link lost on Folder is the same.
    /// An error shown goes once the link dials again or connects, whoever
    /// asked it to: another sheet's Retry, or a window's Reconnect.
    fn link_changed(&mut self, link: &Entity<RemoteLink>, cx: &mut Context<Self>) {
        let (cancelled, dialing, connected, failed) = {
            let link = link.read(cx);
            let pill = link.pill_state();
            (
                link.sign_in_cancelled(),
                link.is_dialing(),
                matches!(pill, PillState::Connected { .. }),
                !link.is_dialing() && pill == PillState::Disconnected,
            )
        };
        if let Step::Connecting(connecting) = &mut self.step
            && connecting.failure.is_some()
            && (dialing || connected)
        {
            connecting.failure = None;
            self.focus_body(cx);
        }
        if cancelled {
            self.close_sheet(cx);
        } else if connected {
            self.folder_if_connected(cx);
        } else if failed {
            if matches!(self.step, Step::Folder(_))
                && let Step::Folder(folder) = std::mem::replace(&mut self.step, Step::Host)
            {
                self.step = Step::Connecting(folder.on);
            }
            let shown = link.read(cx).failure().and_then(Failure::of);
            if let (Some(failure), Step::Connecting(connecting)) = (shown, &mut self.step) {
                connecting.failure = Some(failure);
                self.focus_body(cx);
                cx.notify();
                return;
            }
            self.return_to_host(false, cx);
            let field = self.field.focus_handle(cx);
            (self
                .window
                .update(cx, |_, window, cx| window.focus(&field, cx)))
            .ok();
        }
        cx.notify();
    }

    /// Focus to the Connecting step's body.
    fn focus_body(&self, cx: &mut Context<Self>) {
        let body = self.body.clone();
        (self
            .window
            .update(cx, |_, window, cx| window.focus(&body, cx)))
        .ok();
    }

    /// The error step's action.
    fn run_error_action(
        &mut self,
        action: ErrorAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            ErrorAction::Back => self.back(window, cx),
            ErrorAction::ShowLog => self.show_log(window, cx),
            ErrorAction::Retry => {
                let Step::Connecting(connecting) = &mut self.step else {
                    return;
                };
                connecting.failure = None;
                let (host, path) = (*connecting.target).clone();
                remote_window::connect_for_sheet(
                    &host,
                    &path,
                    self.workbench.clone(),
                    self.window,
                    cx,
                );
                self.folder_if_connected(cx);
                window.focus(&self.step_focus(cx), cx);
                cx.notify();
            }
            ErrorAction::OpenSettings => {
                self.close_sheet(cx);
                if let Some(workbench) = self.workbench.upgrade() {
                    workbench.update(cx, |workbench, cx| workbench.open_settings_ui(window, cx));
                }
            }
        }
    }

    /// The error step's default action.
    fn default_action(&self) -> Option<ErrorAction> {
        match &self.step {
            Step::Connecting(connecting) => connecting.failure.as_ref()?.actions.first().copied(),
            Step::Host | Step::Folder(_) => None,
        }
    }

    /// Back to the Host step, leaving the link, the field as it was. With
    /// `cancel` (Esc, Back, Cancel) from Connecting, the connect under way
    /// is cancelled, whoever else uses the link; without (the connect
    /// ended, the window went), or from Folder, whose link connected and
    /// may be reconnecting for a window, it goes on for them. A link no one
    /// else uses closes.
    fn return_to_host(&mut self, cancel: bool, cx: &mut Context<Self>) {
        let step = std::mem::replace(&mut self.step, Step::Host);
        let cancel = cancel && matches!(step, Step::Connecting(_));
        let link = step.on().map(|on| on.link.clone());
        // Dropped first, so the cancel isn't taken for a failure.
        drop(step);
        if let Some(link) = link {
            remote_window::leave_from_sheet(&link, self.window, cancel, cx);
        }
        cx.notify();
    }

    /// Back: from Connecting, cancels the connect and returns to Host; from
    /// Folder, returns to Host.
    pub(crate) fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.step.on().is_some() {
            self.return_to_host(true, cx);
            window.focus(&self.field.focus_handle(cx), cx);
        }
    }

    /// Esc or Cancel: cancels what's in flight and closes the sheet.
    pub(crate) fn close(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.close_sheet(cx);
    }

    fn close_sheet(&mut self, cx: &mut Context<Self>) {
        if self.closed {
            return;
        }
        self.closed = true;
        self.leave(true, cx);
        cx.emit(DismissEvent);
    }

    /// Leaves the link, cancelling its connect if `cancel`
    /// ([`Self::return_to_host`]), and the window's sheets.
    fn leave(&mut self, cancel: bool, cx: &mut Context<Self>) {
        self.return_to_host(cancel, cx);
        let (id, me) = (self.window.window_id(), cx.entity_id());
        let sheets = cx.default_global::<Sheets>();
        if sheets
            .0
            .get(&id)
            .is_some_and(|sheet| sheet.entity_id() == me)
        {
            sheets.0.remove(&id);
        }
    }

    /// Opens the connection log in a tab, as the pill's Show Log does: under
    /// the sheet, which stays, and keeps focus.
    fn show_log(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(on) = self.step.on() else {
            return;
        };
        let link = on.link.clone();
        remote_window::run_action(
            &link,
            crate::PillAction::ShowLog,
            self.workbench.clone(),
            window,
            cx,
        );
        window.focus(&self.step_focus(cx), cx);
    }

    /// Goes on from Connecting to Folder once the link is connected: the
    /// field at the remembered folder, or else the host's home folder once
    /// it's read. Focus goes to the field from a window's update.
    fn folder_if_connected(&mut self, cx: &mut Context<Self>) {
        let connected = match &self.step {
            Step::Connecting(connecting) => matches!(
                connecting.link.read(cx).pill_state(),
                PillState::Connected { .. }
            ),
            Step::Host | Step::Folder(_) => false,
        };
        if !connected {
            return;
        }
        let Step::Connecting(on) = std::mem::replace(&mut self.step, Step::Host) else {
            return;
        };
        let remembered = on.remembered.clone();
        self.step = Step::Folder(Box::new(Folder::new(on)));
        self.path.update(cx, |path, cx| path.set_value("", cx));
        self.unselect(cx);
        self.filter_folder(cx);
        match remembered {
            Some(folder) => self.start_at(&folder, cx),
            None => self.read_home(cx),
        }
        let path = self.path.focus_handle(cx);
        (self
            .window
            .update(cx, |_, window, cx| window.focus(&path, cx)))
        .ok();
        cx.notify();
    }

    /// Starts the field at `folder`, and lists it: a fresh field, with no
    /// history to undo.
    fn start_at(&mut self, folder: &str, cx: &mut Context<Self>) {
        let mut value = folder.to_owned();
        if !value.ends_with('/') {
            value.push('/');
        }
        self.path.update(cx, |path, cx| path.set_value(&value, cx));
        self.path_set(cx);
        self.list_field_folder(cx);
    }

    /// Reads the host's home folder off the UI thread, and starts the field
    /// there, unless something was typed meanwhile; at `/` if it can't be
    /// read.
    fn read_home(&mut self, cx: &mut Context<Self>) {
        let Step::Folder(folder) = &mut self.step else {
            return;
        };
        let Some((_, process)) = hosts_of(&folder.on.link, cx) else {
            return;
        };
        let home = cx.background_spawn(async move { home_of(&*process) });
        folder._home = cx.spawn(async move |sheet, cx| {
            let home = home.await;
            (sheet.update(cx, |sheet, cx| {
                if matches!(sheet.step, Step::Folder(_)) && sheet.path_value(cx).is_empty() {
                    sheet.start_at(home.as_deref().unwrap_or("/"), cx);
                }
            }))
            .ok();
        });
    }

    /// What the path field holds.
    fn path_value(&self, cx: &App) -> String {
        self.path.read(cx).value().to_owned()
    }

    /// What the path field holds as typed: without an inline completion,
    /// the selected part up to its end.
    fn typed(&self, cx: &App) -> String {
        let path = self.path.read(cx);
        let (value, selected) = (path.value(), path.selected_range());
        match !selected.is_empty() && selected.end == value.len() {
            true => value[..selected.start].to_owned(),
            false => value.to_owned(),
        }
    }

    /// Puts `value` in the path field, the caret at its end, or with
    /// `completed_from..` selected, an inline completion; the rows follow.
    /// It's an edit of the field's, one step its undo takes back, and the
    /// typing before it stays undoable; a value the field already holds
    /// only moves the selection, as Tab taking an inline completion does.
    fn set_path(
        &mut self,
        value: String,
        completed_from: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Step::Folder(folder) = &mut self.step else {
            return;
        };
        let end = value.len();
        let edits = self.path.read(cx).value() != value;
        if edits {
            folder.own = Some(value.clone());
        }
        self.path.update(cx, |path, cx| {
            if edits {
                let all = 0..path.model().len_utf16();
                path.replace_text_in_range(Some(all), &value, window, cx);
            }
            path.set_selection(completed_from.unwrap_or(end), end, cx);
        });
        self.path_set(cx);
    }

    /// The sheet set the path field: nothing waits on what it held, and the
    /// rows follow.
    fn path_set(&mut self, cx: &mut Context<Self>) {
        let Step::Folder(folder) = &mut self.step else {
            return;
        };
        folder.when_listed = None;
        folder._pause = Task::ready(());
        self.unselect(cx);
        self.filter_folder(cx);
    }

    /// Clears the rows' selection.
    fn unselect(&self, cx: &mut Context<Self>) {
        self.entries
            .update(cx, |list, cx| list.set_selected(None, cx));
    }

    /// The selected row, a folder's.
    fn selected_folder(&self, cx: &App) -> Option<usize> {
        self.entries.read(cx).selected()
    }

    /// The user changed the path field: the rows follow it, and after a
    /// pause the segment completes, the folder listed first if it hasn't
    /// been; after a deletion, an undo or a redo, the folder is only
    /// listed. The sheet's own edit ([`Self::set_path`]) has been dealt with.
    fn path_changed(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let value = self.path_value(cx);
        let handle = self.window;
        let Step::Folder(folder) = &mut self.step else {
            return;
        };
        if folder.own.take().is_some_and(|own| own == value) {
            return;
        }
        let how = match std::mem::take(&mut folder.deleting) {
            true => Complete::List,
            false => Complete::Inline,
        };
        folder.when_listed = None;
        folder._pause = cx.spawn(async move |sheet, cx| {
            cx.background_executor().timer(PAUSE).await;
            (cx.update_window(handle, |_, window, cx| {
                sheet.update(cx, |sheet, cx| sheet.complete(how, window, cx))
            }))
            .ok();
        });
        self.unselect(cx);
        self.filter_folder(cx);
    }

    /// The rows: the entries of the field's folder, as listed, that its
    /// segment as typed starts.
    fn filter_folder(&mut self, cx: &mut Context<Self>) {
        let typed = self.typed(cx);
        let Step::Folder(folder) = &self.step else {
            return;
        };
        let rows = match split(&typed) {
            Some((dir, segment)) => FolderRows {
                dir: dir.to_owned(),
                entries: match folder.listed.get(dir) {
                    Some(Ok(entries)) => (entries.iter())
                        .filter(|entry| shows(&entry.name, segment))
                        .cloned()
                        .collect(),
                    _ => Vec::new(),
                },
            },
            None => FolderRows {
                dir: String::new(),
                entries: Vec::new(),
            },
        };
        self.entries.update(cx, |list, cx| {
            let choosable = rows.folders();
            *list.delegate_mut() = rows;
            list.rows_changed(cx);
            if list.selected().is_some_and(|ix| ix >= choosable) {
                list.set_selected(None, cx);
            }
        });
        cx.notify();
    }

    /// Lists the field's folder now, if it hasn't been.
    fn list_field_folder(&mut self, cx: &mut Context<Self>) {
        let value = self.path_value(cx);
        if let Some((dir, _)) = split(&value) {
            self.request_listing(dir.to_owned(), cx);
        }
    }

    /// Asks the host for `dir`'s entries, off the UI thread, unless they're
    /// listed or being: one request. The field's spinner shows if it's out
    /// longer than [`PAUSE`].
    fn request_listing(&mut self, dir: String, cx: &mut Context<Self>) {
        let Step::Folder(folder) = &mut self.step else {
            return;
        };
        if folder.out.contains_key(&dir) || matches!(folder.listed.get(&dir), Some(Ok(_))) {
            return;
        }
        let Some((fs, _)) = hosts_of(&folder.on.link, cx) else {
            let error = std::io::Error::from(std::io::ErrorKind::NotConnected);
            folder.listed.insert(dir, Err(error.to_string()));
            return self.filter_folder(cx);
        };
        folder.requests += 1;
        let at = PathBuf::from(&dir);
        let listing = cx.background_spawn(async move { list(&*fs, &at) });
        let landed = dir.clone();
        let handle = self.window;
        let listing = cx.spawn(async move |sheet, cx| {
            let listing = listing.await;
            (cx.update_window(handle, |_, window, cx| {
                sheet.update(cx, |sheet, cx| sheet.listed(landed, listing, window, cx))
            }))
            .ok();
        });
        let waited = dir.clone();
        let slow = cx.spawn(async move |sheet, cx| {
            cx.background_executor().timer(PAUSE).await;
            (sheet.update(cx, |sheet, cx| {
                if let Step::Folder(folder) = &mut sheet.step
                    && let Some(out) = folder.out.get_mut(&waited)
                {
                    out.slow = true;
                    cx.notify();
                }
            }))
            .ok();
        });
        let out = Out {
            slow: false,
            _listing: listing,
            _slow: slow,
        };
        folder.out.insert(dir, out);
        cx.notify();
    }

    /// `dir`'s listing landed: the rows follow, and the field completes as
    /// was asked while it was out, if it's still on `dir`.
    fn listed(
        &mut self,
        dir: String,
        listing: Listing,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let value = self.path_value(cx);
        let Step::Folder(folder) = &mut self.step else {
            return;
        };
        folder.out.remove(&dir);
        folder.listed.insert(dir.clone(), listing);
        let how = (folder.when_listed.take_if(|(on, _)| *on == dir)).map(|(_, how)| how);
        self.filter_folder(cx);
        if let (Some(how), Some((on, _))) = (how, split(&value))
            && on == dir
        {
            self.apply_completion(how, window, cx);
        }
    }

    /// Completes the field as `how` says, once its folder is listed:
    /// listing it first if it hasn't been.
    fn complete(&mut self, how: Complete, window: &mut Window, cx: &mut Context<Self>) {
        let value = self.path_value(cx);
        let Some((dir, _)) = split(&value) else {
            return;
        };
        let dir = dir.to_owned();
        let Step::Folder(folder) = &mut self.step else {
            return;
        };
        if matches!(folder.listed.get(&dir), Some(Ok(_))) {
            self.apply_completion(how, window, cx);
        } else {
            let how = match folder.when_listed.take() {
                Some((on, asked)) if on == dir => how.max(asked),
                _ => how,
            };
            folder.when_listed = Some((dir.clone(), how));
            self.request_listing(dir, cx);
        }
    }

    /// Completes the field's segment from its folder's listing: see
    /// [`Complete`].
    fn apply_completion(&mut self, how: Complete, window: &mut Window, cx: &mut Context<Self>) {
        let value = self.path_value(cx);
        let typed = self.typed(cx);
        let at_end = self.path.read(cx).selected_range().end == value.len();
        let selected = self.selected_folder(cx);
        let Step::Folder(folder) = &self.step else {
            return;
        };
        if how == Complete::Take
            && let Some(ix) = selected
        {
            return self.enter_row(ix, window, cx);
        }
        let Some((dir, segment)) = split(&typed) else {
            return;
        };
        let Some(Ok(entries)) = folder.listed.get(dir) else {
            return;
        };
        if how == Complete::List || !at_end || segment.is_empty() {
            return;
        }
        let names: Vec<&str> = (entries.iter())
            .filter(|entry| entry.folder && shows(&entry.name, segment))
            .map(|entry| entry.name.as_str())
            .collect();
        // Tab on a segment naming the one folder it starts enters it.
        if let (Complete::Take, [name]) = (how, names.as_slice())
            && *name == segment
        {
            let (dir, name) = (dir.to_owned(), (*name).to_owned());
            return self.enter(&dir, &name, window, cx);
        }
        let start = common_start(&names);
        if start.len() <= segment.len() {
            // Tab over an inline completion keeps it, the caret after it.
            if how == Complete::Take && typed.len() < value.len() {
                self.set_path(value, None, window, cx);
            }
            return;
        }
        let completed = format!("{dir}{start}");
        let from = (how == Complete::Inline).then_some(typed.len());
        self.set_path(completed, from, window, cx);
    }

    /// Enters `dir`'s folder `name`, and lists it.
    fn enter(&mut self, dir: &str, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.set_path(format!("{dir}{name}/"), None, window, cx);
        self.list_field_folder(cx);
    }

    /// Enters row `ix`'s folder.
    fn enter_row(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.step, Step::Folder(_)) {
            return;
        }
        let rows = self.entries.read(cx).delegate();
        let Some(entry) = rows.entries.get(ix).filter(|entry| entry.folder) else {
            return;
        };
        let (dir, name) = (rows.dir.clone(), entry.name.clone());
        self.enter(&dir, &name, window, cx);
    }

    /// →: enters the selected row's folder, or else, the caret at the end,
    /// the folder the segment names (an inline completion's, say). False
    /// if there's none, the key going to the field.
    fn enter_by_key(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(ix) = self.selected_folder(cx) {
            self.enter_row(ix, window, cx);
            return true;
        }
        let Step::Folder(folder) = &self.step else {
            return false;
        };
        let value = self.path_value(cx);
        if self.path.read(cx).selected_range().end != value.len() {
            return false;
        }
        let Some((dir, segment)) = split(&value) else {
            return false;
        };
        let named = matches!(
            folder.listed.get(dir),
            Some(Ok(entries)) if entries.iter().any(|entry| entry.folder && entry.name == segment)
        );
        if named && !segment.is_empty() {
            let (dir, name) = (dir.to_owned(), segment.to_owned());
            self.enter(&dir, &name, window, cx);
        }
        named
    }

    /// ← or Backspace with nothing after the last `/`, the caret there:
    /// goes up a folder, and lists it. False otherwise, the key going to
    /// the field.
    fn up_by_key(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let value = self.path_value(cx);
        let selected = self.path.read(cx).selected_range();
        if !selected.is_empty() || selected.end != value.len() {
            return false;
        }
        let Some(parent) = split(&value)
            .filter(|(_, segment)| segment.is_empty())
            .and_then(|(dir, _)| parent_of(dir))
        else {
            return false;
        };
        self.set_path(parent.to_owned(), None, window, cx);
        self.list_field_folder(cx);
        true
    }

    /// Whether focus is in the Folder step's field.
    fn in_path(&self, window: &Window, cx: &App) -> bool {
        matches!(self.step, Step::Folder(_)) && self.path.focus_handle(cx).is_focused(window)
    }

    fn capture_right(
        &mut self,
        _: &text_field::Right,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.in_path(window, cx) && self.enter_by_key(window, cx) {
            cx.stop_propagation();
        }
    }

    fn capture_left(&mut self, _: &text_field::Left, window: &mut Window, cx: &mut Context<Self>) {
        if self.in_path(window, cx) && self.up_by_key(window, cx) {
            cx.stop_propagation();
        }
    }

    fn capture_backspace(
        &mut self,
        _: &text_field::Backspace,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.in_path(window, cx) {
            return;
        }
        match self.up_by_key(window, cx) {
            true => cx.stop_propagation(),
            false => self.deleting(window, cx),
        }
    }

    /// A deleting key in the path field: [`Self::deleting`].
    fn capture_deleting(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.in_path(window, cx) {
            self.deleting(window, cx);
        }
    }

    /// A deleting key, or undo or redo, before the field takes it: the
    /// change it makes isn't typing, so its pause lists and doesn't
    /// complete what was just deleted or undone again. One that deletes nothing (Delete at the end, Cut with
    /// nothing selected) makes no change, so the mark goes once the key is
    /// done, and doesn't fall on the typing after.
    fn deleting(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Step::Folder(folder) = &mut self.step else {
            return;
        };
        folder.deleting = true;
        let before = self.path_value(cx);
        cx.defer_in(window, move |sheet, _, cx| {
            let unchanged = sheet.path_value(cx) == before;
            if let Step::Folder(folder) = &mut sheet.step
                && unchanged
            {
                folder.deleting = false;
            }
        });
    }

    /// ↑ ↓, Home, End, Page Up and Page Down move the selection among the
    /// rows' folders. False for a key they don't take.
    fn navigate_folder(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        if !matches!(self.step, Step::Folder(_)) {
            return false;
        }
        let list = self.entries.read(cx);
        let count = list.delegate().folders();
        let Some(NavKey::To(ix)) = nav_key(event, list.selected(), count, FOLDER_ROWS) else {
            return false;
        };
        self.entries
            .update(cx, |list, cx| list.set_selected(Some(ix), cx));
        true
    }

    /// Enter in the path field: enters the selected row's folder, or else
    /// opens the field's.
    fn path_submitted(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.step, Step::Folder(_))
            && let Some(ix) = self.selected_folder(cx)
        {
            return self.enter_row(ix, window, cx);
        }
        self.open(window, cx);
    }

    /// The folder Open opens: the field's, absolute, its trailing `/`s
    /// aside and its other bytes as they are (a name may end in a space).
    fn open_target(&self, cx: &App) -> Option<RemotePath> {
        if !matches!(self.step, Step::Folder(_)) {
            return None;
        }
        let value = self.path.read(cx).value();
        if !value.starts_with('/') {
            return None;
        }
        let path = match value.trim_end_matches('/') {
            "" => "/",
            path => path,
        };
        RemotePath::new(path.as_bytes())
    }

    /// Whether Open is on: the field holds an absolute path.
    pub(crate) fn can_open(&self, cx: &App) -> bool {
        self.open_target(cx).is_some()
    }

    /// Open: opens the field's folder on the link, in this window if it's
    /// empty, else in a new one ([`remote_window::open_from_sheet`]), and
    /// the sheet goes. The link stays for the window.
    pub(crate) fn open(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.open_target(cx) else {
            return;
        };
        let Step::Folder(folder) = std::mem::replace(&mut self.step, Step::Host) else {
            return;
        };
        let link = folder.on.link.clone();
        drop(folder);
        let host = link.read(cx).host().clone();
        let location = fe_host::ProjectLocation::Remote { host, path };
        let empty =
            (self.workbench.upgrade()).is_some_and(|workbench| workbench.read(cx).is_empty(cx));
        let window = self.window;
        self.closed = true;
        // With no link in the step, it leaves only the window's sheets.
        self.leave(false, cx);
        cx.emit(DismissEvent);
        cx.defer(move |cx| remote_window::open_from_sheet(location, &link, window, empty, cx));
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        if keystroke.modifiers.modified() {
            return;
        }
        let host = matches!(self.step, Step::Host);
        let folder = matches!(self.step, Step::Folder(_));
        match keystroke.key.as_str() {
            "escape" => self.close(window, cx),
            "enter" if self.default_action().is_some() => {
                let action = self.default_action().expect("checked");
                self.run_error_action(action, window, cx)
            }
            _ if host && self.navigate(event, cx) => {}
            "tab" if host && self.list_shows() => self.take(self.selected.unwrap_or(0), cx),
            _ if folder && self.navigate_folder(event, cx) => {}
            "tab" if folder => self.complete(Complete::Take, window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    /// The status line's state, while connecting.
    pub(crate) fn status(&self, cx: &App) -> Option<Status> {
        match &self.step {
            Step::Host | Step::Folder(_) => None,
            Step::Connecting(connecting) if connecting.failure.is_some() => None,
            Step::Connecting(connecting) => Some(Status::of(connecting.link.read(cx))),
        }
    }

    /// Whether the footnote shows: on a first connect to the host.
    fn footnote(&self, cx: &App) -> bool {
        match &self.step {
            Step::Host | Step::Folder(_) => false,
            Step::Connecting(connecting) => {
                connecting.failure.is_none() && connecting.link.read(cx).installs()
            }
        }
    }

    fn render_rows(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let colors = cx.theme().colors;
        let code = code_family(cx);
        let count = self.rows.len();
        range
            .filter_map(|ix| {
                let suggestion = self.suggestions.get(*self.rows.get(ix)?)?.clone();
                let state = RowState {
                    selected: self.selected == Some(ix),
                    hovered: false,
                    focused: false,
                };
                let source = match suggestion.source {
                    Source::Recent => tr!("workbench-remote-connect-source-recent"),
                    Source::SshConfig => tr!("workbench-remote-connect-source-ssh-config"),
                    Source::Typed => tr!("workbench-remote-connect-source-typed"),
                };
                let row = ListRow::new(state)
                    .px_2()
                    .gap_2()
                    .child(IconRef::Bundled(Icon::Server).element(GLYPH, colors.text.muted))
                    .child(
                        div()
                            .flex_none()
                            .font_family(code.clone())
                            .text_size(CODE_SMALL.size)
                            .text_color(colors.text.primary)
                            .child(suggestion.host.clone()),
                    )
                    .when_some(suggestion.hostname.clone(), |row, hostname| {
                        row.child(
                            div()
                                .ml(px(4.))
                                .font_family(code.clone())
                                .text_size(CODE_SMALL.size)
                                .text_color(colors.text.muted)
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .child(hostname),
                        )
                    })
                    .child(
                        div()
                            .ml_auto()
                            .flex_none()
                            .text_size(UI_SMALL.size)
                            .text_color(colors.text.muted)
                            .child(source),
                    );
                let name = suggestion.host.clone();
                let element = state
                    .option(
                        div().id(("remote-connect-row", ix)),
                        name,
                        (ix, count),
                        window,
                        cx,
                    )
                    .w_full()
                    .cursor_pointer()
                    .hover(|row| row.bg(colors.list.row_hover))
                    .on_click(cx.listener(move |sheet, _, _, cx| sheet.take(ix, cx)))
                    .child(row);
                Some(element.into_any_element())
            })
            .collect()
    }

    fn render_host(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let code = code_family(cx);
        let field = div()
            .relative()
            .font_family(code)
            .child(self.field.clone())
            .when(self.not_host, |field| {
                field.child(
                    div()
                        .debug_selector(|| verbatim!("remote-connect-not-host-edge").to_owned())
                        .absolute()
                        .inset_0()
                        .rounded(radius::CONTROL)
                        .border_1()
                        .border_color(colors.status.error),
                )
            });
        let list = self.list_shows().then(|| {
            let count = self.rows.len();
            let name = tr!("workbench-remote-connect-hosts");
            node(
                div().id("remote-connect-list"),
                window,
                cx,
                Role::ListBox,
                name,
            )
            .debug_selector(|| verbatim!("remote-connect-hosts").to_owned())
            .mt_1()
            .py_1()
            .rounded(radius::MENU)
            .border_1()
            .border_color(colors.border.default)
            .bg(colors.surface.raised)
            .child(
                uniform_list(
                    "remote-connect-rows",
                    count,
                    cx.processor(|sheet, range, window, cx| sheet.render_rows(range, window, cx)),
                )
                .track_scroll(&self.scroll)
                .h(height::ROW * count.min(MAX_ROWS) as f32),
            )
        });
        let error = self.not_host.then(|| {
            div()
                .debug_selector(|| verbatim!("remote-connect-not-host").to_owned())
                .mt_1()
                .flex()
                .items_center()
                .gap_1()
                .child(IconRef::Bundled(Icon::CircleX).element(px(12.), colors.status.error))
                .child(
                    div()
                        .text_size(UI_SMALL.size)
                        .line_height(UI_SMALL.line_height)
                        .text_color(colors.text.muted)
                        .child(tr!("workbench-remote-connect-not-host")),
                )
        });
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .pb_1()
                    .text_size(UI_SMALL.size)
                    .text_color(colors.text.muted)
                    .child(tr!("workbench-remote-connect-host")),
            )
            .child(field)
            .children(error)
            .children(list)
            .into_any_element()
    }

    /// The Folder step's rows: a folder's glyph in its tint and its name in
    /// ink, choosable; a file's glyph and name in muted, not.
    fn render_folder(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let code = code_family(cx);
        let typed = self.typed(cx);
        let Step::Folder(folder) = &self.step else {
            return div().into_any_element();
        };
        let dir = split(&typed).map(|(dir, _)| dir.to_owned());
        let slow = (dir.as_deref())
            .and_then(|dir| folder.out.get(dir))
            .is_some_and(|out| out.slow);
        let failed = (dir.as_deref()).and_then(|dir| match folder.listed.get(dir) {
            Some(Err(error)) => Some((dir.to_owned(), error.clone())),
            _ => None,
        });
        let field = div()
            .relative()
            .font_family(code)
            .child(self.path.clone())
            .when(slow, |field| {
                field.child(
                    div()
                        .debug_selector(|| verbatim!("remote-connect-row-spinner").to_owned())
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .right(px(6.))
                        .flex()
                        .items_center()
                        .child(Spinner::new(SPINNER, colors.text.muted)),
                )
            });
        let contents =
            match failed {
                Some((dir, error)) => div()
                    .debug_selector(|| verbatim!("remote-connect-list-error").to_owned())
                    .h(height::ROW * FOLDER_ROWS as f32)
                    .p_2()
                    .flex()
                    .items_start()
                    .gap_2()
                    .child(div().flex_none().child(
                        IconRef::Bundled(Icon::CircleX).element(SPINNER, colors.status.error),
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(UI_BODY.size)
                            .line_height(UI_BODY.line_height)
                            .text_color(colors.text.primary)
                            .child(tr!(
                                "workbench-remote-connect-list-failed",
                                path = dir.as_str(),
                                error = error.as_str()
                            )),
                    )
                    .into_any_element(),
                None => div()
                    .w_full()
                    .h(height::ROW * FOLDER_ROWS as f32)
                    .child(self.entries.clone())
                    .into_any_element(),
            };
        let list = div()
            .debug_selector(|| verbatim!("remote-connect-entries").to_owned())
            .mt_2()
            .py_1()
            .rounded(radius::MENU)
            .border_1()
            .border_color(colors.border.default)
            .bg(colors.surface.raised)
            .child(contents);
        div()
            .flex()
            .flex_col()
            .child(field)
            .child(list)
            .into_any_element()
    }

    /// The error step's message, in the status line's place.
    fn render_error(&self, failure: &Failure, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        let (icon, selector) = match failure.host_key {
            true => (
                Icon::ShieldAlert,
                verbatim!("remote-connect-error-shield-alert"),
            ),
            false => (Icon::CircleX, verbatim!("remote-connect-error-circle-x")),
        };
        let code = code_family(cx);
        div()
            .track_focus(&self.body)
            .debug_selector(|| verbatim!("remote-connect-error").to_owned())
            .flex()
            .items_start()
            .gap_2()
            .child(
                div()
                    .debug_selector(|| selector.to_owned())
                    .flex_none()
                    .child(IconRef::Bundled(icon).element(SPINNER, colors.status.error)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(UI_BODY.size)
                    .line_height(UI_BODY.line_height)
                    .text_color(colors.text.primary)
                    .child(failure.lead.clone())
                    .when_some(failure.code.clone(), |message, line| {
                        message.child(" ").child(
                            div()
                                .font_family(code)
                                .text_size(CODE_SMALL.size)
                                .child(line),
                        )
                    }),
            )
            .into_any_element()
    }

    fn render_connecting(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if let Step::Connecting(Connecting {
            failure: Some(failure),
            ..
        }) = &self.step
        {
            let failure = failure.clone();
            return self.render_error(&failure, cx);
        }
        let colors = cx.theme().colors;
        let host = match &self.step {
            Step::Connecting(connecting) => connecting.host.clone(),
            Step::Host | Step::Folder(_) => String::new(),
        };
        let status = self.status(cx).unwrap_or(Status::Connecting);
        let fraction = status.fraction();
        let spinning = status != Status::Connected;
        div()
            .track_focus(&self.body)
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when(spinning, |row| {
                        row.child(Spinner::new(SPINNER, colors.text.muted))
                    })
                    .child(
                        div()
                            .debug_selector(|| verbatim!("remote-connect-status").to_owned())
                            .text_size(UI_BODY.size)
                            .line_height(UI_BODY.line_height)
                            .text_color(colors.text.primary)
                            .child(status.line(&host)),
                    ),
            )
            .when_some(fraction, |body, fraction| {
                body.child(div().pl(SPINNER + px(8.)).child(progress_bar(
                    fraction,
                    [
                        verbatim!("remote-connect-bar"),
                        verbatim!("remote-connect-bar-fill"),
                    ],
                    cx,
                )))
            })
            .into_any_element()
    }

    fn render_footnote(&self, host: &str, cx: &mut Context<Self>) -> AnyElement {
        let colors = cx.theme().colors;
        div()
            .debug_selector(|| verbatim!("remote-connect-footnote").to_owned())
            .text_size(UI_SMALL.size)
            .line_height(UI_SMALL.line_height)
            .text_color(colors.text.muted)
            .child(tr!("workbench-remote-connect-footnote", host = host))
            .child(
                Button::new(
                    verbatim!("remote-connect-learn-more"),
                    text!("workbench-remote-connect-learn-more"),
                )
                .ghost()
                .small()
                .focus_handle(&self.learn_more)
                .on_click(|_, _, cx| cx.open_url(crate::help_links::documentation())),
            )
            .into_any_element()
    }

    fn render_buttons(&self, cx: &mut Context<Self>) -> AnyElement {
        let (left, right): (Vec<AnyElement>, Vec<AnyElement>) = match &self.step {
            Step::Host => (
                Vec::new(),
                vec![
                    Button::new(
                        verbatim!("remote-connect-cancel"),
                        text!("workbench-remote-connect-cancel"),
                    )
                    .on_click(cx.listener(|sheet, _, window, cx| sheet.close(window, cx)))
                    .into_any_element(),
                    Button::new(
                        verbatim!("remote-connect-connect"),
                        text!("workbench-remote-connect-connect"),
                    )
                    .primary()
                    .disabled(!self.can_connect(cx))
                    .on_click(cx.listener(|sheet, _, window, cx| sheet.connect(window, cx)))
                    .into_any_element(),
                ],
            ),
            Step::Connecting(Connecting {
                failure: Some(failure),
                ..
            }) => {
                let button = |action: ErrorAction, cx: &mut Context<Self>| {
                    let button = Button::new(action.id(), action.text()).on_click(cx.listener(
                        move |sheet, _, window, cx| sheet.run_error_action(action, window, cx),
                    ));
                    match failure.actions.first() == Some(&action) {
                        true => button.primary(),
                        false => button,
                    }
                    .into_any_element()
                };
                let left = (failure.actions.iter())
                    .filter(|action| **action == ErrorAction::ShowLog)
                    .map(|action| button(*action, cx))
                    .collect();
                // The default sits last, as Connect does.
                let right = (failure.actions.iter().rev())
                    .filter(|action| **action != ErrorAction::ShowLog)
                    .map(|action| button(*action, cx))
                    .collect();
                (left, right)
            }
            Step::Folder(_) => (
                vec![
                    Button::new(
                        verbatim!("remote-connect-back"),
                        text!("workbench-remote-connect-back"),
                    )
                    .on_click(cx.listener(|sheet, _, window, cx| sheet.back(window, cx)))
                    .into_any_element(),
                ],
                vec![
                    Button::new(
                        verbatim!("remote-connect-cancel"),
                        text!("workbench-remote-connect-cancel"),
                    )
                    .on_click(cx.listener(|sheet, _, window, cx| sheet.close(window, cx)))
                    .into_any_element(),
                    Button::new(
                        verbatim!("remote-connect-open"),
                        text!("workbench-remote-connect-open"),
                    )
                    .primary()
                    .disabled(!self.can_open(cx))
                    .on_click(cx.listener(|sheet, _, window, cx| sheet.open(window, cx)))
                    .into_any_element(),
                ],
            ),
            Step::Connecting(_) => (
                vec![
                    Button::new(
                        verbatim!("remote-connect-back"),
                        text!("workbench-remote-connect-back"),
                    )
                    .on_click(cx.listener(|sheet, _, window, cx| sheet.back(window, cx)))
                    .into_any_element(),
                    Button::new(
                        verbatim!("remote-connect-show-log"),
                        text!("workbench-remote-connect-show-log"),
                    )
                    .on_click(cx.listener(|sheet, _, window, cx| sheet.show_log(window, cx)))
                    .into_any_element(),
                ],
                vec![
                    Button::new(
                        verbatim!("remote-connect-cancel"),
                        text!("workbench-remote-connect-cancel"),
                    )
                    .on_click(cx.listener(|sheet, _, window, cx| sheet.close(window, cx)))
                    .into_any_element(),
                ],
            ),
        };
        div()
            .flex()
            .items_center()
            .gap_2()
            .children(left)
            .child(div().flex_1())
            .children(right)
            .into_any_element()
    }
}

/// The code family, for the field and the hosts.
fn code_family(cx: &App) -> SharedString {
    (cx.try_global::<FontFamilies>().cloned().unwrap_or_default()).family(FamilySlot::Code, cx)
}

impl Render for ConnectSheet {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors;
        let look = crate::workbench::toast::card_look(&colors);
        let (heading, host) = match &self.step {
            Step::Host => (tr!("workbench-remote-connect-title"), None),
            Step::Connecting(connecting) => (
                tr!(
                    "workbench-remote-connect-title-connecting",
                    host = connecting.host.as_str()
                ),
                Some(connecting.host.clone()),
            ),
            Step::Folder(folder) => (
                tr!(
                    "workbench-remote-connect-title-folder",
                    host = folder.on.host.as_str()
                ),
                None,
            ),
        };
        let body = match self.step {
            Step::Host => self.render_host(window, cx),
            Step::Connecting(_) => self.render_connecting(cx),
            Step::Folder(_) => self.render_folder(cx),
        };
        let footnote = (host.as_deref())
            .filter(|_| self.footnote(cx))
            .map(|host| self.render_footnote(host, cx));
        let buttons = self.render_buttons(cx);
        let sheet =
            node(
                div().id("remote-connect-sheet"),
                window,
                cx,
                Role::Dialog,
                heading.clone(),
            )
            .debug_selector(|| verbatim!("remote-connect-sheet").to_owned())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key_down))
            // The path field's arrows and deletions, before it takes them.
            .capture_action(cx.listener(Self::capture_right))
            .capture_action(cx.listener(Self::capture_left))
            .capture_action(cx.listener(Self::capture_backspace))
            .capture_action(cx.listener(|sheet, _: &text_field::Delete, window, cx| {
                sheet.capture_deleting(window, cx)
            }))
            .capture_action(
                cx.listener(|sheet, _: &text_field::DeleteWordLeft, window, cx| {
                    sheet.capture_deleting(window, cx)
                }),
            )
            .capture_action(
                cx.listener(|sheet, _: &text_field::DeleteWordRight, window, cx| {
                    sheet.capture_deleting(window, cx)
                }),
            )
            .capture_action(cx.listener(|sheet, _: &text_field::Undo, window, cx| {
                sheet.capture_deleting(window, cx)
            }))
            .capture_action(cx.listener(|sheet, _: &text_field::Redo, window, cx| {
                sheet.capture_deleting(window, cx)
            }))
            .capture_action(cx.listener(|sheet, _: &text_field::Cut, window, cx| {
                sheet.capture_deleting(window, cx)
            }))
            // Clicks stay in the sheet.
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .w(SHEET_WIDTH)
            .max_w_full()
            .mt(px(64.))
            .p(px(16.))
            .flex()
            .flex_col()
            .gap_3()
            .bg(look.fill)
            .rounded(look.radius)
            .shadow(vec![look.shadow])
            .border_1()
            .border_color(colors.border.default)
            .text_color(colors.text.primary)
            .child(
                div()
                    .text_size(UI_HEADING.size)
                    .line_height(UI_HEADING.line_height)
                    .font_weight(gpui::FontWeight(f32::from(UI_HEADING.weight)))
                    .child(heading),
            )
            .child(body)
            .children(footnote)
            .child(buttons);
        // The scrim takes the clicks outside the sheet, so they don't reach
        // the window under it.
        div()
            .id("remote-connect-scrim")
            .occlude()
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .items_center()
            .bg(colors.surface.overlay)
            .child(sheet)
    }
}

#[cfg(all(test, unix))]
impl ConnectSheet {
    /// The completion rows as drawn: each host, its `HostName` and its
    /// source.
    pub(crate) fn shown_rows(&self) -> Vec<(String, Option<String>, String)> {
        if !self.list_shows() {
            return Vec::new();
        }
        (self.rows.iter())
            .map(|&ix| {
                let suggestion = &self.suggestions[ix];
                let source = match suggestion.source {
                    Source::Recent => tr!("workbench-remote-connect-source-recent"),
                    Source::SshConfig => tr!("workbench-remote-connect-source-ssh-config"),
                    Source::Typed => tr!("workbench-remote-connect-source-typed"),
                };
                (
                    suggestion.host.clone(),
                    suggestion.hostname.clone(),
                    source.to_string(),
                )
            })
            .collect()
    }

    /// What the field holds.
    pub(crate) fn host_text(&self, cx: &App) -> String {
        self.field.read(cx).value().to_owned()
    }

    /// "Not an ssh host", if it shows.
    pub(crate) fn not_host_text(&self) -> Option<String> {
        self.not_host
            .then(|| tr!("workbench-remote-connect-not-host").to_string())
    }

    /// The status line as drawn, without its isolation marks, while
    /// connecting.
    pub(crate) fn status_line(&self, cx: &App) -> Option<String> {
        let Step::Connecting(connecting) = &self.step else {
            return None;
        };
        let line = self.status(cx)?.line(&connecting.host);
        Some(kiln_l10n::strip_isolates(&line).into_owned())
    }

    /// The footnote as drawn, without its isolation marks, if it shows.
    pub(crate) fn footnote_text(&self, cx: &App) -> Option<String> {
        let Step::Connecting(connecting) = &self.step else {
            return None;
        };
        self.footnote(cx).then(|| {
            let host = connecting.host.as_str();
            let text = tr!("workbench-remote-connect-footnote", host = host);
            kiln_l10n::strip_isolates(&text).into_owned()
        })
    }

    /// Whether it's on the Connecting step, not showing an error.
    pub(crate) fn is_connecting(&self) -> bool {
        matches!(&self.step, Step::Connecting(connecting) if connecting.failure.is_none())
    }

    /// The error step as drawn, without isolation marks: whether it's the
    /// changed host key's, the message, and the actions' labels, the default
    /// first.
    pub(crate) fn error_shown(&self) -> Option<(bool, String, Vec<String>)> {
        let Step::Connecting(Connecting {
            failure: Some(failure),
            ..
        }) = &self.step
        else {
            return None;
        };
        let mut message = failure.lead.to_string();
        if let Some(code) = &failure.code {
            message.push(' ');
            message.push_str(code);
        }
        let labels = (failure.actions.iter())
            .map(|action| kiln_l10n::strip_isolates(&action.label()).into_owned())
            .collect();
        Some((
            failure.host_key,
            kiln_l10n::strip_isolates(&message).into_owned(),
            labels,
        ))
    }

    /// The footnote's Learn more, for a test to focus.
    pub(crate) fn learn_more_focus(&self) -> FocusHandle {
        self.learn_more.clone()
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.closed
    }

    /// Whether it's on the Folder step.
    pub(crate) fn is_on_folder(&self) -> bool {
        matches!(self.step, Step::Folder(_))
    }

    /// What the path field holds, and the part of it selected: an inline
    /// completion's.
    pub(crate) fn path_shown(&self, cx: &App) -> (String, String) {
        let path = self.path.read(cx);
        let value = path.value().to_owned();
        let selected = value[path.selected_range()].to_owned();
        (value, selected)
    }

    /// The Folder step's rows as drawn: each name, and whether it's a
    /// folder (choosable) or a file (dimmed).
    pub(crate) fn folder_rows(&self, cx: &App) -> Vec<(String, bool)> {
        if !matches!(self.step, Step::Folder(_)) {
            return Vec::new();
        }
        (self.entries.read(cx).delegate().entries.iter())
            .map(|entry| (entry.name.clone(), entry.folder))
            .collect()
    }

    /// The selected row's name.
    pub(crate) fn selected_row(&self, cx: &App) -> Option<String> {
        let ix = self.selected_folder(cx)?;
        self.folder_rows(cx).get(ix).map(|(name, _)| name.clone())
    }

    /// How many listings the Folder step has asked the host for.
    pub(crate) fn listings(&self) -> usize {
        match &self.step {
            Step::Folder(folder) => folder.requests,
            _ => 0,
        }
    }

    /// The link the step follows.
    pub(crate) fn link(&self) -> Option<Entity<RemoteLink>> {
        self.step.on().map(|on| on.link.clone())
    }
}
