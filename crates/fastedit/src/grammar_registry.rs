//! The signed grammar index (`docs/release/grammar-registry.md`): fetched,
//! verified and cached, so the app knows which languages it can install, what
//! they hash to and whether it can load them. The decision record is
//! `docs/decisions/xdwbnpg9a4-grammar-registry-client.md`.
//!
//! - [`verify_index`] checks the signature with the update feed's Ed25519
//!   code ([`crate::update_signature`], the file `fe-registry` includes)
//!   before anything parses the bytes, then parses with
//!   [`fe_registry::grammars::Index::parse`], which refuses another schema.
//! - [`Cache`] keeps the last good index and its signature under the state
//!   directory, and checks them again on every load.
//! - [`refresh`] fetches the signature and the index, retries once when they
//!   don't match (the publisher uploads them one after the other), refuses an
//!   index older than the cached one, and otherwise keeps the cache.
//! - [`start`] runs it in the background at launch, as [`Policy`] decides, and
//!   again when a file opens that nothing knows and the cache is an hour old
//!   ([`Recheck`]).
//! - [`Catalog`] drops what this engine can't load ([`EngineSupport`]), and
//!   finds a language for a file that nothing installed claims
//!   ([`Catalog::language_for`]).
//!
//! The grammar prompt offers and installs from the catalog
//! (`crate::grammar_install::offers`); [`start`] hands it every catalog it has.

use std::{
    cell::Cell,
    fs, io,
    ops::RangeInclusive,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};

use fe_net::{Client, GrammarFetchError};
use fe_registry::grammars::{self, Engine, Index, Language, Registry};
use gpui::{App, BackgroundExecutor};
use kiln::core::ApiVersion;

use crate::update_signature::{PublicKey, SignatureError};

/// `extensions/grammars/registry.toml`, compiled in: where the index is and
/// the key that signs it.
const REGISTRY_TOML: &str = include_str!("../../../extensions/grammars/registry.toml");

/// The most bytes of `index.json.sig` read: the base64 of 64 bytes is 88.
pub(crate) const MAX_SIG_BYTES: u64 = 4 * 1024;

/// The most bytes of `index.json` read.
pub(crate) const MAX_INDEX_BYTES: u64 = 4 * 1024 * 1024;

/// How long [`refresh`] waits before its one retry after a signature that
/// doesn't match: the publisher uploads the signature, then the index.
pub(crate) const RETRY_PAUSE: Duration = Duration::from_secs(5);

/// How old the cache may be before a launch refreshes it.
pub(crate) const MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);

/// How old the cache may be before a file nothing knows refreshes it, and how
/// long after a refresh that failed the next such file tries again.
pub(crate) const RECHECK_AGE: Duration = Duration::from_secs(60 * 60);

/// The cache's directory under the state directory.
const CACHE_DIR: &str = "registry";

/// The signature's file, beside [`grammars::INDEX_FILE`].
const SIG_FILE: &str = "index.json.sig";

/// Held while a launch commits a pair, so two launches refreshing at once
/// can't interleave their writes or roll each other back.
const LOCK_FILE: &str = "index.json.lock";

/// How long a read of the cache waits for a commit to let go of the lock.
const READ_LOCK_WAIT: Duration = Duration::from_secs(2);

/// The last good pair, kept beside the cache while a commit replaces it.
const KEPT_INDEX_FILE: &str = "index.json.kept";
const KEPT_SIG_FILE: &str = "index.json.sig.kept";

/// The highest serial a commit has written, beside the cache's directory
/// (`<state dir>/registry.serial`) rather than in it, so that a pair put back
/// on disk from an older signed index is still a rollback to a plugin
/// install ([`Cache::persisted_serial`]).
const SERIAL_EXTENSION: &str = "serial";

pub(crate) const LOG: &str = "fastedit::grammar_registry";

/// What the app compiled in from `registry.toml`.
#[derive(Debug)]
pub(crate) struct Baked {
    pub(crate) index_url: String,
    pub(crate) url_template: String,
    pub(crate) public_key: PublicKey,
    /// The key as `registry.toml` has it, base64, for
    /// [`fe_registry::plugins::verified_install`].
    pub(crate) public_key_base64: String,
}

/// [`REGISTRY_TOML`], parsed, with its key decoded.
pub(crate) fn baked() -> Result<Baked, String> {
    let path = Path::new("extensions/grammars/registry.toml");
    let registry = Registry::parse(path, REGISTRY_TOML).map_err(|error| error.to_string())?;
    let key = registry
        .public_key
        .ok_or_else(|| "registry.toml has no public_key".to_owned())?;
    let public_key = PublicKey::from_base64(&key).map_err(|error| error.to_string())?;
    Ok(Baked {
        index_url: registry.index_url,
        url_template: registry.url_template,
        public_key,
        public_key_base64: key,
    })
}

/// `<index_url>.sig`.
pub(crate) fn sig_url(index_url: &str) -> String {
    format!("{index_url}.sig")
}

/// Why an index wasn't taken.
#[derive(Debug, thiserror::Error)]
pub(crate) enum IndexError {
    /// The signature doesn't verify, or isn't a signature.
    #[error("the index's signature: {0}")]
    Signature(SignatureError),
    /// The signature verifies but the index isn't one this reads: another
    /// schema, or an entry that doesn't hold together.
    #[error("the index: {0}")]
    Invalid(String),
    /// A signed index older than the cached one: a replay.
    #[error("the index's serial {found} is lower than the cached {cached}")]
    Rollback { found: u64, cached: u64 },
    /// It couldn't be fetched.
    #[error("fetching {url}: {error}")]
    Fetch {
        url: String,
        error: GrammarFetchError,
    },
    /// The cache couldn't be written.
    #[error("writing the cache: {0}")]
    Io(#[from] io::Error),
}

impl IndexError {
    /// Whether the publisher may be partway through an upload: a signature
    /// that doesn't match the index, or a file briefly missing while it's
    /// replaced. Worth one retry.
    fn may_be_mid_publish(&self) -> bool {
        match self {
            IndexError::Signature(_) => true,
            IndexError::Fetch { error, .. } => matches!(error, GrammarFetchError::Status(_)),
            _ => false,
        }
    }
}

/// `bytes`, an `index.json`, once `sig_text`, its `index.json.sig`, verifies
/// against `key` over exactly those bytes; only then is it parsed, and an
/// unknown schema refused.
pub(crate) fn verify_index(
    bytes: &[u8],
    sig_text: &str,
    key: &PublicKey,
) -> Result<Index, IndexError> {
    key.verify(bytes, sig_text).map_err(IndexError::Signature)?;
    let text =
        std::str::from_utf8(bytes).map_err(|_| IndexError::Invalid("it isn't UTF-8".to_owned()))?;
    Index::parse(text).map_err(|error| IndexError::Invalid(error.to_string()))
}

/// The floor's two copies: the serial file beside the cache's directory
/// ([`Cache::persisted_serial`]) and the text of the commit's lock file in
/// it, the one place in the directory a floor can be kept. A cache from
/// before the floor was kept has neither.
///
/// Known limit (T729 C1, outside the threat model): the floor defends
/// against a remote or network rollback, an older signed index served or
/// fetched. Someone who can write the state directory can remove both
/// copies (or restore an older `registry/` with an empty lock file) and put
/// back or let in an older, genuinely signed index, which then reads as a
/// cache from before the floor and sets it lower. Such a writer can already
/// replace the app's own state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct KeptCopies {
    file: Option<u64>,
    lock: Option<u64>,
}

