//! Language features plugins provide: completion, resolve, hover and signature help.
//!
//! A plugin with `language` and `buffer.read` registers providers, each for languages and
//! features. The app-wide [`Languages`] keeps them, and asks one by calling the plugin's
//! `language-handler` through the [`LanguageHandle`] the host binds to each load. The host
//! routes a provider as a trailing add-on language server (fe-lsp's external sources).
//!
//! - **Owners.** Each item is owned by its provider's plugin, provider id and load. A
//!   follow-up (resolve, the item's command) is sent only while that load runs; after a reload
//!   it reaches nothing, and the item stays as it was. Every call carries a [`Wanted`] check
//!   that the host makes again at each wait on its way to the plugin, last on the plugin's own
//!   thread just before the plugin runs it.
//! - **Edits.** The host derives an item's edit from its [`Replace`]: the host's
//!   [`completion_span`], found in the buffer by the editor's own word logic, an empty range at
//!   the caret, or a range the plugin names. Without `buffer.write` the edit has to be one of
//!   the first two, and the item may have no additional edits; any other item is dropped. A
//!   resolved item is checked again against the same span, and one that fails falls back to the
//!   item as answered.
//! - **Limits.** An answer is cut to [`MAX_ITEMS`] items, [`MAX_HOVER_BYTES`] of markdown and
//!   [`MAX_SIGNATURES`] signatures; an item over [`MAX_ITEM_BYTES`], or with a range off a char
//!   boundary or past the text, is dropped. Each is logged once per load.
//! - **Coalescing.** One call per provider, load and feature is under way at once. A request
//!   takes its place in line ([`Languages::queue`]) when it is made, before any thread runs
//!   it; a request made meanwhile waits behind the call under way, and a newer one replaces it,
//!   so it answers nothing: typing never builds a queue. A request that is cancelled (its
//!   [`Cancel`] dropped), passes its deadline, or whose load goes while it waits never reaches
//!   the plugin, and the answer to one whose load went while it ran is dropped.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use fe_buffer::Text;
use kiln_command::capability::{Capability, Grants};
use kiln_plugin::bindings::{Error, unimplemented};
use kiln_plugin::runner::CallError;

use crate::HostState;
use crate::fastedit::editor::language::Host;
pub use crate::fastedit::editor::language::{
    At, CompletionItem, CompletionKind, CompletionList, Features, HoverText, Provider, Replace,
    Signature, Signatures,
};
use kiln_plugin::bindings::kiln::extension::types::Range as WireRange;

/// The most completion items one answer keeps.
pub const MAX_ITEMS: usize = 2_000;
/// The most bytes one completion item may carry: all its strings, and [`ELEMENT_BYTES`] for
/// each commit character and additional edit.
pub const MAX_ITEM_BYTES: usize = 64 * 1024;
/// What each element of an item's lists counts toward [`MAX_ITEM_BYTES`] beside its text, so
/// that many empty ones don't pass as nothing.
pub const ELEMENT_BYTES: usize = 32;
/// The most bytes of hover markdown one answer keeps.
pub const MAX_HOVER_BYTES: usize = 64 * 1024;
/// The most signatures one answer keeps.
pub const MAX_SIGNATURES: usize = 16;
/// The most providers one plugin may register.
pub const MAX_PROVIDERS: usize = 16;

/// A call into a plugin's `language-handler`, or of an item's command.
#[derive(Clone, Debug)]
pub enum LanguageCall {
    Complete {
        provider: String,
        at: At,
        trigger: Option<String>,
    },
    Resolve {
        provider: String,
        item: Box<CompletionItem>,
    },
    Hover {
        provider: String,
        at: At,
    },
    SignatureHelp {
        provider: String,
        at: At,
        trigger: Option<String>,
    },
    /// An item's command, one of the plugin's own, run with no arguments (`{}`).
    RunCommand {
        id: String,
    },
}

impl LanguageCall {
    /// The reply to this call that the plugin answered `error`: what a host answers for a
    /// plugin it can't ask, without unloading it.
    pub fn refused(&self, error: Error) -> LanguageReply {
        match self {
            Self::Complete { .. } => LanguageReply::Complete(Err(error)),
            Self::Resolve { .. } => LanguageReply::Resolve(Err(error)),
            Self::Hover { .. } => LanguageReply::Hover(Err(error)),
            Self::SignatureHelp { .. } => LanguageReply::SignatureHelp(Err(error)),
            Self::RunCommand { .. } => LanguageReply::RunCommand(Err(error)),
        }
    }
}

