//! The Pull Requests panel: the open pull requests of the root's GitHub
//! repository, read through fe-forge with the window's GitHub token
//! ([`github_auth`]). `pr.show_panel` shows it in the sidebar, made the
//! first time it runs and on the rail from its first showing; a remote
//! window doesn't offer it, its token being this machine's.
//!
//! - **Which repository.** The root's repository, opened under the root's
//!   [`GitTrust`]: its `origin` remote (or its only one) as fe-git's GitHub
//!   remote-link provider reads it ([`Repo::commit_web_url`]), as
//!   `owner/name`. A remote elsewhere says "This repository's origin isn't
//!   on github.com"; an untrusted root asks nothing and says, as the
//!   Changes panel does, to trust it ([`git_untrusted`]).
//! - **Which pull requests.** A segmented control picks Mine, Review
//!   requested or All ([`PullFilter`]); Mine at first, and the last choice
//!   is kept for the window (the panel is the window's).
//! - **When it reads.** As it shows, at most once a [`READ_EVERY`] for the
//!   same root and choice; on another choice; and on Refresh (`pr.refresh`,
//!   its header's button). Nothing polls. A newer read drops the one in
//!   flight; a reply is shown only if it answers the newest.
//! - **What it shows.** A row per pull request: `#123`, muted, its title, a
//!   Draft badge and, for one from another repository, a Fork badge; under
//!   them its author, `head → base` and when it was updated
//!   ([`commit_rows::ago`]). Up, Down, Enter and a click, as a [`List`]'s;
//!   Enter or a click opens its changes in a tab
//!   ([`Workbench::open_pull_request_diff`]); a right click offers Open on
//!   GitHub and Copy Link. Or a spinner while reading, "No open pull
//!   requests", signed out (no token, or one GitHub refused after a fresh
//!   one was tried once: [`github_auth::invalidate`]) with **Set GitHub
//!   Token…**, which runs `github.set_token`, rate limited with when it
//!   resets, or why the read failed.
//!
//! The network is behind [`ForgeTransport`]: under test only a transport
//! the test sets answers, so no test reaches GitHub.
//!
//! [`commit_rows::ago`]: crate::workbench::git_commands::commit_rows::ago

use std::{
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use fe_command::{ContextFrame, Invocation, Source};
use fe_forge::{ForgeError, GitHub, PullFilter, PullRequestSummary, RepoId, Transport};
use fe_git::{
    Repo,
    remote_link::{self, RemoteLinkProvider as _},
};
use fe_gpui::commands::RunCommand;
use fe_ui::{
    ActiveTheme as _, BadgeTone, Button, EmptyState, Icon, List, ListDelegate, ListEvent, ListRow,
    MenuEntry, MenuInput, PopupMenu, RowState, SegmentedControl, Spinner, UI_SMALL,
};
use futures::future::BoxFuture;
use gpui::{
    AnyElement, App, AppContext as _, AsyncApp, ClipboardItem, Context, ElementId, Entity,
    EntityId, FocusHandle, Focusable, Global, InteractiveElement as _, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, ParentElement as _, Pixels, Point, Render, SharedString,
    Styled as _, Subscription, Task, WeakEntity, Window, WindowId, anchored, deferred, div,
    prelude::FluentBuilder as _, px,
};
use kiln::{Cx, platform::command_actions::dispatch_window};
use kiln_l10n::{text, tr, verbatim};
use kiln_shell::PaneAction;

use crate::{
    Workbench,
    dock::{DockOp, SidebarPanel},
    git::GitTrust,
    github_auth,
    workbench::git_commands::{
        commit_rows, git_log::commit_diff_view::pull_request::PullOrigin, git_untrusted,
    },
};

/// The panel in the sidebar: on the rail once it has shown, after the
/// other panels made on first use; focused when shown, for its keys.
pub(crate) const SIDEBAR: SidebarPanel = SidebarPanel {
    panel: crate::DockPanel::new("pull_requests"),
    name: verbatim!("Pull Requests"),
    icon: Icon::GitPullRequest,
    show_command: "pr.show_panel",
    show_op: DockOp::ShowPullRequests,
    order: 130,
    always_on_rail: false,
    focus_on_show: true,
};

/// How long a read stands for the same root and choice before showing the
/// panel reads again.
pub(crate) const READ_EVERY: Duration = Duration::from_secs(60);

/// A row's height: two lines.
pub(crate) const ROW_HEIGHT: Pixels = px(44.);

/// The segments, in the control's order.
const FILTERS: [PullFilter; 3] = [
    PullFilter::Mine,
    PullFilter::ReviewRequested,
    PullFilter::All,
];

/// Its element ids.
const FILTER_ID: &str = "pr-filter";
const REFRESH_ID: &str = "pr-refresh";
// Also its selector, which the tests click.
const SET_TOKEN_ID: &str = verbatim!("pr-set-token");
const MENU_ID: &str = "pr-menu";

/// What the panel's requests are sent through: fe-forge's [`NetTransport`]
/// unless set, and under test one that refuses all, so only a fake a test
/// sets answers.
///
/// [`NetTransport`]: fe_forge::NetTransport
#[derive(Clone)]
pub(crate) struct ForgeTransport(pub(crate) Arc<dyn Transport>);

impl Global for ForgeTransport {}

impl ForgeTransport {
    pub(crate) fn of(cx: &App) -> Arc<dyn Transport> {
        if let Some(transport) = cx.try_global::<ForgeTransport>() {
            return transport.0.clone();
        }
        match cx.background_executor().is_test() {
            true => Arc::new(Unset),
            false => Arc::new(fe_forge::NetTransport::new()),
        }
    }
}

/// The transport of a test that set none: every request fails unsent.
struct Unset;

impl Transport for Unset {
    fn post(
        &self,
        _: &str,
        _: Vec<(String, String)>,
        _: Vec<u8>,
    ) -> BoxFuture<'static, Result<fe_forge::Reply, String>> {
        Box::pin(async { Err(verbatim!("no fake transport is set").to_owned()) })
    }
}