impl KeptCopies {
    /// The floor they keep: the higher, while the serial file is there; none
    /// with neither; and with only the lock file's, an error: the serial
    /// file was removed, and the cache may have been put back older with it.
    fn floor(self) -> io::Result<Option<u64>> {
        match (self.file, self.lock) {
            (Some(file), lock) => Ok(Some(file.max(lock.unwrap_or(0)))),
            (None, Some(_)) => Err(io::ErrorKind::NotFound.into()),
            (None, None) => Ok(None),
        }
    }

    /// Whether both copies are `floor`.
    fn both(self, floor: u64) -> bool {
        self.file == Some(floor) && self.lock == Some(floor)
    }
}

/// The last good index and its signature: `<state dir>/registry/index.json`
/// and `index.json.sig`.
#[derive(Clone, Debug)]
pub(crate) struct Cache {
    dir: PathBuf,
}

impl Cache {
    /// The cache under `state_dir`.
    pub(crate) fn new(state_dir: &Path) -> Cache {
        Cache {
            dir: state_dir.join(CACHE_DIR),
        }
    }

    /// The cache under [`fe_config::paths::state_dir`], if there is one.
    pub(crate) fn in_state_dir() -> Option<Cache> {
        fe_config::paths::state_dir().map(|dir| Cache::new(&dir))
    }

    pub(crate) fn index_path(&self) -> PathBuf {
        self.dir.join(grammars::INDEX_FILE)
    }

    pub(crate) fn sig_path(&self) -> PathBuf {
        self.dir.join(SIG_FILE)
    }

    fn kept_index_path(&self) -> PathBuf {
        self.dir.join(KEPT_INDEX_FILE)
    }

    fn kept_sig_path(&self) -> PathBuf {
        self.dir.join(KEPT_SIG_FILE)
    }

    pub(crate) fn serial_path(&self) -> PathBuf {
        self.dir.with_extension(SERIAL_EXTENSION)
    }

