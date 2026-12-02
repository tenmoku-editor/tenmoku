//! Plugins' language providers as fe-lsp's external sources
//! (docs/decisions/dqsjfernkt-plugins-stage-3.md §4.1).
//!
//! [`install`] makes fe-plugin's [`Languages`] the process's external sources: each provider
//! of a document's language is asked after every language server, in plugin id order, and its
//! answers join their merge ([`fe_lsp::external`]). Workspace symbols are asked of every
//! provider with them, whatever its languages, once per root. A request names the buffer as fe-lsp knows
//! it; the main thread gives its id and version as plugins know them, and its text, which the
//! host's completion span is found in ([`Bridge::plugin_buffer`]). The plugin is then called on
//! a thread of its own, as fe-lsp's futures don't block, and the call's answer is admitted as
//! fe-plugin's [`fe_plugin::language`] says.
//!
//! A request takes its place in its provider's line as fe-lsp makes it, before its thread runs
//! ([`Languages::queue`]), so a newer request always replaces an older one. Dropping its
//! future, which fe-lsp does when its own wait for the source runs out or the request is
//! dropped, cancels it: it leaves the line, and isn't asked of the main thread or the plugin
//! if it hasn't been yet. Waiting in line and for the main thread is bounded by the plugins'
//! call deadline too.
//!
//! Locations are kept inside the roots open in a window, and workspace symbols inside the root
//! searched, read on the main thread with the active window's root, which a plugin without an
//! `fs` grant is asked about alone, and with the files open then ([`Bridge::plugin_open`]). A
//! location is inside a root by its words and again with its links resolved, before anything
//! reads it, and it carries its file's open buffer, if the file is open, to be decoded in.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use fe_buffer::{BufferId, Text, Version};
use fe_lsp::external::{
    ExternalAction, ExternalAt, ExternalDoc, ExternalFeature, ExternalHint, ExternalItem,
    ExternalList, ExternalLocation, ExternalOpen, ExternalSource, ExternalSources, ExternalSymbol,
    LocationKind,
};
use fe_lsp::{
    CompletionEdit, Diagnostic, DocumentSymbol, Hover, InlayHintKind, LspError, Severity,
    Signature, SignatureHelp,
};
use fe_plugin::language::{
    Action, At, Cancel, CompletionKind, Edit, Features, Hint, HintKind, Item, Languages, Located,
    Queued, Registered, Request, Roots, SymbolKind,
};
use futures::FutureExt as _;
use futures::future::BoxFuture;
use kiln_core::path_util::{canonical_existing_prefix, canonical_or_self};
use kiln_l10n::verbatim;
use kiln_plugin::bindings::kiln::extension::types as wire;
use lsp_types::CompletionItemKind;

use crate::plugin_bridge::{Bridge, Opened};

/// Open buffers as plugins know them.
pub(crate) trait PluginBuffers: Send + Sync {
    /// `buffer`'s id and plugin version, and its text, if it is open and still at `version`;
    /// waited for until `queued`'s deadline, or until it is cancelled.
    fn at(&self, buffer: BufferId, version: Version, queued: &Queued) -> Option<(u64, u64, Text)>;

    /// The roots and files open now; waited for as [`at`](Self::at) is.
    fn open(&self, queued: &Queued) -> Option<Opened>;
}

/// What one answer's locations are checked against, links resolved once.
struct Inside<'a> {
    /// The roots they must be in.
    roots: Vec<PathBuf>,
    /// The open files, by their resolved paths.
    files: Vec<(PathBuf, &'a (PathBuf, ExternalOpen))>,
}

impl<'a> Inside<'a> {
    fn new(opened: &'a Opened, roots: &[PathBuf]) -> Self {
        Self {
            roots: (roots.iter()).map(|root| canonical_or_self(root)).collect(),
            files: (opened.files.iter())
                .map(|file| (canonical_existing_prefix(&file.0), file))
                .collect(),
        }
    }

