//! The Ports tab (docs/designs/remote-development.md § 6; D § 8 in
//! docs/decisions/j8wvgszah0-remote-development.md): a remote window's
//! bottom panel lists the ports forwarded over its host's link and the
//! ports its programs listen on there, one row per port.
//!
//! | Column | Content |
//! |---|---|
//! | Port | `5173`; a detected port that isn't forwarded is dimmed |
//! | Local address | `localhost:5173`, or `localhost:5174` with "5173 was in use" |
//! | Process | `node (4242)`, when the host knows it |
//! | Source | Detected, Task, Settings or Added |
//!
//! Each row's actions are buttons at its end: Open in Browser, Copy Address
//! and Stop Forwarding for a forward, Open in Browser and Forward for a
//! detected port (Open in Browser forwards it first). The header's
//! **Forward a Port…** opens a small field taking `3000` or `3000:13000`
//! (the host's port, then the local one), as `remote.ports` writes them;
//! Enter forwards it, Escape closes the field. With no rows the tab says
//! "No ports yet. Ports your programs listen on appear here."
//!
//! The rows are the window's [`RemoteLink`]'s ([`RemoteLink::port_rows`]),
//! redrawn as it changes, and its actions run there. The tab is added as
//! the window joins its link ([`crate::attach_remote`]): a local window has
//! none. The pill's Forwarded Ports item shows it ([`Workbench::show_ports`]).
//! It has no rail button and stays in the bottom panel.

use fe_config::remote_settings::PortForward;
use fe_ui::{
    ActiveTheme as _, Button, EmptyState, Icon, IconButton, List, ListDelegate, ListRow, RowState,
    TextField, TextFieldEvent, UI_SMALL,
};
use gpui::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, Entity, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, KeyContext, ParentElement as _, Pixels, Render,
    SharedString, Styled as _, Subscription, WeakEntity, Window, div, prelude::FluentBuilder as _,
    px,
};
use kiln_l10n::{text, tr, verbatim};
use kiln_shell::PanelId;

use crate::{Workbench, remote_window::RemoteLink};

/// The tool window's id in the bottom dock.
pub(crate) const PANEL: &str = "ports";

/// Its tab's icon.
pub(crate) const ICON: Icon = Icon::Plug;

/// Its key context, which the keymap's dock keys name, with [`VIM_FLAG`]
/// while vim is on.
pub(crate) const KEY_CONTEXT: &str = "ports_panel";
const VIM_FLAG: &str = "vim";

/// The key context the Forward a Port… field sits in, so the keys that
/// leave the dock (Escape, ctrl-w) don't apply while typing there.
const FIELD_KEY_CONTEXT: &str = verbatim!("text_input");

/// The columns' widths: Port, Local address and Source; Process takes
/// what's left.
const PORT_WIDTH: Pixels = px(72.);
const LOCAL_WIDTH: Pixels = px(240.);
const SOURCE_WIDTH: Pixels = px(96.);

/// The row actions' slot: room for three buttons, so the columns line up
/// with the header's.
const ACTIONS_WIDTH: Pixels = px(84.);

/// The Forward a Port… field's width.
const FIELD_WIDTH: Pixels = px(160.);

/// The test selectors: the empty state, the column header, the Forward a
/// Port… button and field, the field's error, and a row, with its index
/// after a colon.
pub(crate) const EMPTY_SELECTOR: &str = "ports-empty";
pub(crate) const HEADER_SELECTOR: &str = "ports-header";
pub(crate) const FORWARD_SELECTOR: &str = verbatim!("ports-forward-a-port");
pub(crate) const FIELD_SELECTOR: &str = "ports-field";
pub(crate) const ERROR_SELECTOR: &str = "ports-field-error";
pub(crate) const ROW_SELECTOR: &str = "ports-row";

/// Row `ix`'s test selector.
pub(crate) fn row_selector(ix: usize) -> String {
    format!("{ROW_SELECTOR}:{ix}")
}

