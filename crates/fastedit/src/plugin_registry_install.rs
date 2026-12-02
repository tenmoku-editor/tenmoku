//! Installs a plugin the signed index lists (plugins stage 3 §4.6,
//! `docs/decisions/dqsjfernkt-plugins-stage-3.md`). The workbench asks and
//! prompts ([`fe_workbench::Workbench::install_from_registry`]); this reads
//! the plugin's entry and fetches its archive ([`set`]).
//!
//! - **The index.** The grammar registry's ([`crate::grammar_registry`]): the
//!   cached pair, verified again on every read, and the highest serial a
//!   commit kept ([`Cache::floor`]) as its floor, both through
//!   [`fe_registry::plugins::verified_entry`]. A tampered or unsigned pair
//!   lists nothing; a pair older than that serial, put back on disk, is a
//!   rollback and lists nothing either; a floor that can't be read or kept
//!   refuses too. A cache from before the floor was kept gets its serial as
//!   the floor. A cache missing or older than
//!   [`crate::grammar_registry::MAX_AGE`] is refreshed first
//!   ([`crate::grammar_registry::refresh`], which refuses an older index), the
//!   user having asked to install; a failed refresh keeps the cache.
//! - **The download.** Only of the entry the prompt showed, read again from
//!   the verified cache: if it changed meanwhile, nothing is downloaded. Its
//!   caps on size and entries are checked first, and the download is cut off
//!   past the entry's size ([`fe_net::grammar_fetch::fetch_bounded`]), from
//!   the hosts the grammar downloads may reach.
//! - **The check.** [`fe_registry::plugins::verified_install`] over the same
//!   verified pair and the archive (its size and SHA-256), then
//!   [`fe_workbench::Installed::from_registry`], which checks them again,
//!   unpacks no more entries than listed, and holds the manifest to the
//!   entry's id, version and capabilities before the plugin is placed.

use std::{
    io,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime},
};

use fe_net::{Client, GrammarFetchError};
use fe_registry::plugins::{
    PluginEntry, Refused, verified_entry, verified_install, verified_plugins,
};
use fe_workbench::{InstallError, Installed, Workbench};
use gpui::{App, AppContext as _};

use crate::{
    grammar_registry::{self, Cache, Policy},
    update_signature::PublicKey,
};

const LOG: &str = "fastedit::plugin_registry_install";

/// Where plugins install from: the grammar registry's index, its cache, and
/// the key that signs it.
#[derive(Clone, Debug)]
pub(crate) struct Registry {
    pub(crate) cache: Cache,
    pub(crate) index_url: String,
    /// `{tag}` and `{file}` filled in from an entry ([`PluginEntry::url`]).
    pub(crate) url_template: String,
    pub(crate) key: PublicKey,
    /// The same key, base64, as [`verified_entry`] takes it.
    pub(crate) key_base64: String,
}

impl Registry {
    /// The app's: the compiled-in `registry.toml` and the cache under the
    /// state directory. None, logged, without either.
    pub(crate) fn of_app() -> Option<Registry> {
        let Some(cache) = Cache::in_state_dir() else {
            log::warn!(target: LOG, "no installs from the registry: no state directory");
            return None;
        };
        let baked = match grammar_registry::baked() {
            Ok(baked) => baked,
            Err(error) => {
                log::error!(target: LOG, "the compiled-in registry.toml: {error}");
                return None;
            }
        };
        Some(Registry {
            cache,
            index_url: baked.index_url,
            url_template: baked.url_template,
            key: baked.public_key,
            key_base64: baked.public_key_base64,
        })
    }

    /// Calls `check` with the verified cached index's bytes, its
    /// signature's text and the floor it's held to ([`Cache::floor`],
    /// established first for a cache from before one was kept), under a
    /// shared hold of the commit's lock ([`Cache::with_signed`]): no commit
    /// lands until `check` returns. Fails closed: no verified cache, or a
    /// floor that can't be read, kept or found, refuses.
    fn checked<T>(
        &self,
        check: impl FnOnce(&[u8], &str, u64) -> Result<T, InstallError>,
    ) -> Result<T, InstallError> {
        let path = self.cache.serial_path().display().to_string();
        let unusable =
            |error: io::Error| InstallError::registry_serial_unusable(&path, &error.to_string());
        self.cache.floor(&self.key).map_err(unusable)?;
        let checked = self.cache.with_signed(&self.key, |pair, floor| {
            let Some((_, bytes, sig)) = pair else {
                return Err(InstallError::registry_no_index());
            };
            // Kept above for this cache: gone since, it was removed.
            let Some(floor) = floor else {
                return Err(unusable(io::ErrorKind::NotFound.into()));
            };
            check(&bytes, &String::from_utf8_lossy(&sig), floor)
        });
        checked.map_err(unusable)?
    }