/// What a [`LanguageCall`] returned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LanguageReply {
    Complete(Result<CompletionList, Error>),
    Resolve(Result<Box<CompletionItem>, Error>),
    Hover(Result<Option<HoverText>, Error>),
    SignatureHelp(Result<Option<Signatures>, Error>),
    RunCommand(Result<(), Error>),
}

/// Whether a call is still wanted: not cancelled, nor past its deadline, and its load still
/// the plugin's current one. It may change at any time, and is cheap to ask.
pub type Wanted = Arc<dyn Fn() -> bool + Send + Sync>;

/// Runs [`LanguageCall`]s on one load of a plugin, under its call deadline: a call that fails
/// unloads the plugin, as any call does.
pub trait LanguagePlugin: Send {
    /// Runs `call`, unless `wanted` no longer holds by the time the plugin comes to run it:
    /// then `Ok(None)`, and the plugin never sees it. A host asks `wanted` after each wait on
    /// the way (for the plugin, behind its other calls and events), last just before it runs.
    fn call_language(
        &mut self,
        call: LanguageCall,
        wanted: &Wanted,
    ) -> Result<Option<LanguageReply>, CallError>;
}

/// A load of a plugin, as its providers are asked and its items' commands run.
pub type LanguageHandle = Arc<Mutex<dyn LanguagePlugin>>;

/// Who answered: a provider of one load of a plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Owner {
    pub plugin: String,
    pub provider: String,
    pub load: u64,
}

/// A registered provider, with its owner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Registered {
    pub owner: Owner,
    pub provider: Provider,
}

/// An edit, in bytes of the request's version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub range: Range<usize>,
    pub text: String,
}

/// A completion item the host admitted.
#[derive(Clone, Debug)]
pub struct Item {
    /// As answered, or as resolved once that passed the host's checks.
    pub item: CompletionItem,
    /// Its main edit, as the host derived it.
    pub edit: Edit,
    pub additional_edits: Vec<Edit>,
    pub owner: Owner,
    /// What it was checked against, and is checked against again when resolved.
    asked: Asked,
}

/// The request an item answered.
#[derive(Clone, Debug)]
struct Asked {
    text: Text,
    caret: usize,
    span: Range<usize>,
    may_write: bool,
}

/// A provider's admitted list.
#[derive(Clone, Debug)]
pub struct Completions {
    pub incomplete: bool,
    pub items: Vec<Item>,
}

/// The host's completion span at `caret`: the run of word chars (as the editor's completion
/// menu counts them) that touches the caret, from its start to the caret. It is what the user
/// typed, which the menu filters by and accepting any item replaces anyway.
pub fn completion_span(text: &Text, caret: usize) -> Range<usize> {
    let word = fe_editor::word_completion::word_at(text, caret);
    word.start.min(caret)..caret
}

/// Which call a request is for: each has its own line per provider and load.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Request {
    Complete,
    Resolve,
    Hover,
    SignatureHelp,
}

/// A coalescing slot's key: plugin, provider, load and request.
type SlotKey = (String, String, u64, Request);

/// A request's place in its provider's line, taken when the request was made
/// ([`Languages::queue`]). A newer request of the same kind replaces it while it waits.
pub struct Queued {
    owner: Owner,
    request: Request,
    /// 0 if its load had gone when it was made: it is never asked.
    ticket: u64,
    deadline: Instant,
    cancelled: Arc<AtomicBool>,
    languages: Languages,
}

impl Queued {
    pub fn owner(&self) -> &Owner {
        &self.owner
    }

    /// When it stops waiting, unasked.
    pub fn deadline(&self) -> Instant {
        self.deadline
    }

    /// Whether a [`Cancel`] of it was dropped.
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    /// What cancels it when dropped: held by whoever waits for its answer.
    pub fn cancel_on_drop(&self) -> Cancel {
        Cancel {
            key: self.key(),
            ticket: self.ticket,
            cancelled: self.cancelled.clone(),
            languages: self.languages.clone(),
        }
    }

    fn key(&self) -> SlotKey {
        let owner = &self.owner;
        (
            owner.plugin.clone(),
            owner.provider.clone(),
            owner.load,
            self.request,
        )
    }

    /// Whether it may still be asked: not cancelled, nor past its deadline, and its load still
    /// current; as a check the plugin's host makes along the way.
    fn wanted_check(&self) -> Wanted {
        let (cancelled, deadline) = (self.cancelled.clone(), self.deadline);
        let (languages, owner) = (self.languages.clone(), self.owner.clone());
        Arc::new(move || {
            !cancelled.load(Ordering::SeqCst)
                && Instant::now() < deadline
                && languages.is_current(&owner)
        })
    }
}

