//! The remote pill (docs/designs/remote-development.md § 4): in a remote
//! window's title bar, immediately left of the project widget, a pill with
//! a glyph and the host's name, whose colour follows the signal tokens. It
//! shows where the window's connection is ([`PillState`]), each state with
//! its tooltip, its click menu ([`PillAction`]) and its accessible name, as
//! [`Pill`] words them:
//!
//! | State | Pill | Menu |
//! |---|---|---|
//! | Connecting | spinner + `neon`, neutral | Cancel, Show Log |
//! | Installing | spinner + `neon`, neutral, a progress underline | Cancel, Show Log |
//! | Connected | server + `neon` (`neon · 2` with ports), neutral | Disconnect, Forwarded Ports (n), Show Log, Close Remote Window |
//! | Reconnecting | spinner + `neon`, warning | Reconnect Now, Disconnect, Show Log |
//! | Disconnected | a crossed circle + `neon`, error | Reconnect, Show Log, Close Remote Window |
//! | Needs sign-in | key + `neon`, warning | Sign In, Disconnect |
//!
//! kiln-ui has no broken-link glyph, so Disconnected shows `CircleX`.
//! Forwarded Ports opens the Ports tab, which phase 10 adds: until then
//! it's disabled. A change of state is announced once, by its accessible
//! name ([`RemotePill::announce`]).
//!
//! The pill's connection is the window's [`RemoteLink`]
//! ([`crate::remote_window`]), which runs what the menu chooses.

use std::{cell::Cell, rc::Rc, time::Duration};

use fe_ui::{ActiveTheme as _, Button, Icon, MenuEntry, MenuInput, PopupMenu, Role, Tooltip, node};
use gpui::{
    AnyElement, AppContext as _, Bounds, Context, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, ParentElement as _, Pixels, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, WeakEntity, Window, anchored, canvas, deferred, div, point, px,
};
use kiln_l10n::{Text, tr, verbatim};

use crate::{Workbench, remote_window::RemoteLink};

/// The key context of the pill's open menu, which takes focus.
const MENU_CONTEXT: &str = "remote_pill_menu";

/// The pill's element id and debug selector.
pub(crate) const PILL_ID: &str = verbatim!("title-remote");

/// The open menu's element id and debug selector.
pub(crate) const MENU_ID: &str = verbatim!("title-remote-menu");

/// The progress underline's debug selector, while Installing.
pub(crate) const PROGRESS_ID: &str = verbatim!("title-remote-progress");

/// Where a remote window's connection is (design § 4's table).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PillState {
    /// ssh is starting, the host is probed, or the server is starting.
    Connecting,
    /// The server is being downloaded or uploaded: how far, if known.
    Installing { percent: Option<u8> },
    /// Connected: the heartbeat's last round trip, once a pong has come
    /// back (D § 2.5), and the ports forwarded.
    Connected { rtt: Option<Duration>, ports: usize },
    /// The link dropped and is being tried again (T1991 drives this): the
    /// attempt, and how long until the next.
    Reconnecting { attempt: u32, next_in: Duration },
    /// No link, and none being tried: a failed connect, a lost link, or a
    /// disconnect. Edits are kept.
    Disconnected,
    /// ssh waits for a sign-in prompt to be answered.
    NeedsSignIn,
}

/// What a pill's menu item does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PillAction {
    /// Stops the connect in progress.
    Cancel,
    /// Opens the connection log in a read-only tab.
    ShowLog,
    Disconnect,
    /// Opens the Ports tab: `n` forwarded.
    ForwardedPorts(usize),
    /// Closes the window the pill is in.
    CloseWindow,
    /// Retries at once, while reconnecting.
    ReconnectNow,
    /// Connects again, once disconnected.
    Reconnect,
    /// Brings the sign-in prompt forward.
    SignIn,
}