    /// `found`, as fe-lsp decodes it: `None` unless its path, links resolved as far as it
    /// exists, is inside one of the roots. A file that is open, whichever path names it, is
    /// given by the path it is open at, with its buffer.
    fn located(&self, found: Located) -> Option<ExternalLocation> {
        let resolved = canonical_existing_prefix(&found.path);
        if !self.roots.iter().any(|root| resolved.starts_with(root)) {
            return None;
        }
        // The one open at the very path, if several name the file.
        let same = || (self.files.iter()).filter(|(path, _)| *path == resolved);
        let open = same()
            .find(|(_, (path, _))| *path == found.path)
            .or_else(|| same().next())
            .map(|(_, file)| *file);
        Some(ExternalLocation {
            path: open.map_or(found.path, |(path, _)| path.clone()),
            start: (found.start.line, found.start.byte),
            end: (found.end.line, found.end.byte),
            open: open.map(|(_, open)| open.clone()),
        })
    }
}

/// The open buffers, read on the main thread through the plugins' bridge.
struct Bridged(Bridge);

impl PluginBuffers for Bridged {
    fn at(&self, buffer: BufferId, version: Version, queued: &Queued) -> Option<(u64, u64, Text)> {
        let cancelled = || queued.is_cancelled();
        (self.0).plugin_buffer(buffer, version, queued.deadline(), &cancelled)
    }

    fn open(&self, queued: &Queued) -> Option<Opened> {
        let cancelled = || queued.is_cancelled();
        (self.0).plugin_open(queued.deadline(), &cancelled)
    }
}

/// Makes `languages` the external sources every language-server manager asks, its buffers
/// read through `bridge`, each request waited for at most `wait` (the plugins' call deadline)
/// before it is asked.
pub(crate) fn install(languages: &Languages, bridge: &Bridge, wait: Duration) {
    let buffers = Arc::new(Bridged(bridge.clone()));
    fe_lsp::external::set_default_sources(Some(sources(languages, buffers, wait)));
}

/// `languages` as external sources over `buffers`, each request waited for at most `wait`
/// before it is asked.
pub(crate) fn sources(
    languages: &Languages,
    buffers: Arc<dyn PluginBuffers>,
    wait: Duration,
) -> Arc<dyn ExternalSources> {
    Arc::new(PluginSources {
        languages: languages.clone(),
        buffers,
        wait,
    })
}

struct PluginSources {
    languages: Languages,
    buffers: Arc<dyn PluginBuffers>,
    wait: Duration,
}

impl ExternalSources for PluginSources {
    fn sources(
        &self,
        doc: &ExternalDoc<'_>,
        feature: ExternalFeature,
    ) -> Vec<Arc<dyn ExternalSource>> {
        let providers = self.languages.providers(doc.language, features(feature));
        self.sourced(providers)
    }

    fn root_sources(&self, _: &Path, feature: ExternalFeature) -> Vec<Arc<dyn ExternalSource>> {
        self.sourced(self.languages.providers_of(features(feature)))
    }

    fn provides(&self, language: &str, feature: ExternalFeature) -> bool {
        !(self.languages.providers(language, features(feature))).is_empty()
    }

    fn generation(&self) -> u64 {
        self.languages.generation()
    }
}

impl PluginSources {
    fn sourced(&self, providers: Vec<Registered>) -> Vec<Arc<dyn ExternalSource>> {
        (providers.into_iter())
            .map(|registered| {
                Arc::new(PluginSource {
                    registered,
                    languages: self.languages.clone(),
                    buffers: self.buffers.clone(),
                    wait: self.wait,
                }) as Arc<dyn ExternalSource>
            })
            .collect()
    }
}