    /// The highest serial a commit has kept: none if there's no file yet.
    /// One that can't be read, or isn't a number, is an error, and fails
    /// what reads it closed: a commit, a plugin install.
    ///
    /// Only a plugin install is held to it as a floor
    /// ([`crate::plugin_registry_install`]). The grammar cache isn't: a
    /// cached pair that doesn't verify is no cache, and any verified index
    /// may replace it, as before.
    pub(crate) fn persisted_serial(&self) -> io::Result<Option<u64>> {
        match fs::read_to_string(self.serial_path()) {
            Ok(text) => (text.trim().parse())
                .map(Some)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// The floor a plugin install is held to, from its two copies
    /// ([`KeptCopies`]): the serial file and the text of the commit's lock
    /// file, which only a cache whose floor was kept has. A cache from before
    /// the floor was kept has neither, and its verified index's serial is
    /// kept as the floor from now on. None only then with no verified cache.
    /// A copy that can't be read, a serial file gone while the lock file says
    /// it was kept, or a floor that can't be kept is an error, never passed
    /// over. Read and kept under the commit's lock, so a commit can't land
    /// between reading the cache and keeping its serial.
    pub(crate) fn floor(&self, key: &PublicKey) -> io::Result<Option<u64>> {
        if !self.dir.is_dir() {
            return self.persisted_serial();
        }
        let mut lock = self.lock_file()?;
        lock.lock()?;
        let copies = self.copies(&mut lock)?;
        let floor = match copies.floor()? {
            Some(floor) => Some(floor),
            None => self.cached_serial(key),
        };
        if let Some(floor) = floor
            && !copies.both(floor)
        {
            self.keep_floor(&mut lock, floor)?;
        }
        Ok(floor)
    }

    /// Calls `check` with the verified cached pair (the index, its bytes and
    /// its signature's: the main pair, else the kept one) and the kept floor
    /// ([`KeptCopies::floor`]), under a shared hold of the commit's lock
    /// that waits as long as a commit holds it: no commit lands until
    /// `check` returns, so what it checks stays the cache while it acts on
    /// it. An error taking the lock or reading the floor is returned.
    pub(crate) fn with_signed<T>(
        &self,
        key: &PublicKey,
        check: impl FnOnce(Option<(Index, Vec<u8>, Vec<u8>)>, Option<u64>) -> T,
    ) -> io::Result<T> {
        let (_held, floor) = match self.dir.is_dir() {
            true => {
                let mut lock = self.lock_file()?;
                lock.lock_shared()?;
                let floor = self.copies(&mut lock)?.floor()?;
                (Some(lock), floor)
            }
            false => (None, self.persisted_serial()?),
        };
        let pair = verified(&self.index_path(), &self.sig_path(), key)
            .or_else(|| verified(&self.kept_index_path(), &self.kept_sig_path(), key));
        Ok(check(pair, floor))
    }

    /// The floor's two copies, read through `lock`, the commit's lock file,
    /// held.
    fn copies(&self, lock: &mut fs::File) -> io::Result<KeptCopies> {
        let file = self.persisted_serial()?;
        let mut text = String::new();
        io::Seek::seek(lock, io::SeekFrom::Start(0))?;
        io::Read::read_to_string(lock, &mut text)?;
        let lock = match text.trim() {
            "" => None,
            text => Some(
                (text.parse())
                    .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?,
            ),
        };
        Ok(KeptCopies { file, lock })
    }

    /// Keeps `floor` in both copies, the serial file first: a failure
    /// between them leaves the serial file ahead, which [`KeptCopies::floor`]
    /// takes. `lock` is the commit's lock file, held exclusively.
    fn keep_floor(&self, lock: &mut fs::File, floor: u64) -> io::Result<()> {
        let text = format!("{floor}\n");
        self.write(&self.serial_path(), text.as_bytes())?;
        lock.set_len(0)?;
        io::Seek::seek(lock, io::SeekFrom::Start(0))?;
        io::Write::write_all(lock, text.as_bytes())?;
        lock.sync_all()
    }

    /// The verified cached index's serial: the main pair's, else the kept
    /// one's. Read under the commit's lock.
    fn cached_serial(&self, key: &PublicKey) -> Option<u64> {
        verified(&self.index_path(), &self.sig_path(), key)
            .or_else(|| verified(&self.kept_index_path(), &self.kept_sig_path(), key))
            .map(|(index, ..)| index.serial)
    }

    /// The commit's lock file, opened. Its text is the floor's second copy
    /// ([`KeptCopies`]).
    fn lock_file(&self) -> io::Result<fs::File> {
        fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(self.dir.join(LOCK_FILE))
    }

    /// The cached index, verified against `key` again: one that's missing,
    /// or that was changed on disk, is none. After a commit interrupted
    /// between its two renames, it's the last good pair the commit kept.
    ///
    /// It reads under a shared hold of the commit's lock ([`Cache::reading`]),
    /// so no commit completes between reading the index and its signature, or
    /// between the main pair and the kept one.
    pub(crate) fn load(&self, key: &PublicKey) -> Option<Index> {
        self.load_with(key, || {})
    }

    /// [`Cache::load`], calling `between` between reading the main pair's
    /// index and its signature.
    pub(crate) fn load_with(&self, key: &PublicKey, between: impl FnOnce()) -> Option<Index> {
        let _reading = self.reading();
        verified_with(&self.index_path(), &self.sig_path(), key, between)
            .or_else(|| verified(&self.kept_index_path(), &self.kept_sig_path(), key))
            .map(|(index, ..)| index)
    }

    /// How long ago the cached index was written, if the cache holds a pair
    /// that verifies: none if it's missing, unreadable or doesn't verify, or
    /// if only a kept pair does, so that any of those is due a refresh. A
    /// modification time in the future counts as just written. Read as
    /// [`Cache::load`] reads, so that the age is the verified index's.
    pub(crate) fn usable_age(&self, key: &PublicKey, now: SystemTime) -> Option<Duration> {
        let _reading = self.reading();
        verified(&self.index_path(), &self.sig_path(), key)?;
        let modified = fs::metadata(self.index_path()).ok()?.modified().ok()?;
        Some(now.duration_since(modified).unwrap_or_default())
    }

    /// A shared hold of the lock a commit holds exclusively, released when
    /// it's dropped. A commit holds it for milliseconds; one held past
    /// [`READ_LOCK_WAIT`] is a launch stuck mid-commit, and the read goes
    /// ahead without it, as it would if the lock can't be had at all, logged:
    /// a pair it catches half replaced only fails to verify, and the kept
    /// pair is still there while that commit hasn't finished. None, too, with
    /// no cache directory, which has nothing to read.
    fn reading(&self) -> Option<fs::File> {
        if !self.dir.is_dir() {
            return None;
        }
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.dir.join(LOCK_FILE));
        let lock = match lock {
            Ok(lock) => lock,
            Err(error) => {
                log::warn!(target: LOG, "reading the cache unlocked: {error}");
                return None;
            }
        };
        let deadline = std::time::Instant::now() + READ_LOCK_WAIT;
        loop {
            match lock.try_lock_shared() {
                Ok(()) => return Some(lock),
                Err(fs::TryLockError::WouldBlock) if std::time::Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(error) => {
                    log::warn!(target: LOG, "reading the cache unlocked: {error}");
                    return None;
                }
            }
        }
    }

    /// Writes `index` and `sig`, an index with `serial` verified against
    /// `key`, as the cached pair, unless the cached index's serial is higher:
    /// see [`Cache::commit_with`].
    pub(crate) fn commit(
        &self,
        key: &PublicKey,
        serial: u64,
        index: &[u8],
        sig: &[u8],
    ) -> Result<(), IndexError> {
        self.commit_with(key, serial, index, sig, || Ok(()))
    }

    /// [`Cache::commit`], calling `between` between its two renames.
    ///
    /// Under the cache's lock, it reads the cached serial again (another
    /// launch may have committed since this one fetched) and refuses a lower
    /// one. It keeps the highest serial yet, the new one included
    /// ([`Cache::floor`]), before anything else: a kept serial that can't be
    /// read or written, or a serial file gone while the lock file says it was
    /// kept, fails the commit with the cache as it was, and one kept ahead of a commit that then fails holds plugin
    /// installs to it until a commit lands. It then copies the cached pair
    /// aside, writes the new pair to temporary files and renames them into
    /// place, the signature first, then removes the copy. A reader between
    /// the renames, or after a failure or a crash there, sees a pair that
    /// doesn't verify and takes the kept one.
    pub(crate) fn commit_with(
        &self,
        key: &PublicKey,
        serial: u64,
        index: &[u8],
        sig: &[u8],
        between: impl FnOnce() -> io::Result<()>,
    ) -> Result<(), IndexError> {
        fs::create_dir_all(&self.dir)?;
        let mut lock = self.lock_file()?;
        // Released when `lock` is dropped.
        lock.lock()?;
        let current = verified(&self.index_path(), &self.sig_path(), key);
        let cached = match &current {
            Some((index, ..)) => Some(index.serial),
            None => verified(&self.kept_index_path(), &self.kept_sig_path(), key)
                .map(|(index, ..)| index.serial),
        };
        if let Some(cached) = cached
            && serial < cached
        {
            return Err(IndexError::Rollback {
                found: serial,
                cached,
            });
        }
        // A floor gone missing fails the commit, as an older index would
        // otherwise set it lower.
        let copies = self.copies(&mut lock)?;
        let highest = (copies.floor()?).max(cached).unwrap_or(0).max(serial);
        if !copies.both(highest) {
            self.keep_floor(&mut lock, highest)?;
        }
        if let Some((_, current_index, current_sig)) = &current {
            self.write(&self.kept_sig_path(), current_sig)?;
            self.write(&self.kept_index_path(), current_index)?;
        }
        let (index_file, sig_file) = (self.temporary(index)?, self.temporary(sig)?);
        sig_file
            .persist(self.sig_path())
            .map_err(|error| error.error)?;
        between()?;
        index_file
            .persist(self.index_path())
            .map_err(|error| error.error)?;
        for kept in [self.kept_index_path(), self.kept_sig_path()] {
            if let Err(error) = fs::remove_file(&kept)
                && error.kind() != io::ErrorKind::NotFound
            {
                log::warn!(target: LOG, "removing {}: {error}", kept.display());
            }
        }
        Ok(())
    }

    /// `contents` in a new temporary file in the cache, on disk.
    fn temporary(&self, contents: &[u8]) -> io::Result<tempfile::NamedTempFile> {
        let mut file = tempfile::NamedTempFile::new_in(&self.dir)?;
        io::Write::write_all(&mut file, contents)?;
        file.as_file().sync_all()?;
        Ok(file)
    }

    /// Replaces `path` with `contents` through a temporary file.
    fn write(&self, path: &Path, contents: &[u8]) -> io::Result<()> {
        self.temporary(contents)?
            .persist(path)
            .map(drop)
            .map_err(|error| error.error)
    }
}

/// The index at `index_path`, its bytes and those of its signature at
/// `sig_path`, if both read and verify against `key`. Only a pair that's
/// there but doesn't verify is logged.
fn verified(
    index_path: &Path,
    sig_path: &Path,
    key: &PublicKey,
) -> Option<(Index, Vec<u8>, Vec<u8>)> {
    verified_with(index_path, sig_path, key, || {})
}

/// [`verified`], calling `between` between reading the index and the
/// signature.
fn verified_with(
    index_path: &Path,
    sig_path: &Path,
    key: &PublicKey,
    between: impl FnOnce(),
) -> Option<(Index, Vec<u8>, Vec<u8>)> {
    let bytes = fs::read(index_path).ok()?;
    between();
    let sig = fs::read(sig_path).ok()?;
    match verify_index(&bytes, &String::from_utf8_lossy(&sig), key) {
        Ok(index) => Some((index, bytes, sig)),
        Err(error) => {
            log::warn!(target: LOG, "ignoring the cached {}: {error}", index_path.display());
            None
        }
    }
}

/// Fetches `index_url`'s signature, then the index, with `fetch` (a URL and
/// the most bytes to read), verifies them against `key` and, unless the
/// index's serial is lower than the cached one's when it commits, writes
/// them to `cache` ([`Cache::commit`]) and returns the index.
///
/// A signature that doesn't match, or a file missing, may be the publisher
/// partway through: after `pause` of [`RETRY_PAUSE`], it tries once more.
/// Any failure leaves the cache as it was.
pub(crate) async fn refresh<Fetch, Fetching, Pause, Pausing>(
    cache: &Cache,
    index_url: &str,
    key: &PublicKey,
    fetch: Fetch,
    pause: Pause,
) -> Result<Index, IndexError>
where
    Fetch: Fn(String, u64) -> Fetching,
    Fetching: Future<Output = Result<Vec<u8>, GrammarFetchError>>,
    Pause: FnOnce(Duration) -> Pausing,
    Pausing: Future<Output = ()>,
{
    let (index, bytes, sig) = match fetch_verified(index_url, key, &fetch).await {
        Err(error) if error.may_be_mid_publish() => {
            log::info!(target: LOG, "{error}; trying once more in {RETRY_PAUSE:?}");
            pause(RETRY_PAUSE).await;
            fetch_verified(index_url, key, &fetch).await?
        }
        fetched => fetched?,
    };
    cache.commit(key, index.serial, &bytes, &sig)?;
    Ok(index)
}

/// One try of [`refresh`]: the index, its bytes and its signature's.
async fn fetch_verified<Fetch, Fetching>(
    index_url: &str,
    key: &PublicKey,
    fetch: &Fetch,
) -> Result<(Index, Vec<u8>, Vec<u8>), IndexError>
where
    Fetch: Fn(String, u64) -> Fetching,
    Fetching: Future<Output = Result<Vec<u8>, GrammarFetchError>>,
{
    let get = async |url: String, max_bytes| {
        fetch(url.clone(), max_bytes)
            .await
            .map_err(|error| IndexError::Fetch { url, error })
    };
    let sig = get(sig_url(index_url), MAX_SIG_BYTES).await?;
    let bytes = get(index_url.to_owned(), MAX_INDEX_BYTES).await?;
    let index = verify_index(&bytes, &String::from_utf8_lossy(&sig), key)?;
    Ok((index, bytes, sig))
}

/// Whether this launch refreshes the index, as [`sparkle::Policy`] decides
/// whether Sparkle runs.
///
/// [`sparkle::Policy`]: crate::sparkle::Policy
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Policy {
    /// Nothing is fetched until the user asks to install a language.
    Off,
    /// A stale cache is refreshed in the background.
    Refresh,
}

impl Policy {
    /// Off for a `--perf` or `--wait` launch and under test, and with
    /// `update.automatic_checks` off: like the update check, it's the app
    /// reaching GitHub on its own.
    pub(crate) fn decide(
        perf: bool,
        wait_launch: bool,
        under_test: bool,
        automatic_checks: bool,
    ) -> Policy {
        if perf || wait_launch || under_test || !automatic_checks {
            Policy::Off
        } else {
            Policy::Refresh
        }
    }