impl PillAction {
    /// Its menu item's title.
    pub fn title(self) -> SharedString {
        match self {
            PillAction::Cancel => tr!("workbench-remote-menu-cancel"),
            PillAction::ShowLog => tr!("workbench-remote-menu-show-log"),
            PillAction::Disconnect => tr!("workbench-remote-menu-disconnect"),
            PillAction::ForwardedPorts(count) => {
                tr!("workbench-remote-menu-forwarded-ports", count = count)
            }
            PillAction::CloseWindow => tr!("workbench-remote-menu-close-window"),
            PillAction::ReconnectNow => tr!("workbench-remote-menu-reconnect-now"),
            PillAction::Reconnect => tr!("workbench-remote-menu-reconnect"),
            PillAction::SignIn => tr!("workbench-remote-menu-sign-in"),
        }
    }

    /// Whether it can run yet: the Ports tab is phase 10's.
    pub fn enabled(self) -> bool {
        !matches!(self, PillAction::ForwardedPorts(_))
    }
}

/// The signal colour a state's pill is drawn in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Neutral,
    Warning,
    Error,
}

/// The glyph before the host's name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Glyph {
    Spinner,
    Server,
    Disconnected,
    Key,
}

impl Glyph {
    fn icon(self) -> Icon {
        match self {
            Glyph::Spinner => Icon::LoaderCircle,
            Glyph::Server => Icon::Server,
            Glyph::Disconnected => Icon::CircleX,
            Glyph::Key => Icon::KeyRound,
        }
    }
}

/// A host's pill in a state: its words, glyph, tone and menu.
#[derive(Clone, Copy, Debug)]
pub struct Pill<'a> {
    /// The host as typed: `neon`, `me@box:2222`.
    pub host: &'a str,
    pub state: &'a PillState,
}

