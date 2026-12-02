//! Plugins' language providers as fe-lsp's external sources
//! (docs/decisions/dqsjfernkt-plugins-stage-3.md §4.1).
//!
//! [`install`] makes fe-plugin's [`Languages`] the process's external sources: each provider
//! of a document's language is asked after every language server, in plugin id order, and its
//! answers join their merge ([`fe_lsp::external`]). A request names the buffer as fe-lsp knows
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

use std::sync::Arc;
use std::time::{Duration, Instant};

use fe_buffer::{BufferId, Text, Version};
use fe_lsp::external::{
    ExternalAt, ExternalDoc, ExternalFeature, ExternalItem, ExternalList, ExternalSource,
    ExternalSources,
};
use fe_lsp::{CompletionEdit, Hover, LspError, Signature, SignatureHelp};
use fe_plugin::language::{
    At, Cancel, CompletionKind, Edit, Features, Item, Languages, Queued, Registered, Request,
};
use futures::FutureExt as _;
use futures::future::BoxFuture;
use kiln_l10n::verbatim;
use lsp_types::CompletionItemKind;

use crate::plugin_bridge::Bridge;

/// Open buffers as plugins know them.
pub(crate) trait PluginBuffers: Send + Sync {
    /// `buffer`'s id and plugin version, and its text, if it is open and still at `version`;
    /// waited for until `queued`'s deadline, or until it is cancelled.
    fn at(&self, buffer: BufferId, version: Version, queued: &Queued) -> Option<(u64, u64, Text)>;
}

/// The open buffers, read on the main thread through the plugins' bridge.
struct Bridged(Bridge);

impl PluginBuffers for Bridged {
    fn at(&self, buffer: BufferId, version: Version, queued: &Queued) -> Option<(u64, u64, Text)> {
        let cancelled = || queued.is_cancelled();
        (self.0).plugin_buffer(buffer, version, queued.deadline(), &cancelled)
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
        let features = match feature {
            ExternalFeature::Completion => Features::COMPLETION,
            ExternalFeature::Hover => Features::HOVER,
            ExternalFeature::SignatureHelp => Features::SIGNATURE_HELP,
        };
        (self.languages.providers(doc.language, features).into_iter())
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
