//! Extensions: Show Installed (`workbench.show_extensions`): a [`Picker`]
//! over the extensions kiln has loaded ([`kiln::extensions::loaded_from`]),
//! the user's and a trusted workspace folder's, each with its kinds,
//! licence, source (where it's linked from, for one installed for
//! development) and state, and its language servers' effective
//! invocations (extensions record §1, §3, §6), then those of a workspace
//! folder that isn't trusted, skipped ([`kiln::extensions::skipped`]).
//! One the settings disable ([`kiln::extensions::disabled`]) is listed as
//! such. The rows follow the extensions, the consents, the plugins and the
//! language while it shows: their text is resolved as they're read.
//! Enter on one waiting on the user's consent, or that they declined, asks
//! about each of its servers in turn, those waiting first, through the
//! consent prompt ([`crate::lsp_consent_prompt::ask_in`]). A code plugin's
//! row has its capabilities and state ([`crate::plugin_manage`]); Enter on
//! one waiting for its grant asks for it. On any other, Enter shows all the
//! row has to say. An extension that failed to load isn't listed: its
//! diagnostics are in the config problems list.
//!
//! Extensions: Revoke Plugin Grants, Extensions: Uninstall Plugin,
//! Extensions: Clear Plugin Data and Extensions: Show Plugin Log open it
//! over the user's plugins only ([`open_next_for`]), Enter revoking,
//! uninstalling or clearing the data of the plugin picked, or opening its
//! log.

use std::{collections::VecDeque, path::PathBuf};

use gpui::{
    AnyElement, App, Context, FocusHandle, Global, IntoElement, ParentElement as _, PromptLevel,
    SharedString, Styled as _, Subscription, Window, div, px,
};
use kiln::{
    core::{LicenseClass, Manifest, extension::ExtensionSource as Installed},
    extensions::Skipped,
    platform::locale::ActiveLocale,
};
use kiln_l10n::tr;

use crate::{
    ExtensionConsent, Invocation, PendingConsent, Workbench,
    lsp_consent::{GrantedServer, granted_extension_servers},
    lsp_consent_prompt::{Ask, ask_about, next_to_ask, server_key},
    pending_extension_consents,
    picker::{Picker, PickerDelegate},
    plugin_dev,
    plugin_host::{PluginHost, ask_for_grant, grant_to_ask},
    plugin_kind,
    plugin_manage::{self, PluginRow},
    update_check::one_line,
};

/// Where an extension is installed from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExtensionSource {
    User,
    Workspace,
}

impl From<Installed> for ExtensionSource {
    fn from(installed: Installed) -> Self {
        match installed {
            Installed::User => Self::User,
            Installed::Workspace => Self::Workspace,
        }
    }
}

/// What an extension is doing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ExtensionState {
    Active,
    /// These servers wait for the user's decision.
    NeedsConsent {
        servers: Vec<String>,
    },
    /// The user declined these servers' invocations.
    Declined {
        servers: Vec<String>,
    },
    /// The settings' `extensions.disabled` has it: it contributes nothing.
    Disabled,
    /// A workspace folder's, which isn't trusted: it isn't loaded.
    SkippedUntrusted,
    /// Its plugin runs.
    Running,
    /// Its plugin waits for the user to grant what it asks for.
    WaitingForGrant,
    /// The user declined what its plugin asks for.
    PluginDeclined,
    /// Its plugin failed, or was unloaded: the row's reason says why.
    Stopped,
    /// `extensions.plugins_preview` is off: its plugin doesn't load.
    NeedsPluginsPreview,
    /// Its plugin isn't decided yet: it's starting.
    PluginStarting,
}

