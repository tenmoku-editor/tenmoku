//! A release's server archive (D § 4, "Release assets", "The client
//! downloads, verifies and uploads", "Offline client"; design § 2.2, § 2.4).
//!
//! [`Download`] fetches `tenmoku-server-<version>-<asset>.tar.gz`,
//! `tenmoku-server-<version>-SHA256SUMS` and its `.sig` from the GitHub
//! release `v<version>`, each through fe-net's `fetch_bounded`, which
//! follows the release's redirect to GitHub's storage only to a host the
//! client's grants name. It checks the sums file's Ed25519 signature with
//! the update key, with the app's update check's own code
//! (`crates/fastedit/src/update_signature.rs`), then the archive's SHA-256
//! against its line. Only a verified archive is written, to
//! `<cache>/remote-server/<build>/`, where the next connect, to any host,
//! finds it with no request.
//!
//! A development build never gets here: [`ServerSource::for_build`] gives it
//! its `remote.dev_server`, or nothing.
//!
//! [`ServerSource::for_build`]: crate::ServerSource::for_build

use crate::bootstrap::{Asset, safe_name};
use crate::connect::{Cancel, ConnectError};
use crate::source::{Archive, Release};
use crate::update_signature::PublicKey;
use fe_host::{FsHost as _, LocalFs, WriteError, WriteExpect};
use fe_net::{Client, GrammarFetchError, grammar_fetch::fetch_bounded, sha256_hex};
use futures::future::{Either, select};
use kiln_command::{Capability, Grants};
use std::io;
use std::path::PathBuf;
use std::pin::pin;
use std::sync::Arc;

/// Where the releases are: `<RELEASES>/v<version>/<file>`.
pub const RELEASES: &str = "https://github.com/tenmoku-editor/tenmoku/releases/download";

/// The hosts a download may reach: the release, and the storage its assets
/// redirect to.
pub const GRANTED_HOSTS: [&str; 3] = [
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
];

/// The update key a release build embeds, as the app's update check reads
/// it: the base64 of an Ed25519 public key.
pub const PUBLIC_KEY: Option<&str> = option_env!("TENMOKU_UPDATE_PUBLIC_KEY");

/// The folder in the platform cache dir that holds the archives, one
/// folder per build.
pub const CACHE_DIR: &str = "remote-server";

/// The largest archive read: it is estimated at 10–15 MB.
const MAX_ARCHIVE_BYTES: u64 = 256 << 20;

/// The largest sums file read: three lines.
const MAX_SUMS_BYTES: u64 = 64 << 10;

/// The largest signature read: 88 bytes of base64 and a newline.
const MAX_SIG_BYTES: u64 = 4 << 10;

/// Where a download is, for the connect dialog (design § 2.2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fetching {
    /// "Downloading tenmoku-server 0.3.0 for linux-x86_64… 43%", or with no
    /// percentage while `total` is unknown. Not reported for a cached
    /// archive.
    Downloading { received: u64, total: Option<u64> },
    /// "Verifying…": the signature, then the archive's SHA-256.
    Verifying,
}

/// Why a release's archive wasn't had (design § 2.4).
#[derive(Debug, thiserror::Error)]
pub enum FetchError {
    /// Nothing was cached.
    #[error("Couldn't download tenmoku-server {version}: {error}")]
    Download {
        version: String,
        error: DownloadError,
    },
    /// What failed is for the connection log. Nothing was cached.
    #[error("The downloaded tenmoku-server failed its signature check and was deleted.")]
    Verify(VerifyError),
    /// The verified archive couldn't be written to the cache.
    #[error("Couldn't keep tenmoku-server {version} in {}: {error}", dir.display())]
    Cache {
        version: String,
        dir: PathBuf,
        error: io::Error,
    },
    /// Its [`Cancel`] was cancelled. Nothing was cached.
    #[error("Cancelled the download of tenmoku-server {version}.")]
    Cancelled { version: String },
}

/// Why a download failed before anything could be verified.
#[derive(Debug, thiserror::Error)]
pub enum DownloadError {
    /// A file's request failed: no network, a refused redirect, a 404.
    #[error(transparent)]
    Fetch(GrammarFetchError),
    /// This build embeds no update key, so nothing it downloads can be
    /// trusted.
    #[error("this build has no update key to check it with")]
    NoKey,
    /// The embedded key isn't one.
    #[error("this build's update key can't be used: {0}")]
    BadKey(String),
    /// The signed sums file has no line for the archive.
    #[error("the release's SHA256SUMS doesn't list {0}")]
    NotListed(String),
    /// The build can't name a folder.
    #[error("{0:?} can't name a cache folder")]
    BadBuild(String),
}

