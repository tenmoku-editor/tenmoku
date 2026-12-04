//! What the consents to the programs extensions contribute share, whatever
//! the kind of program: the language servers' ([`crate::lsp_consent`]) and
//! the debug adapters' ([`crate::debug_consent`]).
//!
//! - **The consent file** ([`ConsentStore`]): the last decision for each
//!   (canonical extension directory, program name), read whole, and
//!   written under a lock beside it ([`locked`]), read again first, through
//!   a temporary file renamed over it, so two windows' or processes' writes
//!   both land.
//! - **The flow** of a kind's [`Global`] ([`Kind`], its common state a
//!   [`Flow`]): its programs [`evaluate`]d off the main thread, a decision
//!   [`decide`]d and recorded before it returns, the decisions [`apply`]d,
//!   handing on the programs granted and listing the others as pending, and
//!   the app [`wake`]d to work them out again when a launch finds what it
//!   would run changed.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs, io,
    marker::PhantomData,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use gpui::{App, AppContext as _, Global, Task};
use kiln_core::platform::{WriteOptions, create_private_dir, private, write_atomic};
use kiln_l10n::tr;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use super::{
    Invocation,
    lsp_consent_snapshot::{Session, Snapshots},
};

/// A decision.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Decision {
    Granted,
    Declined,
}

/// An extension's canonical directory and its program's name.
pub(crate) type Key = (PathBuf, String);

/// The last decision on one extension's program, and what it was for.
pub(crate) trait ConsentEntry: Clone + Send + 'static {
    /// Its extension's canonical directory and its program's name.
    fn key(&self) -> Key;
    fn decision(&self) -> Decision;
    /// What the decision was for.
    fn invocation(&self) -> &Invocation;
}

/// A kind's consent file's contents.
pub(crate) trait ConsentFile: Default + Serialize + DeserializeOwned {
    type Entry: ConsentEntry;
    /// What's written above the entries.
    const HEADER: &'static str;
    /// The programs it decides on, as they're asked about again when it
    /// can't be read: "extensions' language servers".
    const PROGRAMS: &'static str;
    /// Whether a file that can't be read is left as it is, and a write
    /// refused, when it holds more than the entries (whose losing would
    /// consent to something); else it's written over with the entry recorded.
    const KEEP_UNREADABLE: bool;

    /// The decisions on the programs, in the file's order.
    fn entries(&mut self) -> &mut Vec<Self::Entry>;

    /// Puts what else it holds in order before it's written.
    fn tidy(&mut self) {}
}

/// The consent file at a path, holding an `F`.
pub(crate) struct ConsentStore<F> {
    path: PathBuf,
    file: PhantomData<fn() -> F>,
}