impl ExtensionState {
    pub(crate) fn label(&self) -> SharedString {
        match self {
            Self::Active => tr!("workbench-extensions-state-active"),
            Self::NeedsConsent { .. } => tr!("workbench-extensions-state-needs-consent"),
            Self::Declined { .. } | Self::PluginDeclined => {
                tr!("workbench-extensions-state-declined")
            }
            Self::Disabled => tr!("workbench-extensions-state-disabled"),
            Self::SkippedUntrusted => tr!("workbench-extensions-state-skipped-untrusted"),
            Self::Running => tr!("workbench-extensions-state-running"),
            Self::WaitingForGrant => tr!("workbench-extensions-state-waiting-for-grant"),
            Self::Stopped => tr!("workbench-extensions-state-stopped"),
            Self::NeedsPluginsPreview => tr!("workbench-extensions-state-needs-plugins-preview"),
            Self::PluginStarting => tr!("workbench-extensions-state-starting"),
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Row {
    pub(crate) name: String,
    /// What its manifest says its code plugin is for, on one line.
    pub(crate) description: Option<String>,
    pub(crate) id: String,
    /// Its directory: the row's identity, as the user's and a workspace's
    /// extension may have one ID.
    pub(crate) dir: PathBuf,
    pub(crate) version: String,
    /// "1 theme, 2 lsp servers": what it contributes.
    pub(crate) kinds: String,
    pub(crate) license: String,
    pub(crate) class: LicenseClass,
    pub(crate) source: ExtensionSource,
    /// The folder it's linked from, if its directory is a link: one
    /// installed for development.
    pub(crate) linked: Option<PathBuf>,
    pub(crate) state: ExtensionState,
    /// Each language server, its effective invocation and its status.
    pub(crate) servers: Vec<String>,
    /// Why it isn't loaded, if it isn't.
    pub(crate) reason: Option<String>,
    /// Its code plugin, if it has one.
    pub(crate) plugin: Option<PluginRow>,
    /// The servers waiting or declined, for the prompt.
    pending: Vec<PendingConsent>,
}

impl Row {
    /// `manifest`'s row: disabled if `disabled`, else as its servers'
    /// consents are, matched by its directory and their names, then as its
    /// `plugin` is.
    fn of(
        manifest: &Manifest,
        source: ExtensionSource,
        disabled: bool,
        pending: &[PendingConsent],
        granted: &[GrantedServer],
        plugin: Option<PluginRow>,
    ) -> Self {
        let (major, minor, patch) = manifest.version;
        // The consents' directories are canonical.
        let dir = (dunce::canonicalize(&manifest.dir)).unwrap_or_else(|_| manifest.dir.clone());
        let own: Vec<PendingConsent> = (pending.iter())
            .filter(|pending| pending.extension_dir == dir)
            .cloned()
            .collect();
        let names = |declined: bool| -> Vec<String> {
            (own.iter())
                .filter(|pending| pending.declined == declined)
                .map(|pending| pending.server.clone())
                .collect()
        };
        let state = if disabled {
            ExtensionState::Disabled
        } else if !names(false).is_empty() {
            ExtensionState::NeedsConsent {
                servers: names(false),
            }
        } else if !names(true).is_empty() {
            ExtensionState::Declined {
                servers: names(true),
            }
        } else if let Some(plugin) = &plugin {
            plugin.state.clone()
        } else {
            ExtensionState::Active
        };
        let mut servers: Vec<String> = (own.iter())
            .map(|pending| {
                let (server, invocation) = (
                    pending.server.as_str(),
                    invocation_line(&pending.invocation),
                );
                match pending.declined {
                    true => tr!(
                        "workbench-extensions-server-declined",
                        server = server,
                        invocation = invocation
                    ),
                    false => tr!(
                        "workbench-extensions-server-pending",
                        server = server,
                        invocation = invocation
                    ),
                }
                .into()
            })
            .collect();
        let listed = manifest.app.get("lsp").and_then(toml::Value::as_table);
        for name in listed.into_iter().flat_map(|table| table.keys()) {
            if own.iter().any(|pending| pending.server == *name) {
                continue;
            }
            let key = (dir.clone(), name.clone());
            if let Some(granted) = granted.iter().find(|granted| granted.key == key) {
                let invocation = invocation_line(&granted.invocation);
                let line = match granted.running {
                    true => tr!(
                        "workbench-extensions-server-granted",
                        server = name,
                        invocation = invocation
                    ),
                    false => tr!(
                        "workbench-extensions-server-granted-shadowed",
                        server = name,
                        invocation = invocation
                    ),
                };
                servers.push(line.into());
            }
        }
        Self {
            name: manifest.name.clone(),
            description: (plugin.as_ref())
                .and(manifest.description.as_deref())
                .map(one_line)
                .filter(|text| !text.is_empty()),
            id: manifest.id.clone(),
            dir: manifest.dir.clone(),
            version: format!("{major}.{minor}.{patch}"),
            kinds: kinds(manifest),
            license: manifest.license.expr.clone(),
            class: manifest.license.class,
            source,
            linked: plugin_dev::linked_from(&manifest.dir),
            state,
            servers,
            reason: None,
            plugin,
            pending: own,
        }
    }

    /// A workspace extension kiln skipped, as its folder isn't trusted:
    /// none of its servers are asked about.
    fn skipped(skipped: &Skipped) -> Self {
        Self {
            state: ExtensionState::SkippedUntrusted,
            reason: Some(skipped.reason.clone()),
            ..Self::of(
                &skipped.manifest,
                ExtensionSource::Workspace,
                false,
                &[],
                &[],
                None,
            )
        }
    }

    /// Its state, and Full access if its plugin was granted that.
    /// Its state, its plugin's too where that's not the row's, and Full
    /// access if its plugin was granted that.
    pub(crate) fn label(&self) -> String {
        let mut label = self.state.label();
        if let Some(plugin) = &self.plugin {
            if plugin.state != self.state {
                label = tr!(
                    "workbench-extensions-label-with-plugin",
                    state = label,
                    plugin = plugin.state.label()
                );
            }
            if plugin.full_access {
                label = tr!("workbench-extensions-label-full-access", label = label);
            }
        }
        label.into()
    }

    /// The licence expression and its class.
    pub(crate) fn license_text(&self) -> String {
        let license = self.license.as_str();
        match self.class {
            LicenseClass::Permissive => {
                tr!("workbench-extensions-license-permissive", license = license)
            }
            LicenseClass::Copyleft => {
                tr!("workbench-extensions-license-copyleft", license = license)
            }
            LicenseClass::Unknown => tr!("workbench-extensions-license-unknown", license = license),
        }
        .into()
    }

    /// User or Workspace, or where it's linked from.
    fn source_text(&self) -> String {
        if let Some(folder) = &self.linked {
            let folder = folder.display().to_string();
            return tr!("workbench-extensions-linked-from", folder = folder).into();
        }
        match self.source {
            ExtensionSource::User => tr!("workbench-extensions-source-user"),
            ExtensionSource::Workspace => tr!("workbench-extensions-source-workspace"),
        }
        .into()
    }

    /// The secondary line, under the name: a plugin's description, then
    /// kinds, licence, source, servers, and why it isn't loaded.
    pub(crate) fn detail(&self) -> String {
        let mut parts: Vec<String> = self.description.iter().cloned().collect();
        parts.extend([self.kinds.clone(), self.license_text(), self.source_text()]);
        parts.extend(self.servers.iter().cloned());
        parts.extend(self.plugin.iter().flat_map(PluginRow::detail));
        parts.extend(self.reason.clone());
        parts.join(" · ")
    }

    /// Everything the row has to say, a line each, for the prompt Enter
    /// shows: the row's line may not have room for it.
    pub(crate) fn full_detail(&self) -> String {
        let dir = self.dir.display().to_string();
        let mut lines: Vec<String> = [
            tr!("workbench-extensions-detail-id", id = self.id.as_str()),
            tr!(
                "workbench-extensions-detail-version",
                version = self.version.as_str()
            ),
            tr!("workbench-extensions-state", state = self.label()),
            tr!(
                "workbench-extensions-detail-contributes",
                kinds = self.kinds.as_str()
            ),
            tr!(
                "workbench-extensions-detail-licence",
                license = self.license_text()
            ),
            tr!(
                "workbench-extensions-detail-source",
                source = self.source_text()
            ),
            tr!("workbench-extensions-detail-directory", dir = dir),
        ]
        .map(String::from)
        .into();
        if let Some(description) = &self.description {
            let line = tr!(
                "workbench-extensions-detail-description",
                description = description.as_str()
            );
            lines.insert(0, line.into());
        }
        if !self.servers.is_empty() {
            lines.push(tr!("workbench-extensions-detail-servers").into());
            lines.extend(self.servers.iter().map(|server| format!("  {}", server)));
        }
        if let Some(plugin) = &self.plugin {
            lines.push(tr!("workbench-extensions-detail-plugin").into());
            lines.extend(
                plugin
                    .full_detail()
                    .iter()
                    .map(|line| format!("  {}", line)),
            );
        }
        lines.extend(self.reason.clone());
        lines.join("\n")
    }

    /// The servers Enter asks about: each waiting for a first decision,
    /// then each declined, as the consents are now.
    fn to_ask(&self, cx: &App) -> VecDeque<(PathBuf, String)> {
        let dir = (self.pending.first()).map(|pending| pending.extension_dir.clone());
        let Some(dir) = dir else {
            return VecDeque::new();
        };
        let mut now: Vec<PendingConsent> = (pending_extension_consents(cx).into_iter())
            .filter(|pending| pending.extension_dir == dir)
            .collect();
        // Stable: undecided first, each in its order.
        now.sort_by_key(|pending| pending.declined);
        now.iter().map(server_key).collect()
    }
}

/// What `invocation` runs, as a shell would read it: its environment, its
/// executable and each argument, quoted where it must be.
fn invocation_line(invocation: &Invocation) -> String {
    let env = (invocation.env.iter()).map(|(name, value)| format!("{name}={}", quoted(value)));
    let command = std::iter::once(quoted(&invocation.command.to_string_lossy()));
    let args = invocation.args.iter().map(|arg| quoted(arg));
    env.chain(command).chain(args).collect::<Vec<_>>().join(" ")
}

/// `word` as a shell word: as it is if nothing in it is special, else
/// single-quoted. On Windows a `\`, its paths' separator, is plain.
fn quoted(word: &str) -> String {
    let plain = |c: char| {
        c.is_ascii_alphanumeric() || "@%+=:,./-_".contains(c) || (cfg!(windows) && c == '\\')
    };
    if !word.is_empty() && word.chars().all(plain) {
        return word.to_owned();
    }
    format!("'{}'", word.replace('\'', "'\\''"))
}

/// How many of a kind an extension contributes, and how that's said.
type KindCount = (usize, fn(usize) -> SharedString);

/// What `manifest` contributes, with counts: "1 theme, 1 lsp server".
fn kinds(manifest: &Manifest) -> String {
    let count = |kind: &str| match manifest.app.get(kind) {
        Some(toml::Value::Array(items)) => items.len(),
        Some(toml::Value::Table(table)) => table.len(),
        _ => 0,
    };
    let counts: [KindCount; 6] = [
        (manifest.themes.len(), |n| {
            tr!("workbench-extensions-kind-themes", count = n)
        }),
        (manifest.keymaps.len(), |n| {
            tr!("workbench-extensions-kind-keymaps", count = n)
        }),
        (manifest.menus.len(), |n| {
            tr!("workbench-extensions-kind-menus", count = n)
        }),
        (count("lsp"), |n| {
            tr!("workbench-extensions-kind-lsp-servers", count = n)
        }),
        (count("grammars"), |n| {
            tr!("workbench-extensions-kind-grammars", count = n)
        }),
        (count("snippets"), |n| {
            tr!("workbench-extensions-kind-snippet-files", count = n)
        }),
    ];
    let parts: Vec<String> = (counts.into_iter())
        .filter(|(n, _)| *n > 0)
        .map(|(n, text)| text(n).into())
        .collect();
    if parts.is_empty() {
        tr!("workbench-extensions-kind-none").into()
    } else {
        parts.join(", ")
    }
}

/// What the picker is open for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Purpose {
    /// Extensions: Show Installed.
    #[default]
    Show,
    /// Extensions: Revoke Plugin Grants, over the user's plugins.
    RevokeGrants,
    /// Extensions: Uninstall Plugin, over the user's plugins.
    Uninstall,
    /// Extensions: Show Plugin Log, over the user's plugins.
    ShowLog,
    /// Extensions: Clear Plugin Data, over the user's plugins.
    ClearData,
}

/// What the picker opens for next, once.
#[derive(Default)]
struct NextPurpose(Option<Purpose>);

impl Global for NextPurpose {}

/// Has the extensions picker open next for `purpose`, rather than to show
/// the extensions: the workbench opens it.
pub(crate) fn open_next_for(purpose: Purpose, cx: &mut App) {
    cx.default_global::<NextPurpose>().0 = Some(purpose);
}

pub(crate) struct ExtensionsPicker {
    purpose: Purpose,
    /// By name, A–Z.
    rows: Vec<Row>,
    /// The rows matching the query, as indices into `rows`.
    matches: Vec<usize>,
    /// The query, lowercased.
    query: String,
    /// What was focused before it opened, focused again once it closes.
    previous_focus: Option<FocusHandle>,
    /// The follow of the extensions, the consents, the plugins and the
    /// language while it shows.
    following: Option<[Subscription; 4]>,
}

impl ExtensionsPicker {
    pub(crate) fn new() -> Self {
        Self {
            purpose: Purpose::Show,
            rows: Vec::new(),
            matches: Vec::new(),
            query: String::new(),
            previous_focus: None,
            following: None,
        }
    }

    /// The picker is opening, with `previous_focus` focused until now, or
    /// opening afresh, keeping what was focused before, if that's `None`,
    /// for what [`open_next_for`] said, else to show the extensions. From
    /// now until it closes, a change to the extensions, the consents, the
    /// plugins or the language shows in the rows.
    pub(crate) fn opened(
        &mut self,
        previous_focus: Option<FocusHandle>,
        cx: &mut Context<Picker<Self>>,
    ) {
        self.purpose = (cx.default_global::<NextPurpose>().0.take()).unwrap_or_default();
        self.previous_focus = previous_focus.or(self.previous_focus.take());
        self.query.clear();
        self.load(cx);
        if self.following.is_none() {
            let picker = cx.entity().downgrade();
            let extensions = kiln::extensions::observe(cx, move |cx| {
                picker.update(cx, refresh_rows).ok();
            });
            let consents = cx.observe_global::<ExtensionConsent>(refresh_rows);
            let plugins = cx.observe_global::<PluginHost>(refresh_rows);
            let language = cx.observe_global::<ActiveLocale>(refresh_rows);
            self.following = Some([extensions, consents, plugins, language]);
        }
    }

    /// Reads the rows again, the query's matches among them: only the
    /// user's plugins, to revoke or uninstall one.
    fn load(&mut self, cx: &App) {
        self.rows = rows_for(self.purpose, cx);
        if self.purpose == Purpose::Show {
            let mut skipped: Vec<Row> = (kiln::extensions::skipped(cx).iter())
                .map(Row::skipped)
                .collect();
            skipped.sort_by_key(|row| row.name.to_lowercase());
            self.rows.extend(skipped);
        }
        self.filter();
    }

    /// The rows whose name or ID holds the query, ignoring case.
    fn filter(&mut self) {
        let query = &self.query;
        self.matches = (self.rows.iter().enumerate())
            .filter(|(_, row)| {
                row.name.to_lowercase().contains(query) || row.id.to_lowercase().contains(query)
            })
            .map(|(ix, _)| ix)
            .collect();
    }

    fn row(&self, ix: usize) -> &Row {
        &self.rows[self.matches[ix]]
    }

    /// Stops following, and focuses what was focused before it opened.
    fn closed(&mut self, window: &mut Window, cx: &mut App) {
        self.following = None;
        if let Some(focus) = self.previous_focus.take() {
            window.focus(&focus, cx);
        }
    }
}

/// The loaded extensions' rows, by name: only the user's plugins, the
/// disabled ones included, to revoke or uninstall one.
fn rows_for(purpose: Purpose, cx: &App) -> Vec<Row> {
    let pending = pending_extension_consents(cx);
    let granted = granted_extension_servers(cx);
    let disabled = kiln::extensions::disabled(cx);
    let plugins = plugin_manage::plugin_rows(cx);
    let preview = plugin_manage::preview_on(cx);
    let mut rows: Vec<Row> = (kiln::extensions::loaded_from(cx).iter())
        .map(|(source, manifest)| {
            let off = disabled.contains(&manifest.id);
            let source = ExtensionSource::from(*source);
            let plugin = (source == ExtensionSource::User)
                .then(|| plugin_of(manifest, &plugins, preview, off))
                .flatten();
            Row::of(manifest, source, off, &pending, &granted, plugin)
        })
        .filter(|row| purpose == Purpose::Show || row.plugin.is_some())
        .collect();
    rows.sort_by_key(|row| row.name.to_lowercase());
    rows
}

/// Whether the user has a plugin to revoke or uninstall.
pub(crate) fn has_user_plugins(cx: &App) -> bool {
    !rows_for(Purpose::Uninstall, cx).is_empty()
}

/// The plugin of `manifest`, a user's extension, among `plugins`, by its
/// directory. One the host hasn't decided is as its manifest says:
/// disabled if `disabled`, else needing the preview if it's off, else
/// starting.
fn plugin_of(
    manifest: &Manifest,
    plugins: &[PluginRow],
    preview: bool,
    disabled: bool,
) -> Option<PluginRow> {
    let found = plugins.iter().find(|plugin| plugin.dir == manifest.dir);
    if let Some(plugin) = found {
        return Some(plugin.clone());
    }
    if !manifest.app.contains_key(plugin_kind().name) {
        return None;
    }
    let state = if disabled {
        ExtensionState::Disabled
    } else if !preview {
        ExtensionState::NeedsPluginsPreview
    } else {
        ExtensionState::PluginStarting
    };
    Some(PluginRow::undecided(manifest, state))
}

/// Reads `picker`'s rows again, keeping the query and the selected row, if
/// it's still there.
fn refresh_rows(picker: &mut Picker<ExtensionsPicker>, cx: &mut Context<Picker<ExtensionsPicker>>) {
    let count = picker.delegate.match_count();
    let selected = (picker.selected() < count).then(|| picker.delegate.match_id(picker.selected()));
    picker.delegate.load(cx);
    let count = picker.delegate.match_count();
    let ix = selected
        .and_then(|id| (0..count).find(|&ix| picker.delegate.match_id(ix) == id))
        .unwrap_or(picker.selected());
    picker.select(ix, cx);
}

#[cfg(test)]
impl ExtensionsPicker {
    /// The matching rows.
    pub(crate) fn rows(&self) -> Vec<Row> {
        (0..self.matches.len())
            .map(|ix| self.row(ix).clone())
            .collect()
    }
}

/// A picker row of two lines in the picker's row height (the design
/// language's "Dense two-line rows"): `top`, then `bottom` under it,
/// smaller, dimmed and cut to the row's width. The extensions picker's, and
/// the clipboard history's.
pub(crate) fn two_line_row(top: impl IntoElement, bottom: impl IntoElement, cx: &App) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(div().text_size(px(11.)).line_height(px(12.)).child(top))
        .child(
            div()
                .text_size(px(10.))
                .line_height(px(11.))
                .truncate()
                .text_color(fe_ui::ui_theme(cx).muted_text)
                .child(bottom),
        )
}

impl PickerDelegate for ExtensionsPicker {
    /// Rows whose name or ID holds `query`, ignoring case.
    fn update_matches(&mut self, query: String, cx: &mut Context<Picker<Self>>) {
        self.query = query.to_lowercase();
        self.filter();
        cx.notify();
        let picker = cx.entity();
        // `Picker::matches_updated` borrows the picker, which is being
        // updated now.
        cx.defer(move |cx| picker.update(cx, |picker, cx| picker.matches_updated(true, cx)));
    }

