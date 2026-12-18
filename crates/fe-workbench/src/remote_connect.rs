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
//!   Once connected, the sheet waits for the Folder step (part 5).
//!
//! Esc cancels whatever is in flight and closes the sheet, and Back
//! returns a step: from Connecting, it cancels the connect and goes back to
//! Host with the field as it was. A link no window uses closes with the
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

// Part 5's `remote.open` command opens it; until then only tests do.
#![allow(dead_code)]

use std::{collections::HashMap, ops::Range, path::PathBuf};

use fe_host::{HostId, RemotePath};
use fe_remote_client::{ConnectError, FetchError, Fetching, State};
use fe_ui::{
    ActiveTheme as _, Button, CODE_SMALL, FamilySlot, FontFamilies, Icon, IconRef, ListRow, NavKey,
    Role, RowState, Spinner, TextField, TextFieldEvent, UI_BODY, UI_HEADING, UI_SMALL, height,
    nav_key, node, radius,
};
use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Context, DismissEvent, Entity, EventEmitter,
    FocusHandle, Focusable, Global, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement as _, Pixels, Render, ScrollStrategy, SharedString,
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

/// The server glyph's side, in a completion row.
const GLYPH: Pixels = px(16.);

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
/// history in `typed`.
#[cfg(test)]
pub(crate) fn set_host_files(cx: &mut App, ssh_config: PathBuf, typed: PathBuf) {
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
    /// Why it failed, once it has: the error step replaces the status.
    failure: Option<Failure>,
    /// The host as typed, as the lines name it.
    host: String,
    _changed: Subscription,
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
        let mut subscriptions = vec![
            cx.subscribe_in(&field, window, |sheet, _, event, window, cx| match event {
                TextFieldEvent::Changed => sheet.field_changed(cx),
                TextFieldEvent::Submitted => sheet.submitted(window, cx),
                _ => {}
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
        // The handshake names the folder of an `ssh://` form; the Folder
        // step (part 5) picks the folder otherwise.
        let path = (entered.folder.as_deref())
            .and_then(|folder| RemotePath::new(folder.as_bytes()))
            .unwrap_or_else(|| RemotePath::new(*b"/").expect("/ is a remote path"));
        let label = host.destination();
        let link =
            remote_window::connect_for_sheet(&host, &path, self.workbench.clone(), self.window, cx);
        let changed = cx.observe(&link, |sheet, link, cx| sheet.link_changed(&link, cx));
        self.step = Step::Connecting(Connecting {
            link,
            target: Box::new((host, path)),
            failure: None,
            host: label,
            _changed: changed,
        });
        self.list_open = false;
        window.focus(&self.body, cx);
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
    /// connect and closes the sheet, as Esc does; a connect that ended
    /// without connecting goes back to Host, focus in the field, its notice
    /// saying why.
    fn link_changed(&mut self, link: &Entity<RemoteLink>, cx: &mut Context<Self>) {
        let (cancelled, failed) = {
            let link = link.read(cx);
            (
                link.sign_in_cancelled(),
                !link.is_dialing() && link.pill_state() == PillState::Disconnected,
            )
        };
        if cancelled {
            self.close_sheet(cx);
        } else if failed {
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
                window.focus(&self.body, cx);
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
            Step::Host => None,
        }
    }

    /// Back to the Host step, leaving the link, the field as it was. With
    /// `cancel` (Esc, Back, Cancel) the connect under way is cancelled,
    /// whoever else uses the link; without (the connect ended, the window
    /// went) it goes on for them. A link no one else uses closes.
    fn return_to_host(&mut self, cancel: bool, cx: &mut Context<Self>) {
        let step = std::mem::replace(&mut self.step, Step::Host);
        if let Step::Connecting(connecting) = step {
            let link = connecting.link.clone();
            // Dropped first, so the cancel isn't taken for a failure.
            drop(connecting);
            remote_window::leave_from_sheet(&link, self.window, cancel, cx);
        }
        cx.notify();
    }

    /// Back: from Connecting, cancels the connect and returns to Host.
    pub(crate) fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.step, Step::Connecting(_)) {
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
        let Step::Connecting(connecting) = &self.step else {
            return;
        };
        let link = connecting.link.clone();
        remote_window::run_action(
            &link,
            crate::PillAction::ShowLog,
            self.workbench.clone(),
            window,
            cx,
        );
        window.focus(&self.step_focus(cx), cx);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        if keystroke.modifiers.modified() {
            return;
        }
        let host = matches!(self.step, Step::Host);
        match keystroke.key.as_str() {
            "escape" => self.close(window, cx),
            "enter" if self.default_action().is_some() => {
                let action = self.default_action().expect("checked");
                self.run_error_action(action, window, cx)
            }
            _ if host && self.navigate(event, cx) => {}
            "tab" if host && self.list_shows() => self.take(self.selected.unwrap_or(0), cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    /// The status line's state, while connecting.
    pub(crate) fn status(&self, cx: &App) -> Option<Status> {
        match &self.step {
            Step::Host => None,
            Step::Connecting(connecting) if connecting.failure.is_some() => None,
            Step::Connecting(connecting) => Some(Status::of(connecting.link.read(cx))),
        }
    }

    /// Whether the footnote shows: on a first connect to the host.
    fn footnote(&self, cx: &App) -> bool {
        match &self.step {
            Step::Host => false,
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
            Step::Host => String::new(),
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
        };
        let body = match self.step {
            Step::Host => self.render_host(window, cx),
            Step::Connecting(_) => self.render_connecting(cx),
        };
        let footnote = (host.as_deref())
            .filter(|_| self.footnote(cx))
            .map(|host| self.render_footnote(host, cx));
        let buttons = self.render_buttons(cx);
        let sheet = node(
            div().id("remote-connect-sheet"),
            window,
            cx,
            Role::Dialog,
            heading.clone(),
        )
        .debug_selector(|| verbatim!("remote-connect-sheet").to_owned())
        .track_focus(&self.focus)
        .on_key_down(cx.listener(Self::on_key_down))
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

    /// The bar's fraction, if it shows.
    pub(crate) fn bar(&self, cx: &App) -> Option<f32> {
        self.status(cx)?.fraction()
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
}