/// Where a row's port came from: its Source column.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PortSource {
    /// Heard of on the host: offered, or forwarded from its toast or by
    /// `remote.auto_forward`.
    Detected,
    /// A task or launch configuration that's running declares it: its
    /// name.
    Task(String),
    /// `remote.ports`.
    Settings,
    /// Forward a Port…, or a row's Forward.
    Added,
}

impl PortSource {
    fn text(&self) -> SharedString {
        match self {
            PortSource::Detected => tr!("workbench-ports-source-detected"),
            PortSource::Task(name) => tr!("workbench-ports-source-task", name = name.clone()),
            PortSource::Settings => tr!("workbench-ports-source-settings"),
            PortSource::Added => tr!("workbench-ports-source-added"),
        }
    }
}

/// One row of the Ports tab: a forwarded port, or one heard of on the host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortRow {
    /// The port on the host.
    pub port: u16,
    /// The local port it's forwarded to; `None` for a detected port that
    /// isn't forwarded, which is dimmed.
    pub local: Option<u16>,
    /// The local port asked for: `local` is another when this one was in
    /// use.
    pub requested: u16,
    /// The command name of the process listening on the host.
    pub process: Option<String>,
    pub pid: Option<u32>,
    pub source: PortSource,
}

/// What a row's buttons do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RowAction {
    /// Opens `http://localhost:<local>`, forwarding the port first if it
    /// isn't.
    OpenInBrowser,
    /// Copies `localhost:<local>`.
    CopyAddress,
    StopForwarding,
    /// Forwards a detected port.
    Forward,
}

impl RowAction {
    fn icon(self) -> Icon {
        match self {
            RowAction::OpenInBrowser => Icon::Globe,
            RowAction::CopyAddress => Icon::Copy,
            RowAction::StopForwarding => Icon::X,
            RowAction::Forward => Icon::Plus,
        }
    }

    fn name(self) -> SharedString {
        match self {
            RowAction::OpenInBrowser => tr!("workbench-ports-open"),
            RowAction::CopyAddress => tr!("workbench-ports-copy"),
            RowAction::StopForwarding => tr!("workbench-ports-stop"),
            RowAction::Forward => tr!("workbench-ports-forward"),
        }
    }

    /// Its button's element id and debug selector in row `ix`.
    pub(crate) fn id(self, ix: usize) -> String {
        let action = match self {
            RowAction::OpenInBrowser => "open",
            RowAction::CopyAddress => "copy",
            RowAction::StopForwarding => "stop",
            RowAction::Forward => "forward",
        };
        format!(verbatim!("ports-{}-{}"), action, ix)
    }
}

impl PortRow {
    /// Whether it's forwarded: a detected one that isn't is dimmed.
    pub fn forwarded(&self) -> bool {
        self.local.is_some()
    }

    /// `localhost:<local>`, once forwarded.
    pub(crate) fn address(&self) -> Option<String> {
        (self.local).map(|local| format!(verbatim!("localhost:{}"), local))
    }

    /// The cells it shows: Port, Local address, Process and Source.
    pub(crate) fn cells(&self) -> [SharedString; 4] {
        let local = self.address().map(SharedString::from).unwrap_or_default();
        [
            self.port.to_string().into(),
            local,
            self.process_text().unwrap_or_default(),
            self.source.text(),
        ]
    }

    /// "5173 was in use", when the local port asked for was taken.
    pub(crate) fn note(&self) -> Option<SharedString> {
        let moved = self.local.is_some_and(|local| local != self.requested);
        moved.then(|| tr!("workbench-ports-in-use", port = self.requested.to_string()))
    }

    fn process_text(&self) -> Option<SharedString> {
        match (&self.process, self.pid) {
            (Some(process), Some(pid)) => Some(tr!(
                "workbench-ports-process",
                process = process.clone(),
                pid = pid.to_string()
            )),
            (Some(process), None) => Some(process.clone().into()),
            (None, Some(pid)) => Some(tr!("workbench-ports-pid", pid = pid.to_string())),
            (None, None) => None,
        }
    }