/// What failed verification.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum VerifyError {
    /// The sums file's signature, with the update check's reason.
    #[error("the SHA256SUMS signature: {0}")]
    Signature(String),
    /// The archive isn't what the sums file says.
    #[error("{file} has SHA-256 {actual}, not the signed {expected}")]
    Sha256 {
        file: String,
        expected: String,
        actual: String,
    },
}

impl FetchError {
    /// The fetch error a connect failed with, when its [`Release`] was a
    /// [`Download::release`]: the dialog shows its message, not the
    /// archive's wrapping.
    pub fn of(error: &ConnectError) -> Option<&FetchError> {
        match error {
            ConnectError::Archive { error, .. } => error.get_ref()?.downcast_ref(),
            _ => None,
        }
    }
}

/// Downloads, verifies and caches one build's release archives.
#[derive(Clone)]
pub struct Download {
    /// [`Download::client`]'s, or a test's.
    pub client: Client,
    /// [`RELEASES`], or a test's server.
    pub releases: String,
    /// The handshake's build, `<version>+<commit>`: the release is
    /// `v<version>`, and the cache folder is the build.
    pub build: String,
    /// The platform cache dir (kiln-core's `AppPaths::cache_dir`); the
    /// archives go in [`CACHE_DIR`]`/<build>/` in it.
    pub cache: PathBuf,
    /// [`PUBLIC_KEY`], or a test's.
    pub public_key: Option<String>,
}

impl Download {
    /// The release download for `build`, caching in `cache`.
    pub fn new(build: &str, cache: PathBuf) -> Download {
        Download {
            client: Download::client(),
            releases: RELEASES.to_owned(),
            build: build.to_owned(),
            cache,
            public_key: PUBLIC_KEY.map(str::to_owned),
        }
    }

    /// A client that reaches [`GRANTED_HOSTS`] only.
    pub fn client() -> Client {
        let grants: Grants = GRANTED_HOSTS
            .iter()
            .flat_map(|host| Capability::parse(&format!("net:{host}")).ok())
            .collect();
        Client::new(&grants)
    }

    /// The release's version: the build before its `+`.
    pub fn version(&self) -> &str {
        self.build.split('+').next().unwrap_or(&self.build)
    }

    /// `tenmoku-server-<version>-<asset>.tar.gz`.
    pub fn archive_name(&self, asset: Asset) -> String {
        format!("tenmoku-server-{}-{asset}.tar.gz", self.version())
    }

    /// `tenmoku-server-<version>-SHA256SUMS`.
    pub fn sums_name(&self) -> String {
        format!("tenmoku-server-{}-SHA256SUMS", self.version())
    }

    /// `<releases>/v<version>/<file>`.
    pub fn url(&self, file: &str) -> String {
        format!(
            "{}/v{}/{file}",
            self.releases.trim_end_matches('/'),
            self.version()
        )
    }

    /// Where `asset`'s archive is cached.
    pub fn cached(&self, asset: Asset) -> PathBuf {
        self.cache
            .join(CACHE_DIR)
            .join(&self.build)
            .join(self.archive_name(asset))
    }

    /// `asset`'s archive: the cached one, with no request, or else
    /// downloaded, verified and cached, with progress to `on_fetching`.
    /// Blocks until it's had or failed.
    pub fn archive(
        &self,
        asset: Asset,
        on_fetching: &dyn Fn(&Fetching),
    ) -> Result<PathBuf, FetchError> {
        self.archive_until(asset, &Cancel::new(), on_fetching)
    }

