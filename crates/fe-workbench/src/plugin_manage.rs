//! The code plugins in Extensions: Show Installed (extensions record §7),
//! and removing them.
//!
//! - **Rows.** A plugin's row ([`PluginRow`], from [`plugin_states`]) has
//!   what it asks for and what it was granted, each capability in plain
//!   words ([`describe`]), a Full access marker when the grant holds a
//!   wildcard ([`is_full_access`]), and its state: Running, Waiting for
//!   grant, Declined, Stopped with its diagnostic, or Needs plugins preview,
//!   naming [`PREVIEW_SETTING`]. One the settings disable is listed too, as
//!   its manifest has it, to revoke or uninstall.
//! - **Revoke.** Extensions: Revoke Plugin Grants holds it in the host
//!   ([`hold_plugin`]): it unloads and nothing of it is asked or recorded.
//!   Once that's settled its grant record is forgotten ([`revoke`]): it
//!   stays stopped, and asks again the next time it loads.
//! - **Clear Data.** Extensions: Clear Plugin Data deletes the files the
//!   plugin keeps for itself under `plugin-data/<id>/` ([`clear_data`]),
//!   under the lock of its data store's counter, so no write of a running
//!   plugin or job races it; it isn't stopped.
//! - **Uninstall.** Extensions: Uninstall Plugin asks first, saying its
//!   stored secrets and data are deleted ([`confirm_uninstall`]). Confirmed,
//!   it's held likewise; once settled, if its directory still holds it, its
//!   data directory ([`PluginData::remove`]) and secrets are deleted ([`PluginSecrets::delete_all`]), its grant record
//!   forgotten and its extension directory removed: a symlink's link, never
//!   what it points at. One whose secrets can't be deleted stays installed,
//!   grants and all, and is as it was before, running again if it ran; the
//!   toast says why. Only one revoke or uninstall of a plugin runs at once.
//!
//! - **Replace.** Install from File or Folder replacing a plugin with a
//!   different component, or a registry-verified one with one that isn't,
//!   holds it likewise and removes its grant record, its secrets or both
//!   before the new one is placed ([`replace_plugin`]).
//!
//! The grant records and the secrets' index are in the state directory, as
//! the plugin host keeps them; the secrets in the platform's keychain,
//! opened only when a plugin has secrets to delete.

use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    sync::Arc,
};

use fe_command::capability::Grants;
use fe_registry::plugins::PluginEntry;
use futures::channel::oneshot;
use gpui::{
    AnyElement, App, AppContext as _, Context, EntityId, Global, IntoElement as _,
    ParentElement as _, PromptLevel, SharedString, Styled as _, Subscription, Task, Window, div,
    px,
};
use kiln::core::{
    extension::{MANIFEST_FILE, Manifest},
    secrets::{KeychainStore, Secret, SecretError, SecretStore},
};
use kiln_l10n::tr;
use kiln_plugin::{
    bindings::Error,
    data::PluginData,
    grants::{GrantStore, Version},
    manifest::{ExtensionOrigin, PluginManifest},
    secrets::PluginSecrets,
    warnings::{describe, is_full_access},
};

use kiln_shell::ModalEvent;

use crate::{
    GRANTS_FILE, InstallError, PluginInfo, PluginState, SECRETS_INDEX_FILE, Workbench,
    extension_install::{PluginRegistry, is_registry_installed},
    extensions_picker::ExtensionState,
    picker::{Picker, PickerDelegate},
    plugin_host::{PluginHost, Release, hold_plugin, plugin_settled, release_plugin},
    plugin_states,
};

/// The setting the plugins load under.
pub(crate) const PREVIEW_SETTING: &str = "extensions.plugins_preview";

/// The uninstall confirmation's buttons, and the index of Uninstall: an
/// answer is matched by its button's index, never its title.
fn uninstall_buttons() -> [SharedString; 2] {
    [
        tr!("workbench-extensions-plugin-uninstall"),
        tr!("workbench-extensions-cancel"),
    ]
}
const UNINSTALL: usize = 0;