/// The provider features that answer `feature`.
fn features(feature: ExternalFeature) -> Features {
    match feature {
        ExternalFeature::Completion => Features::COMPLETION,
        ExternalFeature::Hover => Features::HOVER,
        ExternalFeature::SignatureHelp => Features::SIGNATURE_HELP,
        ExternalFeature::Locations(LocationKind::Definition) => Features::DEFINITION,
        ExternalFeature::Locations(LocationKind::Declaration) => Features::DECLARATION,
        ExternalFeature::Locations(LocationKind::TypeDefinition) => Features::TYPE_DEFINITION,
        ExternalFeature::Locations(LocationKind::Implementation) => Features::IMPLEMENTATION,
        ExternalFeature::Locations(LocationKind::References) => Features::REFERENCES,
        ExternalFeature::DocumentSymbols => Features::DOCUMENT_SYMBOLS,
        ExternalFeature::WorkspaceSymbols => Features::WORKSPACE_SYMBOLS,
        ExternalFeature::CodeActions => Features::CODE_ACTIONS,
        ExternalFeature::InlayHints => Features::INLAY_HINTS,
    }
}

/// One plugin's provider.
struct PluginSource {
    registered: Registered,
    languages: Languages,
    buffers: Arc<dyn PluginBuffers>,
    wait: Duration,
}

impl PluginSource {
    /// A request of `owner`, in line now.
    fn queue(&self, owner: &fe_plugin::language::Owner, request: Request) -> Queued {
        (self.languages).queue(owner, request, Instant::now() + self.wait)
    }

    /// The request at `at`, as the plugin knows its buffer, and the text there: none once the
    /// buffer has moved on or closed, or `queued` is cancelled.
    fn asked(buffers: &dyn PluginBuffers, at: ExternalAt, queued: &Queued) -> Option<(At, Text)> {
        if queued.is_cancelled() {
            return None;
        }
        let (buffer, version, text) = buffers.at(at.buffer, at.version, queued)?;
        let at = At {
            buffer,
            version,
            offset: at.offset as u64,
        };
        Some((at, text))
    }
}

/// Runs `work` on a thread of its own, its answer the future's: a plugin's call blocks until
/// the plugin answers or its deadline passes. The future holds `cancel`: dropping it before
/// it answers cancels the request.
fn off_thread<T: Send + 'static>(
    cancel: Option<Cancel>,
    work: impl FnOnce() -> Option<T> + Send + 'static,
) -> BoxFuture<'static, Option<T>> {
    let (answer, answered) = futures::channel::oneshot::channel();
    let spawned = std::thread::Builder::new()
        .name(verbatim!("plugin language").into())
        .spawn(move || drop(answer.send(work())));
    if let Err(error) = spawned {
        log::warn!("plugin language request not made: {error}");
        return futures::future::ready(None).boxed();
    }
    answered
        .map(move |answer| {
            drop(cancel);
            answer.ok().flatten()
        })
        .boxed()
}

/// Logs a request that failed, which answers nothing.
fn logged<T>(answer: Result<Option<T>, String>) -> Option<T> {
    answer.unwrap_or_else(|why| {
        log::warn!("{why}");
        None
    })
}

impl ExternalSource for PluginSource {
    fn name(&self) -> String {
        self.registered.owner.plugin.clone()
    }

    fn resolves_completions(&self) -> bool {
        self.registered.provider.resolves_completions
    }

    fn completion_triggers(&self) -> Vec<String> {
        self.registered.provider.completion_triggers.clone()
    }

    fn signature_triggers(&self) -> Vec<String> {
        self.registered.provider.signature_triggers.clone()
    }