impl Drop for Queued {
    fn drop(&mut self) {
        self.languages.withdraw(&self.key(), self.ticket);
    }
}

/// Cancels a [`Queued`] request when dropped: one still waiting leaves the line at once, and
/// one not yet asked is never asked.
pub struct Cancel {
    key: SlotKey,
    ticket: u64,
    cancelled: Arc<AtomicBool>,
    languages: Languages,
}

impl Drop for Cancel {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::SeqCst);
        self.languages.withdraw(&self.key, self.ticket);
    }
}

/// Logs what a plugin's answer had cut or dropped: the plugin's id, and the message.
type Log = Arc<dyn Fn(&str, &str) + Send + Sync>;

/// Every plugin's providers, which the app shares with every plugin's language slice. Clones
/// share it.
#[derive(Clone)]
pub struct Languages {
    shared: Arc<(Mutex<Shared>, Condvar)>,
    log: Log,
}

impl Default for Languages {
    fn default() -> Self {
        Self::new(|_, _| {})
    }
}

#[derive(Default)]
struct Shared {
    loads: u64,
    /// Each loaded plugin's current load.
    attached: BTreeMap<String, Load>,
    /// By plugin, then provider id.
    providers: BTreeMap<(String, String), Provider>,
    slots: HashMap<SlotKey, Slot>,
    /// What each load has had logged, once.
    logged: BTreeSet<(String, u64, &'static str)>,
}

struct Load {
    load: u64,
    may_write: bool,
    bound: Option<LanguageHandle>,
}

/// One provider's calls of one feature: whether one is under way, and the newest waiting.
#[derive(Default)]
struct Slot {
    busy: bool,
    tickets: u64,
    waiting: u64,
}

/// A slot taken until dropped.
struct Turn<'a> {
    languages: &'a Languages,
    key: SlotKey,
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        let mut shared = self.languages.lock();
        if let Some(slot) = shared.slots.get_mut(&self.key) {
            slot.busy = false;
        }
        drop(shared);
        self.languages.shared.1.notify_all();
    }
}

impl Languages {
    /// Providers that log what they cut and drop to `log`, with the plugin's id.
    pub fn new(log: impl Fn(&str, &str) + Send + Sync + 'static) -> Self {
        Self {
            shared: Arc::default(),
            log: Arc::new(log),
        }
    }

    /// The providers of `feature` for `language`, of plugins whose load is bound, in plugin id
    /// order, then provider id.
    pub fn providers(&self, language: &str, feature: Features) -> Vec<Registered> {
        let shared = self.lock();
        (shared.providers.iter())
            .filter(|(_, provider)| {
                provider.features.contains(feature)
                    && provider.languages.iter().any(|name| name == language)
            })
            .filter_map(|((plugin, id), provider)| {
                let load = shared.attached.get(plugin)?;
                load.bound.as_ref()?;
                Some(Registered {
                    owner: Owner {
                        plugin: plugin.clone(),
                        provider: id.clone(),
                        load: load.load,
                    },
                    provider: provider.clone(),
                })
            })
            .collect()
    }

    /// Whether `owner`'s load is still the one running, with its provider registered.
    pub fn is_current(&self, owner: &Owner) -> bool {
        let shared = self.lock();
        shared.current(owner).is_some()
    }

    /// Forgets plugin `plugin`: its providers go, and nothing more is asked of it.
    pub fn unload(&self, plugin: &str) {
        self.lock().forget(plugin);
        self.shared.1.notify_all();
    }

    /// A request of `owner`, in line from now: it replaces the one of the same kind waiting,
    /// and waits for its turn no later than `deadline`. Asked with the method for `request`.
    pub fn queue(&self, owner: &Owner, request: Request, deadline: Instant) -> Queued {
        let mut shared = self.lock();
        let key = (
            owner.plugin.clone(),
            owner.provider.clone(),
            owner.load,
            request,
        );
        let ticket = match shared.current(owner) {
            Some(_) => {
                let slot = shared.slots.entry(key).or_default();
                slot.tickets += 1;
                slot.waiting = slot.tickets;
                slot.tickets
            }
            None => 0,
        };
        drop(shared);
        // The request it replaces stops waiting now.
        self.shared.1.notify_all();
        Queued {
            owner: owner.clone(),
            request,
            ticket,
            deadline,
            cancelled: Arc::default(),
            languages: self.clone(),
        }
    }