/// Where the panel reads from, as the workbench says when it shows: its
/// root, and whether that's trusted, with the trust git work holds.
#[derive(Clone)]
pub(crate) enum Origin {
    NoFolder,
    Untrusted {
        git: EntityId,
    },
    Trusted {
        root: PathBuf,
        git: EntityId,
        grant: GitTrust,
    },
}

impl Origin {
    /// What a read is kept for: the root's git state, which a new root
    /// replaces, and whether it's trusted.
    fn key(&self) -> ReadKey {
        match self {
            Origin::NoFolder => None,
            Origin::Untrusted { git } => Some((*git, false)),
            Origin::Trusted { git, .. } => Some((*git, true)),
        }
    }
}

/// What a read is kept for ([`Origin::key`]): the root's git state and
/// whether it's trusted; none without a folder.
type ReadKey = Option<(EntityId, bool)>;

/// What a right click on row `ix` at a point in the window runs.
type OnMenu = Rc<dyn Fn(usize, Point<Pixels>, &mut Window, &mut App)>;

/// What the panel shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Shown {
    /// Nothing read yet.
    Nothing,
    Loading,
    /// The pull requests the choice picks, in GitHub's order.
    Pulls(Vec<PullRequestSummary>),
    /// No token; `refused`, GitHub refused the one there was, and a fresh
    /// one too.
    SignedOut {
        refused: bool,
    },
    /// GitHub's rate limit, lifting at `reset` (seconds since the epoch)
    /// if it said.
    RateLimited {
        reset: Option<i64>,
    },
    /// The repository's remote isn't on github.com.
    NotGitHub,
    NoRepository,
    NoFolder,
    Untrusted,
    /// The read failed: why.
    Failed(String),
}

/// The rows the list shows, and when "updated … ago" counts from.
pub(crate) struct PullRows {
    pulls: Vec<PullRequestSummary>,
    now: i64,
    /// A right click on row `ix` at a point in the window.
    on_menu: OnMenu,
}

impl PullRows {
    /// Row `ix`'s texts: `#123`, its title, its badges (Draft, Fork), and
    /// the line under them.
    pub(crate) fn texts(&self, ix: usize) -> (String, String, Vec<String>, String) {
        let pull = &self.pulls[ix];
        let number = tr!("workbench-pr-number", number = pull.number).to_string();
        let badges = [
            pull.draft.then(|| tr!("workbench-pr-draft").to_string()),
            (pull.cross_repository).then(|| tr!("workbench-pr-fork").to_string()),
        ];
        let refs = tr!(
            "workbench-pr-refs",
            head = pull.head_ref.as_str(),
            base = pull.base_ref.as_str()
        );
        let detail = tr!(
            "workbench-pr-row-detail",
            author = pull.author.as_str(),
            refs = refs.to_string(),
            ago = commit_rows::ago(self.now - pull.updated_at)
        );
        let badges = badges.into_iter().flatten().collect();
        (number, pull.title.clone(), badges, detail.to_string())
    }
}