    /// Whether a cache of `age` (none: missing) is due a refresh.
    pub(crate) fn due(self, age: Option<Duration>) -> bool {
        self == Policy::Refresh && age.is_none_or(|age| age >= MAX_AGE)
    }
}

/// How the index's two files are fetched: a URL and the most bytes to read.
pub(crate) type FetchIndex =
    Arc<dyn Fn(String, u64) -> crate::grammar_install::FileDownload + Send + Sync>;

/// The index's cache, and where it's refreshed from.
#[derive(Clone)]
pub(crate) struct Source {
    pub(crate) cache: Cache,
    pub(crate) index_url: String,
    pub(crate) public_key: PublicKey,
    pub(crate) fetch: FetchIndex,
}

impl Source {
    /// [`refresh`], its pause on `executor`'s clock.
    async fn refresh(&self, executor: &BackgroundExecutor) -> Result<Index, IndexError> {
        refresh(
            &self.cache,
            &self.index_url,
            &self.public_key,
            |url, max_bytes| (self.fetch)(url, max_bytes),
            |pause| executor.timer(pause),
        )
        .await
    }
}

/// What's handed each catalog, on the main thread.
type Publish = Rc<dyn Fn(Option<Catalog>, Policy, &mut App)>;

/// Refreshes the index while the app runs, for a file nothing knows
/// ([`fe_workbench::set_unknown_file`]): its language may have been released
/// since the cache was written, which a launch leaves alone for [`MAX_AGE`].
///
/// At most one refresh runs at a time, the launch's included. One is due once
/// the cache is [`RECHECK_AGE`] old, which every process sharing it goes by,
/// and that long after one that failed, which leaves the cache's age alone.
/// Only a catalog with a higher serial than the last is published, so files
/// that are still unknown aren't looked at again for nothing.
pub(crate) struct Recheck {
    source: Source,
    publish: Publish,
    /// Whether a refresh, or a look at whether one's due, is under way.
    busy: Cell<bool>,
    /// When the last refresh failed, if it did.
    failed: Cell<Option<Instant>>,
    /// The serial of the catalog last published.
    serial: Cell<Option<u64>>,
}

impl Recheck {
    pub(crate) fn new(
        source: Source,
        publish: impl Fn(Option<Catalog>, Policy, &mut App) + 'static,
    ) -> Rc<Recheck> {
        Rc::new(Recheck {
            source,
            publish: Rc::new(publish),
            busy: Cell::new(false),
            failed: Cell::new(None),
            serial: Cell::new(None),
        })
    }

    /// Publishes `index`'s catalog, for what this app can load.
    fn publish(&self, index: Option<Index>, policy: Policy, cx: &mut App) {
        self.serial.set(index.as_ref().map(|index| index.serial));
        let catalog = index.map(|index| Catalog::new(index, &EngineSupport::running()));
        (self.publish)(catalog, policy, cx);
    }

    /// Notes how a refresh went: the index it fetched, if it did.
    fn refreshed(&self, fetched: Result<Index, IndexError>, now: Instant) -> Option<Index> {
        match fetched {
            Ok(index) => {
                self.failed.set(None);
                log::info!(
                    target: LOG,
                    "grammar index {} cached: {} languages",
                    index.serial,
                    index.languages.len()
                );
                Some(index)
            }
            Err(error) => {
                self.failed.set(Some(now));
                log::warn!(target: LOG, "kept the cached grammar index: {error}");
                None
            }
        }
    }

    /// The launch's: the cached catalog published, then a refreshed one if
    /// `policy` says the cache is due it ([`start`]).
    pub(crate) fn launch(self: &Rc<Self>, policy: Policy, cx: &mut App) {
        let this = self.clone();
        let executor = cx.background_executor().clone();
        self.busy.set(true);
        cx.spawn(async move |cx| {
            let source = this.source.clone();
            let (cached, due) = executor
                .spawn(async move {
                    let (cache, key) = (&source.cache, &source.public_key);
                    // A cache that doesn't verify is as good as missing.
                    let due = policy.due(cache.usable_age(key, SystemTime::now()));
                    (cache.load(key), due)
                })
                .await;
            // Before the catalog is published, as that has the files open
            // already looked at.
            this.busy.set(due);
            cx.update(|cx| this.publish(cached, policy, cx));
            if !due {
                return;
            }
            let (source, timers) = (this.source.clone(), executor.clone());
            let fetched = executor
                .spawn(async move { source.refresh(&timers).await })
                .await;
            let fetched = this.refreshed(fetched, executor.now());
            this.busy.set(false);
            if fetched.is_some() {
                cx.update(|cx| this.publish(fetched, policy, cx));
            }
        })
        .detach();
    }