    /// What `queued`'s owner offers at `at`, whose buffer's text at that version is `text`:
    /// its items, admitted as the [module](self) says. `Ok(None)` if it was replaced by a
    /// newer request, cancelled, past its deadline, or its load is gone; `Err` if the call
    /// failed.
    pub fn complete(
        &self,
        queued: Queued,
        at: At,
        text: &Text,
        trigger: Option<String>,
    ) -> Result<Option<Completions>, String> {
        let caret = usize::try_from(at.offset).unwrap_or(usize::MAX);
        if caret > text.len() || !text.is_char_boundary(caret) {
            return Err(format!("offset {caret} is not in the text"));
        }
        let owner = &queued.owner.clone();
        let call = LanguageCall::Complete {
            provider: owner.provider.clone(),
            at,
            trigger,
        };
        let Some((reply, may_write)) = self.ask(queued, Request::Complete, call)? else {
            return Ok(None);
        };
        let LanguageReply::Complete(answer) = reply else {
            return Err(format!("plugin {} answered {reply:?}", owner.plugin));
        };
        let mut list = answer.map_err(|error| failed(owner, &error))?;
        if list.items.len() > MAX_ITEMS {
            self.once(owner, "items", || {
                format!(
                    "provider {} answered {} completion items; the first {MAX_ITEMS} are kept",
                    owner.provider,
                    list.items.len()
                )
            });
            list.items.truncate(MAX_ITEMS);
        }
        let asked = Asked {
            text: text.clone(),
            caret,
            span: completion_span(text, caret),
            may_write,
        };
        let items = (list.items.into_iter())
            .filter_map(|item| match admit(item, &asked, &owner.plugin) {
                Ok(item) => Some(Item {
                    item: item.0,
                    edit: item.1,
                    additional_edits: item.2,
                    owner: owner.clone(),
                    asked: asked.clone(),
                }),
                Err((kind, why)) => {
                    self.once(owner, kind, || {
                        format!("provider {}: an item was dropped: {why}", owner.provider)
                    });
                    None
                }
            })
            .collect();
        Ok(Some(Completions {
            incomplete: list.incomplete,
            items,
        }))
    }

    /// `item` as its provider resolves it, asked as `queued` (of `item`'s owner): its
    /// documentation, detail, additional edits and command, its main edit unchanged. The item
    /// as it is if its load is gone, the call fails, is replaced by a newer one, cancelled or
    /// past its deadline, or if what it answers, or the item made of it, fails the checks
    /// `item` passed.
    pub fn resolve(&self, queued: Queued, item: &Item) -> Item {
        if queued.owner != item.owner {
            return item.clone();
        }
        let call = LanguageCall::Resolve {
            provider: item.owner.provider.clone(),
            item: Box::new(item.item.clone()),
        };
        let reply = match self.ask(queued, Request::Resolve, call) {
            Ok(Some((reply, _))) => reply,
            Ok(None) => return item.clone(),
            Err(why) => {
                (self.log)(&item.owner.plugin, &why);
                return item.clone();
            }
        };
        let resolved = match reply {
            LanguageReply::Resolve(Ok(resolved)) => *resolved,
            _ => return item.clone(),
        };
        let plugin = &item.owner.plugin;
        // What it answered passes the checks the item did, and so does the item made of it: the
        // main edit kept, with the resolved fields (their edits apart from it, all in size).
        let checked = admit(resolved, &item.asked, plugin).and_then(|(resolved, ..)| {
            let mut kept = item.item.clone();
            kept.documentation = resolved.documentation;
            kept.detail = resolved.detail;
            kept.command = resolved.command;
            kept.additional_edits = resolved.additional_edits;
            kept.data = resolved.data;
            admit(kept, &item.asked, plugin)
        });
        match checked {
            Ok((kept, edit, additional_edits)) => Item {
                item: kept,
                edit,
                additional_edits,
                owner: item.owner.clone(),
                asked: item.asked.clone(),
            },
            Err((kind, why)) => {
                self.once(&item.owner, kind, || {
                    let provider = &item.owner.provider;
                    format!("provider {provider}: a resolved item was left as answered: {why}")
                });
                item.clone()
            }
        }
    }