/// A small label badge: `text` in a tone's colours.
fn badge(text: String, tone: BadgeTone, cx: &App) -> gpui::Div {
    let (fill, ink) = tone.colors(&cx.theme().colors);
    div()
        .flex_none()
        .px(px(6.))
        .rounded(fe_ui::radius::CONTROL)
        .bg(fill)
        .text_color(ink)
        .text_size(UI_SMALL.size)
        .line_height(UI_SMALL.line_height)
        .child(text)
}

impl ListDelegate for PullRows {
    fn count(&self) -> usize {
        self.pulls.len()
    }

    /// One click opens a row, as Enter does.
    fn click_confirms(&self) -> bool {
        true
    }

    /// The pull request's URL: a press on one row and a release on the
    /// row a read put in its place aren't a click on either.
    fn row_id(&self, ix: usize) -> ElementId {
        match self.pulls.get(ix) {
            Some(pull) => ElementId::Name(pull.url.clone().into()),
            None => ix.into(),
        }
    }

    fn render_row(
        &mut self,
        ix: usize,
        state: RowState,
        _: &mut Window,
        cx: &mut Context<List<Self>>,
    ) -> AnyElement {
        let c = cx.theme().colors;
        let (number, title, badges, detail) = self.texts(ix);
        let tones = [BadgeTone::Neutral, BadgeTone::Accent];
        let pull = &self.pulls[ix];
        let tones = [pull.draft, pull.cross_repository]
            .into_iter()
            .zip(tones)
            .filter_map(|(shown, tone)| shown.then_some(tone));
        let badges: Vec<_> = (badges.into_iter().zip(tones))
            .map(|(text, tone)| badge(text, tone, cx))
            .collect();
        let first = div()
            .flex()
            .items_center()
            .gap_1()
            .min_w_0()
            .child(div().flex_none().text_color(c.text.muted).child(number))
            .child(
                div()
                    .flex_shrink(1.)
                    .min_w_0()
                    .truncate()
                    .text_color(c.text.primary)
                    .child(title),
            )
            .children(badges);
        let second = div()
            .min_w_0()
            .truncate()
            .text_size(UI_SMALL.size)
            .line_height(UI_SMALL.line_height)
            .text_color(c.text.muted)
            .child(detail);
        let body = ListRow::new(state).h(ROW_HEIGHT).px_3().child(
            div()
                .flex()
                .flex_col()
                .w_full()
                .min_w_0()
                .child(first)
                .child(second),
        );
        let on_menu = self.on_menu.clone();
        div()
            .id(("pr-row", ix))
            .w_full()
            .on_mouse_down(
                MouseButton::Right,
                move |event: &MouseDownEvent, window, cx| {
                    on_menu(ix, event.position, window, cx);
                },
            )
            .child(body)
            .into_any_element()
    }

    fn accessible_name(&self, _: &App) -> SharedString {
        tr!("workbench-pr-list")
    }

    fn row_name(&self, ix: usize, _: &App) -> SharedString {
        let (number, title, badges, detail) = self.texts(ix);
        let badges = badges.join(", ");
        [number, title, badges, detail]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(", ")
            .into()
    }
}

/// An item of a row's menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MenuItem {
    Open,
    CopyLink,
}

const MENU_ITEMS: [MenuItem; 2] = [MenuItem::Open, MenuItem::CopyLink];

impl MenuItem {
    fn title(self) -> SharedString {
        match self {
            MenuItem::Open => tr!("workbench-pr-open"),
            MenuItem::CopyLink => tr!("workbench-pr-copy-link"),
        }
    }
}

/// A row's open menu: the row's pull request's link, the menu, and where
/// it was asked for.
struct RowMenu {
    url: String,
    menu: PopupMenu,
    position: Point<Pixels>,
}

pub(crate) struct PullRequestsPanel {
    filter: PullFilter,
    shown: Shown,
    /// The repository last read and the remote it was found by: for the
    /// header, and to fetch its pull requests from.
    repo: Option<PullOrigin>,
    list: Entity<List<PullRows>>,
    menu: Option<RowMenu>,
    /// Whether it showed when last followed.
    visible: bool,
    /// The last read started: the root it was of, its choice and when.
    read: Option<(ReadKey, PullFilter, Instant)>,
    /// The newest read's number: only its answer is shown.
    generation: u64,
    task: Option<Task<()>>,
    /// The window it's in, whose token it reads with.
    window: WindowId,
    workbench: WeakEntity<Workbench>,
    _list: Subscription,
    _token: Subscription,
}