    fn complete(
        &self,
        at: ExternalAt,
        trigger: Option<String>,
    ) -> BoxFuture<'static, Option<ExternalList>> {
        let (languages, buffers) = (self.languages.clone(), self.buffers.clone());
        let queued = self.queue(&self.registered.owner, Request::Complete);
        off_thread(Some(queued.cancel_on_drop()), move || {
            let (at, text) = Self::asked(&*buffers, at, &queued)?;
            let list = logged(languages.complete(queued, at, &text, trigger))?;
            Some(ExternalList {
                items: list.items.into_iter().map(external_item).collect(),
                is_incomplete: list.incomplete,
            })
        })
    }

    fn resolve(&self, item: ExternalItem) -> BoxFuture<'static, ExternalItem> {
        let Some(offered) = item.data.downcast_ref::<Item>().cloned() else {
            return futures::future::ready(item).boxed();
        };
        let languages = self.languages.clone();
        let queued = self.queue(&offered.owner, Request::Resolve);
        let cancel = queued.cancel_on_drop();
        off_thread(Some(cancel), move || {
            Some(external_item(languages.resolve(queued, &offered)))
        })
        .map(|resolved| resolved.unwrap_or(item))
        .boxed()
    }

    fn run_command(&self, item: ExternalItem) -> BoxFuture<'static, Result<(), LspError>> {
        let Some(offered) = item.data.downcast_ref::<Item>().cloned() else {
            return futures::future::ready(Ok(())).boxed();
        };
        let languages = self.languages.clone();
        off_thread(None, move || Some(languages.run_command(&offered)))
            .map(|ran| match ran {
                Some(Ok(())) => Ok(()),
                Some(Err(why)) => Err(LspError::Unavailable(why.into())),
                None => Err(LspError::ServerDown),
            })
            .boxed()
    }

    fn hover(&self, at: ExternalAt) -> BoxFuture<'static, Option<Hover>> {
        let (languages, buffers) = (self.languages.clone(), self.buffers.clone());
        let queued = self.queue(&self.registered.owner, Request::Hover);
        off_thread(Some(queued.cancel_on_drop()), move || {
            let (at, text) = Self::asked(&*buffers, at, &queued)?;
            let hover = logged(languages.hover(queued, at, &text))?;
            let range = (hover.range).map(|range| range.start as usize..range.end as usize);
            Some(Hover::new(hover.markdown, range))
        })
    }

    fn signature_help(
        &self,
        at: ExternalAt,
        trigger: Option<String>,
    ) -> BoxFuture<'static, Option<SignatureHelp>> {
        let (languages, buffers) = (self.languages.clone(), self.buffers.clone());
        let queued = self.queue(&self.registered.owner, Request::SignatureHelp);
        off_thread(Some(queued.cancel_on_drop()), move || {
            let (at, _) = Self::asked(&*buffers, at, &queued)?;
            let help = logged(languages.signature_help(queued, at, trigger))?;
            let signatures = (help.signatures.into_iter())
                .map(|signature| {
                    let parameters = (signature.parameters.iter())
                        .map(|range| range.start as usize..range.end as usize)
                        .collect();
                    Signature::new(signature.label, signature.documentation, parameters, None)
                })
                .collect();
            let active = help.active_parameter.map(|n| n as usize);
            Some(SignatureHelp::new(
                signatures,
                help.active_signature as usize,
                active,
            ))
        })
    }

    fn locations(
        &self,
        kind: LocationKind,
        at: ExternalAt,
    ) -> BoxFuture<'static, Option<Vec<ExternalLocation>>> {
        let (languages, buffers) = (self.languages.clone(), self.buffers.clone());
        let kind = location_kind(kind);
        let queued = self.queue(&self.registered.owner, Request::locations(kind));
        off_thread(Some(queued.cancel_on_drop()), move || {
            let (at, _) = Self::asked(&*buffers, at, &queued)?;
            let opened = buffers.open(&queued)?;
            let roots = Roots::new(opened.roots.clone());
            let found = logged(languages.locations(queued, kind, at, &roots))?;
            let inside = Inside::new(&opened, &opened.roots);
            let located = found.into_iter().filter_map(|found| inside.located(found));
            Some(located.collect())
        })
    }

    fn document_symbols(
        &self,
        buffer: BufferId,
        version: Version,
    ) -> BoxFuture<'static, Option<Vec<DocumentSymbol>>> {
        let (languages, buffers) = (self.languages.clone(), self.buffers.clone());
        let queued = self.queue(&self.registered.owner, Request::DocumentSymbols);
        off_thread(Some(queued.cancel_on_drop()), move || {
            let (id, plugin_version, text) = buffers.at(buffer, version, &queued)?;
            let found = languages.document_symbols(queued, id, plugin_version, &text);
            Some(document_symbols(logged(found)?))
        })
    }

    fn workspace_symbols(
        &self,
        root: &Path,
        query: &str,
    ) -> BoxFuture<'static, Option<Vec<ExternalSymbol>>> {
        let (languages, buffers) = (self.languages.clone(), self.buffers.clone());
        let (root, query) = (root.to_owned(), query.to_owned());
        // One line per root: two roots are searched apart.
        let deadline = Instant::now() + self.wait;
        let scope = root.to_string_lossy();
        let owner = &self.registered.owner;
        let queued = (self.languages).queue_in(owner, Request::WorkspaceSymbols, &scope, deadline);
        off_thread(Some(queued.cancel_on_drop()), move || {
            if queued.is_cancelled() {
                return None;
            }
            let opened = buffers.open(&queued)?;
            let active = opened.active.as_deref() == Some(root.as_path());
            let roots = Roots::new(opened.roots.clone());
            let found = languages.workspace_symbols(queued, &root, &query, &roots, active);
            // Inside the root searched, links resolved too.
            let inside = Inside::new(&opened, std::slice::from_ref(&root));
            let found = (logged(found)?.into_iter()).filter_map(|found| {
                Some(ExternalSymbol {
                    name: found.name,
                    kind: symbol_kind(found.kind),
                    container: found.container,
                    location: inside.located(found.location)?,
                })
            });
            Some(found.collect())
        })
    }

    fn code_actions(
        &self,
        (buffer, version): (BufferId, Version),
        range: Range<usize>,
        diagnostics: Vec<Diagnostic>,
    ) -> BoxFuture<'static, Option<Vec<ExternalAction>>> {
        let (languages, buffers) = (self.languages.clone(), self.buffers.clone());
        let queued = self.queue(&self.registered.owner, Request::CodeActions);
        let diagnostics = diagnostics.iter().map(wire_diagnostic).collect();
        off_thread(Some(queued.cancel_on_drop()), move || {
            let (id, plugin_version, text) = buffers.at(buffer, version, &queued)?;
            let at = (id, plugin_version);
            let found = languages.code_actions(queued, at, range, diagnostics, &text);
            Some(logged(found)?.into_iter().map(external_action).collect())
        })
    }

    fn resolve_action(&self, action: ExternalAction) -> BoxFuture<'static, ExternalAction> {
        let Some(offered) = action.data.downcast_ref::<Action>().cloned() else {
            return futures::future::ready(action).boxed();
        };
        let languages = self.languages.clone();
        let queued = self.queue(&offered.owner, Request::ResolveCodeAction);
        let cancel = queued.cancel_on_drop();
        off_thread(Some(cancel), move || {
            Some(external_action(
                languages.resolve_code_action(queued, &offered),
            ))
        })
        .map(|resolved| resolved.unwrap_or(action))
        .boxed()
    }

    fn is_current(&self, action: &ExternalAction) -> bool {
        (action.data.downcast_ref::<Action>())
            .is_some_and(|offered| self.languages.is_current(&offered.owner))
    }

    fn run_action_command(
        &self,
        action: ExternalAction,
    ) -> BoxFuture<'static, Result<(), LspError>> {
        let Some(offered) = action.data.downcast_ref::<Action>().cloned() else {
            return futures::future::ready(Ok(())).boxed();
        };
        let languages = self.languages.clone();
        off_thread(None, move || Some(languages.run_action_command(&offered)))
            .map(|ran| match ran {
                Some(Ok(())) => Ok(()),
                Some(Err(why)) => Err(LspError::Unavailable(why.into())),
                None => Err(LspError::ServerDown),
            })
            .boxed()
    }

    fn inlay_hints(
        &self,
        (buffer, version): (BufferId, Version),
        range: Range<usize>,
    ) -> BoxFuture<'static, Option<Vec<ExternalHint>>> {
        let (languages, buffers) = (self.languages.clone(), self.buffers.clone());
        let queued = self.queue(&self.registered.owner, Request::InlayHints);
        off_thread(Some(queued.cancel_on_drop()), move || {
            let (id, plugin_version, text) = buffers.at(buffer, version, &queued)?;
            let found = languages.inlay_hints(queued, (id, plugin_version), range, &text);
            Some(logged(found)?.into_iter().map(external_hint).collect())
        })
    }

    fn resolve_hint(&self, hint: ExternalHint) -> BoxFuture<'static, ExternalHint> {
        let Some(offered) = hint.data.downcast_ref::<Hint>().cloned() else {
            return futures::future::ready(hint).boxed();
        };
        let languages = self.languages.clone();
        let queued = self.queue(&offered.owner, Request::ResolveInlayHint);
        let cancel = queued.cancel_on_drop();
        off_thread(Some(cancel), move || {
            let resolved = languages.resolve_inlay_hint(queued, &offered);
            // Unchanged (not resolved, say, after a reload), it stays the hint it was.
            (resolved != offered).then(|| external_hint(resolved))
        })
        .map(|resolved| resolved.unwrap_or(hint))
        .boxed()
    }
}