impl<F: ConsentFile> ConsentStore<F> {
    pub(crate) fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            file: PhantomData,
        }
    }

    /// The decisions in the file: none if it's missing, or, with a warning,
    /// if it can't be read.
    pub(crate) fn load(&self) -> BTreeMap<Key, F::Entry> {
        self.read().unwrap_or_else(|error| {
            log::warn!("{error}; asking about {} again", F::PROGRAMS);
            BTreeMap::new()
        })
    }

    /// The decisions in the file, none if it's missing; why if it can't be
    /// read or parsed.
    pub(crate) fn read(&self) -> Result<BTreeMap<Key, F::Entry>, String> {
        Ok(std::mem::take(self.read_file()?.entries())
            .into_iter()
            .map(|entry| (entry.key(), entry))
            .collect())
    }

    /// The package hashes the file grants; `None` if it can't be read.
    pub(crate) fn granted_packages(&self) -> Option<HashSet<String>> {
        let entries = self.read().ok()?;
        Some(
            (entries.into_values())
                .filter(|entry| entry.decision() == Decision::Granted)
                .map(|entry| entry.invocation().package_hash.clone())
                .collect(),
        )
    }

    /// Records `entry` over its program's last, keeping every other entry,
    /// another writer's too, as [`ConsentStore::update`] writes.
    pub(crate) fn record(&self, entry: F::Entry) -> io::Result<()> {
        self.update(|file| {
            let mut entries: BTreeMap<Key, F::Entry> = std::mem::take(file.entries())
                .into_iter()
                .map(|entry| (entry.key(), entry))
                .collect();
            entries.insert(entry.key(), entry);
            *file.entries() = entries.into_values().collect();
        })
    }

    /// The whole file, empty if it's missing; why if it can't be read or
    /// parsed.
    pub(crate) fn read_file(&self) -> Result<F, String> {
        let text = match fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(F::default()),
            Err(error) => return Err(self.unreadable(&error)),
        };
        toml::from_str(&text).map_err(|error| self.unreadable(&error))
    }

    /// Why the file can't be read: `error`.
    fn unreadable(&self, error: &dyn std::fmt::Display) -> String {
        tr!(
            "workbench-extensions-lsp-consent-unreadable",
            path = self.path.display().to_string(),
            error = error.to_string()
        )
        .into()
    }

    /// Changes the file with `change`, under a lock, read again first, then
    /// written through a temporary file renamed over it. A file that's there
    /// but can't be read is left as it is, and why is returned, if it
    /// [keeps](ConsentFile::KEEP_UNREADABLE) more than the entries; else
    /// it's read as empty, with a warning, and written over.
    pub(crate) fn update(&self, change: impl FnOnce(&mut F)) -> io::Result<()> {
        locked(&self.path, || {
            let mut file = match self.read_file() {
                Ok(file) => file,
                Err(error) if F::KEEP_UNREADABLE => return Err(io::Error::other(error)),
                Err(error) => {
                    log::warn!("{error}; asking about {} again", F::PROGRAMS);
                    F::default()
                }
            };
            change(&mut file);
            file.tidy();
            let text = toml::to_string(&file).map_err(io::Error::other)?;
            // Its folder is there, private, since the lock is in it.
            let options = WriteOptions {
                private: true,
                sync_dir: true,
                create_dirs: false,
            };
            write_atomic(
                &self.path,
                format!("{}{text}", F::HEADER).as_bytes(),
                options,
            )
        })?
    }
}

/// Runs `f` holding an exclusive lock on `<path>.lock`, made beside `path`
/// and never removed, blocking while another, in this process or another,
/// holds it. `path`'s folder is made, private, if it's missing.
pub(crate) fn locked<T>(path: &Path, f: impl FnOnce() -> T) -> io::Result<T> {
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(".lock");
    let lock_path = path.with_file_name(name);
    create_private_dir(lock_path.parent().unwrap_or(Path::new(".")))?;
    let lock = private(
        fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false),
    )
    .open(&lock_path)?;
    lock.lock()?;
    // Released when `lock` drops, after `f`.
    Ok(f())
}

/// A kind's entry.
pub(crate) type Entry<K> = <<K as Kind>::File as ConsentFile>::Entry;

/// A program as last worked out off the main thread.
pub(crate) trait Evaluated: Clone + Send + 'static {
    /// Its extension's canonical directory and its name.
    fn key(&self) -> Key;
    fn extension_id(&self) -> &str;
    /// What it runs.
    fn invocation(&self) -> &Invocation;
    /// Why its package couldn't be snapshotted, when it couldn't.
    fn unsnapshotted(&self) -> Option<&str>;
}

/// What a kind's [`Global`] keeps of the consents, whatever the kind.
pub(crate) struct Flow<K: Kind> {
    /// Where the decisions are read from and written to, if anywhere.
    pub(crate) file: Option<PathBuf>,
    /// As last worked out.
    pub(crate) evaluated: Vec<K::Evaluated>,
    /// The file's decisions as the last evaluation read them.
    pub(crate) entries: BTreeMap<Key, Entry<K>>,
    /// This session's decisions, over the file's.
    pub(crate) decided: BTreeMap<Key, Entry<K>>,
    /// For each program whose granted invocation differs from its own, what
    /// the last evaluation found of that grant ([`Kind::kept`]).
    pub(crate) kept: HashMap<Key, K::Kept>,
    /// What each program handed on is held to, by name: the first
    /// extension's to contribute that name, as only that one is used.
    pub(crate) grants: Arc<Mutex<HashMap<String, K::Grant>>>,
    /// The packages' snapshots ([`Kind::begin`]).
    pub(crate) snapshots: Snapshots,
    pub(crate) pending: Vec<K::Pending>,
    pub(crate) evaluating: Option<Task<()>>,
    /// What a launch tells when it finds what it would run changed, so the
    /// programs are worked out again ([`wake`]).
    pub(crate) wake: Option<async_channel::Sender<()>>,
    woken: Option<Task<()>>,
}