impl PullRequestsPanel {
    pub(crate) fn new(
        workbench: WeakEntity<Workbench>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let this = cx.entity().downgrade();
        let on_menu: OnMenu = Rc::new({
            let this = this.clone();
            move |ix, position, window, cx| {
                (this.update(cx, |panel, cx| panel.open_menu(ix, position, window, cx))).ok();
            }
        });
        let rows = PullRows {
            pulls: Vec::new(),
            now: commit_rows::now(),
            on_menu,
        };
        let list = cx.new(|cx| List::new(rows, cx));
        let confirmed = cx.subscribe_in(&list, window, |panel, _, event, window, cx| {
            if let ListEvent::Confirmed(ix) = *event {
                panel.open(ix, window, cx);
            }
        });
        let token = cx.observe_global::<github_auth::TokenChanged>(Self::token_changed);
        Self {
            filter: PullFilter::Mine,
            shown: Shown::Nothing,
            repo: None,
            list,
            menu: None,
            visible: false,
            read: None,
            generation: 0,
            task: None,
            window: window.window_handle().window_id(),
            workbench,
            _list: confirmed,
            _token: token,
        }
    }

    /// The keychain's token was set or cleared (in any window): a read
    /// with the token as it is now, at once if it shows, else as it next
    /// comes to show.
    fn token_changed(&mut self, cx: &mut Context<Self>) {
        if !self.visible {
            self.read = None;
            return;
        }
        let workbench = self.workbench.clone();
        // The workbench says where from, once this update is over.
        cx.defer(move |cx| {
            (workbench.update(cx, |workbench, cx| workbench.read_pull_requests(cx))).ok();
        });
    }

    /// The header's actions: Refresh.
    pub(crate) fn pane_actions(&self) -> Vec<PaneAction> {
        let workbench = self.workbench.clone();
        vec![PaneAction {
            id: REFRESH_ID,
            icon: Icon::RefreshCw,
            title: tr!("workbench-pr-refresh"),
            command: Some("pr.refresh"),
            run: Rc::new(move |window, cx| {
                (workbench.update(cx, |workbench, cx| {
                    workbench.refresh_pull_requests(window, cx)
                }))
                .ok();
            }),
            anchored: None,
        }]
    }

    /// Told as the workbench renders whether it shows and where it reads
    /// from: as it comes to show, it reads, unless it read the same root
    /// and choice under a [`READ_EVERY`] ago; and again if the root
    /// changes while it shows.
    pub(crate) fn follow(&mut self, visible: bool, origin: Origin, cx: &mut Context<Self>) {
        let shown_now = visible && !self.visible;
        self.visible = visible;
        if !visible {
            return;
        }
        let stale = match &self.read {
            None => true,
            Some((key, filter, at)) => {
                *key != origin.key()
                    || *filter != self.filter
                    || (shown_now && at.elapsed() >= READ_EVERY)
            }
        };
        if stale {
            self.start_read(origin, cx);
        }
    }

    /// Reads the pull requests the choice picks from `origin`, now, in
    /// place of any read in flight.
    pub(crate) fn start_read(&mut self, origin: Origin, cx: &mut Context<Self>) {
        self.generation += 1;
        let generation = self.generation;
        self.read = Some((origin.key(), self.filter, Instant::now()));
        self.task = None;
        self.menu = None;
        let (root, grant) = match origin {
            Origin::NoFolder => {
                self.repo = None;
                return self.land(Shown::NoFolder, cx);
            }
            Origin::Untrusted { .. } => {
                self.repo = None;
                return self.land(Shown::Untrusted, cx);
            }
            Origin::Trusted { root, grant, .. } => (root, grant),
        };
        self.land(Shown::Loading, cx);
        let (filter, window) = (self.filter, self.window);
        let transport = ForgeTransport::of(cx);
        self.task = Some(cx.spawn(async move |panel, cx| {
            let repo = cx.background_spawn(async move { repo_of(&root, &grant) });
            let repo = repo.await;
            let named = repo.as_ref().ok().cloned();
            let named = panel.update(cx, |panel, cx| {
                panel.repo = named;
                cx.notify();
            });
            let shown = match repo {
                _ if named.is_err() => return,
                Err(shown) => shown,
                Ok(origin) => list(&origin.repo, filter, transport, window, cx).await,
            };
            (panel.update(cx, |panel, cx| {
                if panel.generation == generation {
                    panel.land(shown, cx);
                }
            }))
            .ok();
        }));
    }

    /// Shows `shown`.
    fn land(&mut self, shown: Shown, cx: &mut Context<Self>) {
        let pulls = match &shown {
            Shown::Pulls(pulls) => pulls.clone(),
            _ => Vec::new(),
        };
        self.shown = shown;
        self.list.update(cx, |list, cx| {
            let rows = list.delegate_mut();
            rows.pulls = pulls;
            rows.now = commit_rows::now();
            list.rows_changed(cx);
        });
        cx.notify();
    }