fn location_kind(kind: LocationKind) -> fe_plugin::language::LocationKind {
    use fe_plugin::language::LocationKind as Wire;
    match kind {
        LocationKind::Definition => Wire::Definition,
        LocationKind::Declaration => Wire::Declaration,
        LocationKind::TypeDefinition => Wire::TypeDefinition,
        LocationKind::Implementation => Wire::Implementation,
        LocationKind::References => Wire::References,
    }
}

/// A provider's symbols, in whatever order it gave them, as fe-lsp lists a document's: by
/// start, nested by their ranges, which an admitted symbol's parent's holds.
fn document_symbols(found: Vec<fe_plugin::language::Symbol>) -> Vec<DocumentSymbol> {
    let symbols = found.into_iter().map(|symbol| {
        let kind = fe_lsp::document_symbol::outline_kind(symbol_kind(symbol.kind));
        let range = symbol.range.start as usize..symbol.range.end as usize;
        let mut listed = DocumentSymbol::new(symbol.name, kind, range);
        listed.selection_range = symbol.selection.start as usize..symbol.selection.end as usize;
        listed.detail = symbol.detail.unwrap_or_default();
        listed
    });
    fe_lsp::document_symbol::nest(symbols.collect())
}

fn symbol_kind(kind: SymbolKind) -> lsp_types::SymbolKind {
    use lsp_types::SymbolKind as Lsp;
    match kind {
        SymbolKind::File => Lsp::FILE,
        SymbolKind::Module => Lsp::MODULE,
        SymbolKind::Namespace => Lsp::NAMESPACE,
        SymbolKind::Class => Lsp::CLASS,
        SymbolKind::Method => Lsp::METHOD,
        SymbolKind::Property => Lsp::PROPERTY,
        SymbolKind::Field => Lsp::FIELD,
        SymbolKind::Constructor => Lsp::CONSTRUCTOR,
        SymbolKind::Enum => Lsp::ENUM,
        SymbolKind::Interface => Lsp::INTERFACE,
        SymbolKind::Function => Lsp::FUNCTION,
        SymbolKind::Variable => Lsp::VARIABLE,
        SymbolKind::Constant => Lsp::CONSTANT,
        SymbolKind::String => Lsp::STRING,
        SymbolKind::Number => Lsp::NUMBER,
        SymbolKind::Boolean => Lsp::BOOLEAN,
        SymbolKind::Array => Lsp::ARRAY,
        SymbolKind::Object => Lsp::OBJECT,
        SymbolKind::Key => Lsp::KEY,
        SymbolKind::Struct => Lsp::STRUCT,
        SymbolKind::Event => Lsp::EVENT,
        SymbolKind::Operator => Lsp::OPERATOR,
        SymbolKind::TypeParameter => Lsp::TYPE_PARAMETER,
    }
}

