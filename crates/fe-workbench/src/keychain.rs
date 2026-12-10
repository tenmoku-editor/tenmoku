//! The platform keychain as the workbench's secrets use it: one store for
//! the app, opened on its first use (opening it connects to the Secret
//! Service on Linux, which is the background executor's to do), with every
//! entry under the app id's service (kiln-core's `secrets` naming rule).
//!
//! The chat's API key (`chat_panel.rs`) and the GitHub token
//! (`github_auth.rs`) are kept here.

use std::sync::{Arc, OnceLock};

use kiln::core::secrets::{KeychainStore, Secret, SecretError, SecretStore};

/// The keychain service every secret of the app's is under: the bare app
/// id.
pub(crate) fn service() -> String {
    fe_config::paths::app_id().reverse_dns
}

/// The platform keychain, opened on its first read.
pub(crate) fn keychain() -> Arc<dyn SecretStore> {
    static KEYCHAIN: OnceLock<Arc<Keychain<KeychainStore>>> = OnceLock::new();
    KEYCHAIN
        .get_or_init(|| Arc::new(Keychain::new(KeychainStore::new)))
        .clone()
}

/// A store opened by `open` on its first use. One that fails to open is
/// opened again on the next use, as the Secret Service may be back.
pub(crate) struct Keychain<S> {
    store: OnceLock<S>,
    open: fn() -> Result<S, SecretError>,
}

impl<S> Keychain<S> {
    pub(crate) fn new(open: fn() -> Result<S, SecretError>) -> Self {
        Self {
            store: OnceLock::new(),
            open,
        }
    }

    fn store(&self) -> Result<&S, SecretError> {
        if let Some(store) = self.store.get() {
            return Ok(store);
        }
        let store = (self.open)()?;
        // Another thread may have opened it meanwhile: either will do.
        Ok(self.store.get_or_init(|| store))
    }
}

impl<S: SecretStore> SecretStore for Keychain<S> {
    fn get(&self, service: &str, account: &str) -> Result<Option<Secret>, SecretError> {
        self.store()?.get(service, account)
    }

    fn set(&self, service: &str, account: &str, secret: &str) -> Result<(), SecretError> {
        self.store()?.set(service, account, secret)
    }

    fn delete(&self, service: &str, account: &str) -> Result<(), SecretError> {
        self.store()?.delete(service, account)
    }
}