    /// Its buttons, in order.
    pub(crate) fn actions(&self) -> Vec<RowAction> {
        match self.forwarded() {
            true => vec![
                RowAction::OpenInBrowser,
                RowAction::CopyAddress,
                RowAction::StopForwarding,
            ],
            false => vec![RowAction::OpenInBrowser, RowAction::Forward],
        }
    }

    /// Its name to a screen reader: "Port 5173, localhost:5174, 5173 was
    /// in use, node (4242), Detected".
    fn name(&self) -> SharedString {
        let [port, local, _, source] = self.cells();
        let mut name = match self.forwarded() {
            true => tr!("workbench-ports-row", port = port, local = local),
            false => tr!("workbench-ports-row-detected", port = port),
        };
        if let Some(note) = self.note() {
            name = tr!("workbench-ports-row-part", text = name, part = note);
        }
        if let Some(process) = self.process_text() {
            name = tr!("workbench-ports-row-part", text = name, part = process);
        }
        tr!("workbench-ports-row-part", text = name, part = source)
    }
}

/// The text Forward a Port… takes: `3000`, or `3000:13000` for the host's
/// port and the local one, read as `remote.ports` reads its entries. `None`
/// if it isn't one.
pub(crate) fn parse_port(text: &str) -> Option<(u16, u16)> {
    let text = text.trim();
    let value = match text.parse::<i64>() {
        Ok(number) => toml::Value::Integer(number),
        Err(_) => toml::Value::String(text.to_owned()),
    };
    PortForward::from_toml(&value).ok()?.resolve()
}

/// The list's rows, and the panel that runs their buttons.
pub(crate) struct PortRows {
    rows: Vec<PortRow>,
    panel: WeakEntity<PortsPanel>,
    /// Whether each row was last drawn dimmed, by index.
    #[cfg(test)]
    pub(crate) drawn_dim: std::collections::HashMap<usize, bool>,
}

impl ListDelegate for PortRows {
    fn count(&self) -> usize {
        self.rows.len()
    }

    fn render_row(
        &mut self,
        ix: usize,
        state: RowState,
        _: &mut Window,
        cx: &mut Context<List<Self>>,
    ) -> AnyElement {
        let row = &self.rows[ix];
        let c = cx.theme().colors;
        let dim = !row.forwarded();
        #[cfg(test)]
        self.drawn_dim.insert(ix, dim);
        let (strong, weak) = match dim {
            true => (c.text.faint, c.text.faint),
            false => (c.text.primary, c.text.muted),
        };
        let [port, local, process, source] = row.cells();
        let local = div()
            .flex()
            .gap_2()
            .min_w_0()
            .child(div().flex_none().text_color(weak).child(local))
            .when_some(row.note(), |cell, note| {
                cell.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(c.text.faint)
                        .child(note),
                )
            });
        let ui = fe_ui::ui_theme(cx);
        let buttons = row.actions().into_iter().map(|action| {
            let (panel, port) = (self.panel.clone(), row.port);
            IconButton::new(action.id(ix), action.icon(), action.name(), &ui).on_click(
                move |_, window, cx| {
                    // The row's own click only selects it.
                    cx.stop_propagation();
                    (panel.update(cx, |panel, cx| panel.act(port, action, window, cx))).ok();
                },
            )
        });
        div()
            .id(("ports-row", ix))
            .debug_selector(move || row_selector(ix))
            .w_full()
            .child(
                ListRow::new(state)
                    .px_3()
                    .text_size(UI_SMALL.size)
                    .line_height(UI_SMALL.line_height)
                    .child(cell(PORT_WIDTH).text_color(strong).child(port))
                    .child(cell(LOCAL_WIDTH).child(local))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(weak)
                            .child(process),
                    )
                    .child(cell(SOURCE_WIDTH).text_color(weak).child(source))
                    .child(
                        div()
                            .w(ACTIONS_WIDTH)
                            .flex_none()
                            .flex()
                            .justify_end()
                            .children(buttons),
                    ),
            )
            .into_any_element()
    }

    fn accessible_name(&self, _: &App) -> SharedString {
        tr!("workbench-ports-title")
    }

    fn row_name(&self, ix: usize, _: &App) -> SharedString {
        self.rows[ix].name()
    }
}