    /// A segment chosen: the pull requests it picks, read now.
    fn choose(&mut self, filter: PullFilter, cx: &mut Context<Self>) {
        if self.filter == filter {
            return;
        }
        self.filter = filter;
        cx.notify();
        let workbench = self.workbench.clone();
        // The workbench says where from, once this update is over.
        cx.defer(move |cx| {
            (workbench.update(cx, |workbench, cx| workbench.read_pull_requests(cx))).ok();
        });
    }

    /// Opens row `ix`'s pull request's changes in a tab
    /// ([`Workbench::open_pull_request_diff`]), once this update is over.
    fn open(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pull) = self.list.read(cx).delegate().pulls.get(ix) else {
            return;
        };
        let Some(origin) = self.repo.clone() else {
            return;
        };
        let (number, title) = (pull.number, pull.title.clone());
        let workbench = self.workbench.clone();
        window.defer(cx, move |window, cx| {
            (workbench.update(cx, |workbench, cx| {
                workbench.open_pull_request_diff(origin, number, Some(title), window, cx);
            }))
            .ok();
        });
    }

    /// A right click on row `ix` at `position`: selects it and opens its
    /// menu.
    fn open_menu(
        &mut self,
        ix: usize,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pull) = self.list.read(cx).delegate().pulls.get(ix) else {
            return;
        };
        let url = pull.url.clone();
        self.list.update(cx, |list, cx| list.select(ix, cx));
        let entries = (MENU_ITEMS.iter())
            .map(|item| MenuEntry::Item {
                title: item.title(),
                shortcut: None,
            })
            .collect();
        self.menu = Some(RowMenu {
            url,
            menu: PopupMenu::new(entries),
            position,
        });
        window.focus(&self.focus_handle(cx), cx);
        cx.notify();
    }

    /// Runs `item` for the open menu's row, closing it.
    fn run_menu_item(&mut self, item: MenuItem, cx: &mut Context<Self>) {
        let Some(menu) = self.menu.take() else {
            return;
        };
        cx.notify();
        match item {
            MenuItem::Open => cx.open_url(&menu.url),
            MenuItem::CopyLink => cx.write_to_clipboard(ClipboardItem::new_string(menu.url)),
        }
    }

    /// What the open menu's keys and pointer ask.
    fn on_menu_input(&mut self, input: MenuInput, _: &mut Window, cx: &mut Context<Self>) {
        match input {
            MenuInput::Handled => cx.notify(),
            MenuInput::Chosen(ix) => {
                if let Some(&item) = MENU_ITEMS.get(ix) {
                    self.run_menu_item(item, cx);
                }
            }
            MenuInput::Escape | MenuInput::PressedOutside(_) => {
                self.menu = None;
                cx.notify();
            }
        }
    }

    /// A key while the menu is open is the menu's.
    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = &mut self.menu else {
            return;
        };
        if event.keystroke.modifiers.modified() {
            return;
        }
        if let Some(input) = menu.menu.key(event) {
            cx.stop_propagation();
            self.on_menu_input(input, window, cx);
        }
    }

    /// The open menu, drawn over the window where it was asked for.
    fn render_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.menu.as_ref()?;
        let element = menu.menu.render(
            MENU_ID,
            cx,
            |panel| Some(&mut panel.menu.as_mut()?.menu),
            Self::on_menu_input,
        );
        Some(
            deferred(
                anchored()
                    .position(menu.position)
                    .snap_to_window()
                    .child(element),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    /// The heading and hint shown in place of the rows, if any: none while
    /// it lists rows, has read nothing or is reading.
    pub(crate) fn state_texts(&self) -> Option<(SharedString, Option<SharedString>)> {
        Some(match &self.shown {
            Shown::Pulls(pulls) if pulls.is_empty() => (tr!("workbench-pr-none"), None),
            Shown::Pulls(_) | Shown::Nothing | Shown::Loading => return None,
            Shown::SignedOut { refused: true } => (
                tr!("workbench-pr-refused"),
                Some(tr!("workbench-pr-signed-out-hint")),
            ),
            Shown::SignedOut { refused: false } => (
                tr!("workbench-pr-signed-out"),
                Some(tr!("workbench-pr-signed-out-hint")),
            ),
            Shown::RateLimited { reset } => {
                let hint = match reset {
                    Some(reset) => {
                        // Rounded up: "in 0 minutes" would be wrong.
                        let minutes = ((reset - commit_rows::now()).max(1) + 59) / 60;
                        tr!("workbench-pr-rate-limited-until", minutes = minutes)
                    }
                    None => tr!("workbench-pr-rate-limited-later"),
                };
                (tr!("workbench-pr-rate-limited"), Some(hint))
            }
            Shown::NotGitHub => (tr!("workbench-pr-not-github"), None),
            Shown::NoRepository => (tr!("workbench-pr-no-repository"), None),
            Shown::NoFolder => (tr!("workbench-pr-no-folder"), None),
            Shown::Untrusted => (SharedString::from(git_untrusted()), None),
            Shown::Failed(why) => (tr!("workbench-pr-failed"), Some(why.clone().into())),
        })
    }

    /// The block shown in place of the rows, if any: a spinner while it
    /// reads, else [`Self::state_texts`], signed out with Set GitHub
    /// Token…, which runs `github.set_token`.
    fn render_state(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.shown == Shown::Loading {
            let muted = cx.theme().colors.text.muted;
            return Some(
                div()
                    .debug_selector(|| "pr-loading".into())
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(Spinner::new(px(16.), muted))
                    .into_any_element(),
            );
        }
        let (heading, hint) = self.state_texts()?;
        let mut state = EmptyState::new().heading(heading).selector("pr-state");
        if let Some(hint) = hint {
            state = state.hint(hint);
        }
        if let Shown::SignedOut { .. } = self.shown {
            let button = Button::new(SET_TOKEN_ID, text!("workbench-pr-set-token"))
                .on_click(|_, window, cx| run_command(verbatim!("github.set_token"), window, cx));
            state = state
                .icon(Icon::KeyRound)
                .action(div().debug_selector(|| SET_TOKEN_ID.into()).child(button));
        }
        Some(state.into_any_element())
    }
}

/// `root`'s repository on GitHub and the remote it's found by, or what to
/// show in its place: the remote [`Repo::fetch_remote`] picks (HEAD's
/// upstream's, else `origin`), its URL through fe-git's GitHub remote-link
/// provider.
fn repo_of(root: &std::path::Path, grant: &GitTrust) -> Result<PullOrigin, Shown> {
    let repo = match Repo::discover_with(root, grant) {
        Ok(Some(repo)) => repo,
        Ok(None) => return Err(Shown::NoRepository),
        Err(error) => return Err(Shown::Failed(error.to_string())),
    };
    let remote = (repo.fetch_remote())
        .map_err(|error| Shown::Failed(error.to_string()))?
        .ok_or(Shown::NotGitHub)?;
    let url = repo.remote_url(&remote).ok_or(Shown::NotGitHub)?;
    let repo = github_repo(&url).ok_or(Shown::NotGitHub)?;
    Ok(PullOrigin { repo, remote, url })
}

/// The repository remote `url` names, if GitHub's remote-link provider
/// knows it (`owner/name` at github.com, in any URL form git takes).
fn github_repo(url: &str) -> Option<RepoId> {
    let remote =
        remote_link::parse_remote(url).filter(|remote| remote_link::GitHub.matches(remote))?;
    let (owner, name) = remote.path.split_once('/')?;
    Some(RepoId::new(owner, name))
}

/// `repo`'s pull requests `filter` picks, read with window `window`'s
/// token ([`read_github`]).
async fn list(
    repo: &RepoId,
    filter: PullFilter,
    transport: Arc<dyn Transport>,
    window: WindowId,
    cx: &mut AsyncApp,
) -> Shown {
    let repo = repo.clone();
    let read = read_github(transport, window, cx, move |github| {
        let repo = repo.clone();
        Box::pin(async move { github.pulls(&repo, filter).await })
    });
    match read.await {
        Ok(pulls) => Shown::Pulls(pulls),
        Err(GitHubRead::SignedOut { refused }) => Shown::SignedOut { refused },
        Err(GitHubRead::Failed(ForgeError::RateLimited { reset })) => Shown::RateLimited { reset },
        Err(GitHubRead::Failed(error)) => Shown::Failed(error.to_string()),
    }
}

/// Why [`read_github`] read nothing.
#[derive(Debug)]
pub(crate) enum GitHubRead {
    /// No token; `refused`, GitHub refused the one there was, and a fresh
    /// one too.
    SignedOut {
        refused: bool,
    },
    Failed(ForgeError),
}

/// What `read` reads from GitHub through `transport` with window
/// `window`'s token, on the background executor: a 401 has the token
/// resolved again ([`github_auth::invalidate`]) and the read made once
/// more with it.
pub(crate) async fn read_github<T: Send + 'static>(
    transport: Arc<dyn Transport>,
    window: WindowId,
    cx: &mut AsyncApp,
    read: impl Fn(GitHub) -> BoxFuture<'static, Result<T, ForgeError>>,
) -> Result<T, GitHubRead> {
    let mut retried = false;
    loop {
        let token = cx.update(|cx| github_auth::token(window, cx)).await;
        let Some(token) = token else {
            return Err(GitHubRead::SignedOut { refused: retried });
        };
        let github = GitHub::new(transport.clone(), token.secret.clone());
        match cx.background_spawn(read(github)).await {
            Ok(value) => return Ok(value),
            Err(ForgeError::Unauthorized) if !retried => {
                retried = true;
                cx.update(|cx| github_auth::invalidate(window, token.generation, cx));
            }
            Err(ForgeError::Unauthorized) => return Err(GitHubRead::SignedOut { refused: true }),
            Err(error) => return Err(GitHubRead::Failed(error)),
        }
    }
}