/// A plugin's part of its extension's row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PluginRow {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) version: Version,
    /// The extension's directory.
    pub(crate) dir: PathBuf,
    /// Whether it wasn't installed from the signed index: from a file or
    /// folder, or linked for development. It is allowed all the same.
    pub(crate) unsigned: bool,
    /// One of the plugin states.
    pub(crate) state: ExtensionState,
    /// Whether what it was granted holds `net:*` or `process.spawn:*`.
    pub(crate) full_access: bool,
    /// Each capability it asks for, with what it lets it do.
    pub(crate) requested: Vec<String>,
    /// Each capability it was granted, likewise.
    pub(crate) granted: Vec<String>,
    /// Why it doesn't run, if it doesn't for a reason of its own: its
    /// diagnostic, or the setting it needs.
    pub(crate) reason: Option<String>,
}

impl PluginRow {
    /// `info`'s row.
    pub(crate) fn of(info: &PluginInfo) -> Self {
        let (state, reason) = match &info.state {
            PluginState::Running => (ExtensionState::Running, None),
            PluginState::WaitingForGrant => (ExtensionState::WaitingForGrant, None),
            PluginState::Declined => (ExtensionState::PluginDeclined, None),
            PluginState::Stopped(diagnostic) => (
                ExtensionState::Stopped,
                Some(
                    tr!(
                        "workbench-extensions-plugin-stopped",
                        diagnostic = diagnostic.to_string()
                    )
                    .into(),
                ),
            ),
            PluginState::PreviewOff => (ExtensionState::NeedsPluginsPreview, Some(needs_preview())),
        };
        Self {
            id: info.id.clone(),
            name: info.name.clone(),
            version: info.version,
            dir: info.dir.clone(),
            unsigned: !is_registry_installed(&info.dir),
            state,
            full_access: is_full_access(&info.granted),
            requested: capability_lines(&info.requested),
            granted: capability_lines(&info.granted),
            reason,
        }
    }

    /// The row of `manifest`'s plugin, which the host hasn't decided, in
    /// `state`: Needs plugins preview or Disabled. What it asks for is its
    /// manifest's; what it was granted isn't known.
    pub(crate) fn undecided(manifest: &Manifest, state: ExtensionState) -> Self {
        let plugin = PluginManifest::from_extension(manifest, ExtensionOrigin::User);
        let requested = (plugin.ok().flatten()).map(|plugin| plugin.capabilities);
        let reason = (state == ExtensionState::NeedsPluginsPreview).then(needs_preview);
        Self {
            id: manifest.id.clone(),
            name: manifest.name.clone(),
            version: manifest.version,
            dir: manifest.dir.clone(),
            unsigned: !is_registry_installed(&manifest.dir),
            state,
            full_access: false,
            requested: requested.as_ref().map(capability_lines).unwrap_or_default(),
            granted: Vec::new(),
            reason,
        }
    }

    /// What the row's line says of it: the marker, what it asks for and
    /// what it has, then why it doesn't run.
    pub(crate) fn detail(&self) -> Vec<String> {
        let mut parts = Vec::new();
        if self.full_access {
            parts.push(tr!("workbench-extensions-plugin-full-access").into());
        }
        if self.unsigned {
            parts.push(tr!("workbench-extensions-plugin-unsigned").into());
        }
        if !self.requested.is_empty() {
            let asks = self.requested.join("; ");
            parts.push(tr!("workbench-extensions-plugin-row-asks", capabilities = asks).into());
        }
        if !self.granted.is_empty() {
            let granted = self.granted.join("; ");
            let granted = tr!(
                "workbench-extensions-plugin-row-granted",
                capabilities = granted
            );
            parts.push(granted.into());
        }
        parts.extend(self.reason.clone());
        parts
    }