impl<K: Kind> Default for Flow<K> {
    fn default() -> Self {
        Self {
            file: None,
            evaluated: Vec::new(),
            entries: BTreeMap::new(),
            decided: BTreeMap::new(),
            kept: HashMap::new(),
            grants: Arc::default(),
            snapshots: Snapshots::default(),
            pending: Vec::new(),
            evaluating: None,
            wake: None,
            woken: None,
        }
    }
}

impl<K: Kind> Flow<K> {
    /// The decision on `key`: this session's, else the file's.
    pub(crate) fn decision(&self, key: &Key) -> Option<&Entry<K>> {
        self.decided.get(key).or_else(|| self.entries.get(key))
    }

    /// Why the package of the program `key` running `invocation`, as last
    /// worked out, couldn't be snapshotted, if it couldn't.
    pub(crate) fn unsnapshotted(&self, key: &Key, invocation: &Invocation) -> Option<String> {
        (self.evaluated.iter())
            .find(|evaluated| evaluated.key() == *key && evaluated.invocation() == invocation)
            .and_then(|evaluated| evaluated.unsnapshotted().map(str::to_owned))
    }
}

/// A program handed on, and the invocation granted it.
pub(crate) struct Handed<S> {
    pub(crate) key: Key,
    pub(crate) invocation: Invocation,
    pub(crate) spec: S,
}

/// A kind of program extensions contribute that the user consents to, by
/// its [`Global`], which keeps its [`Flow`].
pub(crate) trait Kind: Global + Default {
    type File: ConsentFile;
    type Evaluated: Evaluated;
    /// What's asked about.
    type Pending: Clone;
    /// What a launch of one handed on is held to.
    type Grant;
    /// What's handed on to run.
    type Spec;
    /// What an evaluation found of a grant of other than what runs now.
    type Kept: Send + 'static;
    /// What an evaluation works from, taken on the main thread.
    type Input: Send + 'static;

    /// The program, as logs say: "language server".
    const PROGRAM: &'static str;

    fn flow(&self) -> &Flow<Self>;
    fn flow_mut(&mut self) -> &mut Flow<Self>;

    /// Starts work on its store of packages' snapshots, beside the consent
    /// `file`.
    fn begin<'a>(snapshots: &'a Snapshots, file: Option<&Path>) -> io::Result<Session<'a>>;

    /// What [`evaluate`] works from.
    fn input(cx: &mut App) -> Self::Input;

    /// Works out each program in `input`, its package snapshotted in `store`
    /// if there's one. Blocking.
    fn work_out(input: Self::Input, store: Option<&mut Session<'_>>) -> Vec<Self::Evaluated>;

    /// What's to be kept of `evaluated`'s grant of `granted`, other than
    /// what it runs now, if anything. Blocking.
    fn kept(
        granted: &Invocation,
        evaluated: &Self::Evaluated,
        store: Option<&mut Session<'_>>,
    ) -> Option<Self::Kept>;

    /// Whether `evaluated`, as an evaluation just found it, is still given.
    fn keeps(&self, evaluated: &Self::Evaluated) -> bool {
        let _ = evaluated;
        true
    }

    /// Done once an evaluation is applied.
    fn evaluated(cx: &mut App) {
        let _ = cx;
    }

    /// Done when a launch wakes the app ([`wake`]).
    fn woken(cx: &mut App) {
        evaluate::<Self>(cx);
    }

    /// Whether `evaluated` is either asked about or handed on.
    fn listed(evaluated: &Self::Evaluated) -> bool {
        let _ = evaluated;
        true
    }

    /// Whether a stored `entry` is a decision at all.
    fn holds(entry: &Entry<Self>) -> bool {
        let _ = entry;
        true
    }

    /// `evaluated`, asked about: once granted `previous`, or declined.
    fn ask(
        evaluated: &Self::Evaluated,
        previous: Option<Invocation>,
        declined: bool,
    ) -> Self::Pending;

    /// What `evaluated`, granted `granted` (what it runs now, or what it
    /// ran before), is handed on as, and held to; `None` if it can't run
    /// as granted.
    fn hand(
        &self,
        evaluated: &Self::Evaluated,
        granted: &Invocation,
    ) -> Option<(Self::Grant, Self::Spec)>;

    /// Hands on `handed`, in extension order.
    fn handed(cx: &mut App, handed: Vec<Handed<Self::Spec>>);
}