/// Runs workbench command `command` from a click, as its key would.
fn run_command(command: &'static str, window: &mut Window, cx: &mut App) {
    let Ok(invocation) = Invocation::of(command) else {
        return;
    };
    let context = [ContextFrame::new(crate::KEY_CONTEXT)]
        .into_iter()
        .collect();
    let invocation = invocation.source(Source::Mouse).context(context);
    window.dispatch_action(Box::new(RunCommand(invocation)), cx);
}

impl Focusable for PullRequestsPanel {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.list.focus_handle(cx)
    }
}

impl Render for PullRequestsPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.theme().colors;
        let segments = FILTERS.map(|filter| match filter {
            PullFilter::Mine => tr!("workbench-pr-filter-mine"),
            PullFilter::ReviewRequested => tr!("workbench-pr-filter-review-requested"),
            PullFilter::All => tr!("workbench-pr-filter-all"),
        });
        let chosen = FILTERS.iter().position(|filter| *filter == self.filter);
        let control = SegmentedControl::new(FILTER_ID, tr!("workbench-pr-filter"))
            .small()
            .segments(segments)
            .selected(chosen.unwrap_or(0))
            .on_change(cx.listener(|panel, ix: &usize, _, cx| {
                if let Some(&filter) = FILTERS.get(*ix) {
                    panel.choose(filter, cx);
                }
            }));
        let repo = (self.repo.as_ref()).map(|origin| {
            let repo = &origin.repo;
            format!("{}/{}", repo.owner, repo.name)
        });
        let state = self.render_state(cx);
        let menu = self.render_menu(cx);
        div()
            .size_full()
            .flex()
            .flex_col()
            .capture_key_down(cx.listener(Self::on_key_down))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .px_3()
                    .py_2()
                    .when_some(repo, |header, repo| {
                        header.child(
                            div()
                                .debug_selector(|| "pr-repo".into())
                                .truncate()
                                .text_size(UI_SMALL.size)
                                .line_height(UI_SMALL.line_height)
                                .text_color(c.text.muted)
                                .child(repo),
                        )
                    })
                    .child(div().flex().child(control)),
            )
            .map(|panel| match state {
                Some(state) => panel.child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .track_focus(&self.list.focus_handle(cx))
                        .child(state),
                ),
                None => panel.child(div().flex_1().min_h_0().child(self.list.clone())),
            })
            .children(menu)
    }
}