/// A diagnostic the host shows, as a plugin is handed it: its range in bytes of the version
/// asked about, no severity read as information.
fn wire_diagnostic(diagnostic: &Diagnostic) -> wire::Diagnostic {
    wire::Diagnostic {
        range: wire::Range {
            start: diagnostic.range.start as u64,
            end: diagnostic.range.end as u64,
        },
        severity: match diagnostic.severity {
            Some(Severity::Error) => wire::Severity::Error,
            Some(Severity::Warning) => wire::Severity::Warning,
            Some(Severity::Information) | None => wire::Severity::Info,
            Some(Severity::Hint) => wire::Severity::Hint,
        },
        message: diagnostic.message.clone(),
        source: diagnostic.source.clone(),
        code: diagnostic.code.clone(),
    }
}

/// An admitted action, as fe-lsp merges it.
fn external_action(action: Action) -> ExternalAction {
    let wire = &action.action;
    ExternalAction {
        title: wire.title.clone(),
        kind: wire.kind.clone(),
        is_preferred: wire.preferred,
        disabled: wire.disabled.clone(),
        edits: (action.edits.iter())
            .map(|edit| (edit.range.clone(), edit.text.clone()))
            .collect(),
        command: wire.command.clone(),
        resolves: action.resolves(),
        data: Arc::new(action),
    }
}