    /// All it has to say, a line each, for the details Enter shows.
    pub(crate) fn full_detail(&self) -> Vec<String> {
        let state = self.state.label();
        let mut lines = vec![tr!("workbench-extensions-state", state = state).into()];
        if self.unsigned {
            lines.push(tr!("workbench-extensions-plugin-unsigned").into());
        }
        if self.full_access {
            lines.push(tr!("workbench-extensions-plugin-full-access-detail").into());
        }
        let titles = [
            (
                tr!("workbench-extensions-plugin-row-asks-title"),
                &self.requested,
            ),
            (tr!("workbench-extensions-plugin-granted"), &self.granted),
        ];
        for (title, capabilities) in titles {
            lines.push(title.into());
            if capabilities.is_empty() {
                let nothing = tr!("workbench-extensions-plugin-nothing");
                lines.push(format!("  {}", nothing));
            }
            lines.extend(capabilities.iter().map(|line| format!("  {}", line)));
        }
        lines.extend(self.reason.clone());
        lines
    }
}

/// Why a plugin waits on the preview.
fn needs_preview() -> String {
    tr!(
        "workbench-extensions-plugin-needs-preview",
        setting = PREVIEW_SETTING
    )
    .into()
}

/// `grants`, each as `net:example.com: connect to example.com`.
fn capability_lines(grants: &Grants) -> Vec<String> {
    grants
        .iter()
        .map(|capability| {
            let capability_text = capability.to_string();
            let description = describe(capability);
            let line = tr!(
                "workbench-extensions-plugin-capability",
                capability = capability_text,
                description = description
            );
            line.into()
        })
        .collect()
}

/// Whether `extensions.plugins_preview` is on, as the host follows it.
pub(crate) fn preview_on(cx: &App) -> bool {
    crate::plugin_host::preview_on(cx)
}

/// The plugins' rows, in extension order.
pub(crate) fn plugin_rows(cx: &App) -> Vec<PluginRow> {
    let preview = preview_on(cx);
    (plugin_states(cx).iter())
        .map(|info| match PluginRow::of(info) {
            // Its first load: not decided yet.
            row if preview && row.state == ExtensionState::NeedsPluginsPreview => PluginRow {
                state: ExtensionState::PluginStarting,
                reason: None,
                ..row
            },
            row => row,
        })
        .collect()
}

/// Where the grant records and the secrets are.
struct Stores {
    state_dir: Option<PathBuf>,
    secrets: Arc<dyn SecretStore>,
}

impl Global for Stores {}

impl Stores {
    fn grants(&self) -> Option<GrantStore> {
        let dir = self.state_dir.as_ref()?;
        Some(GrantStore::new(dir.join(GRANTS_FILE)))
    }

    fn secrets(&self, id: &str) -> Option<PluginSecrets> {
        let dir = self.state_dir.as_ref()?;
        let service = fe_config::paths::app_id().reverse_dns;
        let index = dir.join(SECRETS_INDEX_FILE);
        Some(PluginSecrets::new(self.secrets.clone(), service, id, index))
    }
}

/// The app's: its state directory and the keychain; under test, none until
/// the test sets them ([`set_stores`]).
fn stores(cx: &mut App) -> &Stores {
    if !cx.has_global::<Stores>() {
        let state_dir = if cfg!(test) {
            None
        } else {
            fe_config::paths::state_dir()
        };
        cx.set_global(Stores {
            state_dir,
            secrets: Arc::new(Keychain),
        });
    }
    cx.global::<Stores>()
}

/// Has the grant records and the secrets' index be read from `state_dir`,
/// the secrets from `secrets`, as the test's plugin host keeps them.
#[cfg(test)]
pub(crate) fn set_stores(cx: &mut App, state_dir: PathBuf, secrets: Arc<dyn SecretStore>) {
    cx.set_global(Stores {
        state_dir: Some(state_dir),
        secrets,
    });
}