    fn match_count(&self) -> usize {
        self.matches.len()
    }

    fn match_id(&self, ix: usize) -> SharedString {
        self.row(ix).dir.to_string_lossy().into_owned().into()
    }

    fn render_match(&self, ix: usize, _: bool, cx: &App) -> AnyElement {
        let row = self.row(ix);
        let top = format!("{}  {} {}  {}", row.name, row.id, row.version, row.label());
        two_line_row(top, row.detail(), cx).into_any_element()
    }

    /// The extension's name and version, then its state.
    fn match_label(&self, ix: usize, _: &App) -> SharedString {
        let row = self.row(ix);
        format!("{} {}, {}", row.name, row.version, row.label()).into()
    }

    /// On a row waiting or declined, asks about each of its servers that
    /// waits now, those undecided first, through the consent prompt; if
    /// one's being asked about already, or none waits now, nothing. On a
    /// plugin waiting for its grant, asks for it. On any other row, shows
    /// all it has to say. To revoke or uninstall, does that to the row's
    /// plugin, uninstalling once the user confirms; to show a log, opens
    /// the row's plugin's. Focus goes back to
    /// where it was before the list opened first, so the prompt takes it
    /// from there and gives it back there.
    fn confirm(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Picker<Self>>) -> bool {
        let row = self.row(ix);
        let plugin = row.plugin.clone();
        match (self.purpose, plugin) {
            (Purpose::RevokeGrants, Some(plugin)) => {
                self.closed(window, cx);
                plugin_manage::revoke(&plugin.id, &plugin.name, cx);
                return true;
            }
            (Purpose::Uninstall, Some(plugin)) => {
                self.closed(window, cx);
                plugin_manage::confirm_uninstall(&plugin, window, cx);
                return true;
            }
            (Purpose::ClearData, Some(plugin)) => {
                self.closed(window, cx);
                plugin_manage::clear_data(&plugin.id, &plugin.name, cx);
                return true;
            }
            (Purpose::ShowLog, Some(plugin)) => {
                self.closed(window, cx);
                if let Some(workbench) = window.root::<Workbench>().flatten() {
                    // The workbench may be the one updating now.
                    window.defer(cx, move |window, cx| {
                        workbench.update(cx, |workbench, cx| {
                            workbench.show_plugin_log(&plugin.id, &plugin.name, window, cx)
                        })
                    });
                }
                return true;
            }
            // Its plugin waits, whatever its servers do: that's asked
            // first, and its servers next time.
            (Purpose::Show, Some(plugin)) if plugin.state == ExtensionState::WaitingForGrant => {
                if let Some(pending) = grant_to_ask(&plugin.id, window, cx) {
                    self.closed(window, cx);
                    ask_for_grant(window, pending, cx);
                    return true;
                }
            }
            _ => {}
        }
        let row = self.row(ix);
        let waiting = matches!(
            row.state,
            ExtensionState::NeedsConsent { .. } | ExtensionState::Declined { .. }
        );
        if waiting {
            let mut ask = Ask::These(row.to_ask(cx));
            let Some(pending) = next_to_ask(window, cx, &mut ask) else {
                return false;
            };
            self.closed(window, cx);
            ask_about(window, cx, pending, ask);
        } else {
            let question = format!("{} {}", row.name, row.version);
            let detail = row.full_detail();
            self.closed(window, cx);
            // Answered by closing it: nothing follows.
            let ok = tr!("workbench-extensions-ok");
            let buttons = [ok.as_ref()];
            drop(window.prompt(PromptLevel::Info, &question, Some(&detail), &buttons, cx));
        }
        true
    }