    /// A file nothing knows has opened: refreshes the index in the background
    /// if `policy` allows it and it's due, and publishes what's newer.
    pub(crate) fn unknown_file(self: &Rc<Self>, policy: Policy, cx: &mut App) {
        let executor = cx.background_executor().clone();
        let lately =
            |failed: Instant| executor.now().saturating_duration_since(failed) < RECHECK_AGE;
        if policy == Policy::Off || self.busy.get() || self.failed.get().is_some_and(lately) {
            return;
        }
        self.busy.set(true);
        let this = self.clone();
        cx.spawn(async move |cx| {
            let (source, timers) = (this.source.clone(), executor.clone());
            let fetched = executor
                .spawn(async move {
                    let (cache, key) = (&source.cache, &source.public_key);
                    let age = cache.usable_age(key, SystemTime::now());
                    if age.is_some_and(|age| age < RECHECK_AGE) {
                        // Another process, or a plugin install, may have
                        // refreshed it since this one read it.
                        return Err(cache.load(key));
                    }
                    Ok(source.refresh(&timers).await)
                })
                .await;
            let index = match fetched {
                Ok(fetched) => this.refreshed(fetched, executor.now()),
                Err(cached) => cached,
            };
            this.busy.set(false);
            if let Some(index) = index.filter(|index| Some(index.serial) > this.serial.get()) {
                cx.update(|cx| this.publish(Some(index), policy, cx));
            }
        })
        .detach();
    }
}

/// Hands `publish` the cached catalog, read and verified off the main
/// thread (none without one), with the launch's [`Policy`], then, if [`Policy::decide`] says so and the
/// cache is missing or older than [`MAX_AGE`], refreshes it in the background
/// and hands `publish` the new one. Never blocks the launch; a failed refresh
/// is logged and the cache kept. From then on a file nothing knows has it
/// refreshed too ([`Recheck::unknown_file`]), while
/// `update.automatic_checks`, read each time, is on.
pub(crate) fn start(
    perf: bool,
    wait_launch: bool,
    under_test: bool,
    automatic_checks: bool,
    publish: impl Fn(Option<Catalog>, Policy, &mut App) + 'static,
    cx: &mut App,
) {
    let policy = Policy::decide(perf, wait_launch, under_test, automatic_checks);
    let Some(cache) = Cache::in_state_dir() else {
        publish(None, policy, cx);
        return;
    };
    let baked = match baked() {
        Ok(baked) => baked,
        Err(error) => {
            log::error!(target: LOG, "the compiled-in registry.toml: {error}");
            publish(None, policy, cx);
            return;
        }
    };
    let source = Source {
        cache,
        index_url: baked.index_url,
        public_key: baked.public_key,
        fetch: Arc::new(|url, max_bytes| {
            Box::pin(async move {
                let client = Client::new(&crate::grammar_install::grants());
                fe_net::grammar_fetch::fetch_bounded(&client, &url, max_bytes).await
            })
        }),
    };
    let recheck = Recheck::new(source, publish);
    let unknown = {
        let recheck = recheck.clone();
        move |cx: &mut App| {
            let automatic_checks = cx
                .try_global::<kiln::GlobalSettings<fe_config::Settings>>()
                .map_or(automatic_checks, |global| {
                    global.settings().update.automatic_checks
                });
            let policy = Policy::decide(perf, wait_launch, under_test, automatic_checks);
            recheck.unknown_file(policy, cx);
        }
    };
    fe_workbench::set_unknown_file(cx, Rc::new(unknown));
    recheck.launch(policy, cx);
}

/// What the running app can load: an index entry needing more isn't offered
/// or detected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EngineSupport {
    /// The kiln extension API version ([`crate::config::EXTENSION_API`]).
    pub(crate) api: ApiVersion,
    /// The tree-sitter ABIs it loads.
    pub(crate) abi: RangeInclusive<u32>,
    /// The highlight capture names' version it colours with.
    pub(crate) captures: u32,
}

impl EngineSupport {
    /// This app's.
    pub(crate) fn running() -> EngineSupport {
        EngineSupport {
            api: crate::config::EXTENSION_API,
            abi: tree_sitter::MIN_COMPATIBLE_LANGUAGE_VERSION as u32
                ..=tree_sitter::LANGUAGE_VERSION as u32,
            captures: grammars::CAPTURES,
        }
    }

    /// Why `engine` isn't one this loads, if it isn't: an extension API of
    /// another major or a higher minor (as kiln refuses a manifest), an ABI
    /// out of range, or a higher captures version.
    pub(crate) fn refuses(&self, engine: &Engine) -> Option<String> {
        let api = engine.tenmoku.split_once('.').and_then(|(major, minor)| {
            Some((major.parse::<u32>().ok()?, minor.parse::<u32>().ok()?))
        });
        match api {
            Some((major, minor)) if major == self.api.major && minor <= self.api.minor => {}
            _ => {
                return Some(format!(
                    "it needs extension API {}, and this app has {}",
                    engine.tenmoku, self.api
                ));
            }
        }
        if !self.abi.contains(&engine.abi) {
            return Some(format!(
                "its tree-sitter ABI is {}, and this app loads {} to {}",
                engine.abi,
                self.abi.start(),
                self.abi.end()
            ));
        }
        if engine.captures > self.captures {
            return Some(format!(
                "it needs capture names version {}, and this app has {}",
                engine.captures, self.captures
            ));
        }
        None
    }
}

/// An index with only the languages this engine loads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Catalog {
    index: Index,
}

/// A language of a [`Catalog`]: its key and its entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Entry<'a> {
    pub(crate) language: &'a str,
    pub(crate) entry: &'a Language,
}

impl Catalog {
    /// `index` without the languages `engine` refuses, each logged once
    /// here, and without them in its packs' lists. A pack left with none is
    /// dropped too. A language with an indents entry this engine loads is
    /// offered and installed from it, its `indents.scm` included
    /// ([`Index::resolve_indents`]).
    pub(crate) fn new(mut index: Index, engine: &EngineSupport) -> Catalog {
        index.languages.retain(|language, entry| {
            let refused = engine.refuses(&entry.engine);
            if let Some(reason) = &refused {
                log::info!(target: LOG, "not offering {language} {}: {reason}", entry.version);
            }
            refused.is_none()
        });
        index.resolve_indents();
        for pack in index.packs.values_mut() {
            pack.languages
                .retain(|language| index.languages.contains_key(language));
        }
        index.packs.retain(|_, pack| !pack.languages.is_empty());
        Catalog { index }
    }

    pub(crate) fn index(&self) -> &Index {
        &self.index
    }