    /// Runs `item`'s command, one of its plugin's own, if its load still runs. Nothing for an
    /// item with no command.
    pub fn run_command(&self, item: &Item) -> Result<(), String> {
        let Some(command) = &item.item.command else {
            return Ok(());
        };
        let handle = {
            let shared = self.lock();
            let load = (shared.current(&item.owner)).ok_or_else(|| reloaded(&item.owner))?;
            load.bound.clone()
        };
        let handle = handle.ok_or_else(|| reloaded(&item.owner))?;
        let call = LanguageCall::RunCommand {
            id: command.clone(),
        };
        // It may wait for the plugin, which may reload meanwhile.
        let (languages, owner) = (self.clone(), item.owner.clone());
        let wanted: Wanted = Arc::new(move || languages.is_current(&owner));
        let mut plugin = handle.lock().unwrap_or_else(PoisonError::into_inner);
        if !wanted() {
            return Err(reloaded(&item.owner));
        }
        let reply = plugin.call_language(call, &wanted);
        drop(plugin);
        match reply {
            Ok(Some(LanguageReply::RunCommand(Ok(())))) => Ok(()),
            Ok(Some(LanguageReply::RunCommand(Err(error)))) => Err(failed(&item.owner, &error)),
            Ok(Some(reply)) => Err(format!("{command}: plugin answered {reply:?}")),
            Ok(None) => Err(reloaded(&item.owner)),
            Err(error) => {
                self.lock().forget_load(&item.owner);
                Err(format!("{command}: {error:?}"))
            }
        }
    }

    /// What `queued`'s owner says about `at`, whose buffer's text at that version is `text`: its
    /// markdown cut to [`MAX_HOVER_BYTES`], a range not in the text left out. `Ok(None)` for
    /// none, as for [`complete`](Self::complete).
    pub fn hover(&self, queued: Queued, at: At, text: &Text) -> Result<Option<HoverText>, String> {
        let owner = &queued.owner.clone();
        let call = LanguageCall::Hover {
            provider: owner.provider.clone(),
            at,
        };
        let Some((reply, _)) = self.ask(queued, Request::Hover, call)? else {
            return Ok(None);
        };
        let LanguageReply::Hover(answer) = reply else {
            return Err(format!("plugin {} answered {reply:?}", owner.plugin));
        };
        let Some(mut hover) = answer.map_err(|error| failed(owner, &error))? else {
            return Ok(None);
        };
        if hover.markdown.len() > MAX_HOVER_BYTES {
            self.once(owner, "hover", || {
                format!(
                    "provider {}'s hover of {} bytes was cut to {MAX_HOVER_BYTES}",
                    owner.provider,
                    hover.markdown.len()
                )
            });
            let end = floor_char_boundary(&hover.markdown, MAX_HOVER_BYTES);
            hover.markdown.truncate(end);
        }
        if let Some(range) = &hover.range
            && in_text(text, range).is_none()
        {
            self.once(owner, "hover-range", || {
                format!(
                    "provider {}'s hover range is not in the text",
                    owner.provider
                )
            });
            hover.range = None;
        }
        Ok((!hover.markdown.trim().is_empty()).then_some(hover))
    }

    /// `queued`'s owner's signature help at `at`: cut to [`MAX_SIGNATURES`], a signature
    /// whose parameter is not in its label dropped. The active signature is the one the plugin
    /// chose, where it now is; if that one isn't kept (or is out of range), the first kept one
    /// is active, with no active parameter. `Ok(None)` for none, as for
    /// [`complete`](Self::complete).
    pub fn signature_help(
        &self,
        queued: Queued,
        at: At,
        trigger: Option<String>,
    ) -> Result<Option<Signatures>, String> {
        let owner = &queued.owner.clone();
        let call = LanguageCall::SignatureHelp {
            provider: owner.provider.clone(),
            at,
            trigger,
        };
        let Some((reply, _)) = self.ask(queued, Request::SignatureHelp, call)? else {
            return Ok(None);
        };
        let LanguageReply::SignatureHelp(answer) = reply else {
            return Err(format!("plugin {} answered {reply:?}", owner.plugin));
        };
        let Some(help) = answer.map_err(|error| failed(owner, &error))? else {
            return Ok(None);
        };
        if help.signatures.len() > MAX_SIGNATURES {
            self.once(owner, "signatures", || {
                format!(
                    "provider {} answered {} signatures; the first {MAX_SIGNATURES} are kept",
                    owner.provider,
                    help.signatures.len()
                )
            });
        }
        let chosen = usize::try_from(help.active_signature).ok();
        let (mut signatures, mut active, mut dropped) = (Vec::new(), None, false);
        for (n, signature) in help.signatures.into_iter().enumerate() {
            if n >= MAX_SIGNATURES {
                break;
            }
            if !(signature.parameters.iter()).all(|range| in_label(&signature.label, range)) {
                dropped = true;
                continue;
            }
            if Some(n) == chosen {
                active = Some(signatures.len());
            }
            signatures.push(signature);
        }
        if dropped {
            self.once(owner, "parameters", || {
                let provider = &owner.provider;
                format!("provider {provider}: a signature whose parameter is not in its label was dropped")
            });
        }
        if signatures.is_empty() {
            return Ok(None);
        }
        let active_parameter = active.and(help.active_parameter);
        Ok(Some(Signatures {
            signatures,
            active_signature: active.unwrap_or(0) as u32,
            active_parameter,
        }))
    }