/// The panel's commands' declarations: see [`init`].
#[allow(dead_code)]
struct PullRequestCommands;

// Not offered in a remote window: the token is this machine's.
#[kiln::command(context = "workbench && !remote")]
#[allow(dead_code)]
impl PullRequestCommands {
    /// Pull Requests: Show
    ///
    /// Shows the open pull requests of the folder's GitHub repository.
    #[command(id = "pr.show_panel")]
    fn show_pull_requests(&mut self, _: &mut Cx<Self>) {}

    /// Pull Requests: Refresh
    ///
    /// Reads the open pull requests again.
    #[command(id = "pr.refresh")]
    fn refresh_pull_requests(&mut self, _: &mut Cx<Self>) {}
}

/// Handles `pr.show_panel` and `pr.refresh` in the window they're run in.
pub(crate) fn init(cx: &mut App) {
    cx.on_action(|_: &ShowPullRequests, cx| {
        in_workbench(cx, |workbench, window, cx| {
            workbench.show_pull_requests(window, cx)
        });
    });
    cx.on_action(|_: &RefreshPullRequests, cx| {
        in_workbench(cx, |workbench, window, cx| {
            workbench.refresh_pull_requests(window, cx)
        });
    });
}

/// Runs `run` on the workbench of the window an action was run in, once
/// the dispatch is over.
fn in_workbench(
    cx: &mut App,
    run: impl FnOnce(&mut Workbench, &mut Window, &mut Context<Workbench>) + 'static,
) {
    let Some(handle) = dispatch_window(cx).or_else(|| cx.active_window()) else {
        return;
    };
    cx.defer(move |cx| {
        handle
            .update(cx, |_, window, cx| {
                if let Some(Some(workbench)) = window.root::<Workbench>() {
                    workbench.update(cx, |workbench, cx| run(workbench, window, cx));
                }
            })
            .ok();
    });
}

