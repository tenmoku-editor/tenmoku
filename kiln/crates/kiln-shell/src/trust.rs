// SPDX-License-Identifier: Apache-2.0

//! Workspace trust: whether a window's root folder may run its project's
//! code, such as through language servers that run build scripts.
//!
//! The decisions are kiln-core's [`TrustStore`], held in a global that
//! [`set_trust_file`] loads and every window shares; deciding writes the
//! decision off the main thread, and quitting waits for it. Each window's
//! host view holds a [`RootTrust`] for its root, follows the decisions
//! and emits [`TrustChanged`] when its root's trust changes. The first
//! time a folder is opened as one, it asks whether to trust it, with the
//! host's [`TrustPrompt`]. Any other folder's trust is the decision
//! [`decided`] gives it, which [`observe`] follows.
//!
//! A root, and a decision, is a folder's [`LocationKey`]: a local folder
//! by its canonical path, and a remote one by its URI, which inherits only
//! from its ancestors on its own host (see [`kiln_core::trust`]). A host
//! resolves a remote root as it can ([`RootTrust::resolve_location`]),
//! and its prompt may ask about one in words of its own
//! ([`TrustPrompt::remote`]). The path-taking calls ([`decide`],
//! [`decided`], [`decisions`]) are for local folders.
//!
//! ```ignore
//! impl TrustHost for Notes {
//!     fn root_trust(&mut self) -> &mut RootTrust {
//!         &mut self.trust
//!     }
//! }
//!
//! RootTrust::follow(&mut notes, window, cx);
//! RootTrust::resolve(&mut notes, Some(root), true, window, cx);
//! ```

use std::{
    cell::RefCell,
    collections::{BTreeMap, VecDeque},
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    sync::{Arc, Mutex, PoisonError},
};

use gpui::{
    App, AppContext as _, Context, EventEmitter, Global, PromptButton, PromptLevel, Subscription,
    Task, Window,
};
use kiln_core::{
    layout::LocationKey,
    trust::{Trust, TrustStore, canonical},
};
use kiln_l10n::{Text, text};

/// The host's root became trusted (`true`) or stopped being trusted
/// (`false`): see [`RootTrust::trusted`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrustChanged(pub bool);

/// The question and the detail a prompt asks about a remote folder with,
/// by its URI.
pub type RemoteText = dyn Fn(&str) -> (String, String);

/// What the trust prompt says: the question, the detail under it for the
/// folder asked about, and its two buttons. Each is resolved in the active
/// locale when the prompt shows, so a host builds this once.
pub struct TrustPrompt {
    pub question: Text,
    pub detail: Box<dyn Fn(&Path) -> String>,
    /// The question and the detail for a remote folder, by its URI; with
    /// none, a remote folder is asked about as a local one is, its URI as
    /// the folder.
    pub remote: Option<Box<RemoteText>>,
    pub trust: Text,
    pub dont_trust: Text,
}

impl TrustPrompt {
    /// A prompt asking `question`, with `detail` for a folder under it,
    /// and "Trust Folder" and "Don't Trust" buttons.
    pub fn new(question: impl Into<Text>, detail: impl Fn(&Path) -> String + 'static) -> Self {
        Self {
            question: question.into(),
            detail: Box::new(detail),
            remote: None,
            trust: text!("kiln-shell-trust-folder"),
            dont_trust: text!("kiln-shell-trust-dont"),
        }
    }

    /// Asks about a remote folder with the question and the detail
    /// `remote` gives for its URI, resolved when the prompt shows.
    pub fn remote(mut self, remote: impl Fn(&str) -> (String, String) + 'static) -> Self {
        self.remote = Some(Box::new(remote));
        self
    }

    /// The question and the detail for the folder at `folder`, in the
    /// active locale: what the prompt asking about it says.
    pub fn text(&self, folder: &LocationKey) -> (String, String) {
        match (folder, &self.remote) {
            (LocationKey::Remote(uri), Some(remote)) => remote(uri),
            _ => (
                self.question.resolve().to_string(),
                (self.detail)(Path::new(folder.text())),
            ),
        }
    }
}

