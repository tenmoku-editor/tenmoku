//! External sources: completions, hovers, signature help, locations, symbols, code actions and
//! inlay hints from something other than a language server, such as a plugin's language provider
//! (docs/decisions/dqsjfernkt-plugins-stage-3.md §4.1).
//!
//! A source is routed as one more add-on server of the document, after every language server,
//! in the order [`ExternalSources::sources`] gives, and is never the lead. Completion merges
//! its list after the servers' (one version per list, its items final unless it resolves
//! them); hover joins its text after the servers', a rule apart; signature help asks it last,
//! so it is used only when no server answers. Locations (the goto family and references) join
//! the servers' after them, deduped by file and range; document symbols are asked of it only
//! when no server of the document provides them; workspace symbols are asked of it once per
//! root ([`ExternalSources::root_sources`]), deduped by name, kind and location; code actions
//! join after the servers' with their dedupe; inlay hints join theirs, ordered by offset, then
//! source. Resolving an item, action or hint it offered, and running its command, go back to it.
//!
//! The manager waits for a source at most [`EXTERNAL_WAIT`], or the feature's `lsp.timeouts`
//! entry if that is shorter, and leaves a late answer out, as a slow server's is.
//!
//! A host sets the process's sources once ([`set_default_sources`]); a manager can be given its
//! own instead ([`LspManager::set_external_sources`](crate::LspManager::set_external_sources)).

use std::any::Any;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use fe_buffer::{BufferId, Text, Version};
use futures::FutureExt as _;
use futures::future::BoxFuture;
use lsp_types::{CompletionItemKind, SymbolKind};

use crate::completion::CompletionEdit;
use crate::diagnostics::Diagnostic;
use crate::document_symbol::DocumentSymbol;
use crate::event::LspError;
use crate::hover::Hover;
use crate::inlay_hint::InlayHintKind;
use crate::signature_help::SignatureHelp;

/// The longest the manager waits for a source's answer.
pub const EXTERNAL_WAIT: Duration = Duration::from_millis(100);

/// What a source is asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExternalFeature {
    Completion,
    Hover,
    SignatureHelp,
    Locations(LocationKind),
    DocumentSymbols,
    WorkspaceSymbols,
    CodeActions,
    InlayHints,
}

/// What sources' answers for a buffer belong to
/// ([`LspManager::external_identity`](crate::LspManager::external_identity)).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExternalIdentity {
    /// The sources' [generation](ExternalSources::generation).
    pub(crate) generation: u64,
    /// The routed document's opening, by the manager's count.
    pub(crate) opened: Option<u64>,
}

/// Which locations a source is asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocationKind {
    Definition,
    Declaration,
    TypeDefinition,
    Implementation,
    References,
}

/// A range of a file a source names: an absolute path, and 0-based (line, byte in line) at
/// each end. Decoded against the file's text as the request saw it, and dropped if it isn't in
/// that text, on char boundaries: the request's own text for its file, `open`'s for a file the
/// host has open (one not yet saved included), and the file on disk otherwise.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExternalLocation {
    pub path: PathBuf,
    pub start: (u32, u32),
    pub end: (u32, u32),
    /// The file as the host has it open, if it does: what the location is decoded in, which a
    /// server's answer needn't have carried.
    pub open: Option<ExternalOpen>,
}

/// An open buffer as the host has it, at one version.
#[derive(Clone)]
pub struct ExternalOpen {
    pub buffer: BufferId,
    pub version: Version,
    pub text: Text,
}

impl std::fmt::Debug for ExternalOpen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        (f.debug_struct("ExternalOpen"))
            .field("buffer", &self.buffer)
            .field("version", &self.version)
            .finish_non_exhaustive()
    }
}

/// One buffer at one version is one text.
impl PartialEq for ExternalOpen {
    fn eq(&self, other: &Self) -> bool {
        (self.buffer, self.version) == (other.buffer, other.version)
    }
}

impl Eq for ExternalOpen {}

/// A workspace symbol a source finds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExternalSymbol {
    pub name: String,
    pub kind: SymbolKind,
    pub container: Option<String>,
    pub location: ExternalLocation,
}

/// A code action a source offers.
#[derive(Clone)]
pub struct ExternalAction {
    pub title: String,
    pub kind: Option<String>,
    pub is_preferred: bool,
    pub disabled: Option<String>,
    /// Edits of the request's buffer, in bytes of the version asked about: sorted, apart.
    pub edits: Vec<(Range<usize>, String)>,
    /// The command run after its edits, through [`ExternalSource::run_action_command`].
    pub command: Option<String>,
    /// Whether it is resolved, through [`ExternalSource::resolve_action`], before it is applied:
    /// if not, it is final.
    pub resolves: bool,
    /// The source's own, handed back on resolve and to run the command.
    pub data: Arc<dyn Any + Send + Sync>,
}