impl Pill<'_> {
    /// What the pill reads: the host, and the forwarded ports' count while
    /// connected with some (`neon · 2`).
    pub fn label(&self) -> SharedString {
        match self.state {
            PillState::Connected { ports, .. } if *ports > 0 => {
                tr!(
                    "workbench-remote-pill-ports",
                    host = self.host,
                    count = *ports
                )
            }
            _ => SharedString::from(self.host.to_owned()),
        }
    }

    pub fn glyph(&self) -> Glyph {
        match self.state {
            PillState::Connecting
            | PillState::Installing { .. }
            | PillState::Reconnecting { .. } => Glyph::Spinner,
            PillState::Connected { .. } => Glyph::Server,
            PillState::Disconnected => Glyph::Disconnected,
            PillState::NeedsSignIn => Glyph::Key,
        }
    }

    pub fn tone(&self) -> Tone {
        match self.state {
            PillState::Reconnecting { .. } | PillState::NeedsSignIn => Tone::Warning,
            PillState::Disconnected => Tone::Error,
            _ => Tone::Neutral,
        }
    }

    /// The underline's, while Installing: how far the install is, 0 to
    /// 1, if that's known.
    pub fn progress(&self) -> Option<Option<f32>> {
        match self.state {
            PillState::Installing { percent } => {
                Some(percent.map(|percent| f32::from(percent.min(100)) / 100.))
            }
            _ => None,
        }
    }

    /// The tooltip's text.
    pub fn tooltip(&self) -> SharedString {
        let host = self.host;
        match self.state {
            PillState::Connecting => tr!("workbench-remote-tip-connecting", host = host),
            PillState::Installing {
                percent: Some(percent),
            } => tr!(
                "workbench-remote-tip-installing-percent",
                percent = *percent
            ),
            PillState::Installing { percent: None } => tr!("workbench-remote-tip-installing"),
            PillState::Connected { rtt, ports } => {
                let mut tip = tr!("workbench-remote-tip-connected", host = host);
                if let Some(rtt) = rtt {
                    tip = tr!("workbench-remote-tip-rtt", text = tip, ms = millis(*rtt));
                }
                if *ports > 0 {
                    tip = tr!("workbench-remote-tip-ports", text = tip, count = *ports);
                }
                tip
            }
            PillState::Reconnecting { attempt, next_in } => tr!(
                "workbench-remote-tip-reconnecting",
                host = host,
                attempt = *attempt,
                seconds = next_in.as_secs()
            ),
            PillState::Disconnected => tr!("workbench-remote-tip-disconnected", host = host),
            PillState::NeedsSignIn => tr!("workbench-remote-tip-sign-in", host = host),
        }
    }

    /// The accessible name: "Remote: neon, connected, 34 milliseconds".
    pub fn name(&self) -> SharedString {
        let host = self.host;
        match self.state {
            PillState::Connecting => tr!("workbench-remote-name-connecting", host = host),
            PillState::Installing {
                percent: Some(percent),
            } => tr!(
                "workbench-remote-name-installing-percent",
                host = host,
                percent = *percent
            ),
            PillState::Installing { percent: None } => {
                tr!("workbench-remote-name-installing", host = host)
            }
            PillState::Connected { rtt, ports } => {
                let mut name = tr!("workbench-remote-name-connected", host = host);
                if let Some(rtt) = rtt {
                    name = tr!("workbench-remote-name-rtt", text = name, ms = millis(*rtt));
                }
                if *ports > 0 {
                    name = tr!("workbench-remote-name-ports", text = name, count = *ports);
                }
                name
            }
            PillState::Reconnecting { .. } => {
                tr!("workbench-remote-name-reconnecting", host = host)
            }
            PillState::Disconnected => tr!("workbench-remote-name-disconnected", host = host),
            PillState::NeedsSignIn => tr!("workbench-remote-name-sign-in", host = host),
        }
    }

    /// What's said once as the state changes: the accessible name without
    /// what changes while the state doesn't (the round trip, the
    /// percentage).
    pub fn announcement(&self) -> SharedString {
        let steady = match self.state {
            PillState::Installing { .. } => PillState::Installing { percent: None },
            PillState::Connected { ports, .. } => PillState::Connected {
                rtt: None,
                ports: *ports,
            },
            state => state.clone(),
        };
        Pill {
            host: self.host,
            state: &steady,
        }
        .name()
    }

    /// The click menu's items, in order.
    pub fn menu(&self) -> Vec<PillAction> {
        use PillAction::*;
        match self.state {
            PillState::Connecting | PillState::Installing { .. } => vec![Cancel, ShowLog],
            PillState::Connected { ports, .. } => {
                vec![Disconnect, ForwardedPorts(*ports), ShowLog, CloseWindow]
            }
            PillState::Reconnecting { .. } => vec![ReconnectNow, Disconnect, ShowLog],
            PillState::Disconnected => vec![Reconnect, ShowLog, CloseWindow],
            PillState::NeedsSignIn => vec![SignIn, Disconnect],
        }
    }
}

/// `rtt` in whole milliseconds, at least 1.
fn millis(rtt: Duration) -> u64 {
    (rtt.as_millis() as u64).max(1)
}

/// A remote window's pill: drawn by its title bar ([`crate::title_bar`]),
/// with its menu while open.
pub(crate) struct RemotePill {
    link: Entity<RemoteLink>,
    workbench: WeakEntity<Workbench>,
    focus: FocusHandle,
    /// The open menu, and the action of each of its entries.
    menu: Option<(PopupMenu, Vec<PillAction>)>,
    /// Where the pill was last drawn, for the menu to open under.
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// The announcement last made, so each state is announced once.
    announced: Option<SharedString>,
    /// Each announcement made, for tests.
    #[cfg(all(test, unix))]
    said: Vec<SharedString>,
    _link: gpui::Subscription,
}