    /// Calls `call` on `queued`'s load in its turn, with whether the load may write. `None`
    /// once a newer request took the turn, it was cancelled or passed its deadline, or the
    /// load went, before the call or while it ran.
    fn ask(
        &self,
        queued: Queued,
        request: Request,
        call: LanguageCall,
    ) -> Result<Option<(LanguageReply, bool)>, String> {
        debug_assert_eq!(queued.request, request);
        let owner = &queued.owner;
        let Some(_turn) = self.turn(&queued) else {
            return Ok(None);
        };
        let bound = {
            let shared = self.lock();
            let Some(load) = shared.current(owner) else {
                return Ok(None);
            };
            (load.bound.clone()).map(|handle| (handle, load.may_write))
        };
        let Some((handle, may_write)) = bound else {
            return Ok(None);
        };
        let wanted = queued.wanted_check();
        let mut plugin = handle.lock().unwrap_or_else(PoisonError::into_inner);
        // Its other providers' calls may have held the plugin meanwhile.
        if !wanted() {
            return Ok(None);
        }
        let reply = plugin.call_language(call, &wanted);
        drop(plugin);
        match reply {
            Ok(Some(reply)) if self.is_current(owner) => Ok(Some((reply, may_write))),
            // Withdrawn on the way, or the load went while it ran: its answer is no one's.
            Ok(_) => Ok(None),
            // The call unloaded the plugin: its providers go with it.
            Err(error) => {
                self.lock().forget_load(owner);
                Err(format!("plugin {}: {error:?}", owner.plugin))
            }
        }
    }

    /// Waits for `queued`'s turn, unless a newer request replaces it, it is cancelled, its
    /// deadline passes or its load goes first.
    fn turn(&self, queued: &Queued) -> Option<Turn<'_>> {
        if queued.ticket == 0 {
            return None;
        }
        let key = queued.key();
        let mut shared = self.lock();
        loop {
            if queued.is_cancelled() || shared.current(&queued.owner).is_none() {
                return None;
            }
            let slot = shared.slots.get_mut(&key)?;
            if slot.waiting != queued.ticket {
                return None;
            }
            if !slot.busy {
                slot.busy = true;
                slot.waiting = 0;
                return Some(Turn {
                    languages: self,
                    key,
                });
            }
            let left = queued.deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                slot.waiting = 0;
                return None;
            }
            shared = (self.shared.1.wait_timeout(shared, left))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Takes the request with `ticket` out of `key`'s line, if it still waits there.
    fn withdraw(&self, key: &SlotKey, ticket: u64) {
        let mut shared = self.lock();
        if let Some(slot) = shared.slots.get_mut(key)
            && slot.waiting == ticket
            && ticket != 0
        {
            slot.waiting = 0;
        }
        drop(shared);
        self.shared.1.notify_all();
    }

    /// Logs `message` for `owner`'s load, the first time `kind` comes up in it.
    fn once(&self, owner: &Owner, kind: &'static str, message: impl FnOnce() -> String) {
        let first = (self.lock().logged).insert((owner.plugin.clone(), owner.load, kind));
        if first {
            (self.log)(&owner.plugin, &message());
        }
    }

    /// Attaches a new load of `plugin`, which starts with no providers.
    fn attach(&self, plugin: &str, may_write: bool) -> u64 {
        let mut shared = self.lock();
        shared.forget(plugin);
        shared.loads += 1;
        let load = shared.loads;
        let attached = Load {
            load,
            may_write,
            bound: None,
        };
        shared.attached.insert(plugin.to_owned(), attached);
        load
    }

    fn bind(&self, plugin: &str, load: u64, handle: LanguageHandle) {
        let mut shared = self.lock();
        if let Some(attached) = shared.attached.get_mut(plugin)
            && attached.load == load
        {
            attached.bound = Some(handle);
        }
    }