/// Records `entry`, a decision on one of `extension_id`'s programs, in this
/// session at once and in the consent file before returning: on the main
/// thread, as a quit right after mustn't lose it (a lost decline would let
/// a grant it replaced start the program again). The file is small and its
/// lock held only to rewrite it. The programs are then worked out again, so
/// a change made while the user decided is asked about. The decision holds
/// for this session even if the write fails, which is returned.
pub(crate) fn decide<K: Kind>(cx: &mut App, extension_id: &str, entry: Entry<K>) -> io::Result<()> {
    let flow = cx.default_global::<K>().flow_mut();
    let key = entry.key();
    flow.decided.insert(key.clone(), entry.clone());
    let written = match &flow.file {
        Some(file) => (ConsentStore::<K::File>::new(file).record(entry)).inspect_err(|error| {
            log::error!(
                "can't record the decision on {extension_id}'s {} {} in {}: {error}",
                K::PROGRAM,
                key.1,
                file.display()
            );
        }),
        None => Ok(()),
    };
    apply::<K>(cx);
    evaluate::<K>(cx);
    written
}

/// Works out the programs' invocations and reads the decisions off the main
/// thread, then [`apply`]s them, dropping an evaluation under way.
pub(crate) fn evaluate<K: Kind>(cx: &mut App) {
    let input = K::input(cx);
    let flow = cx.default_global::<K>().flow();
    let file = flow.file.clone();
    let decided = flow.decided.clone();
    let snapshots = flow.snapshots.clone();
    let task = cx.spawn(async move |cx| {
        let evaluation = cx
            .background_spawn(async move { evaluation::<K>(input, file, decided, &snapshots) })
            .await;
        cx.update(|cx| {
            let state = cx.global_mut::<K>();
            // Only those still given: one withdrawn meanwhile stays out.
            let evaluated = (evaluation.evaluated.into_iter())
                .filter(|evaluated| state.keeps(evaluated))
                .collect();
            let flow = state.flow_mut();
            flow.evaluated = evaluated;
            flow.entries = evaluation.entries;
            flow.kept = evaluation.kept;
            apply::<K>(cx);
            K::evaluated(cx);
        });
    });
    cx.global_mut::<K>().flow_mut().evaluating = Some(task);
}

/// What an evaluation found.
struct Evaluation<K: Kind> {
    evaluated: Vec<K::Evaluated>,
    /// The file's decisions.
    entries: BTreeMap<Key, Entry<K>>,
    kept: HashMap<Key, K::Kept>,
}