/// The platform keychain, opened on each use: only an uninstall reaches it,
/// and only for a plugin with secrets.
struct Keychain;

impl SecretStore for Keychain {
    fn get(&self, service: &str, account: &str) -> Result<Option<Secret>, SecretError> {
        KeychainStore::new()?.get(service, account)
    }

    fn set(&self, service: &str, account: &str, secret: &str) -> Result<(), SecretError> {
        KeychainStore::new()?.set(service, account, secret)
    }

    fn delete(&self, service: &str, account: &str) -> Result<(), SecretError> {
        KeychainStore::new()?.delete(service, account)
    }
}

/// Holds plugin `name` (`id`) and, once nothing of it runs or is being
/// recorded, forgets its grant record: it stays stopped, and asks again
/// the next time it loads.
pub(crate) fn revoke(id: &str, name: &str, cx: &mut App) {
    let Some(store) = stores(cx).grants() else {
        return notify_error(cx, cant_revoke(name), no_state_dir());
    };
    let Some(token) = hold_plugin(id, cx) else {
        return notify_error(cx, cant_revoke(name), busy());
    };
    let (settled, following) = settled(id, cx);
    let (id, name) = (id.to_owned(), name.to_owned());
    cx.spawn(async move |cx| {
        settled.await.ok();
        drop(following);
        let forgetting = id.clone();
        let forgot = cx
            .background_spawn(async move { store.forget(&forgetting) })
            .await;
        cx.update(|cx| {
            let release = if forgot.is_ok() {
                Release::Forgotten
            } else {
                Release::Restored
            };
            release_plugin(&id, token, release, cx);
            match forgot {
                Ok(_) => Workbench::notify(
                    cx,
                    log::Level::Info,
                    tr!("workbench-extensions-plugin-revoked", name = name.as_str()).into(),
                    Some(tr!("workbench-extensions-plugin-revoked-detail").into()),
                ),
                Err(error) => notify_error(cx, cant_revoke(&name), error.to_string()),
            }
        });
    })
    .detach();
}

/// Replaces the installed plugin `id` through `place`, which puts a
/// different package in its place: holds it and, once nothing of it runs or
/// is being recorded, off the main thread deletes its secrets if
/// `delete_secrets`, forgets its grant record if `forget_grants` and only
/// then calls `place`. It's then decided again, so with its record
/// forgotten what's there asks as a new plugin. If what's to be removed
/// can't be, nothing is placed. With no state
/// directory nothing was ever recorded.
pub(crate) fn replace_plugin<T: Send + 'static>(
    id: &str,
    forget_grants: bool,
    delete_secrets: bool,
    place: impl FnOnce() -> Result<T, InstallError> + Send + 'static,
    cx: &mut App,
) -> Task<Result<T, InstallError>> {
    let stores = stores(cx);
    let (Some(grants), Some(secrets)) = (stores.grants(), stores.secrets(id)) else {
        return cx.background_spawn(async move { place() });
    };
    let Some(token) = hold_plugin(id, cx) else {
        return Task::ready(Err(InstallError::Refused(busy())));
    };
    let (settled, following) = settled(id, cx);
    let id = id.to_owned();
    cx.spawn(async move |cx| {
        settled.await.ok();
        drop(following);
        let forgetting = id.clone();
        let placed = cx
            .background_spawn(async move {
                if delete_secrets {
                    secrets.delete_all().map_err(|error| {
                        let error = error_text(&error);
                        let reason = tr!("workbench-extensions-plugin-secrets-kept", error = error);
                        InstallError::Io(reason.into())
                    })?;
                }
                if forget_grants {
                    (grants.forget(&forgetting))
                        .map_err(|error| InstallError::Io(error.to_string()))?;
                }
                place()
            })
            .await;
        // Decided again, placed or not: its record may be gone.
        cx.update(|cx| release_plugin(&id, token, Release::Restored, cx));
        placed
    })
}