/// A fixed-width column's cell.
fn cell(width: Pixels) -> gpui::Div {
    div().w(width).flex_none().min_w_0().pr_2().truncate()
}

/// The Ports tool window: see the module docs.
pub(crate) struct PortsPanel {
    link: Entity<RemoteLink>,
    list: Entity<List<PortRows>>,
    /// Forward a Port…'s field, while it's open, and what follows it.
    field: Option<(Entity<TextField>, Subscription)>,
    /// Why the field's text, or a row's port, wasn't forwarded.
    error: Option<SharedString>,
    /// The whole tab's: header and rows. The dock focuses it, and it hands
    /// focus to the rows.
    focus: FocusHandle,
    _link: Subscription,
    _to_list: Subscription,
}

impl PortsPanel {
    pub(crate) fn new(
        link: Entity<RemoteLink>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let rows = PortRows {
            rows: Vec::new(),
            panel: cx.weak_entity(),
            #[cfg(test)]
            drawn_dim: std::collections::HashMap::new(),
        };
        let list = cx.new(|cx| List::new(rows, cx));
        let observed = cx.observe(&link, |panel, _, cx| panel.refresh(cx));
        let focus = cx.focus_handle();
        let to_list = cx.on_focus(&focus, window, |panel, window, cx| {
            window.focus(&panel.list.focus_handle(cx), cx);
        });
        let mut panel = Self {
            link,
            list,
            field: None,
            error: None,
            focus,
            _link: observed,
            _to_list: to_list,
        };
        panel.refresh(cx);
        panel
    }