    /// `language`'s entry.
    pub(crate) fn get(&self, language: &str) -> Option<Entry<'_>> {
        let (language, entry) = self.index.languages.get_key_value(language)?;
        Some(Entry { language, entry })
    }

    /// The language to offer for `path`, whose first line is `first_line`:
    /// one that isn't built in or installed under `extensions`
    /// ([`crate::grammar_install::is_installed`]), matched by the whole file
    /// name, else by the extension (case-insensitive, the longest first),
    /// else by the `#!` interpreter. None if a registered language already
    /// claims the file ([`fe_syntax::language_name_for_path`], or
    /// [`fe_syntax::language_name_for_shebang`] for the interpreter). When
    /// several match equally, the lowest name is taken, but for a tie
    /// [`TIE_WINNERS`] settles (objc over matlab for `.m`), and the tie logged.
    pub(crate) fn language_for(
        &self,
        path: &Path,
        first_line: Option<&str>,
        extensions: &Path,
    ) -> Option<Entry<'_>> {
        if fe_syntax::language_name_for_path(path).is_some() {
            return None;
        }
        let candidates = || {
            self.index
                .languages
                .iter()
                .filter(|(language, _)| !crate::grammar_install::is_installed(language, extensions))
        };
        let name = path.file_name()?.to_str()?;
        let by_name = candidates()
            .filter(|(_, entry)| entry.file_names.iter().any(|file| file == name))
            .map(|matched| (0, matched));
        if let Some(found) = pick(path, by_name, false) {
            return Some(found);
        }
        let by_extension = candidates().filter_map(|matched| {
            let longest = matched
                .1
                .extensions
                .iter()
                .filter(|extension| has_extension(name, extension))
                .map(String::len)
                .max()?;
            Some((usize::MAX - longest, matched))
        });
        if let Some(found) = pick(path, by_extension, true) {
            return Some(found);
        }
        let first_line = first_line?;
        if fe_syntax::language_name_for_shebang(first_line).is_some() {
            return None;
        }
        let program = fe_syntax::shebang_program(first_line)?;
        let by_shebang = candidates()
            .filter(|(_, entry)| {
                entry
                    .shebangs
                    .iter()
                    .any(|interpreter| interpreter_matches(interpreter, &program))
            })
            .map(|matched| (0, matched));
        pick(path, by_shebang, false)
    }

    /// The language the grammar prompt offers for `path`: as
    /// [`Catalog::language_for`] finds it, with two of the prompt's rules from
    /// before the index (T426, T1433). A whole file name matches in any ASCII
    /// case (`GO.MOD` for a `go.mod` entry), still before any extension, for a
    /// file no registered language claims. And for a file one does claim, an
    /// extension is offered that the registered claim wouldn't keep once it's
    /// installed ([`fe_syntax::Language::extension_would_take`]): Blade's
    /// `blade.php` over the built-in PHP's `php` for `x.blade.php`.
    pub(crate) fn language_to_offer(
        &self,
        path: &Path,
        first_line: Option<&str>,
        extensions: &Path,
    ) -> Option<Entry<'_>> {
        let candidates = || {
            self.index
                .languages
                .iter()
                .filter(|(language, _)| !crate::grammar_install::is_installed(language, extensions))
        };
        let name = path.file_name()?.to_str()?;
        if fe_syntax::language_name_for_path(path).is_none() {
            let by_name = candidates()
                .filter(|(_, entry)| {
                    (entry.file_names.iter()).any(|file| file.eq_ignore_ascii_case(name))
                })
                .map(|matched| (0, matched));
            return pick(path, by_name, false)
                .or_else(|| self.language_for(path, first_line, extensions));
        }
        let taking = candidates().filter_map(|matched| {
            let longest = (matched.1.extensions.iter())
                .filter(|extension| has_extension(name, extension))
                .filter(|extension| {
                    let extension = extension.to_ascii_lowercase();
                    fe_syntax::Language::extension_would_take(path, &extension)
                })
                .map(String::len)
                .max()?;
            Some((usize::MAX - longest, matched))
        });
        pick(path, taking, true)
    }

    /// The packs `language` is in, as its entry lists them: the first is its
    /// main pack. Empty for a language the catalog doesn't have.
    pub(crate) fn packs_of(&self, language: &str) -> &[String] {
        self.index
            .languages
            .get(language)
            .map_or(&[], |entry| entry.packs.as_slice())
    }

    /// The languages in `pack` that this app loads, sorted.
    pub(crate) fn pack_languages(&self, pack: &str) -> Vec<Entry<'_>> {
        self.index
            .packs
            .get(pack)
            .into_iter()
            .flat_map(|pack| &pack.languages)
            .filter_map(|language| self.get(language))
            .collect()
    }
}

/// Ties [`pick`] settles by a decision rather than by the lower name: for a
/// file with the extension, when exactly these languages tie on it as the
/// longest extension each claims the file by, the first one. A tie on a
/// compound extension ending in it (`special.m`), or on a file name, is no
/// such tie.
/// Objective-C and MATLAB both claim `.m`, which fe-syntax tells apart by the
/// file's content once one is installed; with neither, Objective-C is offered
/// (user decision 11-26).
const TIE_WINNERS: &[(&str, [&str; 2])] = &[("m", ["objc", "matlab"])];

/// The best of `matches`, each with a rank (lower is better), in the index's
/// order: the lowest rank, and of those the lowest name, unless
/// [`TIE_WINNERS`] settles the tie, for `by_extension` matches. A tie is
/// logged.
fn pick<'a>(
    path: &Path,
    matches: impl Iterator<Item = (usize, (&'a String, &'a Language))>,
    by_extension: bool,
) -> Option<Entry<'a>> {
    let mut best: Vec<(usize, &'a String, &'a Language)> = Vec::new();
    for (rank, (language, entry)) in matches {
        match best.first() {
            Some(&(top, ..)) if rank > top => {}
            Some(&(top, ..)) if rank == top => best.push((rank, language, entry)),
            _ => best = vec![(rank, language, entry)],
        }
    }
    let settled = by_extension.then(|| tie_winner(path, &best)).flatten();
    let &(_, language, entry) = settled.or_else(|| best.first())?;
    if best.len() > 1 {
        let names: Vec<&str> = best.iter().map(|(_, name, _)| name.as_str()).collect();
        log::warn!(
            target: LOG,
            "the grammar index has {} for {}; taking {language}",
            names.join(", "),
            path.display()
        );
    }
    Some(Entry { language, entry })
}

/// The one of `best`, tied by extension, that [`TIE_WINNERS`] picks for
/// `path`, if they are exactly a pair it lists for the path's extension, and
/// that extension is the longest each claims the file by.
fn tie_winner<'b, 'a>(
    path: &Path,
    best: &'b [(usize, &'a String, &'a Language)],
) -> Option<&'b (usize, &'a String, &'a Language)> {
    let name = path.file_name()?.to_str()?;
    let &(extension, pair) = TIE_WINNERS
        .iter()
        .find(|(extension, _)| has_extension(name, extension))?;
    let tied = |language: &str| best.iter().any(|(_, name, _)| name.as_str() == language);
    if best.len() != pair.len() || !pair.iter().all(|language| tied(language)) {
        return None;
    }
    let by_plain = |entry: &Language| {
        (entry.extensions.iter())
            .filter(|claim| has_extension(name, claim))
            .all(|claim| claim.eq_ignore_ascii_case(extension))
    };
    if !best.iter().all(|(_, _, entry)| by_plain(entry)) {
        return None;
    }
    best.iter().find(|(_, name, _)| name.as_str() == pair[0])
}

/// Whether the file `name` ends in `.extension`, ignoring ASCII case, with
/// something before the dot.
fn has_extension(name: &str, extension: &str) -> bool {
    let Some(cut) = name.len().checked_sub(extension.len() + 1) else {
        return false;
    };
    cut > 0
        && name.is_char_boundary(cut)
        && name[cut..].starts_with('.')
        && name[cut + 1..].eq_ignore_ascii_case(extension)
}

/// Whether a shebang table's `interpreter` runs `program`: the same name,
/// or it with a version suffix (`python3.12` for `python`).
fn interpreter_matches(interpreter: &str, program: &str) -> bool {
    program.strip_prefix(interpreter).is_some_and(|suffix| {
        suffix.is_empty()
            || suffix
                .split('.')
                .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
    })
}

/// Carried finding F5 of T1484: a reader overlapping a commit. These sit here
/// rather than in `grammar_registry_tests.rs`, which T1485's scope doesn't
/// cover.
#[cfg(test)]
mod cache_read_tests {
    use std::{fs, sync::mpsc, thread, time::Duration};