/// Deletes plugin `name`'s (`id`) stored data, off the main thread, under the lock of its data
/// store's counter: a running plugin and its jobs share that counter, so none of their writes
/// races it. The plugin keeps running, and starts again from an empty store.
pub(crate) fn clear_data(id: &str, name: &str, cx: &mut App) {
    let Some(state_dir) = stores(cx).state_dir.clone() else {
        return notify_error(cx, cant_clear_data(name), no_state_dir());
    };
    let (id, name) = (id.to_owned(), name.to_owned());
    cx.spawn(async move |cx| {
        let cleared = cx
            .background_spawn(async move {
                // Opened here: it takes the store's lock and counts its files.
                PluginData::open(&state_dir, &id)?.clear()
            })
            .await;
        cx.update(|cx| match cleared {
            Ok(()) => Workbench::notify(
                cx,
                log::Level::Info,
                tr!(
                    "workbench-extensions-plugin-data-cleared",
                    name = name.as_str()
                )
                .into(),
                Some(tr!("workbench-extensions-plugin-data-cleared-detail").into()),
            ),
            Err(error) => notify_error(cx, cant_clear_data(&name), error_text(&error).to_owned()),
        });
    })
    .detach();
}

/// The uninstall confirmation's question and detail for `plugin`.
pub(crate) fn uninstall_prompt_text(plugin: &PluginRow) -> (String, String) {
    let (major, minor, patch) = plugin.version;
    let question = tr!(
        "workbench-extensions-plugin-uninstall-question",
        name = plugin.name.as_str()
    );
    let detail = tr!(
        "workbench-extensions-plugin-uninstall-detail",
        id = plugin.id.as_str(),
        version = format!("{major}.{minor}.{patch}"),
        dir = plugin.dir.display().to_string()
    );
    (question.into(), detail.into())
}

/// Asks in `window` whether to uninstall `plugin`, and does it if so.
pub(crate) fn confirm_uninstall(plugin: &PluginRow, window: &mut Window, cx: &mut App) {
    let (question, detail) = uninstall_prompt_text(plugin);
    let buttons = uninstall_buttons();
    let answer = window.prompt(
        PromptLevel::Warning,
        &question,
        Some(&detail),
        &buttons.each_ref().map(|button| button.as_ref()),
        cx,
    );
    let plugin = plugin.clone();
    cx.spawn(async move |cx| {
        if answer.await == Ok(UNINSTALL) {
            cx.update(|cx| uninstall(plugin, cx));
        }
    })
    .detach();
}

/// Why an uninstall stopped.
enum Failure {
    /// Its directory no longer holds it: nothing was touched.
    Replaced(String),
    /// Its secrets weren't deleted: nothing else was touched.
    Secrets(Error),
    /// Its data wasn't deleted: nothing else was touched.
    Data(Error),
    /// Its grant record wasn't forgotten, or its directory removed.
    Other(String),
}