    /// Takes the link's rows, keeping the selection on its port.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let rows = self.link.read(cx).port_rows(cx);
        self.list.update(cx, |list, cx| {
            let selected = (list.selected())
                .and_then(|ix| list.delegate().rows.get(ix))
                .map(|row| row.port);
            if list.delegate().rows == rows {
                return;
            }
            let at = selected.and_then(|port| rows.iter().position(|row| row.port == port));
            list.delegate_mut().rows = rows;
            list.rows_changed(cx);
            list.keep_selected(at, cx);
        });
        cx.notify();
    }

    /// The rows it shows.
    pub(crate) fn rows<'a>(&self, cx: &'a App) -> &'a [PortRow] {
        &self.list.read(cx).delegate().rows
    }

    /// Runs row action `action` on host port `port`.
    pub(crate) fn act(
        &mut self,
        port: u16,
        action: RowAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = self.rows(cx).iter().find(|row| row.port == port).cloned() else {
            return;
        };
        match (action, row.address()) {
            (RowAction::OpenInBrowser, Some(address)) => {
                cx.open_url(&format!(verbatim!("http://{}"), address));
            }
            (RowAction::OpenInBrowser, None) => {
                self.forward(port, port, true, cx);
            }
            (RowAction::CopyAddress, Some(address)) => {
                cx.write_to_clipboard(ClipboardItem::new_string(address));
            }
            (RowAction::Forward, _) => {
                self.forward(port, port, false, cx);
            }
            (RowAction::StopForwarding, _) => {
                self.link.update(cx, |link, cx| link.stop_port(port, cx));
            }
            (RowAction::CopyAddress, None) => {}
        }
        window.focus(&self.list.focus_handle(cx), cx);
    }

    /// Opens Forward a Port…'s field, focused.
    pub(crate) fn open_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((field, _)) = &self.field {
            window.focus(&field.focus_handle(cx), cx);
            return;
        }
        let field = cx.new(|cx| {
            TextField::new(window, cx)
                .placeholder(text!("workbench-ports-field-placeholder"))
                .name(tr!("workbench-ports-field-name"))
        });
        let followed = cx.subscribe_in(&field, window, |panel, field, event, window, cx| {
            match event {
                TextFieldEvent::Submitted => {
                    let text = field.read(cx).value().to_owned();
                    panel.submit(&text, window, cx);
                }
                TextFieldEvent::Changed => {
                    panel.error = None;
                    cx.notify();
                }
                // Left empty, it goes.
                TextFieldEvent::Blurred if field.read(cx).value().trim().is_empty() => {
                    panel.close_field(cx);
                }
                _ => {}
            }
        });
        window.focus(&field.focus_handle(cx), cx);
        self.field = Some((field, followed));
        self.error = None;
        cx.notify();
    }

    /// Forwards host `port` at `local`, opening it in the browser if
    /// `open`. With no connection to forward it over, says so: false then.
    fn forward(&mut self, port: u16, local: u16, open: bool, cx: &mut Context<Self>) -> bool {
        let forwarded = (self.link).update(cx, |link, cx| link.forward_port(port, local, open, cx));
        self.error = match forwarded {
            true => None,
            false => {
                let host = self.link.read(cx).host_label();
                Some(tr!("workbench-ports-not-connected", host = host))
            }
        };
        cx.notify();
        forwarded
    }

    /// Forwards the port `text` names, closing the field; if it names none,
    /// or there's no connection, says so and keeps it open. False then.
    pub(crate) fn submit(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((port, local)) = parse_port(text) else {
            self.error = Some(tr!("workbench-ports-bad-port"));
            cx.notify();
            return false;
        };
        if !self.forward(port, local, false, cx) {
            return false;
        }
        self.close_field(cx);
        window.focus(&self.list.focus_handle(cx), cx);
        true
    }

    /// Closes the field, if open.
    pub(crate) fn close_field(&mut self, cx: &mut Context<Self>) {
        self.field = None;
        self.error = None;
        cx.notify();
    }

    /// The field, while it's open.
    #[cfg(all(test, unix))]
    pub(crate) fn field(&self) -> Option<&Entity<TextField>> {
        self.field.as_ref().map(|(field, _)| field)
    }

    /// Why the field's text wasn't forwarded.
    #[cfg(all(test, unix))]
    pub(crate) fn error(&self) -> Option<&SharedString> {
        self.error.as_ref()
    }

    /// Whether row `ix` was last drawn dimmed.
    #[cfg(all(test, unix))]
    pub(crate) fn drawn_dim(&self, ix: usize, cx: &App) -> Option<bool> {
        self.list.read(cx).delegate().drawn_dim.get(&ix).copied()
    }

    /// The header: Forward a Port…, or its field and why its text wasn't a
    /// port, then the columns' names.
    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.theme().colors;
        let error = self.error.clone().map(|error| {
            div()
                .debug_selector(|| ERROR_SELECTOR.into())
                .min_w_0()
                .truncate()
                .text_color(c.status.error)
                .child(error)
        });
        let forward = match &self.field {
            Some((field, _)) => div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .debug_selector(|| FIELD_SELECTOR.into())
                        .key_context(FIELD_KEY_CONTEXT)
                        .w(FIELD_WIDTH)
                        .on_key_down(cx.listener(
                            |panel, event: &gpui::KeyDownEvent, window, cx| {
                                if event.keystroke.key == verbatim!("escape") {
                                    cx.stop_propagation();
                                    panel.close_field(cx);
                                    window.focus(&panel.list.focus_handle(cx), cx);
                                }
                            },
                        ))
                        .child(field.clone()),
                )
                .into_any_element(),
            None => div()
                .debug_selector(|| FORWARD_SELECTOR.into())
                .child(
                    Button::new(FORWARD_SELECTOR, text!("workbench-ports-forward-a-port"))
                        .icon(Icon::Plus)
                        .ghost()
                        .small()
                        .on_click(cx.listener(|panel, _, window, cx| panel.open_field(window, cx))),
                )
                .into_any_element(),
        };
        let heading = |width: Option<Pixels>, text: SharedString| {
            let heading = div().min_w_0().truncate().child(text);
            match width {
                Some(width) => heading.w(width).flex_none().pr_2(),
                None => heading.flex_1(),
            }
        };
        div()
            .flex()
            .flex_col()
            .flex_none()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .h(px(32.))
                    .px_3()
                    .child(forward)
                    .children(error),
            )
            .child(
                div()
                    .debug_selector(|| HEADER_SELECTOR.into())
                    .flex()
                    .items_center()
                    .h(fe_ui::ROW_HEIGHT)
                    .px_3()
                    .border_b_1()
                    .border_color(c.border.subtle)
                    .text_size(UI_SMALL.size)
                    .line_height(UI_SMALL.line_height)
                    .text_color(c.text.muted)
                    .child(heading(
                        Some(PORT_WIDTH),
                        tr!("workbench-ports-column-port"),
                    ))
                    .child(heading(
                        Some(LOCAL_WIDTH),
                        tr!("workbench-ports-column-local"),
                    ))
                    .child(heading(None, tr!("workbench-ports-column-process")))
                    .child(heading(
                        Some(SOURCE_WIDTH),
                        tr!("workbench-ports-column-source"),
                    ))
                    .child(div().w(ACTIONS_WIDTH).flex_none()),
            )
    }

    fn empty_state(&self, cx: &App) -> EmptyState {
        EmptyState::new()
            .icon(ICON)
            .heading(tr!("workbench-ports-empty"))
            .hint(tr!("workbench-ports-empty-hint"))
            .selector(EMPTY_SELECTOR)
            .track_focus(&self.list.focus_handle(cx))
    }
}