    use fe_registry::grammars::{Index, SCHEMA};

    use super::{Cache, LOCK_FILE};
    use crate::update_signature::{self, PrivateKey, PublicKey};

    /// An empty index with `serial`, its bytes and its signature's.
    fn signed(serial: u64, key: &PrivateKey) -> (Vec<u8>, Vec<u8>) {
        let index = Index {
            schema: SCHEMA,
            serial,
            url_template: "https://github.com/acme/registry/releases/download/{tag}/{file}".into(),
            packs: Default::default(),
            languages: Default::default(),
            plugins: Default::default(),
        };
        let bytes = index.to_json().into_bytes();
        let sig = update_signature::sign(key, &bytes).into_bytes();
        (bytes, sig)
    }

    /// A reader paused between the index and its signature, while another
    /// commits a newer pair, still reads one pair whole: the commit waits for
    /// it, and lands once it's done.
    #[test]
    fn a_commit_waits_for_a_reader_between_its_two_files() {
        let (public, private) = update_signature::generate();
        let (public, private) = (
            PublicKey::from_base64(&public).unwrap(),
            PrivateKey::from_base64(&private).unwrap(),
        );
        let state = tempfile::tempdir().unwrap();
        let cache = Cache::new(state.path());
        let (index, sig) = signed(5, &private);
        cache.commit(&public, 5, &index, &sig).unwrap();
        let (newer, newer_sig) = signed(7, &private);

        let (done, committed) = mpsc::channel();
        let mut writer = None;
        let read = cache.load_with(&public, || {
            // The reader holds the lock: no exclusive hold can be had.
            let lock = fs::File::open(cache.dir.join(LOCK_FILE)).unwrap();
            assert!(matches!(lock.try_lock(), Err(fs::TryLockError::WouldBlock)));
            let (cache, public) = (cache.clone(), public.clone());
            writer = Some(thread::spawn(move || {
                cache.commit(&public, 7, &newer, &newer_sig).unwrap();
                done.send(()).unwrap();
            }));
            assert!(
                committed.recv_timeout(Duration::from_millis(200)).is_err(),
                "the commit waits"
            );
        });

        assert_eq!(read.map(|index| index.serial), Some(5));
        writer.unwrap().join().unwrap();
        assert_eq!(cache.load(&public).map(|index| index.serial), Some(7));
    }

    /// Keys for a test.
    fn keys() -> (PublicKey, PrivateKey) {
        let (public, private) = update_signature::generate();
        (
            PublicKey::from_base64(&public).unwrap(),
            PrivateKey::from_base64(&private).unwrap(),
        )
    }

    /// Each commit keeps the highest serial beside the cache's directory,
    /// before it writes the pair, which a cache that no longer verifies
    /// doesn't lower: only the grammar cache takes the older index then.
    #[test]
    fn commits_keep_the_highest_serial_beside_the_cache() {
        let (public, private) = keys();
        let state = tempfile::tempdir().unwrap();
        let cache = Cache::new(state.path());
        assert_eq!(cache.persisted_serial().unwrap(), None);
        assert_eq!(cache.floor(&public).unwrap(), None);
        for serial in [5, 7] {
            let (index, sig) = signed(serial, &private);
            cache.commit(&public, serial, &index, &sig).unwrap();
            assert_eq!(cache.persisted_serial().unwrap(), Some(serial));
        }
        assert_eq!(cache.serial_path(), state.path().join("registry.serial"));
        // Its second copy is the lock file's text.
        assert_eq!(
            fs::read_to_string(cache.dir.join(LOCK_FILE)).unwrap(),
            "7\n"
        );

        // The cached pair is edited on disk: an older index replaces it, and
        // the serial kept stays the highest.
        fs::write(cache.sig_path(), "not a signature\n").unwrap();
        let (older, older_sig) = signed(3, &private);
        cache.commit(&public, 3, &older, &older_sig).unwrap();
        assert_eq!(cache.load(&public).map(|index| index.serial), Some(3));
        assert_eq!(cache.persisted_serial().unwrap(), Some(7));
        assert_eq!(cache.floor(&public).unwrap(), Some(7));
    }

    /// Makes `cache` as one written before the floor was kept: no serial
    /// file, and an empty lock file.
    fn from_before_the_floor(cache: &Cache) {
        fs::remove_file(cache.serial_path()).unwrap();
        fs::write(cache.dir.join(LOCK_FILE), "").unwrap();
    }

    /// A cache from before the serial was kept gets its verified serial as
    /// the floor, kept from then on.
    #[test]
    fn a_cache_without_a_kept_serial_gets_its_own() {
        let (public, private) = keys();
        let state = tempfile::tempdir().unwrap();
        let cache = Cache::new(state.path());
        let (index, sig) = signed(6, &private);
        cache.commit(&public, 6, &index, &sig).unwrap();
        from_before_the_floor(&cache);
        assert_eq!(cache.floor(&public).unwrap(), Some(6));
        assert_eq!(fs::read_to_string(cache.serial_path()).unwrap(), "6\n");
        assert_eq!(
            fs::read_to_string(cache.dir.join(LOCK_FILE)).unwrap(),
            "6\n"
        );
        // An older pair put back on disk afterwards doesn't lower it.
        let (older, older_sig) = signed(4, &private);
        fs::write(cache.index_path(), older).unwrap();
        fs::write(cache.sig_path(), older_sig).unwrap();
        assert_eq!(cache.floor(&public).unwrap(), Some(6));
    }

    /// A floor that was kept and whose serial file is gone isn't taken for
    /// a cache from before it: the floor, a check and a commit all fail, so
    /// an older pair put back, or an older index fetched, never sets it.
    #[test]
    fn a_kept_floor_gone_missing_fails_closed() {
        let (public, private) = keys();
        let state = tempfile::tempdir().unwrap();
        let cache = Cache::new(state.path());
        let (index, sig) = signed(7, &private);
        cache.commit(&public, 7, &index, &sig).unwrap();
        fs::remove_file(cache.serial_path()).unwrap();
        let (older, older_sig) = signed(4, &private);
        fs::write(cache.index_path(), &older).unwrap();
        fs::write(cache.sig_path(), &older_sig).unwrap();
        assert!(cache.floor(&public).is_err());
        assert!(cache.with_signed(&public, |_, _| ()).is_err());
        assert!(matches!(
            cache.commit(&public, 4, &older, &older_sig),
            Err(super::IndexError::Io(_))
        ));
        // Nor with a cached pair that no longer verifies, as a refresh of an
        // older index would commit.
        fs::write(cache.sig_path(), "not a signature\n").unwrap();
        let (oldest, oldest_sig) = signed(3, &private);
        assert!(matches!(
            cache.commit(&public, 3, &oldest, &oldest_sig),
            Err(super::IndexError::Io(_))
        ));
        assert!(!cache.serial_path().exists());
        assert_eq!(
            fs::read_to_string(cache.dir.join(LOCK_FILE)).unwrap(),
            "7\n"
        );
        assert_eq!(fs::read(cache.index_path()).unwrap(), older);
    }

