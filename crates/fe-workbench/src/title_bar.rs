//! The unified macOS title bar the standalone app draws itself, which is
//! kiln-shell's [`kiln_shell::TitleBar`], with the workbench's items in its
//! slots (the design's title bar, `docs/design/design-system.md`):
//!
//! - **Left**, after the traffic lights: back and forward (`nav.back`,
//!   `nav.forward`), each off while the navigation history has nowhere to
//!   go; in a remote window, the remote pill, its host and where its
//!   connection is ([`crate::remote_pill`]); then the project widget, a folder icon, the root folder's name (a
//!   remote one's with its host, `app — neon`, as Open Recent shows it) and
//!   a muted chevron,
//!   which opens Open Recent (`workbench.open_recent`); and beside it, no
//!   slash between them, the branch widget, a branch icon, HEAD's branch
//!   (its short id when detached), its marks and ahead/behind arrows
//!   (`git_branch`, [`crate::git::sync_arrows`]) and a muted chevron, which opens the branches menu under it (`git.branches_menu`),
//!   shown only in a repository; its tooltip names the branch's upstream.
//!   After the branch, while any agent lane is Working, the chip `N agents
//!   working` in `agent.base` (never the accent), which shows the Agents
//!   panel (`agent.show_panel`). Where the platform draws the title bar the
//!   `agents` status item says the same ([`crate::status_bar::agents_item`]).
//! - **Right**: search, which runs `quick_open.toggle` as its key does
//!   (Go to File, and the palette by its prefixes), and a settings gear
//!   (`workbench.open_settings_ui`).
//!
//! Each is a ghost button, filled while hovered, with an accessible name
//! and a tooltip naming it and its key (as the keymap has it when the
//! tooltip shows). A click runs its command as from the mouse, as the
//! pane toolbar's buttons do, and leaves focus where it was.

use std::{collections::HashMap, path::Path, rc::Rc};

use fe_command::Source;
use fe_host::ProjectLocation;
use fe_ui::{Button, Icon, IconButton, Tooltip};
use gpui::{
    AnyElement, App, AppContext as _, Bounds, Empty, Entity, Global, InteractiveElement as _,
    IntoElement as _, ParentElement as _, Pixels, SharedString, StatefulInteractiveElement as _,
    Styled as _, WeakEntity, Window, WindowId, canvas, div, px,
};
use kiln_l10n::{Text, tr};
use kiln_shell::{TitleBarItems, TitleBarSlot};

use crate::{
    Workbench,
    pane_toolbar::{self, NavButtons},
    remote_pill::RemotePill,
    workbench::recent_picker::remote_label,
};

// The unified title bar's metrics and window options are kiln's.
pub use kiln_platform::window_options::{
    TITLE_BAR_HEIGHT, TRAFFIC_LIGHT_INSET, TRAFFIC_LIGHTS, titlebar_options,
};

/// What the bar reads with no root folder.
const NO_ROOT: &str = fe_config::APP_NAME;

/// The gap between back and forward, and between the two widgets.
const GAP: gpui::Pixels = px(2.);

/// The gap between forward and the project widget.
const NAV_GAP: gpui::Pixels = px(6.);

/// The widest the project and branch widgets get: a longer name ends in an
/// ellipsis.
const PROJECT_MAX_WIDTH: gpui::Pixels = px(240.);
const BRANCH_MAX_WIDTH: gpui::Pixels = px(200.);

/// What the bar shows, from the workbench.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct State {
    pub(crate) nav: NavButtons,
    /// The root folder's name: see [`name`].
    pub(crate) project: SharedString,
    /// HEAD's branch, or its short id when detached; none outside a
    /// repository.
    pub(crate) branch: Option<SharedString>,
    /// How the branch stands with its upstream.
    pub(crate) tracking: Tracking,
    /// The lanes Working ([`fe_editor::lane::LaneCounts::working`]): the
    /// chip after the branch, none at zero.
    pub(crate) working: usize,
}

/// Whether HEAD's branch has an upstream, and how far it is from it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Tracking {
    /// HEAD is detached, or there's no repository: nothing to say.
    Detached,
    /// A branch never pushed or set to track anything.
    None,
    Upstream(fe_git::Upstream),
}

/// What a mouse down on the bar asked the window to do, under test, where
/// the platform's window move is unimplemented.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Request {
    Move,
    DoubleClick,
}