impl std::fmt::Debug for ExternalAction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExternalAction")
            .field("title", &self.title)
            .field("edits", &self.edits)
            .field("command", &self.command)
            .field("resolves", &self.resolves)
            .finish_non_exhaustive()
    }
}

/// An inlay hint a source gives.
#[derive(Clone)]
pub struct ExternalHint {
    /// In bytes of the version asked about.
    pub offset: usize,
    pub label: String,
    pub kind: Option<InlayHintKind>,
    pub tooltip: Option<String>,
    pub padding_left: bool,
    pub padding_right: bool,
    /// Whether it is resolved, through [`ExternalSource::resolve_hint`], for its tooltip.
    pub resolves: bool,
    /// The source's own, handed back on resolve.
    pub data: Arc<dyn Any + Send + Sync>,
}

impl std::fmt::Debug for ExternalHint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExternalHint")
            .field("offset", &self.offset)
            .field("label", &self.label)
            .field("resolves", &self.resolves)
            .finish_non_exhaustive()
    }
}

impl PartialEq for ExternalHint {
    fn eq(&self, other: &Self) -> bool {
        self.offset == other.offset
            && self.label == other.label
            && self.kind == other.kind
            && self.tooltip == other.tooltip
            && self.padding_left == other.padding_left
            && self.padding_right == other.padding_right
            && self.resolves == other.resolves
            && Arc::ptr_eq(&self.data, &other.data)
    }
}

/// A source an item came from, compared by identity.
#[derive(Clone)]
pub(crate) struct Sourced(pub(crate) Arc<dyn ExternalSource>);

impl PartialEq for Sourced {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl std::fmt::Debug for Sourced {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0.name())
    }
}

/// The document a request is about.
#[derive(Clone, Copy, Debug)]
pub struct ExternalDoc<'a> {
    pub buffer: BufferId,
    /// The editor's name for its language, as it was opened with.
    pub language: &'a str,
}

/// Where a request is: byte `offset` of `buffer` at `version`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExternalAt {
    pub buffer: BufferId,
    pub version: Version,
    pub offset: usize,
}

/// A completion a source offers, its edits in bytes of the version asked about.
#[derive(Clone)]
pub struct ExternalItem {
    pub label: String,
    pub kind: Option<CompletionItemKind>,
    pub detail: Option<String>,
    /// Markdown.
    pub documentation: Option<String>,
    pub filter_text: Option<String>,
    pub sort_text: Option<String>,
    pub edit: CompletionEdit,
    pub additional_edits: Vec<CompletionEdit>,
    pub snippet: bool,
    pub commit_characters: Vec<String>,
    /// The command run after it is accepted, through
    /// [`ExternalSource::run_command`].
    pub command: Option<String>,
    /// The source's own, handed back on resolve and to run the command.
    pub data: Arc<dyn Any + Send + Sync>,
}

impl std::fmt::Debug for ExternalItem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExternalItem")
            .field("label", &self.label)
            .field("edit", &self.edit)
            .field("command", &self.command)
            .finish_non_exhaustive()
    }
}

impl PartialEq for ExternalItem {
    fn eq(&self, other: &Self) -> bool {
        self.label == other.label
            && self.kind == other.kind
            && self.detail == other.detail
            && self.documentation == other.documentation
            && self.filter_text == other.filter_text
            && self.sort_text == other.sort_text
            && self.edit == other.edit
            && self.additional_edits == other.additional_edits
            && self.snippet == other.snippet
            && self.commit_characters == other.commit_characters
            && self.command == other.command
            && Arc::ptr_eq(&self.data, &other.data)
    }
}

/// A source's list.
#[derive(Clone, Debug, Default)]
pub struct ExternalList {
    pub items: Vec<ExternalItem>,
    /// Typing more should ask again.
    pub is_incomplete: bool,
}

/// One source of language features. Each future is dropped once the manager stops waiting.
pub trait ExternalSource: Send + Sync {
    /// What it is called where two sources offer the same label, and the id its code actions'
    /// edits apply under ([`FileEdits::plugin`](crate::FileEdits::plugin)).
    fn name(&self) -> String;

    /// Whether its completion items may be resolved: if not, they are final, and may be
    /// merged with an equal item a server offers.
    fn resolves_completions(&self) -> bool;

    /// The characters that ask it for completions when typed.
    fn completion_triggers(&self) -> Vec<String>;

    /// The characters that ask it for signature help when typed.
    fn signature_triggers(&self) -> Vec<String>;

    /// What it offers at `at`; `trigger` is the character typed, if one asked. `None` for
    /// nothing.
    fn complete(
        &self,
        at: ExternalAt,
        trigger: Option<String>,
    ) -> BoxFuture<'static, Option<ExternalList>>;