/// The decisions, and where they're written.
#[derive(Default)]
struct TrustState {
    store: TrustStore,
    /// The trust file: `None` until [`set_trust_file`], when decisions last
    /// the session and no prompt is shown.
    path: Option<PathBuf>,
    writes: Arc<Mutex<Writes>>,
    /// The running writer, which quitting waits for.
    writer: Rc<RefCell<Option<Task<()>>>>,
    /// Each host's restricted mode, swept as each decision is made: GPUI
    /// tells observers once per update however many decisions it held, so
    /// a flip and its undoing in one update would be seen as neither.
    restrictions: Rc<RefCell<Vec<Weak<RefCell<Restriction>>>>>,
}

impl Global for TrustState {}

impl TrustState {
    /// Whether a host whose resolved root is `root` is restricted under
    /// these decisions: see [`RootTrust::restricted`].
    fn restricts(&self, root: Option<&LocationKey>) -> bool {
        self.path.is_some()
            && root.is_some_and(|root| self.store.trust_of_location(root) != Trust::Trusted)
    }

    /// Records each host's flip under the decisions as they are now, and
    /// forgets the hosts gone.
    fn sweep(&self) {
        self.restrictions.borrow_mut().retain(|restriction| {
            let Some(restriction) = restriction.upgrade() else {
                return false;
            };
            restriction.borrow_mut().track(self);
            true
        });
    }
}

/// A host's restricted mode as its decisions were made, and the flips not
/// yet told to it ([`TrustHost::restricted_changed`]).
#[derive(Default)]
struct Restriction {
    /// Its resolved root.
    root: Option<LocationKey>,
    /// Whether it was last restricted.
    restricted: bool,
    /// Each flip since it was last told, in order.
    flips: VecDeque<bool>,
    /// Its flips are being told: one a hook's call causes waits behind
    /// those still to tell.
    telling: bool,
    /// It's in [`TrustState::restrictions`].
    registered: bool,
}

impl Restriction {
    /// Records a flip, if `state` flips it.
    fn track(&mut self, state: &TrustState) {
        let restricted = state.restricts(self.root.as_ref());
        if restricted != self.restricted {
            self.restricted = restricted;
            self.flips.push_back(restricted);
        }
    }
}

/// The decisions still to write to the trust file, by one writer at a
/// time. Each write applies them to the file as it is then, so the
/// decisions another process wrote meanwhile are kept, even for a folder
/// decided here earlier and written already.
#[derive(Default)]
struct Writes {
    /// The trust file.
    path: Option<PathBuf>,
    /// Each folder decided and not written yet: the decision, and its
    /// number, which tells a newer decision from the one being written.
    pending: BTreeMap<LocationKey, (bool, u64)>,
    numbered: u64,
    /// A writer is running, and will write what's pending.
    running: bool,
}

/// Reads the trust file at `path` as it is now (one gone bad stays as it
/// is), applies `decisions` and writes it back, all under the store's
/// lock so another process's write can't be lost. A failure is logged:
/// the decisions hold for the session.
fn write(path: &Path, decisions: &BTreeMap<LocationKey, (bool, u64)>) {
    let updated = TrustStore::update(path, |store| {
        for (folder, &(trusted, _)) in decisions {
            store.decide_location(folder, trusted);
            if folder.text().to_str().is_none() {
                log::error!(
                    "{} isn't UTF-8, so its trust can't be saved; it holds for this session",
                    folder.text().display()
                );
            }
        }
    });
    if let Err(error) = updated {
        log::error!(
            "can't save trust decisions in {}: {error}; they hold for this session",
            path.display()
        );
    }
}

/// Loads the trust decisions from `path`, on this thread, and turns
/// prompting on: from now on a host asks about a folder opened for the
/// first time, and each decision is written to `path`. Until this is
/// called, decisions last the session, nothing is asked, and every folder
/// is untrusted.
pub fn set_trust_file(cx: &mut App, path: PathBuf) {
    let (writes, writer, restrictions) = cx
        .try_global::<TrustState>()
        .map(|state| {
            let restrictions = state.restrictions.clone();
            (state.writes.clone(), state.writer.clone(), restrictions)
        })
        .unwrap_or_default();
    {
        // Decisions not written yet were for the old file.
        let mut writes = lock(&writes);
        writes.path = Some(path.clone());
        writes.pending.clear();
    }
    cx.set_global(TrustState {
        store: TrustStore::load(&path),
        path: Some(path),
        writes,
        writer,
        restrictions,
    });
    cx.global::<TrustState>().sweep();
}