#[cfg(test)]
thread_local! {
    pub(crate) static REQUESTS: std::cell::RefCell<Vec<Request>> = const { std::cell::RefCell::new(Vec::new()) };
    /// The text of the last tooltip one of the bar's buttons built.
    pub(crate) static LAST_TOOLTIP: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
    /// Each button the bar last drew, left to right: its id and its
    /// accessible name.
    /// The colour the agents chip last drew its text in.
    pub(crate) static CHIP_COLOR: std::cell::Cell<Option<gpui::Hsla>> = const { std::cell::Cell::new(None) };
    pub(crate) static DRAWN: std::cell::RefCell<Vec<(&'static str, SharedString)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Records the title bar's requests of the window in [`REQUESTS`].
#[cfg(test)]
pub(crate) fn record_requests(cx: &mut gpui::App) {
    use kiln_shell::window_frame::{WindowRequest, intercept_window_requests};
    intercept_window_requests(cx, |request| {
        let request = match request {
            WindowRequest::Move => Request::Move,
            WindowRequest::TitlebarDoubleClick => Request::DoubleClick,
            _ => return,
        };
        REQUESTS.with_borrow_mut(|requests| requests.push(request));
    });
}

/// Where each window's bar last drew its branch widget, which the branches
/// menu opens under.
#[derive(Default)]
struct BranchAnchors(HashMap<WindowId, Bounds<Pixels>>);

impl Global for BranchAnchors {}

/// Where `window`'s bar last drew its branch widget, if it has.
pub(crate) fn branch_anchor(window: &Window, cx: &App) -> Option<Bounds<Pixels>> {
    let anchors = &cx.try_global::<BranchAnchors>()?.0;
    anchors.get(&window.window_handle().window_id()).copied()
}

/// The local root folder's name, or Tenmoku with no root: see
/// [`location_name`].
pub(crate) fn name(root: Option<&Path>) -> SharedString {
    location_name(
        root.map(|root| ProjectLocation::Local(root.to_owned()))
            .as_ref(),
    )
}

/// The name of the root folder at `location`, which titles its window: a
/// local one's last component, or a remote one's and its host's
/// destination, `app — neon` ([`remote_label`]); Tenmoku with no root.
pub(crate) fn location_name(location: Option<&ProjectLocation>) -> SharedString {
    match location {
        Some(ProjectLocation::Local(root)) => root.file_name().map_or_else(
            || SharedString::from(NO_ROOT),
            |name| SharedString::from(name.to_string_lossy().into_owned()),
        ),
        Some(remote) => remote_label(remote).unwrap_or_default().into(),
        None => SharedString::from(NO_ROOT),
    }
}

/// What names a window and its project ▾: its remote `location`'s
/// [`location_name`], `app — neon`, else its local `root`'s [`name`].
pub(crate) fn window_name(location: Option<&ProjectLocation>, root: Option<&Path>) -> SharedString {
    match location {
        Some(remote) if remote.is_remote() => location_name(Some(remote)),
        _ => name(root),
    }
}

/// The bar's items for `workbench`, which read its state each time the bar
/// draws.
pub(crate) fn items(workbench: WeakEntity<Workbench>) -> TitleBarItems {
    let pill = {
        let workbench = workbench.clone();
        move |cx: &App| {
            let id = workbench.upgrade()?.entity_id();
            crate::remote_window::pill_entity(id, cx)
        }
    };
    let state = move |cx: &App| {
        let workbench = workbench.upgrade()?;
        let workbench = workbench.read(cx);
        let mut state = workbench.title_bar_state();
        state.working = workbench.lanes.read(cx).counts().working;
        Some(state)
    };
    let state = Rc::new(state);
    let left: TitleBarSlot = Rc::new({
        let state = state.clone();
        move |_, cx| match state(cx) {
            Some(state) => left_with(&state, pill(cx), cx),
            None => Empty.into_any_element(),
        }
    });
    let right: TitleBarSlot = Rc::new(move |_, cx| match state(cx) {
        Some(_) => right(cx),
        None => Empty.into_any_element(),
    });
    TitleBarItems {
        left: Some(left),
        right: Some(right),
    }
}

/// Back, forward, the project widget and the branch widget: a local
/// window's [`left_with`].
#[cfg_attr(not(test), allow(dead_code))]
fn left(state: &State, cx: &App) -> AnyElement {
    left_with(state, None, cx)
}

/// Back, forward, a remote window's `pill`, the project widget and the
/// branch widget.
fn left_with(state: &State, pill: Option<Entity<RemotePill>>, cx: &App) -> AnyElement {
    #[cfg(test)]
    DRAWN.with_borrow_mut(Vec::clear);
    let nav = div()
        .flex()
        .flex_none()
        .items_center()
        .gap(GAP)
        .child(icon_button(
            "title-back",
            Icon::ArrowLeft,
            tr!("workbench-chrome-back"),
            "nav.back",
            !state.nav.back,
            cx,
        ))
        .child(icon_button(
            "title-forward",
            Icon::ArrowRight,
            tr!("workbench-chrome-forward"),
            "nav.forward",
            !state.nav.forward,
            cx,
        ));
    #[cfg(test)]
    if let Some(pill) = &pill {
        let name = pill.read(cx).name(cx);
        DRAWN.with_borrow_mut(|drawn| drawn.push((crate::remote_pill::PILL_ID, name)));
    }
    let project = widget(
        "title-project",
        (Icon::Folder, "title-project-icon"),
        PROJECT_MAX_WIDTH,
        state.project.clone(),
        tr!("workbench-chrome-project", name = &state.project),
        tr!("workbench-chrome-open-recent"),
        "workbench.open_recent",
        cx,
    );
    let branch = state.branch.clone().map(|branch| {
        let sync = match &state.tracking {
            Tracking::Upstream(upstream) => crate::git::sync_counts(Some(upstream)),
            _ => None,
        }
        .map(SharedString::from);
        let name = match &sync {
            Some(sync) => {
                tr!(
                    "workbench-chrome-branch-synced",
                    name = &branch,
                    counts = sync
                )
            }
            None => tr!("workbench-chrome-branch", name = &branch),
        };
        let title = match &state.tracking {
            Tracking::Upstream(upstream) => tr!(
                "workbench-git-sync-switch-branch-counts",
                ahead = upstream.ahead,
                behind = upstream.behind,
                upstream = &upstream.name
            ),
            Tracking::None => tr!("workbench-git-sync-no-upstream"),
            Tracking::Detached => tr!("workbench-chrome-branches-menu"),
        };
        // The name gives way to the bar's width, ending in an ellipsis; the
        // arrows between it and the chevron never do.
        #[cfg(test)]
        if let Some(sync) = &sync {
            DRAWN.with_borrow_mut(|drawn| drawn.push(("title-branch-sync", sync.clone())));
        }
        let counts = match &state.tracking {
            Tracking::Upstream(upstream) => {
                crate::git::sync_arrows(upstream.ahead, upstream.behind, cx)
            }
            _ => None,
        }
        .map(|arrows| arrows.debug_selector(|| "title-branch-sync".into()));
        let button = widget(
            "title-branch",
            (Icon::GitBranch, "title-branch-icon"),
            BRANCH_MAX_WIDTH,
            branch,
            name,
            title,
            "git.branches_menu",
            cx,
        );
        let button = match counts {
            Some(counts) => button.after_icon(counts),
            None => button,
        };
        // Giving way as the button does, with its bounds noted as it's laid
        // out, for the menu to open under.
        div()
            .relative()
            .flex()
            .flex_shrink(1.)
            .min_w_0()
            .child(button)
            .child(
                canvas(
                    |bounds, window, cx| {
                        let id = window.window_handle().window_id();
                        cx.default_global::<BranchAnchors>().0.insert(id, bounds);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
    });
    div()
        .flex()
        .min_w_0()
        .items_center()
        .gap(NAV_GAP)
        .child(nav)
        .child(
            div()
                .flex()
                .min_w_0()
                .items_center()
                .gap(GAP)
                .children(pill)
                .child(project)
                .children(branch)
                .children(chip(state.working, cx)),
        )
        .into_any_element()
}

/// The agents chip for `working` lanes Working, which shows the Agents
/// panel; none at zero.
fn chip(working: usize, cx: &App) -> Option<gpui::Stateful<gpui::Div>> {
    use fe_ui::ActiveTheme as _;
    if working == 0 {
        return None;
    }
    let text = tr!("workbench-chrome-agents-working", count = working);
    let colors = &cx.theme().colors;
    let agent = colors.agent.base;
    #[cfg(test)]
    {
        DRAWN.with_borrow_mut(|drawn| drawn.push(("title-agents", text.clone())));
        CHIP_COLOR.set(Some(agent));
    }
    let hover = colors.state.hover;
    let command = crate::agents_panel::SHOW_COMMAND;
    Some(
        div()
            .id("title-agents")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .px(px(8.))
            .h(px(24.))
            .rounded(px(4.))
            .cursor_pointer()
            .whitespace_nowrap()
            .text_size(px(12.))
            .text_color(agent)
            .hover(move |style| style.bg(hover))
            .debug_selector(|| "title-agents".into())
            .tooltip(tooltip(text.clone(), command))
            .on_click(move |_, window, cx| run(command, window, cx))
            .child(
                gpui::svg()
                    .path(Icon::Bot.path())
                    .size(px(14.))
                    .flex_none()
                    .text_color(agent),
            )
            .child(text),
    )
}

/// Search and the settings gear.
fn right(cx: &App) -> AnyElement {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(GAP)
        .child(icon_button(
            "title-search",
            Icon::Search,
            tr!("workbench-chrome-go-to-file"),
            "quick_open.toggle",
            false,
            cx,
        ))
        .child(icon_button(
            "title-settings",
            Icon::Settings,
            tr!("workbench-chrome-settings"),
            "workbench.open_settings_ui",
            false,
            cx,
        ))
        .into_any_element()
}

/// An icon button named `name` that runs `command`, its key in its tooltip.
fn icon_button(
    id: &'static str,
    icon: Icon,
    name: SharedString,
    command: &'static str,
    disabled: bool,
    cx: &App,
) -> IconButton {
    #[cfg(test)]
    DRAWN.with_borrow_mut(|drawn| drawn.push((id, name.clone())));
    let ui = fe_ui::ui_theme(cx);
    let button = IconButton::new(id, icon, name.clone(), &ui)
        .disabled(disabled)
        .tooltip(tooltip(name, command))
        .on_click(move |_, window, cx| run(command, window, cx));
    match pane_toolbar::shortcut(command, cx) {
        Some(key) => button.shortcut(key),
        None => button,
    }
}

/// A labelled ghost button with `icon` before its `label` and a muted
/// chevron after it, named `name`, that runs `command`, its `title` and key
/// in its tooltip. The icon is only drawn, with its debug selector beside
/// it.
#[allow(clippy::too_many_arguments)]
fn widget(
    id: &'static str,
    (icon, icon_selector): (Icon, &'static str),
    max_width: gpui::Pixels,
    label: SharedString,
    name: SharedString,
    title: SharedString,
    command: &'static str,
    cx: &App,
) -> Button {
    use fe_ui::ActiveTheme as _;
    #[cfg(test)]
    DRAWN.with_borrow_mut(|drawn| drawn.push((id, name.clone())));
    let list = &cx.theme().colors.list;
    let icon = gpui::svg()
        .path(icon.path())
        .size(px(14.))
        .flex_none()
        .text_color(list.icon)
        .debug_selector(move || icon_selector.into());
    Button::new(id, Text::Verbatim(label))
        .ghost()
        .icon(Icon::ChevronDown)
        .icon_color(list.chevron)
        // With the row reversed, before the label.
        .after_label(icon)
        .name(name)
        // The chevron after the label.
        .flex_row_reverse()
        // Up to `max_width`, then in a narrow bar both widgets give way,
        // their labels ending in an ellipsis, their chevrons kept.
        .flex_shrink(1.)
        .min_w_0()
        .max_w(max_width)
        .debug_selector(move || id.into())
        .tooltip(tooltip(title, command))
        .on_click(move |_, window, cx| run(command, window, cx))
}

/// A tooltip of `title` and `command`'s key, as the keymap has it when it
/// shows.
fn tooltip(
    title: SharedString,
    command: &'static str,
) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView + 'static {
    move |_, cx| {
        let shortcut = pane_toolbar::shortcut(command, cx);
        let tooltip = Tooltip::new(title.clone(), shortcut, &fe_ui::ui_theme(cx));
        #[cfg(test)]
        LAST_TOOLTIP.with_borrow_mut(|last| *last = Some(tooltip.text()));
        cx.new(|_| tooltip).into()
    }
}

/// Runs `command` from the mouse, as a key would.
fn run(command: &'static str, window: &mut Window, cx: &mut App) {
    pane_toolbar::dispatch(command, Source::Mouse, window, cx);
}

#[cfg(test)]
#[path = "tests/title_bar_icons.rs"]
mod icons_tests;