    fn register(
        &self,
        plugin: &str,
        load: u64,
        id: String,
        provider: Provider,
    ) -> Result<(), Error> {
        let mut shared = self.lock();
        shared.is_load(plugin, load)?;
        let own = (shared.providers.keys()).filter(|(owner, _)| owner == plugin);
        let key = (plugin.to_owned(), id);
        if own.count() >= MAX_PROVIDERS && !shared.providers.contains_key(&key) {
            return Err(Error::InvalidArgument(format!(
                "a plugin registers at most {MAX_PROVIDERS} language providers"
            )));
        }
        shared.providers.insert(key, provider);
        Ok(())
    }

    fn unregister(&self, plugin: &str, load: u64, id: String) -> Result<(), Error> {
        let mut shared = self.lock();
        shared.is_load(plugin, load)?;
        match shared.providers.remove(&(plugin.to_owned(), id.clone())) {
            Some(_) => Ok(()),
            None => Err(Error::NotFound(format!("no language provider {id}"))),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Shared> {
        self.shared.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Shared {
    /// `owner`'s load, while it is the plugin's current one and has the provider.
    fn current(&self, owner: &Owner) -> Option<&Load> {
        let key = (owner.plugin.clone(), owner.provider.clone());
        let load = (self.attached.get(&owner.plugin)).filter(|load| load.load == owner.load)?;
        self.providers.contains_key(&key).then_some(load)
    }

    fn is_load(&self, plugin: &str, load: u64) -> Result<(), Error> {
        match self.attached.get(plugin) {
            Some(attached) if attached.load == load => Ok(()),
            _ => Err(Error::Denied(format!("plugin {plugin} was unloaded"))),
        }
    }

    fn forget(&mut self, plugin: &str) {
        self.attached.remove(plugin);
        self.providers.retain(|(owner, _), _| owner != plugin);
        self.slots.retain(|(owner, ..), _| owner != plugin);
        self.logged.retain(|(owner, ..)| owner != plugin);
    }

    /// Forgets `owner`'s plugin if `owner`'s load is still its current one.
    fn forget_load(&mut self, owner: &Owner) {
        if (self.attached.get(&owner.plugin)).is_some_and(|load| load.load == owner.load) {
            self.forget(&owner.plugin);
        }
    }
}

fn failed(owner: &Owner, error: &Error) -> String {
    format!(
        "plugin {} provider {}: {error:?}",
        owner.plugin, owner.provider
    )
}

fn reloaded(owner: &Owner) -> String {
    format!("plugin {} reloaded since it offered the item", owner.plugin)
}

/// `range` as offsets into `text`, if both are in it, in order and on char boundaries.
fn in_text(text: &Text, range: &WireRange) -> Option<Range<usize>> {
    let start = usize::try_from(range.start).ok()?;
    let end = usize::try_from(range.end).ok()?;
    (start <= end
        && end <= text.len()
        && text.is_char_boundary(start)
        && text.is_char_boundary(end))
    .then_some(start..end)
}

/// Whether `range` is in `label`, in order and on char boundaries.
fn in_label(label: &str, range: &WireRange) -> bool {
    let (Ok(start), Ok(end)) = (usize::try_from(range.start), usize::try_from(range.end)) else {
        return false;
    };
    start <= end
        && label.is_char_boundary(start)
        && label.is_char_boundary(end)
        && end <= label.len()
}

/// The largest char boundary of `text` at or before `at`.
fn floor_char_boundary(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// The bytes `item` carries.
fn item_bytes(item: &CompletionItem) -> usize {
    let strings = [
        &item.detail,
        &item.documentation,
        &item.filter_text,
        &item.sort_text,
    ];
    let edits = (item.additional_edits.iter()).map(|edit| edit.text.len());
    item.label.len()
        + item.text.len()
        + strings
            .iter()
            .flat_map(|s| s.as_deref())
            .map(str::len)
            .sum::<usize>()
        + item.data.as_deref().map_or(0, str::len)
        + item.command.as_deref().map_or(0, str::len)
        + item
            .commit_characters
            .iter()
            .map(|c| c.len() + ELEMENT_BYTES)
            .sum::<usize>()
        + edits.map(|text| text + ELEMENT_BYTES).sum::<usize>()
}

/// What went wrong with an item, as logged once per load.
type Refused = (&'static str, String);

/// `item`, answered to `asked` by a provider of `plugin`, with its main and additional edits,
/// if the host admits it (see the [module](self)); its command is dropped unless it is the
/// plugin's own.
fn admit(
    mut item: CompletionItem,
    asked: &Asked,
    plugin: &str,
) -> Result<(CompletionItem, Edit, Vec<Edit>), Refused> {
    if item_bytes(&item) > MAX_ITEM_BYTES {
        let why = format!("{} is over {MAX_ITEM_BYTES} bytes", item.label);
        return Err(("size", why));
    }
    if (item.commit_characters.iter()).any(|c| c.chars().count() != 1) {
        let why = format!(
            "{}'s commit characters aren't each one character",
            item.label
        );
        return Err(("commit", why));
    }
    let caret = asked.caret;
    let range = match &item.replace {
        Replace::Word => asked.span.clone(),
        Replace::Caret => caret..caret,
        Replace::Range(range) => {
            let Some(range) = in_text(&asked.text, range) else {
                let why = format!("{}'s range is not in the text", item.label);
                return Err(("range", why));
            };
            let host = range == asked.span || range == (caret..caret);
            let contains_caret = range.start <= caret && caret <= range.end;
            if !(host || asked.may_write && contains_caret) {
                let why = match asked.may_write {
                    false => format!(
                        "{} replaces {range:?}, not the completion span {:?}, without buffer.write",
                        item.label, asked.span
                    ),
                    true => format!("{} replaces {range:?}, away from the caret", item.label),
                };
                return Err(("write", why));
            }
            range
        }
    };
    if !item.additional_edits.is_empty() && !asked.may_write {
        let why = format!("{} has additional edits, without buffer.write", item.label);
        return Err(("write", why));
    }
    let mut additional = Vec::with_capacity(item.additional_edits.len());
    for edit in &item.additional_edits {
        let Some(at) = in_text(&asked.text, &edit.range) else {
            let why = format!("{}'s additional edit is not in the text", item.label);
            return Err(("range", why));
        };
        let apart = at.end <= range.start || at.start >= range.end;
        let after = (additional.last()).is_none_or(|last: &Edit| last.range.end <= at.start);
        if !apart || !after {
            let why = format!("{}'s additional edits overlap", item.label);
            return Err(("range", why));
        }
        additional.push(Edit {
            range: at,
            text: edit.text.clone(),
        });
    }
    let own = (item.command.as_deref()).is_none_or(|command| {
        command
            .strip_prefix(plugin)
            .is_some_and(|rest| rest.starts_with('.'))
    });
    if !own {
        item.command = None;
    }
    let edit = Edit {
        range,
        text: item.text.clone(),
    };
    Ok((item, edit, additional))
}

/// The language slice of [`HostState`]. The default has no [`Languages`] and answers every
/// import with [`unimplemented`].
#[derive(Default)]
pub struct State {
    attached: Option<Attached>,
}

struct Attached {
    plugin: String,
    grants: Grants,
    languages: Languages,
    load: u64,
}

impl State {
    /// Plugin `plugin`'s slice on `languages`, as far as `grants` allow. It is a new load of the
    /// plugin: an earlier load's providers are dropped, its items' follow-ups reach nothing, and
    /// that load's slice registers nothing more.
    pub fn new(plugin: &str, grants: &Grants, languages: &Languages) -> Self {
        let may_write = grants.allows(&Capability::BufferWrite);
        Self {
            attached: Some(Attached {
                plugin: plugin.to_owned(),
                grants: grants.clone(),
                load: languages.attach(plugin, may_write),
                languages: languages.clone(),
            }),
        }
    }

    /// Sets `handle` as what this load's providers are asked, and their items' commands run,
    /// through. Once a newer load has attached, or this one is unloaded, it binds nothing.
    pub fn bind(&self, handle: LanguageHandle) {
        if let Some(attached) = &self.attached {
            (attached.languages).bind(&attached.plugin, attached.load, handle);
        }
    }

    fn attached(&mut self, import: &str) -> Result<&mut Attached, Error> {
        match self.attached.as_mut() {
            Some(attached) => Ok(attached),
            None => unimplemented(import),
        }
    }
}

impl Attached {
    fn granted(&self, import: &str) -> Result<(), Error> {
        for capability in [Capability::Language, Capability::BufferRead] {
            if !self.grants.allows(&capability) {
                return Err(Error::Denied(format!(
                    "{import} needs the {capability} capability"
                )));
            }
        }
        Ok(())
    }
}

impl Host for HostState {
    fn register(&mut self, id: String, provider: Provider) -> Result<(), Error> {
        let import = "fastedit:editor/language.register";
        let attached = self.language.attached(import)?;
        attached.granted(import)?;
        (attached.languages).register(&attached.plugin, attached.load, id, provider)
    }

    fn unregister(&mut self, id: String) -> Result<(), Error> {
        let import = "fastedit:editor/language.unregister";
        let attached = self.language.attached(import)?;
        attached.granted(import)?;
        (attached.languages).unregister(&attached.plugin, attached.load, id)
    }
}