/// Holds `plugin` and, once nothing of it runs or is being recorded, off
/// the main thread checks its directory still holds it, deletes its
/// secrets, forgets its grants and removes its directory. On a failure it
/// is as it was before.
fn uninstall(plugin: PluginRow, cx: &mut App) {
    let stores = stores(cx);
    let (Some(grants), Some(secrets), Some(state_dir)) = (
        stores.grants(),
        stores.secrets(&plugin.id),
        stores.state_dir.clone(),
    ) else {
        return notify_error(cx, cant_uninstall(&plugin.name), no_state_dir());
    };
    let Some(token) = hold_plugin(&plugin.id, cx) else {
        return notify_error(cx, cant_uninstall(&plugin.name), busy());
    };
    let (settled, following) = settled(&plugin.id, cx);
    cx.spawn(async move |cx| {
        settled.await.ok();
        drop(following);
        let dir = plugin.dir.clone();
        let id = plugin.id.clone();
        let removed = cx
            .background_spawn(async move {
                check_still_installed(&dir, &id).map_err(Failure::Replaced)?;
                // Its data first: the likelier to fail, and before anything else is gone.
                PluginData::open(&state_dir, &id)
                    .and_then(|data| data.remove())
                    .map_err(Failure::Data)?;
                secrets.delete_all().map_err(Failure::Secrets)?;
                (grants.forget(&id)).map_err(|error| Failure::Other(error.to_string()))?;
                remove_extension_dir(&dir).map_err(|error| {
                    Failure::Other(
                        tr!(
                            "workbench-extensions-path-error",
                            path = dir.display().to_string(),
                            error = error.to_string()
                        )
                        .into(),
                    )
                })
            })
            .await;
        cx.update(|cx| {
            let name = &plugin.name;
            let failure = match removed {
                Ok(()) => {
                    release_plugin(&plugin.id, token, Release::Forgotten, cx);
                    let message = tr!("workbench-extensions-plugin-uninstalled", name = name);
                    return Workbench::notify(cx, log::Level::Info, message.into(), None);
                }
                Err(Failure::Secrets(error)) => tr!(
                    "workbench-extensions-plugin-secrets-kept",
                    error = error_text(&error)
                )
                .into(),
                Err(Failure::Data(error)) => tr!(
                    "workbench-extensions-plugin-data-kept",
                    error = error_text(&error)
                )
                .into(),
                Err(Failure::Replaced(message) | Failure::Other(message)) => message,
            };
            release_plugin(&plugin.id, token, Release::Restored, cx);
            notify_error(cx, cant_uninstall(name), failure);
        });
    })
    .detach();
}

/// Whether the extension in `dir` is still plugin `id`: its manifest names
/// it. If not, why not.
fn check_still_installed(dir: &Path, id: &str) -> Result<(), String> {
    let manifest = dir.join(MANIFEST_FILE);
    let text = fs::read_to_string(&manifest).map_err(|error| {
        tr!(
            "workbench-extensions-plugin-manifest-unreadable",
            path = manifest.display().to_string(),
            error = error.to_string()
        )
        .to_string()
    })?;
    let named = (text.parse::<toml::Table>().ok())
        .and_then(|table| table.get("id")?.as_str().map(str::to_owned));
    if named.as_deref() == Some(id) {
        Ok(())
    } else {
        Err(tr!(
            "workbench-extensions-plugin-replaced",
            dir = dir.display().to_string()
        )
        .into())
    }
}

/// Removes the extension directory `dir`: the link only, if it's a symlink
/// or a junction (std reports both as symlinks).
fn remove_extension_dir(dir: &Path) -> io::Result<()> {
    if fs::symlink_metadata(dir)?.file_type().is_symlink() {
        // A directory symlink is a directory on Windows.
        fs::remove_file(dir).or_else(|_| fs::remove_dir(dir))
    } else {
        fs::remove_dir_all(dir)
    }
}

/// Resolves once nothing of plugin `id` runs, loads, unloads or is being
/// recorded ([`plugin_settled`]), while the subscription is held.
fn settled(id: &str, cx: &mut App) -> (oneshot::Receiver<()>, Option<Subscription>) {
    let (sender, receiver) = oneshot::channel();
    let id = id.to_owned();
    if plugin_settled(&id, cx) {
        sender.send(()).ok();
        return (receiver, None);
    }
    let mut sender = Some(sender);
    let following = cx.observe_global::<PluginHost>(move |cx| {
        if plugin_settled(&id, cx)
            && let Some(sender) = sender.take()
        {
            sender.send(()).ok();
        }
    });
    (receiver, Some(following))
}