    /// [`Download::archive`], until `cancel` is cancelled: then the request
    /// in progress is dropped, closing its connection, and it fails with
    /// [`FetchError::Cancelled`], having cached nothing.
    pub fn archive_until(
        &self,
        asset: Asset,
        cancel: &Cancel,
        on_fetching: &dyn Fn(&Fetching),
    ) -> Result<PathBuf, FetchError> {
        let failed = |error| FetchError::Download {
            version: self.version().to_owned(),
            error,
        };
        if !safe_name(&self.build) {
            return Err(failed(DownloadError::BadBuild(self.build.clone())));
        }
        let cached = self.cached(asset);
        if cached.is_file() {
            return Ok(cached);
        }
        let key = match &self.public_key {
            None => return Err(failed(DownloadError::NoKey)),
            Some(key) => PublicKey::from_base64(key)
                .map_err(|error| failed(DownloadError::BadKey(error.to_string())))?,
        };

        let name = self.archive_name(asset);
        let sums_name = self.sums_name();
        let cancelled = || FetchError::Cancelled {
            version: self.version().to_owned(),
        };
        let get = |file: &str, max_bytes| {
            let url = self.url(file);
            let fetch = pin!(fetch_bounded(&self.client, &url, max_bytes));
            match futures::executor::block_on(select(fetch, pin!(cancel.cancelled()))) {
                Either::Left((fetched, _)) => {
                    fetched.map_err(|error| failed(DownloadError::Fetch(error)))
                }
                Either::Right(_) => Err(cancelled()),
            }
        };
        on_fetching(&Fetching::Downloading {
            received: 0,
            total: None,
        });
        let sums = get(&sums_name, MAX_SUMS_BYTES)?;
        let sig = get(&format!("{sums_name}.sig"), MAX_SIG_BYTES)?;
        // fetch_bounded hands over the whole body, so the percentage comes
        // only at the end.
        let bytes = get(&name, MAX_ARCHIVE_BYTES)?;
        let total = bytes.len() as u64;
        on_fetching(&Fetching::Downloading {
            received: total,
            total: Some(total),
        });

        on_fetching(&Fetching::Verifying);
        key.verify(&sums, &String::from_utf8_lossy(&sig))
            .map_err(|error| FetchError::Verify(VerifyError::Signature(error.to_string())))?;
        let expected = sum_for(&String::from_utf8_lossy(&sums), &name)
            .ok_or_else(|| failed(DownloadError::NotListed(name.clone())))?;
        let actual = sha256_hex(&bytes);
        if actual != expected {
            return Err(FetchError::Verify(VerifyError::Sha256 {
                file: name,
                expected,
                actual,
            }));
        }

        if cancel.is_cancelled() {
            return Err(cancelled());
        }
        // Never a partial archive at the name: LocalFs writes a new file
        // beside it, created exclusively, and renames it over.
        let dir = cached.parent().unwrap_or(&cached);
        std::fs::create_dir_all(dir)
            .and_then(
                |()| match LocalFs.write_atomic(&cached, &bytes, WriteExpect::Overwrite) {
                    Ok(_) => Ok(()),
                    Err(WriteError::Io(error)) => Err(error),
                    Err(conflict) => Err(io::Error::other(conflict)),
                },
            )
            .map_err(|error| FetchError::Cache {
                version: self.version().to_owned(),
                dir: dir.to_owned(),
                error,
            })?;
        Ok(cached)
    }

    /// A [`ServerSource::Release`] of these archives, with each download's
    /// progress to `on_fetching`. A failure is an `io::Error` holding the
    /// [`FetchError`], which [`FetchError::of`] finds in the connect's.
    ///
    /// [`ServerSource::Release`]: crate::ServerSource::Release
    pub fn release(
        self,
        on_fetching: impl Fn(Asset, &Fetching) + Send + Sync + 'static,
    ) -> Release {
        self.release_until(Cancel::new(), on_fetching)
    }

    /// [`Download::release`], each download stopping once `cancel` is
    /// cancelled: the connect's own, so the connect's cancel stops it.
    pub fn release_until(
        self,
        cancel: Cancel,
        on_fetching: impl Fn(Asset, &Fetching) + Send + Sync + 'static,
    ) -> Release {
        Arc::new(move |asset| {
            self.archive_until(asset, &cancel, &|fetching| on_fetching(asset, fetching))
                .map(Archive::Path)
                .map_err(io::Error::other)
        })
    }
}

/// The SHA-256 a `sha256sum` listing gives `file`: a line of its hex, a
/// space, then the name after a space (text mode) or `*` (binary mode).
fn sum_for(sums: &str, file: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let (hash, name) = line.split_once(' ')?;
        let name = name.strip_prefix([' ', '*'])?;
        let valid = hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit());
        (valid && name == file).then(|| hash.to_ascii_lowercase())
    })
}

#[cfg(test)]
mod tests {
    use super::sum_for;

    const HASH: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    #[test]
    fn sums_lines_in_either_mode_name_their_file_exactly() {
        let sums = format!("{HASH}  a.tar.gz\n{} *b.tar.gz\n", HASH.to_uppercase());
        assert_eq!(sum_for(&sums, "a.tar.gz").as_deref(), Some(HASH));
        assert_eq!(sum_for(&sums, "b.tar.gz").as_deref(), Some(HASH));
        assert_eq!(sum_for(&sums, "a.tar"), None);
        assert_eq!(sum_for(&format!("{HASH} a.tar.gz"), "a.tar.gz"), None);
        assert_eq!(sum_for(&format!("{HASH}  *a.tar.gz"), "a.tar.gz"), None);
        assert_eq!(sum_for("abc  a.tar.gz", "a.tar.gz"), None);
    }
}