/// What [`evaluate`] works out: blocking. Snapshots each program's package
/// (its invocation's package hash is the snapshot's), then collects the
/// snapshots nothing keeps.
fn evaluation<K: Kind>(
    input: K::Input,
    file: Option<PathBuf>,
    decided: BTreeMap<Key, Entry<K>>,
    snapshots: &Snapshots,
) -> Evaluation<K> {
    let mut store = K::begin(snapshots, file.as_deref())
        .inspect_err(|error| log::warn!("no store for extension package snapshots: {error}"))
        .ok();
    let entries = file
        .map(|file| ConsentStore::<K::File>::new(file).load())
        .unwrap_or_default();
    let evaluated = K::work_out(input, store.as_mut());
    let mut kept = HashMap::new();
    for evaluated in &evaluated {
        let key = evaluated.key();
        if let Some(entry) = decided.get(&key).or_else(|| entries.get(&key))
            && entry.decision() == Decision::Granted
            && entry.invocation() != evaluated.invocation()
            && let Some(found) = K::kept(entry.invocation(), evaluated, store.as_mut())
        {
            kept.insert(key, found);
        }
    }
    let mut keep: HashSet<String> = (evaluated.iter())
        .map(|evaluated| evaluated.invocation().package_hash.clone())
        .collect();
    keep.extend(
        (decided.values().chain(entries.values()))
            .filter(|entry| entry.decision() == Decision::Granted)
            .map(|entry| entry.invocation().package_hash.clone()),
    );
    if let Some(mut store) = store {
        store.keep(keep);
        store.collect();
    }
    Evaluation {
        evaluated,
        entries,
        kept,
    }
}

/// Hands on the programs the decisions allow, with their grants, and lists
/// the others as pending: one with no decision, one declined, and one
/// granted other than what it runs now, which is handed on as granted, if
/// it can still run as granted ([`Kind::hand`]), until the user decides.
/// Only the first extension's program of a name is handed on, as only that
/// one is used, so a launch is checked against its own grant alone.
pub(crate) fn apply<K: Kind>(cx: &mut App) {
    let state = cx.default_global::<K>();
    let mut handed = Vec::new();
    let mut pending = Vec::new();
    let mut grants: HashMap<String, K::Grant> = HashMap::new();
    let flow = state.flow();
    for evaluated in &flow.evaluated {
        if !K::listed(evaluated) {
            continue;
        }
        let key = evaluated.key();
        let invocation = evaluated.invocation();
        let entry = flow.decision(&key).filter(|entry| K::holds(entry));
        let granted = match entry {
            Some(entry) if entry.invocation() == invocation => match entry.decision() {
                Decision::Granted => entry.invocation(),
                Decision::Declined => {
                    pending.push(K::ask(evaluated, None, true));
                    continue;
                }
            },
            // What was granted is handed on, if it still runs as granted,
            // until the user decides on the change.
            Some(entry) if entry.decision() == Decision::Granted => {
                pending.push(K::ask(evaluated, Some(entry.invocation().clone()), false));
                entry.invocation()
            }
            _ => {
                pending.push(K::ask(evaluated, None, false));
                continue;
            }
        };
        let Some((grant, spec)) = state.hand(evaluated, granted) else {
            continue;
        };
        let name = &key.1;
        if grants.contains_key(name) {
            log::warn!(
                "extension {}'s {} {name} is ignored: an earlier extension has one of that name",
                evaluated.extension_id(),
                K::PROGRAM,
            );
            continue;
        }
        grants.insert(name.clone(), grant);
        handed.push(Handed {
            invocation: granted.clone(),
            key,
            spec,
        });
    }
    let flow = state.flow_mut();
    flow.pending = pending;
    *lock(&flow.grants) = grants;
    K::handed(cx, handed);
    // Tells the views that follow the consents.
    gpui::BorrowAppContext::update_global::<K, _>(cx, |_, _| {});
}

/// The channel launches wake the app through, listened to the first time:
/// each wakes [`Kind::woken`] once, however many arrive meanwhile.
pub(crate) fn wake<K: Kind>(cx: &mut App) -> async_channel::Sender<()> {
    if let Some(wake) = &cx.default_global::<K>().flow().wake {
        return wake.clone();
    }
    let (sender, woken) = async_channel::unbounded::<()>();
    let task = cx.spawn(async move |cx| {
        while woken.recv().await.is_ok() {
            while woken.try_recv().is_ok() {}
            cx.update(K::woken);
        }
    });
    let flow = cx.global_mut::<K>().flow_mut();
    flow.wake = Some(sender.clone());
    flow.woken = Some(task);
    sender
}

/// `mutex`'s guard, a poisoned one's too.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