/// An admitted hint, as fe-lsp merges it.
fn external_hint(hint: Hint) -> ExternalHint {
    let wire = &hint.hint;
    ExternalHint {
        offset: hint.offset,
        label: wire.label.clone(),
        kind: match wire.kind {
            HintKind::Type => Some(InlayHintKind::Type),
            HintKind::Parameter => Some(InlayHintKind::Parameter),
            HintKind::Other => None,
        },
        tooltip: wire.tooltip.clone(),
        padding_left: wire.pad_left,
        padding_right: wire.pad_right,
        resolves: hint.resolves(),
        data: Arc::new(hint),
    }
}

/// An admitted item, as fe-lsp merges it.
fn external_item(item: Item) -> ExternalItem {
    let edit = |edit: &Edit| CompletionEdit {
        range: edit.range.clone(),
        text: edit.text.clone(),
    };
    let wire = &item.item;
    ExternalItem {
        label: wire.label.clone(),
        kind: Some(kind(wire.kind)),
        detail: wire.detail.clone(),
        documentation: wire.documentation.clone(),
        filter_text: wire.filter_text.clone(),
        sort_text: wire.sort_text.clone(),
        edit: edit(&item.edit),
        additional_edits: item.additional_edits.iter().map(edit).collect(),
        snippet: wire.snippet,
        commit_characters: wire.commit_characters.clone(),
        command: wire.command.clone(),
        data: Arc::new(item),
    }
}

fn kind(kind: CompletionKind) -> CompletionItemKind {
    match kind {
        CompletionKind::Text => CompletionItemKind::TEXT,
        CompletionKind::Method => CompletionItemKind::METHOD,
        CompletionKind::Function => CompletionItemKind::FUNCTION,
        CompletionKind::Field => CompletionItemKind::FIELD,
        CompletionKind::Variable => CompletionItemKind::VARIABLE,
        CompletionKind::Class => CompletionItemKind::CLASS,
        CompletionKind::Module => CompletionItemKind::MODULE,
        CompletionKind::Property => CompletionItemKind::PROPERTY,
        CompletionKind::Keyword => CompletionItemKind::KEYWORD,
        CompletionKind::Snippet => CompletionItemKind::SNIPPET,
        CompletionKind::Color => CompletionItemKind::COLOR,
        CompletionKind::File => CompletionItemKind::FILE,
        CompletionKind::Folder => CompletionItemKind::FOLDER,
        CompletionKind::Constant => CompletionItemKind::CONSTANT,
    }
}

#[cfg(test)]
#[path = "plugin_language_tests.rs"]
mod plugin_language_tests;
#[cfg(test)]
pub(crate) use plugin_language_tests::{Notes, notes};