/// Holds the session's decisions unless [`set_trust_file`] came first,
/// and has quitting wait for a write under way. Call once, at startup.
pub fn init(cx: &mut App) {
    if !cx.has_global::<TrustState>() {
        cx.set_global(TrustState::default());
    }
    cx.on_app_quit(|cx| {
        let writer = cx
            .try_global::<TrustState>()
            .and_then(|state| state.writer.take());
        async move {
            if let Some(writer) = writer {
                writer.await;
            }
        }
    })
    .detach();
}

/// Records whether canonical folder `folder` is trusted, for every window
/// at once, and writes it off the main thread, if there's a trust file.
/// A failed write is logged; the decision still holds for the session.
pub fn decide(folder: &Path, trusted: bool, cx: &mut App) {
    decide_location(&LocationKey::Local(folder.to_owned()), trusted, cx);
}

/// Records whether the folder at `folder` is trusted, as [`decide`] does.
pub fn decide_location(folder: &LocationKey, trusted: bool, cx: &mut App) {
    if !cx.has_global::<TrustState>() {
        return;
    }
    let state = cx.global_mut::<TrustState>();
    state.store.decide_location(folder, trusted);
    state.sweep();
    if state.path.is_none() {
        return;
    }
    let (writes, writer) = (state.writes.clone(), state.writer.clone());
    {
        let mut writes = lock(&writes);
        writes.numbered += 1;
        let number = writes.numbered;
        writes.pending.insert(folder.to_owned(), (trusted, number));
        if writes.running {
            return;
        }
        writes.running = true;
    }
    let task = cx.background_spawn(async move {
        loop {
            let (path, decisions) = {
                let mut writes = lock(&writes);
                match writes.path.clone() {
                    Some(path) if !writes.pending.is_empty() => (path, writes.pending.clone()),
                    _ => {
                        writes.running = false;
                        return;
                    }
                }
            };
            write(&path, &decisions);
            // Written, or failed for the session: not again, unless decided
            // anew meanwhile.
            let mut writes = lock(&writes);
            for (folder, (_, number)) in decisions {
                if writes
                    .pending
                    .get(&folder)
                    .is_some_and(|&(_, n)| n == number)
                {
                    writes.pending.remove(&folder);
                }
            }
        }
    });
    writer.replace(Some(task));
}

/// The decision recorded for canonical path `path`, or for its nearest
/// decided ancestor: `None` if neither it nor an ancestor has one. No I/O.
pub fn decided(path: &Path, cx: &App) -> Option<bool> {
    trust_of(cx.try_global::<TrustState>()?.store.trust_of(path))
}

/// The decision recorded for canonical path `path` itself, not inherited
/// from an ancestor: `None` if it has none of its own, though an ancestor
/// may. A folder trusted only by an ancestor's decision was never shown
/// to the user as itself. No I/O.
pub fn decided_itself(path: &Path, cx: &App) -> Option<bool> {
    cx.try_global::<TrustState>()?.store.decided(path)
}

/// The decision recorded for the folder at `folder`, or for its nearest
/// decided ancestor (a remote one's on its own host): `None` if neither it
/// nor an ancestor has one. No I/O.
pub fn decided_location(folder: &LocationKey, cx: &App) -> Option<bool> {
    trust_of(
        cx.try_global::<TrustState>()?
            .store
            .trust_of_location(folder),
    )
}

/// The decision recorded for the folder at `folder` itself, as
/// [`decided_itself`] has it. No I/O.
pub fn decided_location_itself(folder: &LocationKey, cx: &App) -> Option<bool> {
    cx.try_global::<TrustState>()?
        .store
        .decided_location(folder)
}

/// The decisions as they are now, as [`decided_location`] gives them, for
/// a check off the main thread or without the app; they don't follow
/// later ones ([`observe`] does).
pub fn location_decisions(
    cx: &App,
) -> impl Fn(&LocationKey) -> Option<bool> + Send + Sync + 'static + use<> {
    let store = cx
        .try_global::<TrustState>()
        .map(|state| state.store.clone());
    move |folder| trust_of(store.as_ref()?.trust_of_location(folder))
}

/// The decisions as they are now, as [`decided`] gives them, for a check
/// off the main thread or without the app; they don't follow later ones
/// ([`observe`] does).
pub fn decisions(cx: &App) -> impl Fn(&Path) -> Option<bool> + Send + Sync + 'static {
    let store = cx
        .try_global::<TrustState>()
        .map(|state| state.store.clone());
    move |path| trust_of(store.as_ref()?.trust_of(path))
}