impl Focusable for PortsPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for PortsPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = fe_ui::ui_theme(cx);
        let empty = self.list.read(cx).delegate().rows.is_empty();
        let mut context = KeyContext::default();
        context.add(KEY_CONTEXT);
        if fe_gpui::vim_enabled(cx) {
            context.add(VIM_FLAG);
        }
        let body = match empty {
            true => self.empty_state(cx).into_any_element(),
            false => div()
                .flex_1()
                .min_h_0()
                .child(self.list.clone())
                .into_any_element(),
        };
        div()
            .key_context(context)
            .track_focus(&self.focus)
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(ui.panel_background)
            .text_color(ui.text)
            .text_size(px(12.))
            .child(self.render_header(cx))
            .child(body)
    }
}

impl Workbench {
    /// Adds the Ports tab to the bottom panel, its rows `link`'s: a remote
    /// window's, as it joins its host's link. Once only.
    pub(crate) fn add_ports_tab(
        &mut self,
        link: Entity<RemoteLink>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.ports_panel.is_some() {
            return;
        }
        let panel = cx.new(|cx| PortsPanel::new(link, window, cx));
        let focus = panel.focus_handle(cx);
        (self.dock()).update(cx, |dock, _| dock.set_ports_focus(focus.clone()));
        (self.terminal_dock()).update(cx, |dock, cx| dock.add_panel(panel.clone(), cx));
        // As each bottom tool window's focus leaving does.
        let left = cx.on_focus_out(&focus, window, |workbench, _, _, _| {
            workbench.bottom_from_sidebar = false;
        });
        self.ports_panel = Some((panel, left));
    }

    /// Shows the Ports tab, focused (the pill's Forwarded Ports); nothing
    /// in a local window, which has none.
    pub fn show_ports(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((panel, _)) = &self.ports_panel else {
            return;
        };
        let focus = panel.focus_handle(cx);
        self.show_bottom_panel(PanelId(PANEL), window, cx);
        window.focus(&focus, cx);
    }

    /// The Ports tab, in a remote window.
    #[cfg(all(test, unix))]
    pub(crate) fn ports_panel(&self) -> Option<&Entity<PortsPanel>> {
        self.ports_panel.as_ref().map(|(panel, _)| panel)
    }
}