impl Workbench {
    /// `pr.show_panel`: shows the Pull Requests panel, made now if it
    /// hasn't been; nothing in a remote window, which doesn't offer it.
    pub(crate) fn show_pull_requests(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pull_requests_panel(window, cx).is_none() {
            return;
        }
        self.run_dock_op(DockOp::ShowPullRequests, window, cx);
    }

    /// `pr.refresh`, and the header's Refresh: reads the pull requests
    /// again, now, if the panel has been made.
    pub(crate) fn refresh_pull_requests(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.read_pull_requests(cx);
    }

    /// Has the panel, if made, read now.
    pub(crate) fn read_pull_requests(&mut self, cx: &mut Context<Self>) {
        let Some(panel) = self.dock().read(cx).pull_requests().cloned() else {
            return;
        };
        let origin = self.pull_requests_origin(cx);
        panel.update(cx, |panel, cx| panel.start_read(origin, cx));
    }

    /// The Pull Requests panel, made and registered now if it hasn't
    /// been; none in a remote window.
    fn pull_requests_panel(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<PullRequestsPanel>> {
        if self.is_remote(cx) {
            return None;
        }
        if let Some(panel) = self.dock().read(cx).pull_requests() {
            return Some(panel.clone());
        }
        let workbench = cx.entity().downgrade();
        let panel = cx.new(|cx| PullRequestsPanel::new(workbench, window, cx));
        self.dock()
            .update(cx, |dock, cx| dock.set_pull_requests(panel.clone(), cx));
        Some(panel)
    }

    /// Where the panel reads from now.
    fn pull_requests_origin(&self, cx: &App) -> Origin {
        let Some(root) = self.root() else {
            return Origin::NoFolder;
        };
        let git = self.git_id();
        match self.git_trust(cx).filter(|_| self.root_trusted()) {
            Some(grant) => Origin::Trusted {
                root: root.to_owned(),
                git,
                grant,
            },
            None => Origin::Untrusted { git },
        }
    }

    /// Tells the Pull Requests panel, if it has been made, whether it
    /// shows and where it reads from: called as the workbench renders, so
    /// showing it, from its command or its rail button, reads.
    pub(crate) fn follow_pull_requests(&mut self, cx: &mut Context<Self>) {
        let Some(panel) = self.dock().read(cx).pull_requests().cloned() else {
            return;
        };
        let visible = self.tool_shown(crate::DockPanel::PullRequests.id(), cx);
        if !visible && !panel.read(cx).visible {
            return;
        }
        let origin = self.pull_requests_origin(cx);
        panel.update(cx, |panel, cx| panel.follow(visible, origin, cx));
    }
}

#[cfg(test)]
impl PullRequestsPanel {
    /// What it shows.
    pub(crate) fn shown(&self) -> &Shown {
        &self.shown
    }

    pub(crate) fn filter(&self) -> PullFilter {
        self.filter
    }

    /// Chooses `filter`'s segment, as a click on it does.
    pub(crate) fn choose_for_test(&mut self, filter: PullFilter, cx: &mut Context<Self>) {
        self.choose(filter, cx);
    }

    /// The repository its header names.
    pub(crate) fn repo_shown(&self) -> Option<String> {
        (self.repo.as_ref()).map(|origin| format!("{}/{}", origin.repo.owner, origin.repo.name))
    }

    /// Each row's texts: `#123`, title, badges and the line under them.
    pub(crate) fn rows(&self, cx: &App) -> Vec<(String, String, Vec<String>, String)> {
        let rows = self.list.read(cx).delegate();
        (0..rows.count()).map(|ix| rows.texts(ix)).collect()
    }

    pub(crate) fn list(&self) -> &Entity<List<PullRows>> {
        &self.list
    }

    /// Opens row `ix`'s menu at `position`.
    pub(crate) fn open_menu_for_test(
        &mut self,
        ix: usize,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_menu(ix, position, window, cx);
    }

    /// Runs the open menu's `item`.
    pub(crate) fn run_menu_item_for_test(&mut self, item: MenuItem, cx: &mut Context<Self>) {
        self.run_menu_item(item, cx);
    }
}