    /// A kept serial that can't be read fails closed: the floor is an error,
    /// and a commit fails with the cache as it was.
    #[test]
    fn an_unreadable_kept_serial_fails_closed() {
        let (public, private) = keys();
        let state = tempfile::tempdir().unwrap();
        let cache = Cache::new(state.path());
        let (index, sig) = signed(5, &private);
        cache.commit(&public, 5, &index, &sig).unwrap();
        for unreadable in ["seven\n", ""] {
            fs::write(cache.serial_path(), unreadable).unwrap();
            assert!(cache.persisted_serial().is_err(), "{unreadable:?}");
            assert!(cache.floor(&public).is_err(), "{unreadable:?}");
            let (newer, newer_sig) = signed(6, &private);
            assert!(matches!(
                cache.commit(&public, 6, &newer, &newer_sig),
                Err(super::IndexError::Io(_))
            ));
            assert_eq!(cache.load(&public).map(|index| index.serial), Some(5));
        }
        // A directory there can't be read either.
        fs::remove_file(cache.serial_path()).unwrap();
        fs::create_dir(cache.serial_path()).unwrap();
        assert!(cache.floor(&public).is_err());
    }

    /// A serial that can't be kept fails the commit before the pair is
    /// touched, and fails a floor a cache would get its own serial for.
    #[cfg(unix)]
    #[test]
    fn a_serial_that_cannot_be_kept_fails_the_commit() {
        use std::os::unix::fs::PermissionsExt as _;
        let (public, private) = keys();
        let state = tempfile::tempdir().unwrap();
        let cache = Cache::new(state.path());
        let (index, sig) = signed(5, &private);
        cache.commit(&public, 5, &index, &sig).unwrap();
        from_before_the_floor(&cache);
        // The serial goes beside the cache's directory: that's read-only now.
        let permissions = fs::metadata(state.path()).unwrap().permissions();
        fs::set_permissions(state.path(), fs::Permissions::from_mode(0o555)).unwrap();
        let (newer, newer_sig) = signed(6, &private);
        let committed = cache.commit(&public, 6, &newer, &newer_sig);
        let floor = cache.floor(&public);
        fs::set_permissions(state.path(), permissions).unwrap();
        assert!(
            matches!(committed, Err(super::IndexError::Io(_))),
            "{committed:?}"
        );
        assert!(floor.is_err(), "{floor:?}");
        assert_eq!(cache.load(&public).map(|index| index.serial), Some(5));
        assert_eq!(cache.persisted_serial().unwrap(), None);
    }

    /// A commit interrupted between its renames has kept its serial already:
    /// the floor is ahead of the kept pair until the next commit lands.
    #[test]
    fn an_interrupted_commit_leaves_the_floor_ahead() {
        let (public, private) = keys();
        let state = tempfile::tempdir().unwrap();
        let cache = Cache::new(state.path());
        let (index, sig) = signed(5, &private);
        cache.commit(&public, 5, &index, &sig).unwrap();
        let (newer, newer_sig) = signed(7, &private);
        let failed = cache.commit_with(&public, 7, &newer, &newer_sig, || {
            Err(std::io::Error::other("interrupted"))
        });
        assert!(failed.is_err());
        assert_eq!(cache.load(&public).map(|index| index.serial), Some(5));
        assert_eq!(cache.floor(&public).unwrap(), Some(7));
        cache.commit(&public, 7, &newer, &newer_sig).unwrap();
        assert_eq!(cache.load(&public).map(|index| index.serial), Some(7));
        assert_eq!(cache.floor(&public).unwrap(), Some(7));
    }

    /// A commit waits while a reader holds the cache through
    /// [`Cache::with_signed`], so what it checks stays the cache.
    #[test]
    fn a_commit_waits_for_a_check_holding_the_cache() {
        let (public, private) = keys();
        let state = tempfile::tempdir().unwrap();
        let cache = Cache::new(state.path());
        let (index, sig) = signed(5, &private);
        cache.commit(&public, 5, &index, &sig).unwrap();
        let (newer, newer_sig) = signed(7, &private);
        let (done, committed) = mpsc::channel();
        let mut writer = None;
        let seen = cache
            .with_signed(&public, |pair, floor| {
                let (cache, public) = (cache.clone(), public.clone());
                writer = Some(thread::spawn(move || {
                    cache.commit(&public, 7, &newer, &newer_sig).unwrap();
                    done.send(()).unwrap();
                }));
                assert!(
                    committed.recv_timeout(Duration::from_millis(200)).is_err(),
                    "the commit waits"
                );
                (pair.map(|(index, ..)| index.serial), floor)
            })
            .unwrap();
        assert_eq!(seen, (Some(5), Some(5)));
        writer.unwrap().join().unwrap();
        assert_eq!(cache.load(&public).map(|index| index.serial), Some(7));
    }
}

/// [`pick`]'s ties: Objective-C wins the `.m` tie with MATLAB, and any other
/// tie, a third claimant's included, goes to the lowest name as before.
#[cfg(test)]
mod tie_tests {
    use std::path::Path;

    use fe_registry::grammars::Language;

    use super::pick;
    use crate::grammar_install_index_tests::{engine, entry};

    fn language(name: &str, extensions: &[&str]) -> Language {
        entry(name, &[], extensions, &[], engine())
    }

    /// What `pick` takes for `path` from `names`, all tied by extension, in
    /// this order, each claiming `extensions`.
    fn picked_claiming(path: &str, names: &[&str], extensions: &[&str]) -> String {
        picked_by(path, names, extensions, true)
    }

    fn picked(path: &str, names: &[&str]) -> String {
        picked_claiming(path, names, &["m"])
    }

    fn picked_by(path: &str, names: &[&str], extensions: &[&str], by_extension: bool) -> String {
        let entries: Vec<(String, Language)> = names
            .iter()
            .map(|&name| (name.to_owned(), language(name, extensions)))
            .collect();
        let matches = entries.iter().map(|(name, entry)| (0, (name, entry)));
        (pick(Path::new(path), matches, by_extension)
            .unwrap()
            .language)
            .to_owned()
    }

    #[test]
    fn objc_wins_the_m_tie_with_matlab() {
        assert_eq!(picked("a.m", &["matlab", "objc"]), "objc");
        assert_eq!(picked("dir/Foo.M", &["matlab", "objc"]), "objc");
        assert_eq!(picked("a.m", &["objc", "matlab"]), "objc");
    }

    #[test]
    fn other_ties_keep_the_lowest_name() {
        // A third claimant of `.m` makes it no longer the decided pair.
        assert_eq!(picked("a.m", &["matlab", "mercury", "objc"]), "matlab");
        // The pair tied on another extension, or for no `.m` at all.
        assert_eq!(picked("a.mm", &["matlab", "objc"]), "matlab");
        assert_eq!(picked("a.mat", &["matlab", "objc"]), "matlab");
        assert_eq!(picked(".m", &["matlab", "objc"]), "matlab");
        // Another pair on `.m`.
        assert_eq!(picked("a.m", &["mercury", "objc"]), "mercury");
        assert_eq!(picked("a.m", &["matlab", "mercury"]), "matlab");
        assert_eq!(picked("a.zz", &["alpha", "beta"]), "alpha");
        // A tie on a compound extension ending in `.m`, or not by extension.
        let both = ["m", "special.m"];
        assert_eq!(
            picked_claiming("a.special.m", &["matlab", "objc"], &both),
            "matlab"
        );
        assert_eq!(
            picked_claiming("a.special.m", &["matlab", "objc"], &["special.m"]),
            "matlab"
        );
        assert_eq!(picked_claiming("a.m", &["matlab", "objc"], &both), "objc");
        assert_eq!(
            picked_by("a.m", &["matlab", "objc"], &["m"], false),
            "matlab"
        );
    }
}