pub(crate) fn error_text(error: &Error) -> &str {
    match error {
        Error::Unimplemented(message)
        | Error::Denied(message)
        | Error::NotFound(message)
        | Error::InvalidArgument(message)
        | Error::Conflict(message)
        | Error::Failed(message) => message,
    }
}

fn busy() -> String {
    tr!("workbench-extensions-plugin-busy").into()
}

fn no_state_dir() -> String {
    tr!("workbench-extensions-plugin-no-state-dir").into()
}

fn cant_revoke(name: &str) -> String {
    tr!("workbench-extensions-plugin-cant-revoke", name = name).into()
}

fn cant_clear_data(name: &str) -> String {
    tr!("workbench-extensions-plugin-cant-clear-data", name = name).into()
}

fn cant_uninstall(name: &str) -> String {
    tr!("workbench-extensions-plugin-cant-uninstall", name = name).into()
}

fn notify_error(cx: &mut App, message: String, detail: String) {
    Workbench::notify(cx, log::Level::Error, message, Some(detail));
}

/// The modal layer's id for the registry plugin picker.
pub(crate) const REGISTRY_PICKER: kiln_shell::ModalId = kiln_shell::ModalId("registry_plugins");

/// The plugins of the verified cached index, offered by Extensions: Install
/// Plugin from Registry…: picking one runs
/// [`Workbench::install_from_registry`] on its id.
pub(crate) struct RegistryPicker {
    workbench: gpui::WeakEntity<Workbench>,
    entries: Vec<PluginEntry>,
    matches: Vec<usize>,
}

impl RegistryPicker {
    fn new(workbench: gpui::WeakEntity<Workbench>, mut entries: Vec<PluginEntry>) -> Self {
        entries.sort_by_key(|entry| entry.name.to_lowercase());
        Self {
            workbench,
            matches: (0..entries.len()).collect(),
            entries,
        }
    }

    fn entry(&self, ix: usize) -> &PluginEntry {
        &self.entries[self.matches[ix]]
    }
}

impl PickerDelegate for RegistryPicker {
    /// Plugins whose name, id or description holds `query`, ignoring case.
    fn update_matches(&mut self, query: String, cx: &mut Context<Picker<Self>>) {
        let query = query.to_lowercase();
        self.matches = (0..self.entries.len())
            .filter(|&row| {
                let entry = &self.entries[row];
                let description = entry.description.as_deref().unwrap_or("");
                [entry.name.as_str(), entry.id.as_str(), description]
                    .iter()
                    .any(|text| text.to_lowercase().contains(&query))
            })
            .collect();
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
        self.entry(ix).id.clone().into()
    }

    fn render_match(&self, ix: usize, _: bool, cx: &App) -> AnyElement {
        let entry = self.entry(ix);
        // Two lines in the picker's row height.
        div()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                div()
                    .text_size(px(11.))
                    .line_height(px(12.))
                    .child(format!("{}  {} {}", entry.name, entry.id, entry.version)),
            )
            .child(
                div()
                    .text_size(px(10.))
                    .line_height(px(11.))
                    .truncate()
                    .text_color(fe_ui::ui_theme(cx).muted_text)
                    .child(entry.description.clone().unwrap_or_default()),
            )
            .into_any_element()
    }

    fn match_label(&self, ix: usize, _: &App) -> SharedString {
        let entry = self.entry(ix);
        format!("{} {}", entry.name, entry.version).into()
    }

    /// Installs the plugin: asks first, as any install from the registry
    /// does. Deferred, the picker being updated now.
    fn confirm(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Picker<Self>>) -> bool {
        let id = self.entry(ix).id.clone();
        let workbench = self.workbench.clone();
        window.defer(cx, move |window, cx| {
            if let Some(workbench) = workbench.upgrade() {
                workbench.update(cx, |workbench, cx| {
                    workbench.install_from_registry(&id, window, cx)
                });
            }
        });
        true
    }

    fn dismissed(&mut self, _: &mut Window, _: &mut Context<Picker<Self>>) {}
}