impl RemotePill {
    pub(crate) fn new(
        link: Entity<RemoteLink>,
        workbench: WeakEntity<Workbench>,
        cx: &mut Context<Self>,
    ) -> Self {
        let observed = cx.observe(&link, |pill, _, cx| {
            pill.announce(cx);
            cx.notify();
        });
        let mut pill = Self {
            link,
            workbench,
            focus: cx.focus_handle(),
            menu: None,
            bounds: Rc::default(),
            announced: None,
            #[cfg(all(test, unix))]
            said: Vec::new(),
            _link: observed,
        };
        // Its first state isn't a change.
        pill.announced = Some(pill.link.read(cx).pill_state().clone()).map(|state| {
            let host = pill.link.read(cx).host_label();
            Pill {
                host: &host,
                state: &state,
            }
            .announcement()
        });
        pill
    }

    /// Its accessible name, as it's drawn now.
    #[cfg(test)]
    pub(crate) fn name(&self, cx: &gpui::App) -> SharedString {
        let link = self.link.read(cx);
        let (host, state) = (link.host_label(), link.pill_state());
        Pill {
            host: &host,
            state: &state,
        }
        .name()
    }

    /// Each announcement it has made.
    #[cfg(all(test, unix))]
    pub(crate) fn said(&self) -> &[SharedString] {
        &self.said
    }

    /// Its window's link.
    #[cfg(all(test, unix))]
    pub(crate) fn link(&self) -> &Entity<RemoteLink> {
        &self.link
    }

    /// Says the state once it's changed kind ([`Pill::announcement`]). An
    /// open menu whose items no longer fit the state closes.
    fn announce(&mut self, cx: &mut Context<Self>) {
        let link = self.link.read(cx);
        let host = link.host_label();
        let state = link.pill_state().clone();
        let pill = Pill {
            host: &host,
            state: &state,
        };
        let said = pill.announcement();
        if self.announced.as_ref() == Some(&said) {
            return;
        }
        let was_same = self
            .menu
            .as_ref()
            .is_some_and(|(_, items)| *items == pill.menu());
        if !was_same && let Some((menu, _)) = self.menu.take() {
            drop(menu.close_later());
        }
        self.announced = Some(said.clone());
        #[cfg(all(test, unix))]
        self.said.push(said.clone());
        fe_ui::announce(cx, said, fe_ui::Politeness::Polite);
    }

    /// The menu's items while it's open.
    #[cfg(all(test, unix))]
    pub(crate) fn menu_items(&self) -> Option<&[PillAction]> {
        Some(&self.menu.as_ref()?.1)
    }