/// Calls `changed` on `host` whenever a decision may have changed, any
/// folder's, in any window, for as long as the subscription is held.
pub fn observe<H: 'static>(
    cx: &mut Context<H>,
    mut changed: impl FnMut(&mut H, &mut Context<H>) + 'static,
) -> Subscription {
    cx.observe_global::<TrustState>(move |host, cx| changed(host, cx))
}

/// A local root's canonical path; a remote one as it is.
fn local_canonical(root: LocationKey) -> LocationKey {
    match root {
        LocationKey::Local(path) => LocationKey::Local(canonical(&path)),
        remote => remote,
    }
}

fn trust_of(trust: Trust) -> Option<bool> {
    match trust {
        Trust::Trusted => Some(true),
        Trust::Untrusted => Some(false),
        Trust::Undecided => None,
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A view holding a [`RootTrust`]: it emits [`TrustChanged`] for it.
pub trait TrustHost: EventEmitter<TrustChanged> + Sized + 'static {
    fn root_trust(&mut self) -> &mut RootTrust;

    /// The root's decision, its own or its nearest decided ancestor's,
    /// settled: once the root is resolved, and again each time it changes
    /// (`None` is undecided). A host may show what that means here, as a
    /// restricted-mode notice. Nothing by default.
    fn root_decided(&mut self, decided: Option<bool>, window: &mut Window, cx: &mut Context<Self>) {
        let _ = (decided, window, cx);
    }

    /// The root's resolution failed, for the `failures`th time since it
    /// became the root: it stays unresolved, so untrusted, until the host
    /// calls [`RootTrust::retry`], as soon as what it's resolved through
    /// can answer, which may be now. Every failure is told, so a retry
    /// asked for while an attempt was still under way (which does
    /// nothing) is never the last. Nothing by default.
    fn root_unresolved(&mut self, failures: u32, window: &mut Window, cx: &mut Context<Self>) {
        let _ = (failures, window, cx);
    }

    /// [`RootTrust::restricted`] flipped to `restricted`: as the root
    /// resolves, as a decision is made for it in this window or another,
    /// as the trust file is set, or as a new root comes. Called once per
    /// flip, so never as a trusted root resolves. Nothing by default.
    ///
    /// Each flip is told, in order, even one undone within the same update
    /// (a folder trusted and untrusted again at once), once the decisions'
    /// observers run; [`RootTrust::restricted`] already says what's so.
    fn restricted_changed(
        &mut self,
        restricted: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let _ = (restricted, window, cx);
    }
}

/// A host's root folder, as trust sees it.
pub struct RootTrust {
    prompt: Rc<TrustPrompt>,
    /// Bumped with each new root, so a resolution for an old one lands
    /// nowhere.
    generation: u64,
    /// There's a root.
    rooted: bool,
    /// The root's location, once resolved (a local one's canonical path),
    /// and whether it was opened as a folder (not as a file's parent),
    /// which is when it's prompted for.
    resolved: Option<(LocationKey, bool)>,
    /// A decision made before the root was resolved, for it.
    pending: Option<bool>,
    /// What [`RootTrust::trusted`] last said.
    trusted: bool,
    /// The folder the prompt that shows asks about.
    asking: Option<LocationKey>,
    /// The root, and whether it was opened as a folder, whose resolution
    /// failed: [`RootTrust::retry`] tries it again.
    unresolved: Option<(LocationKey, bool)>,
    /// The resolved root's decision last given to
    /// [`TrustHost::root_decided`].
    reported: Option<Option<bool>>,
    /// What has [`RootTrust::retry`] called, held as long as the root.
    retrying: Option<Subscription>,
    /// The root's resolutions that failed.
    failures: u32,
    /// Its restricted mode, followed decision by decision.
    restriction: Rc<RefCell<Restriction>>,
    _observer: Option<Subscription>,
}

impl RootTrust {
    /// No root yet, asking with `prompt` once one is resolved.
    pub fn new(prompt: TrustPrompt) -> Self {
        Self {
            prompt: Rc::new(prompt),
            generation: 0,
            rooted: false,
            resolved: None,
            pending: None,
            trusted: false,
            asking: None,
            unresolved: None,
            reported: None,
            retrying: None,
            failures: 0,
            restriction: Rc::default(),
            _observer: None,
        }
    }

    /// Whether the root is trusted: true only once its location is
    /// resolved and is `Trusted`, its own decision or its nearest decided
    /// ancestor's.
    pub fn trusted(&self) -> bool {
        self.trusted
    }

    /// Whether the host is in restricted mode: its root is resolved, a
    /// trust file is set ([`set_trust_file`]), and the root isn't
    /// `Trusted`, being undecided or `Untrusted` by its own decision or its
    /// nearest decided ancestor's. False with no root and before the root
    /// resolves, so a trusted folder never shows as restricted, and false
    /// without a trust file, where nothing is ever asked.
    /// [`TrustHost::restricted_changed`] is told each time it flips.
    pub fn restricted(&self, cx: &App) -> bool {
        let root = self.folder();
        cx.try_global::<TrustState>()
            .is_some_and(|state| state.restricts(root))
    }

    /// The root's location, once resolved (a local one's canonical path).
    pub fn folder(&self) -> Option<&LocationKey> {
        self.resolved.as_ref().map(|(folder, _)| folder)
    }

    /// Whether the prompt asking whether to trust a folder shows, the one
    /// asked the first time a folder is opened as one. The folder it asks
    /// about may no longer be the root.
    pub fn asking(&self) -> bool {
        self.asking.is_some()
    }

    /// Has `host` follow the decisions, wherever they're made; call once,
    /// as it's made.
    pub fn follow<H: TrustHost>(host: &mut H, window: &mut Window, cx: &mut Context<H>) {
        let observer = cx.observe_global_in::<TrustState>(window, |host, window, cx| {
            Self::changed(host, cx);
            Self::flip(host, window, cx);
            Self::settle(host, window, cx);
            Self::ask(host, window, cx);
        });
        host.root_trust()._observer = Some(observer);
    }

    /// Resolves the trust of `host`'s new root, `root`, opened as a folder
    /// if `as_folder` (else as a file's parent), off the main thread; it's
    /// untrusted until then. Then asks about it, if that's due.
    pub fn resolve<H: TrustHost>(
        host: &mut H,
        root: Option<PathBuf>,
        as_folder: bool,
        window: &mut Window,
        cx: &mut Context<H>,
    ) {
        let root = root.map(LocationKey::Local);
        let canonical = |root| Some(local_canonical(root));
        Self::resolve_location(host, root, as_folder, canonical, window, cx);
    }

    /// [`resolve`](Self::resolve)s the root at `root`, a location, which
    /// `canonical` resolves off the main thread: a local folder to its
    /// canonical path ([`canonical`]), and a remote one as its host has it.
    /// If `canonical` can't (`None`: its host is out of reach, say), the
    /// root stays unresolved, so untrusted, unasked about, and a decision
    /// made for it pending, until [`retry`](Self::retry) resolves it.
    pub fn resolve_location<H: TrustHost>(
        host: &mut H,
        root: Option<LocationKey>,
        as_folder: bool,
        canonical: impl FnOnce(LocationKey) -> Option<LocationKey> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<H>,
    ) {
        let trust = host.root_trust();
        trust.generation += 1;
        trust.resolved = None;
        trust.pending = None;
        trust.unresolved = None;
        trust.reported = None;
        trust.retrying = None;
        trust.failures = 0;
        trust.rooted = root.is_some();
        Self::changed(host, cx);
        Self::flip(host, window, cx);
        if let Some(root) = root {
            Self::attempt(host, root, as_folder, canonical, window, cx);
        }
    }

    /// Tries again to resolve a root whose resolution failed, with
    /// `canonical` as [`resolve_location`](Self::resolve_location) takes it;
    /// nothing if there's none, as while an attempt is under way, whose
    /// failure is told ([`TrustHost::root_unresolved`]).
    pub fn retry<H: TrustHost>(
        host: &mut H,
        canonical: impl FnOnce(LocationKey) -> Option<LocationKey> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<H>,
    ) {
        if let Some((root, as_folder)) = host.root_trust().unresolved.take() {
            Self::attempt(host, root, as_folder, canonical, window, cx);
        }
    }

    /// Holds `retrying`, what calls [`retry`](Self::retry), until the next
    /// root.
    pub fn retry_with(&mut self, retrying: Subscription) {
        self.retrying = Some(retrying);
    }

    /// Resolves `root` off the main thread, for the root as it is now.
    fn attempt<H: TrustHost>(
        host: &mut H,
        root: LocationKey,
        as_folder: bool,
        canonical: impl FnOnce(LocationKey) -> Option<LocationKey> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<H>,
    ) {
        let generation = host.root_trust().generation;
        let given = root.clone();
        let resolved = cx.background_spawn(async move { canonical(root) });
        cx.spawn_in(window, async move |host, cx| {
            let resolved = resolved.await;
            host.update_in(cx, |host, window, cx| {
                let trust = host.root_trust();
                if trust.generation != generation {
                    return;
                }
                let Some(resolved) = resolved else {
                    trust.unresolved = Some((given, as_folder));
                    trust.failures += 1;
                    let failures = trust.failures;
                    host.root_unresolved(failures, window, cx);
                    return;
                };
                trust.resolved = Some((resolved.clone(), as_folder));
                if let Some(trusted) = trust.pending.take() {
                    decide_location(&resolved, trusted, cx);
                }
                Self::changed(host, cx);
                Self::flip(host, window, cx);
                Self::settle(host, window, cx);
                Self::ask(host, window, cx);
            })
            .ok();
        })
        .detach();
    }

    /// Records whether `host`'s root is trusted, for every window. One
    /// before the root is resolved applies once it is; with no root it
    /// does nothing.
    pub fn set_trusted<H: TrustHost>(host: &mut H, trusted: bool, cx: &mut Context<H>) {
        let trust = host.root_trust();
        if !trust.rooted {
            return;
        }
        match &trust.resolved {
            Some((folder, _)) => {
                let folder = folder.clone();
                decide_location(&folder, trusted, cx);
                Self::changed(host, cx);
            }
            None => trust.pending = Some(trusted),
        }
    }

    fn trust_of_root(&self, cx: &App) -> bool {
        let (Some((root, _)), Some(state)) = (&self.resolved, cx.try_global::<TrustState>()) else {
            return false;
        };
        state.store.trust_of_location(root) == Trust::Trusted
    }

    /// Tells `host` the resolved root's decision, if it changed since it
    /// was last told ([`TrustHost::root_decided`]).
    fn settle<H: TrustHost>(host: &mut H, window: &mut Window, cx: &mut Context<H>) {
        let trust = host.root_trust();
        let Some((root, _)) = &trust.resolved else {
            return;
        };
        let decided = decided_location(root, cx);
        if trust.reported == Some(decided) {
            return;
        }
        trust.reported = Some(decided);
        host.root_decided(decided, window, cx);
    }

    /// Tells `host` each flip of [`restricted`](Self::restricted) since it
    /// was last told ([`TrustHost::restricted_changed`]): those the
    /// decisions made meanwhile recorded, in order, then its root's own.
    /// One the hook's call causes (a new root, say) is told after those
    /// still to tell, by the call already telling them.
    fn flip<H: TrustHost>(host: &mut H, window: &mut Window, cx: &mut Context<H>) {
        let trust = host.root_trust();
        let root = trust.folder().cloned();
        let restriction = trust.restriction.clone();
        {
            let mut tracked = restriction.borrow_mut();
            tracked.root = root;
            if let Some(state) = cx.try_global::<TrustState>() {
                if !tracked.registered {
                    tracked.registered = true;
                    let weak = Rc::downgrade(&restriction);
                    state.restrictions.borrow_mut().push(weak);
                }
                tracked.track(state);
            }
            if tracked.telling || tracked.flips.is_empty() {
                return;
            }
            tracked.telling = true;
        }
        cx.notify();
        loop {
            let next = {
                let mut tracked = restriction.borrow_mut();
                let next = tracked.flips.pop_front();
                tracked.telling = next.is_some();
                next
            };
            let Some(restricted) = next else {
                return;
            };
            host.restricted_changed(restricted, window, cx);
        }
    }

    /// Emits [`TrustChanged`] if the root's trust changed.
    fn changed<H: TrustHost>(host: &mut H, cx: &mut Context<H>) {
        let trust = host.root_trust();
        let trusted = trust.trust_of_root(cx);
        if trusted != trust.trusted {
            trust.trusted = trusted;
            cx.emit(TrustChanged(trusted));
            cx.notify();
        }
    }

    /// Asks whether to trust the root, if prompting is on, the root is
    /// resolved and undecided, it was opened as a folder, and no prompt
    /// shows already. The answer applies to the folder asked about, even if
    /// the root has changed since; the new root is then asked about if
    /// it's undecided. Escape is "Don't Trust", and is remembered too.
    fn ask<H: TrustHost>(host: &mut H, window: &mut Window, cx: &mut Context<H>) {
        let Some(state) = cx.try_global::<TrustState>() else {
            return;
        };
        let trust = host.root_trust();
        let Some((folder, true)) = &trust.resolved else {
            return;
        };
        if state.path.is_none()
            || trust.asking.is_some()
            || state.store.trust_of_location(folder) != Trust::Undecided
        {
            return;
        }
        let folder = folder.clone();
        let prompt = trust.prompt.clone();
        let (question, detail) = prompt.text(&folder);
        let buttons = [
            PromptButton::ok(prompt.trust.resolve()),
            PromptButton::cancel(prompt.dont_trust.resolve()),
        ];
        let answer = window.prompt(PromptLevel::Warning, &question, Some(&detail), &buttons, cx);
        trust.asking = Some(folder.clone());
        cx.notify();
        cx.spawn_in(window, async move |host, cx| {
            let answer = answer.await;
            host.update_in(cx, |host, window, cx| {
                host.root_trust().asking = None;
                cx.notify();
                // Gone without an answer (the window closed): nothing
                // is decided. Nor is a folder given a decision of its
                // own meanwhile (in another window, say): that one
                // stands. One an ancestor got doesn't count.
                let undecided = cx
                    .try_global::<TrustState>()
                    .is_some_and(|state| state.store.decided_location(&folder).is_none());
                if let Ok(button) = answer
                    && undecided
                {
                    decide_location(&folder, button == 0, cx);
                }
                Self::changed(host, cx);
                Self::flip(host, window, cx);
                Self::ask(host, window, cx);
            })
            .ok();
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use gpui::{
        Context, Entity, EventEmitter, IntoElement, Render, TestAppContext, VisualTestContext,
        Window, div,
    };
    use kiln_core::layout::LocationKey;

    use super::{
        RootTrust, TrustChanged, TrustHost, TrustPrompt, decide, decide_location, decided,
        decided_itself, decisions, init,
    };

    /// A view whose root resolves as a test says, and the decisions
    /// [`TrustHost::root_decided`] gave it.
    struct Host {
        trust: RootTrust,
        decided: Vec<Option<bool>>,
        /// The failures [`TrustHost::root_unresolved`] was told of.
        failed: Vec<u32>,
    }

    impl EventEmitter<TrustChanged> for Host {}

    impl TrustHost for Host {
        fn root_trust(&mut self) -> &mut RootTrust {
            &mut self.trust
        }

        fn root_decided(&mut self, decided: Option<bool>, _: &mut Window, _: &mut Context<Self>) {
            self.decided.push(decided);
        }

        fn root_unresolved(&mut self, failures: u32, _: &mut Window, _: &mut Context<Self>) {
            self.failed.push(failures);
        }
    }

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    const ROOT: &str = "ssh://neon/home/me/src/app";

    fn remote(uri: &str) -> LocationKey {
        LocationKey::Remote(uri.into())
    }

    /// A host on [`ROOT`], whose resolution `resolves` decides.
    fn opened(
        resolves: Option<&'static str>,
        cx: &mut TestAppContext,
    ) -> (Entity<Host>, VisualTestContext) {
        cx.update(init);
        let window = cx.add_window(move |window, cx| {
            let prompt =
                TrustPrompt::new(kiln_l10n::Text::verbatim("Trust it?"), |_| String::new());
            let mut host = Host {
                trust: RootTrust::new(prompt),
                decided: Vec::new(),
                failed: Vec::new(),
            };
            RootTrust::follow(&mut host, window, cx);
            let canonical = move |_| resolves.map(remote);
            RootTrust::resolve_location(&mut host, Some(remote(ROOT)), true, canonical, window, cx);
            host
        });
        let host = window.root(cx).unwrap();
        let cx = VisualTestContext::from_window(*window, cx);
        (host, cx)
    }

    #[gpui::test]
    fn a_root_that_cant_be_resolved_stays_untrusted_under_a_trusted_ancestor(
        cx: &mut TestAppContext,
    ) {
        let (host, mut window) = opened(None, cx);
        window.update(|_, cx| decide_location(&remote("ssh://neon/home/me"), true, cx));
        window.run_until_parked();
        host.read_with(&window, |host, _| {
            assert!(!host.trust.trusted());
            assert!(host.decided.is_empty(), "{:?}", host.decided);
        });
    }

    #[gpui::test]
    fn a_failed_resolution_is_tried_again_by_retry(cx: &mut TestAppContext) {
        let (host, mut window) = opened(None, cx);
        window.run_until_parked();
        // Decided while unresolved: it waits for the root.
        host.update(&mut window, |host, cx| {
            RootTrust::set_trusted(host, true, cx)
        });
        window.update(|window, cx| {
            host.update(cx, |host, cx| {
                RootTrust::retry(host, |_| Some(remote(ROOT)), window, cx)
            })
        });
        window.run_until_parked();
        host.read_with(&window, |host, _| {
            assert!(host.trust.trusted());
            assert_eq!(host.decided, vec![Some(true)]);
        });
    }

    #[gpui::test]
    fn each_failed_resolution_is_told_after_a_retry_asked_too_soon(cx: &mut TestAppContext) {
        let (host, mut window) = opened(None, cx);
        // Asked for while the first attempt is under way: nothing to retry.
        window.update(|window, cx| {
            host.update(cx, |host, cx| {
                RootTrust::retry(host, |_| Some(remote(ROOT)), window, cx)
            })
        });
        window.run_until_parked();
        host.read_with(&window, |host, _| {
            assert!(!host.trust.trusted());
            assert_eq!(host.failed, vec![1]);
        });
        // Told, the host retries, and fails again: told again.
        window.update(|window, cx| {
            host.update(cx, |host, cx| RootTrust::retry(host, |_| None, window, cx))
        });
        window.run_until_parked();
        host.read_with(&window, |host, _| assert_eq!(host.failed, vec![1, 2]));
    }

    #[gpui::test]
    fn the_hosts_told_the_roots_decision_as_it_settles(cx: &mut TestAppContext) {
        let (host, mut window) = opened(Some(ROOT), cx);
        window.run_until_parked();
        window.update(|_, cx| decide_location(&remote(ROOT), false, cx));
        window.run_until_parked();
        // Again, unchanged: not told twice.
        window.update(|_, cx| decide_location(&remote(ROOT), false, cx));
        window.run_until_parked();
        host.read_with(&window, |host, _| {
            assert_eq!(host.decided, vec![None, Some(false)]);
        });
    }

    #[gpui::test]
    fn decided_is_the_nearest_decided_ancestors(cx: &mut TestAppContext) {
        cx.update(|cx| {
            assert_eq!(decided(Path::new("/t"), cx), None, "no decisions yet");
            init(cx);
            decide(Path::new("/t"), true, cx);
            decide(Path::new("/t/w/no"), false, cx);
            let snapshot = decisions(cx);
            for (path, expected) in [
                ("/t", Some(true)),
                ("/t/other/src", Some(true)),
                ("/t/w/no", Some(false)),
                ("/t/w/no/deeper", Some(false)),
                ("/t/w", Some(true)),
                // By components: `/tt` isn't under `/t`.
                ("/tt", None),
                ("/", None),
            ] {
                assert_eq!(decided(Path::new(path), cx), expected, "{path}");
                assert_eq!(snapshot(Path::new(path)), expected, "{path}");
            }
            // The snapshot keeps the decisions it was taken with.
            decide(Path::new("/tt"), true, cx);
            assert_eq!(decided(Path::new("/tt/x"), cx), Some(true));
            assert_eq!(snapshot(Path::new("/tt/x")), None);
        });
    }

    #[gpui::test]
    fn decided_itself_is_the_folders_own_decision(cx: &mut TestAppContext) {
        cx.update(|cx| {
            assert_eq!(
                decided_itself(Path::new("/t"), cx),
                None,
                "no decisions yet"
            );
            init(cx);
            decide(Path::new("/t"), true, cx);
            decide(Path::new("/t/w/no"), false, cx);
            for (path, expected) in [
                ("/t", Some(true)),
                ("/t/w/no", Some(false)),
                // Trusted, but only by `/t`'s decision.
                ("/t/w", None),
                ("/t/w/no/deeper", None),
                ("/tt", None),
            ] {
                assert_eq!(decided_itself(Path::new(path), cx), expected, "{path}");
            }
        });
    }
}