/// Each workbench's listing of the registry's plugins under way, by its id.
/// Removing one cancels it.
#[derive(Default)]
struct Listings(HashMap<EntityId, Listing>);

impl Global for Listings {}

struct Listing {
    task: Task<()>,
    /// Cancels it once a modal shows or goes.
    _modals: Subscription,
}

impl Workbench {
    /// Lists the plugins of the verified cached index in a picker, and
    /// installs the one picked. Without a verified index, or with a failed
    /// read of it, says so in a toast and offers nothing; so for an index
    /// that lists nothing this app can run. Asked again, or once a modal
    /// shows or is dismissed meanwhile, the listing under way is dropped.
    pub(crate) fn pick_registry_plugin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(registry) = cx.try_global::<PluginRegistry>().cloned() else {
            let detail = InstallError::registry_no_index().to_string();
            let message = tr!("workbench-extensions-registry-list-failed").to_string();
            return Workbench::notify(cx, log::Level::Error, message, Some(detail));
        };
        let id = cx.entity_id();
        let modals = self.shell().read(cx).modals().clone();
        let modals = cx.subscribe(&modals, move |_, _, _: &ModalEvent, cx| {
            cx.default_global::<Listings>().0.remove(&id);
        });
        let listing = (registry.plugins)(cx);
        let task = cx.spawn_in(window, async move |workbench, cx| {
            let listed = listing.await;
            workbench
                .update_in(cx, |workbench, window, cx| {
                    // Done: showing the picker mustn't cancel this.
                    if let Some(listing) = cx.default_global::<Listings>().0.remove(&id) {
                        listing.task.detach();
                    }
                    workbench.show_listing(listed, window, cx);
                })
                .ok();
        });
        let listing = Listing {
            task,
            _modals: modals,
        };
        cx.default_global::<Listings>().0.insert(id, listing);
    }

    /// Shows the picker of what the registry `listed`, or a toast of why not.
    fn show_listing(
        &mut self,
        listed: Result<Vec<PluginEntry>, InstallError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match listed {
            Err(error) => {
                let message = tr!("workbench-extensions-registry-list-failed").to_string();
                Workbench::notify(cx, log::Level::Error, message, Some(error.to_string()));
            }
            Ok(entries) if entries.is_empty() => {
                let message = tr!("workbench-extensions-registry-none-listed").to_string();
                Workbench::notify(cx, log::Level::Info, message, None);
            }
            Ok(entries) => {
                let delegate = RegistryPicker::new(cx.weak_entity(), entries);
                self.dismiss_palette(window, cx);
                let picker = cx.new(|cx| {
                    Picker::new(
                        delegate,
                        kiln_l10n::text!("workbench-extensions-registry-pick-placeholder"),
                        fe_ui::ui_theme(cx),
                        cx,
                    )
                });
                picker.update(cx, |picker, cx| picker.show(window, cx));
                (self.shell().clone()).update(cx, |shell, cx| {
                    shell.show_modal(REGISTRY_PICKER, picker, window, cx)
                });
            }
        }
    }
}

#[cfg(test)]
impl RegistryPicker {
    /// The matching plugins' ids.
    pub(crate) fn ids(&self) -> Vec<String> {
        (0..self.matches.len())
            .map(|ix| self.entry(ix).id.clone())
            .collect()
    }
}

#[cfg(test)]
impl Workbench {
    /// The registry picker in the modal layer, if it's the modal showing.
    pub(crate) fn registry_picker(&self, cx: &App) -> Option<gpui::Entity<Picker<RegistryPicker>>> {
        let layer = self.shell().read(cx).modals().read(cx);
        layer.modal().filter(|id| *id == REGISTRY_PICKER)?;
        layer.modal_view()?.clone().downcast().ok()
    }
}

#[cfg(test)]
#[path = "plugin_manage_tests.rs"]
mod plugin_manage_tests;