    /// Opens the menu, or closes it if it's open.
    pub(crate) fn toggle_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((menu, _)) = self.menu.take() {
            menu.close(window, cx);
            cx.notify();
            return;
        }
        let link = self.link.read(cx);
        let host = link.host_label();
        let state = link.pill_state().clone();
        let items = Pill {
            host: &host,
            state: &state,
        }
        .menu();
        let entries = (items.iter())
            .map(|item| MenuEntry::Item {
                title: item.title(),
                shortcut: None,
            })
            .collect();
        let disabled = (items.iter().enumerate())
            .filter(|(_, item)| !item.enabled())
            .map(|(ix, _)| ix);
        let menu = PopupMenu::new(entries)
            .disabled(disabled)
            .item_nodes()
            .take_focus(&self.focus, MENU_CONTEXT, window, cx, |pill, _, cx| {
                pill.menu = None;
                cx.notify();
            });
        self.menu = Some((menu, items));
        cx.notify();
    }

    /// Runs the menu's item `ix`, closing it.
    pub(crate) fn choose(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some((menu, items)) = self.menu.take() else {
            return;
        };
        menu.close(window, cx);
        cx.notify();
        let Some(&action) = items.get(ix).filter(|action| action.enabled()) else {
            return;
        };
        let (link, workbench) = (self.link.clone(), self.workbench.clone());
        // After this update: closing the window or opening a tab in it.
        window.defer(cx, move |window, cx| {
            crate::remote_window::run_action(&link, action, workbench, window, cx)
        });
    }

    fn on_menu_input(&mut self, input: MenuInput, window: &mut Window, cx: &mut Context<Self>) {
        match input {
            MenuInput::Handled => cx.notify(),
            MenuInput::Chosen(ix) => self.choose(ix, window, cx),
            MenuInput::Escape => {
                if let Some((menu, _)) = self.menu.take() {
                    menu.close(window, cx);
                }
                cx.notify();
            }
            // The pill's own click toggles it.
            MenuInput::PressedOutside(at) if self.bounds.get().is_some_and(|b| b.contains(&at)) => {
            }
            MenuInput::PressedOutside(_) => {
                if let Some((menu, _)) = self.menu.take() {
                    drop(menu.close_later());
                }
                cx.notify();
            }
        }
    }

    fn render_menu(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (menu, _) = self.menu.as_ref()?;
        let element = menu.render(
            MENU_ID,
            cx,
            |pill| Some(&mut pill.menu.as_mut()?.0),
            Self::on_menu_input,
        );
        let element = node(
            element,
            window,
            cx,
            Role::Menu,
            tr!("workbench-remote-menu"),
        );
        let bounds = self.bounds.get()?;
        let below = bounds.bottom_left() + point(px(0.), px(2.));
        Some(
            deferred(
                anchored()
                    .position(below)
                    .snap_to_window_with_margin(px(4.))
                    .child(element),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }
}

impl Render for RemotePill {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let link = self.link.read(cx);
        let host = link.host_label();
        let state = link.pill_state().clone();
        let pill = Pill {
            host: &host,
            state: &state,
        };
        let name = pill.name();
        let colors = &cx.theme().colors;
        let (icon, text) = match pill.tone() {
            Tone::Neutral => (colors.list.icon, colors.text.primary),
            Tone::Warning => (colors.status.warning, colors.status.warning),
            Tone::Error => (colors.status.error, colors.status.error),
        };
        let underline = colors.accent.base;
        let tip_link = self.link.clone();
        let entity = cx.entity().downgrade();
        let button = Button::new(PILL_ID, Text::Verbatim(pill.label()))
            .ghost()
            .icon(pill.glyph().icon())
            .icon_color(icon)
            .text_color(text)
            .name(name)
            .focus_handle(&self.focus)
            // A long host ends in an ellipsis in a narrow bar.
            .flex_shrink(1.)
            .min_w_0()
            .h(px(20.))
            .debug_selector(|| PILL_ID.into())
            .tooltip(move |_, cx| {
                // Read as it shows: the round trip moves on its own.
                let link = tip_link.read(cx);
                let (host, state) = (link.host_label(), link.pill_state().clone());
                let text = Pill {
                    host: &host,
                    state: &state,
                }
                .tooltip();
                let tooltip = Tooltip::new(text, None::<SharedString>, &fe_ui::ui_theme(cx));
                #[cfg(test)]
                crate::title_bar::LAST_TOOLTIP.with_borrow_mut(|last| *last = Some(tooltip.text()));
                cx.new(|_| tooltip).into()
            })
            .on_click(move |_, window, cx| {
                (entity.update(cx, |pill, cx| pill.toggle_menu(window, cx))).ok();
            });
        let bounds = self.bounds.clone();
        div()
            .relative()
            .flex()
            .flex_shrink(1.)
            .min_w_0()
            .child(button)
            // As a running row's in the Runs panel: filled to the progress,
            // or faint across the whole width when it isn't known.
            .children(pill.progress().and_then(|progress| {
                let running = crate::runs::RunStatus::Running { progress };
                let (width, color) = crate::runs_panel::progress_line(running, underline)?;
                Some(
                    div()
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .h(px(2.))
                        .w(gpui::relative(width))
                        .bg(color)
                        .debug_selector(|| PROGRESS_ID.into()),
                )
            }))
            .child(
                canvas(move |at, _, _| bounds.set(Some(at)), |_, _, _, _| {})
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
            )
            .children(self.render_menu(window, cx))
    }
}