    fn dismissed(&mut self, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        self.closed(window, cx);
    }
}

#[cfg(test)]
#[path = "extensions_picker_tests.rs"]
mod extensions_picker_tests;

#[cfg(test)]
#[path = "extensions_picker_workspace_tests.rs"]
mod extensions_picker_workspace_tests;

#[cfg(test)]
#[path = "extensions_picker_disable_tests.rs"]
mod extensions_picker_disable_tests;

/// The text that outlives the moment it's resolved in follows a change of
/// language, what it's made from unchanged: the open picker's rows, a user
/// snippet's detail and a plugin log's tabs.
#[cfg(test)]
mod locale_tests {
    use std::fs;

    use fe_lsp::ServerSpec;
    use gpui::{TestAppContext, VisualTestContext};
    use kiln::{
        Config,
        core::{ApiVersion, extension::MANIFEST_FILE},
        platform::config::batch_channel,
    };
    use kiln_shell::PaneItem as _;

    use super::extensions_picker_tests::{dispatch, draw, picker, rows, workbench};
    use crate::{
        ExtensionServer, extension_snippets::snippet_completions, open::ConfigDirOverride,
        plugin_kind, set_extension_servers,
    };

    /// The user snippet's detail is `tests::lsp_fragments_locale`'s, in this
    /// binary too.
    static FAKE_LOCALE: kiln_l10n::Resources = kiln_l10n::Resources {
        crate_name: "fe-workbench-extensions-fake-locale",
        manifest_dir: env!("CARGO_MANIFEST_DIR"),
        declared_in: file!(),
        files: &[kiln_l10n::ResourceFile {
            locale: "qps-ploc",
            path: "qps-ploc/extensions-picker.ftl",
            source: "workbench-extensions-kind-themes = ⟦{ $count } thémé⟧\n\
                     workbench-extensions-server-pending = ⟦{ $server }: { $invocation } péñdíñg⟧\n\
                     workbench-extensions-plugin-row-asks = ⟦Áskś: { $capabilities }⟧\n\
                     workbench-extensions-plugin-capability = ⟦{ $capability } → { $description }⟧\n\
                     workbench-extensions-plugin-needs-preview = ⟦Túrñ óñ { $setting }⟧\n\
                     workbench-extensions-plugin-log-title = ⟦Lóg óf { $name }⟧\n",
        }],
        dynamic_prefixes: &[],
    };

