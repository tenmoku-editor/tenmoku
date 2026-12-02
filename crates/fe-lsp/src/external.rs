//! External sources: completions, hovers and signature help from something other than a
//! language server, such as a plugin's language provider
//! (docs/decisions/dqsjfernkt-plugins-stage-3.md §4.1).
//!
//! A source is routed as one more add-on server of the document, after every language server,
//! in the order [`ExternalSources::sources`] gives, and is never the lead. Completion merges
//! its list after the servers' (one version per list, its items final unless it resolves
//! them); hover joins its text after the servers', a rule apart; signature help asks it last,
//! so it is used only when no server answers. Resolving an item it offered, and running its
//! command, go back to it.
//!
//! The manager waits for a source at most [`EXTERNAL_WAIT`], or the feature's `lsp.timeouts`
//! entry if that is shorter, and leaves a late answer out, as a slow server's is.
//!
//! A host sets the process's sources once ([`set_default_sources`]); a manager can be given its
//! own instead ([`LspManager::set_external_sources`](crate::LspManager::set_external_sources)).

use std::any::Any;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use fe_buffer::{BufferId, Version};
use futures::future::BoxFuture;
use lsp_types::CompletionItemKind;

use crate::completion::CompletionEdit;
use crate::event::LspError;
use crate::hover::Hover;
use crate::signature_help::SignatureHelp;

/// The longest the manager waits for a source's answer.
pub const EXTERNAL_WAIT: Duration = Duration::from_millis(100);

/// What a source is asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExternalFeature {
    Completion,
    Hover,
    SignatureHelp,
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
    /// What it is called where two sources offer the same label.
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
}

/// Where the manager finds the sources of a document.
pub trait ExternalSources: Send + Sync {
    /// The sources of `feature` for `doc`, in the order they are asked and merged.
    fn sources(
        &self,
        doc: &ExternalDoc<'_>,
        feature: ExternalFeature,
    ) -> Vec<Arc<dyn ExternalSource>>;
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