    /// `id`'s entry in the verified cached index, held to the floor, if this
    /// app's extension API can run it.
    pub(crate) fn entry(&self, id: &str) -> Result<PluginEntry, InstallError> {
        self.checked(|bytes, sig, floor| {
            let (entry, _) =
                verified_entry(bytes, sig, &self.key_base64, Some(floor), id).map_err(refused)?;
            check_api(&entry)?;
            Ok(entry)
        })
    }

    /// Every plugin in the verified cached index, held to the floor. One
    /// that needs a newer extension API is listed too: choosing it says so
    /// ([`Registry::entry`]) before anything is shown or downloaded.
    pub(crate) fn entries(&self) -> Result<Vec<PluginEntry>, InstallError> {
        self.checked(|bytes, sig, floor| {
            let (entries, _) =
                verified_plugins(bytes, sig, &self.key_base64, Some(floor)).map_err(refused)?;
            Ok(entries)
        })
    }

    /// Whether the verified cached index is older than the floor: after a
    /// commit kept its serial and then failed, or a pair put back on disk.
    fn behind(&self) -> bool {
        let floor = self.cache.persisted_serial().ok().flatten();
        let cached = self.cache.load(&self.key).map(|index| index.serial);
        matches!((floor, cached), (Some(floor), Some(cached)) if cached < floor)
    }
}

/// What the workbench says of a refusal.
fn refused(refused: Refused) -> InstallError {
    match refused {
        Refused::NotListed(id) => InstallError::registry_not_listed(&id),
        other => InstallError::registry_refused(&other.to_string()),
    }
}

/// Refuses an entry that needs a higher minor of the extension API than the
/// app's ([`crate::config::EXTENSION_API`]), before anything is shown or
/// downloaded: its manifest would be refused once unpacked.
fn check_api(entry: &PluginEntry) -> Result<(), InstallError> {
    let api = crate::config::EXTENSION_API;
    if entry.api_minor > api.minor {
        let needs = format!("{}.{}", api.major, entry.api_minor);
        return Err(InstallError::registry_needs_api(&needs, &api.to_string()));
    }
    Ok(())
}

/// The entry the install prompt shows for `id`: the cache is refreshed first
/// if it's missing, doesn't verify, is older than
/// [`grammar_registry::MAX_AGE`] at `now` or has a serial below the floor,
/// with `fetch` (a URL and the most
/// bytes to read) and `pause` for its retry; a refresh that fails is logged
/// and the cache read as it is.
pub(crate) async fn listing<Fetch, Fetching, Pause, Pausing>(
    registry: &Registry,
    id: &str,
    fetch: Fetch,
    pause: Pause,
    now: SystemTime,
) -> Result<PluginEntry, InstallError>
where
    Fetch: Fn(String, u64) -> Fetching,
    Fetching: Future<Output = Result<Vec<u8>, GrammarFetchError>>,
    Pause: FnOnce(Duration) -> Pausing,
    Pausing: Future<Output = ()>,
{
    refresh_if_due(registry, fetch, pause, now).await;
    registry.entry(id)
}

/// The plugins the picker lists, read as [`listing`] reads one entry: the
/// cache refreshed first if it's due, then every plugin of the verified
/// index. Empty with no verified index is an error, not an empty list.
pub(crate) async fn listing_all<Fetch, Fetching, Pause, Pausing>(
    registry: &Registry,
    fetch: Fetch,
    pause: Pause,
    now: SystemTime,
) -> Result<Vec<PluginEntry>, InstallError>
where
    Fetch: Fn(String, u64) -> Fetching,
    Fetching: Future<Output = Result<Vec<u8>, GrammarFetchError>>,
    Pause: FnOnce(Duration) -> Pausing,
    Pausing: Future<Output = ()>,
{
    refresh_if_due(registry, fetch, pause, now).await;
    registry.entries()
}

/// Refreshes the cache if it's due or behind its floor; a failure is logged
/// and the cache read as it is.
async fn refresh_if_due<Fetch, Fetching, Pause, Pausing>(
    registry: &Registry,
    fetch: Fetch,
    pause: Pause,
    now: SystemTime,
) where
    Fetch: Fn(String, u64) -> Fetching,
    Fetching: Future<Output = Result<Vec<u8>, GrammarFetchError>>,
    Pause: FnOnce(Duration) -> Pausing,
    Pausing: Future<Output = ()>,
{
    let age = registry.cache.usable_age(&registry.key, now);
    if Policy::Refresh.due(age) || registry.behind() {
        let refreshed = grammar_registry::refresh(
            &registry.cache,
            &registry.index_url,
            &registry.key,
            fetch,
            pause,
        )
        .await;
        if let Err(error) = refreshed {
            log::warn!(target: LOG, "installing from the cached index: {error}");
        }
    }
}