    /// `item`, one it offered, as it resolves it: the item as it is if it can't.
    fn resolve(&self, item: ExternalItem) -> BoxFuture<'static, ExternalItem>;

    /// Runs `item`'s command.
    fn run_command(&self, item: ExternalItem) -> BoxFuture<'static, Result<(), LspError>>;

    fn hover(&self, at: ExternalAt) -> BoxFuture<'static, Option<Hover>>;

    /// `trigger` is the character typed, if one asked.
    fn signature_help(
        &self,
        at: ExternalAt,
        trigger: Option<String>,
    ) -> BoxFuture<'static, Option<SignatureHelp>>;

    /// The locations of `kind` for what is at `at`. `None` for none.
    fn locations(
        &self,
        _kind: LocationKind,
        _at: ExternalAt,
    ) -> BoxFuture<'static, Option<Vec<ExternalLocation>>> {
        futures::future::ready(None).boxed()
    }

    /// The symbols of `buffer` at `version`, in pre-order, with their depths and parents, in
    /// bytes of that version. `None` for none.
    fn document_symbols(
        &self,
        _buffer: BufferId,
        _version: Version,
    ) -> BoxFuture<'static, Option<Vec<DocumentSymbol>>> {
        futures::future::ready(None).boxed()
    }

    /// The symbols matching `query` under `root`, a workspace root. `None` for none.
    fn workspace_symbols(
        &self,
        _root: &Path,
        _query: &str,
    ) -> BoxFuture<'static, Option<Vec<ExternalSymbol>>> {
        futures::future::ready(None).boxed()
    }

    /// The actions for `range` (bytes of `version`) of `buffer`, where the host shows
    /// `diagnostics`. `None` for none.
    fn code_actions(
        &self,
        _at: (BufferId, Version),
        _range: Range<usize>,
        _diagnostics: Vec<Diagnostic>,
    ) -> BoxFuture<'static, Option<Vec<ExternalAction>>> {
        futures::future::ready(None).boxed()
    }

    /// `action`, one it offered that [resolves](ExternalAction::resolves), as it resolves it:
    /// the action as it is if it can't.
    fn resolve_action(&self, action: ExternalAction) -> BoxFuture<'static, ExternalAction> {
        futures::future::ready(action).boxed()
    }

    /// Whether `action`, one it offered, may still be acted on: its edits taken, or it
    /// resolved. Not once what offered it is gone (a plugin's load that has ended, say); asked
    /// right before its edits are handed out.
    fn is_current(&self, _action: &ExternalAction) -> bool {
        true
    }

    /// Runs `action`'s command.
    fn run_action_command(
        &self,
        _action: ExternalAction,
    ) -> BoxFuture<'static, Result<(), LspError>> {
        futures::future::ready(Ok(())).boxed()
    }

    /// The hints for `range` (bytes of `version`) of `buffer`. `None` for none.
    fn inlay_hints(
        &self,
        _at: (BufferId, Version),
        _range: Range<usize>,
    ) -> BoxFuture<'static, Option<Vec<ExternalHint>>> {
        futures::future::ready(None).boxed()
    }

    /// `hint`, one it gave that [resolves](ExternalHint::resolves), as it resolves it: the hint
    /// as it is if it can't.
    fn resolve_hint(&self, hint: ExternalHint) -> BoxFuture<'static, ExternalHint> {
        futures::future::ready(hint).boxed()
    }
}

/// Where the manager finds the sources of a document.
pub trait ExternalSources: Send + Sync {
    /// The sources of `feature` for `doc`, in the order they are asked and merged.
    fn sources(
        &self,
        doc: &ExternalDoc<'_>,
        feature: ExternalFeature,
    ) -> Vec<Arc<dyn ExternalSource>>;

    /// The sources of `feature` (workspace symbols) for the workspace at `root`, in the order
    /// they are asked and merged.
    fn root_sources(
        &self,
        _root: &Path,
        _feature: ExternalFeature,
    ) -> Vec<Arc<dyn ExternalSource>> {
        Vec::new()
    }

    /// Whether any source has `feature` for documents of `language`.
    fn provides(&self, _language: &str, _feature: ExternalFeature) -> bool {
        false
    }

    /// A number that changes whenever the sources do (one comes or goes, or what it provides
    /// changes): what the host keys what it asked of them by, as it keys a server's answers by
    /// its session.
    fn generation(&self) -> u64 {
        0
    }
}

static DEFAULT: RwLock<Option<Arc<dyn ExternalSources>>> = RwLock::new(None);

/// Sets the sources every manager asks unless given its own: none to ask none.
pub fn set_default_sources(sources: Option<Arc<dyn ExternalSources>>) {
    *DEFAULT.write().unwrap_or_else(PoisonError::into_inner) = sources;
}

/// The sources set by [`set_default_sources`].
pub(crate) fn default_sources() -> Option<Arc<dyn ExternalSources>> {
    DEFAULT
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}