    kiln_l10n::__private::inventory::submit! { kiln_l10n::Registered(&FAKE_LOCALE) }

    fn set_locale(tag: Option<&str>, cx: &mut VisualTestContext) {
        let tags: Vec<kiln_l10n::LanguageIdentifier> =
            tag.into_iter().map(|tag| tag.parse().unwrap()).collect();
        cx.update(|_, cx| kiln_platform::locale::set_locale(cx, &tags));
        draw(cx);
    }

    #[gpui::test]
    fn extension_text_follows_a_change_of_language(cx: &mut TestAppContext) {
        // One extension with a theme, a language server and a plugin, and a
        // user snippet.
        let host = tempfile::tempdir().unwrap();
        let extension = host.path().join("extensions/tool");
        fs::create_dir_all(extension.join("themes")).unwrap();
        fs::write(
            extension.join("themes/night.toml"),
            "name = \"Night\"\nappearance = \"dark\"\n",
        )
        .unwrap();
        fs::write(extension.join("plugin.wasm"), "").unwrap();
        fs::write(
            extension.join(MANIFEST_FILE),
            "id = \"acme.tool\"\nname = \"Tool\"\nversion = \"1.0.0\"\nlicense = \"MIT\"\n\n\
             [engine]\ntenmoku = \"1.0\"\n\n\
             [contributes]\nthemes = [\"themes/night.toml\"]\n\n\
             [contributes.lsp.zls]\ncommand = \"zls\"\n\n\
             [contributes.plugin]\nwasm = \"plugin.wasm\"\ncapabilities = [\"commands\"]\n",
        )
        .unwrap();
        let config = host.path().join("config");
        fs::create_dir_all(config.join("snippets")).unwrap();
        fs::write(
            config.join("snippets/all.code-snippets"),
            r#"{ "Todo": { "prefix": "todo", "body": "TODO $1" } }"#,
        )
        .unwrap();
        let (_sender, batches) = batch_channel();
        let plugin = plugin_kind();
        let app = Config::new("dev.fastedit.test", "fastedit")
            .extensions(
                host.path().join("extensions"),
                &fe_config::paths::app_id().short,
                ApiVersion { major: 1, minor: 0 },
            )
            .extension_kind("lsp", serde_json::json!({ "type": "object" }))
            .extension_kind(plugin.name, plugin.schema)
            .watch_with(batches);
        cx.update(|cx| assert_eq!(kiln::init(cx, app), []));
        let (workbench, mut cx) = workbench(&host, cx);
        let server = ExtensionServer {
            extension_id: "acme.tool".into(),
            extension_name: "Tool".into(),
            extension_version: "1.0.0".into(),
            extension_license: "MIT".into(),
            extension_dir: dunce::canonicalize(&extension).unwrap(),
            spec: ServerSpec::new("zls", "/opt/zls"),
        };
        cx.update(|_, cx| {
            cx.set_global(ConfigDirOverride(Some(config)));
            set_extension_servers(cx, vec![server]);
        });

        // The picker, open through both changes.
        dispatch("workbench.show_extensions", &mut cx);
        let picker = picker(&workbench, &mut cx);
        let detail = |cx: &mut VisualTestContext| rows(&picker, cx)[0].detail();
        let english = detail(&mut cx);
        // The command as the consent shows it: resolved, so rooted.
        let zls = crate::tests::rooted("/opt/zls").display().to_string();
        for part in [
            "1 theme",
            &format!("zls: {zls} (pending)"),
            "Asks to: commands: ",
            "Turn on extensions.plugins_preview",
        ] {
            assert!(english.contains(part), "{part} in {english}");
        }
        set_locale(Some("qps-ploc"), &mut cx);
        let fake = detail(&mut cx);
        for part in [
            "⟦1 thémé⟧",
            &format!("⟦zls: {zls} péñdíñg⟧"),
            "⟦Áskś: ⟦commands → ",
            "⟦Túrñ óñ extensions.plugins_preview⟧",
        ] {
            assert!(fake.contains(part), "{part} in {fake}");
        }
        set_locale(None, &mut cx);
        assert_eq!(detail(&mut cx), english);
        cx.simulate_keystrokes("escape");
        draw(&mut cx);

        // The snippet, read once: its files don't change.
        dispatch("workbench.new_file", &mut cx);
        let weak = workbench.downgrade();
        let snippet_detail = |cx: &mut VisualTestContext| {
            let editor = workbench.read_with(cx, |w, cx| w.active_editor(cx).cloned());
            let editor = editor.expect("the new file's");
            let (buffer, version) = editor.read_with(cx, |editor, _| {
                let snapshot = editor.model().snapshot();
                (snapshot.id(), snapshot.version())
            });
            let list = cx.update(|_, cx| snippet_completions(cx, &weak, buffer, version, 0));
            list.items[0].detail.clone().unwrap()
        };
        assert_eq!(snippet_detail(&mut cx), "User snippet");
        set_locale(Some("qps-ploc"), &mut cx);
        assert_eq!(snippet_detail(&mut cx), "⟦Úsér sñíppét⟧");
        set_locale(None, &mut cx);
        assert_eq!(snippet_detail(&mut cx), "User snippet");

        // The plugin's log, in a tab and a split of it.
        cx.update(|window, cx| {
            workbench.update(cx, |workbench, cx| {
                workbench.show_plugin_log("acme.tool", "Tool", window, cx)
            })
        });
        draw(&mut cx);
        dispatch("pane.split_right", &mut cx);
        let titles = |cx: &mut VisualTestContext| {
            workbench.read_with(cx, |workbench, cx| {
                (workbench.open_editors(cx).into_iter())
                    .map(|editor| editor.read(cx).tab_title(cx).to_string())
                    .filter(|title| title.contains("Tool"))
                    .collect::<Vec<_>>()
            })
        };
        assert_eq!(titles(&mut cx), ["Tool Log", "Tool Log"]);
        set_locale(Some("qps-ploc"), &mut cx);
        assert_eq!(titles(&mut cx), ["⟦Lóg óf Tool⟧", "⟦Lóg óf Tool⟧"]);
        set_locale(None, &mut cx);
        assert_eq!(titles(&mut cx), ["Tool Log", "Tool Log"]);
    }
}