/// Downloads `shown`'s archive with `fetch` and installs it into
/// `extensions_dir`, replacing one installed with its id.
///
/// `shown` is what the prompt showed: the entry is read again from the
/// verified cache, and one that changed since is refused before anything is
/// downloaded. Its caps are checked, then at most its size is read. Once
/// it's downloaded, the cache and the floor are read again, the archive goes
/// through [`verified_install`] over that pair, the entry must still be
/// `shown`, and [`Installed::from_registry`] places it: all under the
/// cache's shared lock, so an index another launch commits meanwhile is
/// either seen by the check or waits until the plugin is placed.
pub(crate) async fn install<Fetch, Fetching>(
    registry: &Registry,
    shown: &PluginEntry,
    extensions_dir: &Path,
    reserved: Vec<String>,
    fetch: Fetch,
) -> Result<Installed, InstallError>
where
    Fetch: FnOnce(String, u64) -> Fetching,
    Fetching: Future<Output = Result<Vec<u8>, GrammarFetchError>>,
{
    let key = registry.key_base64.as_str();
    let entry = registry.checked(|bytes, sig, floor| {
        let (entry, _) =
            verified_entry(bytes, sig, key, Some(floor), &shown.id).map_err(refused)?;
        if entry != *shown {
            return Err(InstallError::registry_changed());
        }
        check_api(&entry)?;
        entry
            .check_limits()
            .map_err(|reason| InstallError::registry_refused(&reason))?;
        Ok(entry)
    })?;
    let url = entry.url(&registry.url_template);
    log::info!(target: LOG, "downloading {} {} from {url}", entry.id, entry.version);
    let archive = fetch(url, entry.size)
        .await
        .map_err(|error| InstallError::registry_download(&error.to_string()))?;
    registry.checked(|bytes, sig, floor| {
        let (entry, _) =
            verified_install(bytes, sig, key, Some(floor), &shown.id, &archive).map_err(refused)?;
        if entry != *shown {
            return Err(InstallError::registry_changed());
        }
        Installed::from_registry(&entry, &archive, extensions_dir, reserved)
    })
}

/// Has the workbench install plugins from `registry`, off the main thread,
/// each request with a client that reaches only the hosts grammar downloads
/// do ([`crate::grammar_install::grants`]).
pub(crate) fn set(registry: Registry, cx: &mut App) {
    set_with(
        registry,
        || Client::new(&crate::grammar_install::grants()),
        cx,
    );
}

/// [`set`], each request with a client `client` makes: a test's reaches a
/// loopback registry.
pub(crate) fn set_with(registry: Registry, client: fn() -> Client, cx: &mut App) {
    let registry = Arc::new(registry);
    let listing_from = registry.clone();
    let all_from = registry.clone();
    let listing = move |id: &str, cx: &mut App| {
        let (registry, id) = (listing_from.clone(), id.to_owned());
        let timers = cx.background_executor().clone();
        cx.background_spawn(async move {
            let client = client();
            let client = &client;
            listing(
                &registry,
                &id,
                |url, max_bytes| async move {
                    fe_net::grammar_fetch::fetch_bounded(client, &url, max_bytes).await
                },
                |pause| timers.timer(pause),
                SystemTime::now(),
            )
            .await
        })
    };
    let plugins = move |cx: &mut App| {
        let registry = all_from.clone();
        let timers = cx.background_executor().clone();
        cx.background_spawn(async move {
            let client = client();
            let client = &client;
            listing_all(
                &registry,
                |url, max_bytes| async move {
                    fe_net::grammar_fetch::fetch_bounded(client, &url, max_bytes).await
                },
                |pause| timers.timer(pause),
                SystemTime::now(),
            )
            .await
        })
    };
    let install =
        move |entry: &PluginEntry, extensions_dir: PathBuf, reserved: Vec<String>, cx: &mut App| {
            let (registry, entry) = (registry.clone(), entry.clone());
            cx.background_spawn(async move {
                let client = client();
                let client = &client;
                install(
                    &registry,
                    &entry,
                    &extensions_dir,
                    reserved,
                    |url, max_bytes| async move {
                        fe_net::grammar_fetch::fetch_bounded(client, &url, max_bytes).await
                    },
                )
                .await
            })
        };
    Workbench::set_plugin_registry(cx, listing, plugins, install);
}
