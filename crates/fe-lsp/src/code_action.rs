//! `textDocument/codeAction` and `codeAction/resolve`: quick fixes and
//! refactors at a range, whose edits are workspace edits
//! ([`crate::workspace_edit`]) and whose commands the server may carry out
//! through `workspace/applyEdit`.
//!
//! - **Request.** The range and the diagnostics the host shows over it,
//!   in the session's encoding, each with the `data` its server gave it.
//!   Timeout 10 s (`lsp.timeouts.code_action`): an empty list.
//! - **Servers.** Merged (docs/decisions/q5j03ax2af-lsp-add-on-servers.md
//!   §5): every server of the document with `codeActionProvider` is asked
//!   at once, at the one version (a lead that is the document's only
//!   server is asked whatever it advertises, as ever), and their actions
//!   joined in server order (the lead first). Each action keeps its
//!   server ([`Payload`]): it resolves and runs there alone. A server that
//!   fails or times out contributes nothing; the answer fails only if
//!   every server did. Actions are deduped only as `merge` says: both of
//!   two actions must be final, edit-carrying and command-free. External
//!   sources ([`crate::external`]) are asked after every server, their
//!   actions joining the list after the servers' as an add-on's do, each
//!   resolved and run by its source alone; one is final when it doesn't
//!   [resolve](crate::external::ExternalAction::resolves). Their edits are
//!   of the request's buffer, at the request's version.
//! - **Order.** Quick fixes first, preferred ones first, then in server
//!   order and as each server sent them. A bare `Command` is an action with that title and
//!   no kind. Disabled actions are kept, with their reason, and never run.
//! - **Kinds.** [`CodeActionQuery`] asks for actions of given kinds
//!   (`context.only`) and says whether the ask is automatic (the lightbulb,
//!   `triggerKind` 2). Servers may ignore `only`, so only actions of a kind
//!   asked for are kept: the kind itself or a dot-separated child of it
//!   (`source` keeps `source.organizeImports`, not `sourcery`). A bare
//!   `Command` or an action with no kind is kept only when `only` is `None`.
//! - **Edits.** Decoded when the action arrives, against the document
//!   version the request was made on; [`resolve_code_action`] decodes the
//!   resolved edit against the documents the server has then.
//!
//! [`resolve_code_action`]: LspManager::resolve_code_action

use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use fe_buffer::{BufferId, Version};
use fe_text::Bias;
use futures::FutureExt;
use futures::future::BoxFuture;
use lsp_types::request::{CodeActionRequest, CodeActionResolveRequest, ExecuteCommand};
use lsp_types::{
    CodeActionContext, CodeActionKind, CodeActionOrCommand, CodeActionParams,
    CodeActionProviderCapability, CodeActionTriggerKind, ExecuteCommandParams, NumberOrString,
    ServerCapabilities, TextDocumentIdentifier,
};

use crate::completion::Origin;
use crate::diagnostics::{Diagnostic, DiagnosticTag, Severity};
use crate::document::{Admitted, Opened};
use crate::encoding::to_lsp;
use crate::event::LspError;
use crate::event::ServerId;
use crate::external::{ExternalAction, ExternalFeature, ExternalSource, Sourced};
use crate::identity::{IncarnationId, SessionId};
use crate::manager::LspManager;
use crate::requests::{Gate, merged};
use crate::workspace_edit::{EditTarget, FileEdits, OperationId};

/// What a server offers to do at a range.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct CodeAction {
    pub title: String,
    /// As the server gave it (`quickfix`, `refactor.extract`, ...).
    pub kind: Option<String>,
    pub is_preferred: bool,
    /// Why it can't be run now, if it can't: to grey it out with.
    pub disabled: Option<String>,
    /// How many of the diagnostics the request carried it says it fixes.
    pub diagnostics_fixed: usize,
    /// The name of the server that offers it, when the list has an action
    /// with the same title from another server: for a menu to show after
    /// the title, to tell the two apart.
    pub server_name: Option<String>,
    /// What's needed to resolve and run it.
    pub payload: Payload,
}

impl CodeAction {
    /// The server that offers it.
    #[cfg(test)]
    pub(crate) fn server(&self) -> ServerId {
        match &self.payload.by {
            By::Server { server, .. } => *server,
            By::External { .. } => panic!("{} is an external source's", self.title),
        }
    }

    /// Whether an external source offers it.
    pub fn is_external(&self) -> bool {
        matches!(self.payload.by, By::External { .. })
    }

    /// A quick fix, or a kind within one (`quickfix.import`).
    pub fn is_quick_fix(&self) -> bool {
        self.kind.as_deref().is_some_and(|kind| {
            kind == CodeActionKind::QUICKFIX.as_str()
                || kind
                    .strip_prefix(CodeActionKind::QUICKFIX.as_str())
                    .is_some_and(|rest| rest.starts_with('.'))
        })
    }

    /// Whether the kind is `kind` or a dot-separated child of it
    /// (`source.organizeImports` is a `source`, `sourcery` isn't).
    pub fn kind_is(&self, kind: &str) -> bool {
        self.kind.as_deref().is_some_and(|own| {
            own == kind
                || own
                    .strip_prefix(kind)
                    .is_some_and(|rest| rest.starts_with('.'))
        })
    }
}

/// What a request for code actions asks for beyond a range.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CodeActionQuery {
    /// The kinds wanted (`context.only`); `None` for all.
    pub only: Option<Vec<String>>,
    /// Asked for without the user having invoked it (`triggerKind` 2).
    pub automatic: bool,
}

/// What an action keeps of the server's reply: opaque to the host.
#[derive(Clone, Debug)]
pub struct Payload {
    by: By,
    /// Its edit, decoded when it came.
    edits: Result<Vec<FileEdits>, LspError>,
}

/// Who offers an action.
#[derive(Clone, Debug)]
enum By {
    Server {
        server: ServerId,
        /// The document it was asked for, as that session had it open:
        /// only then does it mean anything to the server.
        from: (BufferId, (SessionId, IncarnationId)),
        /// A bare `Command` in the reply, which isn't resolved.
        bare: bool,
        raw: Arc<lsp_types::CodeAction>,
    },
    /// An external source, the `order`th asked, and its action as given,
    /// to resolve and run.
    External {
        source: Sourced,
        action: ExternalAction,
        order: usize,
        /// The buffer, its path and the version the edits are of.
        at: (BufferId, PathBuf, Version),
    },
}

impl Payload {
    /// Who offers it, as the merge tells offerers apart.
    fn origin(&self) -> Origin {
        match &self.by {
            By::Server { server, .. } => Origin::Server(*server),
            By::External { order, .. } => Origin::External(*order),
        }
    }
}

impl LspManager {
    /// The code actions for `range` (bytes of `version`) of open buffer
    /// `buffer`, with `diagnostics`: those the host shows overlapping it.
    ///
    /// Empty if the server offers none, or doesn't say within
    /// `lsp.timeouts.code_action`, 10 s (which also cancels the request). Dropping the
    /// future cancels it too. It doesn't borrow the manager.
    pub fn code_actions(
        &self,
        buffer: BufferId,
        version: Version,
        range: Range<usize>,
        diagnostics: Vec<Diagnostic>,
    ) -> impl Future<Output = Result<Vec<CodeAction>, LspError>> + Send + 'static + use<> {
        self.code_actions_for(
            buffer,
            version,
            range,
            diagnostics,
            CodeActionQuery::default(),
        )
    }

    /// As [`code_actions`](Self::code_actions), asking as `query` says and
    /// keeping only the actions of the kinds it names.
    pub fn code_actions_for(
        &self,
        buffer: BufferId,
        version: Version,
        range: Range<usize>,
        diagnostics: Vec<Diagnostic>,
        query: CodeActionQuery,
    ) -> impl Future<Output = Result<Vec<CodeAction>, LspError>> + Send + 'static + use<> {
        let mut names: Vec<(Origin, String)> = (self.server_names(buffer).into_iter())
            .map(|(server, name)| (Origin::Server(server), name))
            .collect();
        let path = self.document_path(buffer);
        let sources = self.external_sources(buffer, ExternalFeature::CodeActions);
        let external: Vec<_> = (sources.into_iter().enumerate())
            .map(|(order, source)| {
                names.push((Origin::External(order), source.name()));
                let asked =
                    source.code_actions((buffer, version), range.clone(), diagnostics.clone());
                let path = path.clone();
                asked
                    .map(move |actions| {
                        let at = (buffer, path?, version);
                        let actions = (actions?.into_iter())
                            .map(|action| external(action, source.clone(), order, at.clone()));
                        Some(actions.collect::<Vec<_>>())
                    })
                    .boxed()
            })
            .collect();
        let external = self.external_asks(
            <CodeActionRequest as lsp_types::request::Request>::METHOD,
            external,
        );
        let given = diagnostics.clone();
        let only = query.only.clone();
        let trigger = if query.automatic {
            CodeActionTriggerKind::AUTOMATIC
        } else {
            CodeActionTriggerKind::INVOKED
        };
        let wanted = query.only.clone().map(|kinds| {
            kinds
                .into_iter()
                .map(CodeActionKind::from)
                .collect::<Vec<_>>()
        });
        // Whether each server resolves actions, as its capabilities are
        // known now: one still initializing counts as resolving.
        let resolving: Vec<ServerId> = (self.servers_of(buffer).into_iter())
            .filter(|&server| self.capabilities(server).is_none_or(|c| resolves(&c)))
            .collect();
        let only_external = query.only.clone();
        let mut asks = self.ask_each::<CodeActionRequest, _>(
            buffer,
            version,
            Gate::UnlessLoneLead,
            FEATURE,
            provides_actions,
            move |at| {
                let text = &at.document.sent.text;
                let end = text.clip_offset(range.end, Bias::Right);
                let start = text.clip_offset(range.start, Bias::Left).min(end);
                CodeActionParams {
                    text_document: TextDocumentIdentifier {
                        uri: at.document.uri.clone(),
                    },
                    range: lsp_types::Range::new(
                        to_lsp(text, start, at.encoding),
                        to_lsp(text, end, at.encoding),
                    ),
                    context: CodeActionContext {
                        diagnostics: diagnostics.iter().map(|d| encode(d, at)).collect(),
                        only: wanted.clone(),
                        trigger_kind: Some(trigger),
                    },
                    work_done_progress_params: Default::default(),
                    partial_result_params: Default::default(),
                }
            },
            move |server, reply, admitted| {
                let sent: Vec<_> = given.iter().map(|d| encode(d, &admitted)).collect();
                let actions: Vec<_> = (reply.result.into_iter().flatten())
                    .map(|action| convert(action, &admitted, server, &sent))
                    .filter(|action| match &only {
                        None => true,
                        Some(kinds) => kinds.iter().any(|kind| action.kind_is(kind)),
                    })
                    .collect();
                (actions, !resolving.contains(&server))
            },
        );
        // After every server, each action final unless it resolves.
        for ask in external {
            let only = only_external.clone();
            asks.push(
                // One that doesn't answer has failed, as a server that
                // doesn't has.
                ask.map(move |actions| {
                    let actions = (actions?.into_iter())
                        .filter(|action| match &only {
                            None => true,
                            Some(kinds) => kinds.iter().any(|kind| action.kind_is(kind)),
                        })
                        .collect();
                    Ok(Some((actions, true)))
                })
                .boxed(),
            );
        }
        merged(asks).map(move |answer| match answer {
            Ok(parts) => {
                let mut actions = merge(parts.unwrap_or_default(), &names);
                // Stable: server order, then each server's own, within
                // each rank.
                let rank =
                    |action: &CodeAction| match (action.is_quick_fix(), action.diagnostics_fixed) {
                        (true, 1..) => 0,
                        (true, 0) => 1,
                        (false, _) => 2,
                    };
                actions.sort_by_key(|action| (rank(action), !action.is_preferred));
                Ok(actions)
            }
            Err(LspError::Timeout) => Ok(Vec::new()),
            Err(err) => Err(err),
        })
    }

    /// `action` with the edit its server resolves: `codeAction/resolve`, if
    /// the server advertises `resolveProvider` and the action has no edit.
    /// Otherwise, or if the server doesn't answer within
    /// `lsp.timeouts.resolve`, the action as it is.
    pub fn resolve_code_action(
        &self,
        action: &CodeAction,
    ) -> BoxFuture<'static, Result<CodeAction, LspError>> {
        let action = action.clone();
        let (server, from, bare, raw) = match &action.payload.by {
            By::Server {
                server,
                from,
                bare,
                raw,
            } => (*server, *from, *bare, raw.clone()),
            By::External {
                source,
                action: given,
                order,
                at,
            } => {
                // Gone with what offered it, final or not.
                if !source.0.is_current(given) {
                    return futures::future::ready(Err(LspError::ServerDown)).boxed();
                }
                if !given.resolves || action.disabled.is_some() {
                    return futures::future::ready(Ok(action)).boxed();
                }
                let method = <CodeActionResolveRequest as lsp_types::request::Request>::METHOD;
                let (source, order, at) = (source.0.clone(), *order, at.clone());
                let asked = source.resolve_action(given.clone()).map(Some).boxed();
                let asked = self.external_asks(method, [asked]).remove(0);
                return asked
                    .map(move |resolved| {
                        Ok(match resolved {
                            Ok(resolved) => {
                                let mut resolved = external(resolved, source, order, at);
                                // What the host shows stays as it was.
                                resolved.title = action.title;
                                resolved.kind = action.kind;
                                resolved.is_preferred = action.is_preferred;
                                resolved.disabled = action.disabled;
                                resolved.diagnostics_fixed = action.diagnostics_fixed;
                                resolved.server_name = action.server_name;
                                resolved
                            }
                            Err(_) => action,
                        })
                    })
                    .boxed();
            }
        };
        let resolves = action.disabled.is_none()
            && !bare
            && raw.edit.is_none()
            && self
                .capabilities(server)
                .is_some_and(|capabilities| resolves(&capabilities));
        let reply = resolves.then(|| {
            self.request_with_documents_if::<CodeActionResolveRequest>(
                server,
                (*raw).clone(),
                move |opened| has_open(opened, from),
            )
            .boxed()
        });
        async move {
            let Some(reply) = reply else {
                return Ok(action);
            };
            match reply.await {
                Err(LspError::Timeout) => Ok(action),
                Err(err) => Err(err),
                // The session or document it came from has gone.
                Ok(None) => Ok(action),
                Ok(Some((reply, opened))) => {
                    let mut action = action;
                    let resolved = reply.result;
                    action.payload.edits = match resolved.edit.clone() {
                        Some(edit) => opened.decode_workspace_edit(edit),
                        None => Ok(Vec::new()),
                    };
                    if let By::Server { raw, .. } = &mut action.payload.by {
                        *raw = Arc::new(lsp_types::CodeAction {
                            // What the host shows stays as it was.
                            title: raw.title.clone(),
                            diagnostics: raw.diagnostics.clone(),
                            command: resolved.command.clone().or_else(|| raw.command.clone()),
                            ..resolved
                        });
                    }
                    Ok(action)
                }
            }
        }
        .boxed()
    }

    /// `action`'s edit decoded: empty if it has none. The edit of an
    /// action as it came, or as [`resolve_code_action`](Self::resolve_code_action)
    /// gave it. `ServerDown` for an external source's action once what
    /// offered it is gone ([`ExternalSource::is_current`]).
    pub fn code_action_edits(&self, action: &CodeAction) -> Result<Vec<FileEdits>, LspError> {
        // A source's, only while what offered it is there to: none from a
        // plugin's load that has ended, resolved or not.
        if let By::External {
            source,
            action: given,
            ..
        } = &action.payload.by
            && !source.0.is_current(given)
        {
            return Err(LspError::ServerDown);
        }
        action.payload.edits.clone()
    }

    /// Has `action`'s server run its command, with its arguments
    /// (`workspace/executeCommand`). Any edit it applies in doing so
    /// arrives as [`LspEvent::ApplyEdit`](crate::LspEvent::ApplyEdit).
    ///
    /// Nothing is sent for an action with no command, and a disabled one
    /// is an error: it's never run.
    pub fn run_code_action_command(
        &self,
        action: &CodeAction,
    ) -> impl Future<Output = Result<(), LspError>> + Send + 'static + use<> {
        let refused = action.disabled.as_ref().map(|why| {
            LspError::Unavailable(
                kiln_l10n::tr!("lsp-action-disabled", why = why.as_str())
                    .to_string()
                    .into(),
            )
        });
        let reply = match (&refused, &action.payload.by) {
            (
                None,
                By::Server {
                    server, from, raw, ..
                },
            ) => (raw.command.as_ref())
                .map(|command| self.execute_command(*server, command, *from).boxed()),
            (None, By::External { source, action, .. }) => {
                (action.command.is_some()).then(|| source.0.run_action_command(action.clone()))
            }
            _ => None,
        };
        async move {
            if let Some(err) = refused {
                return Err(err);
            }
            match reply {
                Some(reply) => reply.await,
                None => Ok(()),
            }
        }
    }

    /// Has `server` run `command` with its arguments
    /// (`workspace/executeCommand`), sent only while the session `from`
    /// came from has that opening of the document: `Unavailable` if not.
    pub(crate) fn execute_command(
        &self,
        server: ServerId,
        command: &lsp_types::Command,
        from: (BufferId, (SessionId, IncarnationId)),
    ) -> impl Future<Output = Result<(), LspError>> + Send + 'static + use<> {
        let reply = self
            .request_if::<ExecuteCommand>(
                server,
                ExecuteCommandParams {
                    command: command.command.clone(),
                    arguments: command.arguments.clone().unwrap_or_default(),
                    work_done_progress_params: Default::default(),
                },
                move |opened| has_open(opened, from),
            )
            .boxed();
        async move {
            match reply.await? {
                Some(_) => Ok(()),
                None => Err(LspError::Unavailable(
                    kiln_l10n::tr!("lsp-action-stale").to_string().into(),
                )),
            }
        }
    }
}

/// What `Unavailable` says when no server provides code actions.
const FEATURE: &str = "codeAction";

/// Whether the server provides code actions.
fn provides_actions(capabilities: &ServerCapabilities) -> bool {
    !matches!(
        capabilities.code_action_provider,
        None | Some(CodeActionProviderCapability::Simple(false))
    )
}

/// Whether the server resolves the code actions it gives.
fn resolves(capabilities: &ServerCapabilities) -> bool {
    matches!(
        capabilities.code_action_provider,
        Some(CodeActionProviderCapability::Options(
            lsp_types::CodeActionOptions {
                resolve_provider: Some(true),
                ..
            }
        ))
    )
}

/// Servers' actions, in server order, each with whether its server
/// doesn't resolve actions, as one list (§5, "Code-action dedupe"): two
/// actions from different servers collapse into the earlier server's only
/// when *each* has an edit, has no command, and comes from a server that
/// doesn't resolve, and the two are equal in title, kind, edit (as
/// decoded, so position encodings don't matter), `disabled` and
/// `isPreferred`. Otherwise both stay, and entries left with the same
/// title from two servers carry their server's name.
fn merge(parts: Vec<(Vec<CodeAction>, bool)>, names: &[(Origin, String)]) -> Vec<CodeAction> {
    let mut actions: Vec<CodeAction> = Vec::new();
    // The qualifying actions kept, by title.
    let mut kept: std::collections::HashMap<String, Vec<usize>> = Default::default();
    for (given, final_actions) in parts {
        for action in given {
            if final_actions && qualifies(&action) {
                let same = kept.entry(action.title.clone()).or_default();
                let earlier = (same.iter()).any(|&at| {
                    let other: &CodeAction = &actions[at];
                    other.payload.origin() != action.payload.origin() && equivalent(other, &action)
                });
                if earlier {
                    continue;
                }
                same.push(actions.len());
            }
            actions.push(action);
        }
    }
    crate::completion::name_twins(
        &mut actions,
        |action| &action.title,
        |action| action.payload.origin(),
        names,
        |action, name| action.server_name = Some(name),
    );
    actions
}

/// Whether `action`, from a server that doesn't resolve, may collapse
/// with an equal one: it has an edit, decoded, and no command. An
/// external source's has edits, no command, and doesn't resolve.
fn qualifies(action: &CodeAction) -> bool {
    match &action.payload.by {
        By::Server { bare, raw, .. } => {
            !bare && raw.edit.is_some() && action.payload.edits.is_ok() && raw.command.is_none()
        }
        By::External { action: given, .. } => {
            !given.resolves
                && !given.edits.is_empty()
                && given.command.is_none()
                && action.payload.edits.is_ok()
        }
    }
}

/// Whether two qualifying actions do exactly the same.
fn equivalent(a: &CodeAction, b: &CodeAction) -> bool {
    a.title == b.title
        && a.kind == b.kind
        && a.disabled == b.disabled
        && a.is_preferred == b.is_preferred
        && same_edits(&a.payload.edits, &b.payload.edits)
}

/// Whether two decoded edits do the same, whatever [`OperationId`]s each
/// decoding minted: operations are matched by their place in the edit, so
/// a dependency names the same operation in both or it doesn't match.
fn same_edits(a: &Result<Vec<FileEdits>, LspError>, b: &Result<Vec<FileEdits>, LspError>) -> bool {
    let (Ok(a), Ok(b)) = (a, b) else {
        return a == b;
    };
    let ids = |edits: &[FileEdits]| -> Vec<OperationId> {
        edits.iter().filter_map(|edit| edit.operation).collect()
    };
    let (ids_a, ids_b) = (ids(a), ids(b));
    a.len() == b.len()
        && ids_a.len() == ids_b.len()
        && a.iter().zip(b).all(|(a, b)| {
            a.path == b.path
                && a.operation.is_some() == b.operation.is_some()
                && same_target(&a.target, &b.target, (&ids_a, &ids_b))
        })
}

/// Whether two targets are equal, their dependencies compared by the
/// ordinal of the operation they name in `(a's, b's)` operations.
fn same_target(a: &EditTarget, b: &EditTarget, ids: (&[OperationId], &[OperationId])) -> bool {
    let place = |ids: &[OperationId], id| ids.iter().position(|&known| known == id);
    let same_result = |a: &Result<EditTarget, String>, b: &Result<EditTarget, String>| match (a, b)
    {
        (Ok(a), Ok(b)) => same_target(a, b, ids),
        (Err(a), Err(b)) => a == b,
        _ => false,
    };
    match (a, b) {
        (
            EditTarget::Depends {
                on: on_a,
                made: made_a,
                skipped: skipped_a,
            },
            EditTarget::Depends {
                on: on_b,
                made: made_b,
                skipped: skipped_b,
            },
        ) => {
            let (at_a, at_b) = (place(ids.0, *on_a), place(ids.1, *on_b));
            at_a.is_some()
                && at_a == at_b
                && same_result(made_a, made_b)
                && same_result(skipped_a, skipped_b)
        }
        _ => a == b,
    }
}

/// Whether the server has the document an action came from open as it was.
fn has_open(opened: &Opened, (buffer, identity): (BufferId, (SessionId, IncarnationId))) -> bool {
    (opened.documents.iter())
        .any(|document| document.buffer == buffer && document.identity == identity)
}

/// `diagnostic` as the server has the document `at`.
fn encode(diagnostic: &Diagnostic, at: &Admitted) -> lsp_types::Diagnostic {
    let text = &at.document.sent.text;
    let end = text.clip_offset(diagnostic.range.end, Bias::Right);
    let start = text
        .clip_offset(diagnostic.range.start, Bias::Left)
        .min(end);
    let tags: Vec<_> = (diagnostic.tags.iter())
        .map(|tag| match tag {
            DiagnosticTag::Unnecessary => lsp_types::DiagnosticTag::UNNECESSARY,
            DiagnosticTag::Deprecated => lsp_types::DiagnosticTag::DEPRECATED,
        })
        .collect();
    lsp_types::Diagnostic {
        range: lsp_types::Range::new(
            to_lsp(text, start, at.encoding),
            to_lsp(text, end, at.encoding),
        ),
        severity: diagnostic.severity.map(|severity| match severity {
            Severity::Error => lsp_types::DiagnosticSeverity::ERROR,
            Severity::Warning => lsp_types::DiagnosticSeverity::WARNING,
            Severity::Information => lsp_types::DiagnosticSeverity::INFORMATION,
            Severity::Hint => lsp_types::DiagnosticSeverity::HINT,
        }),
        // A code of digits was a number as often as not.
        code: diagnostic
            .code
            .as_ref()
            .map(|code| match code.parse::<i32>() {
                Ok(number) if number.to_string() == *code => NumberOrString::Number(number),
                _ => NumberOrString::String(code.clone()),
            }),
        source: diagnostic.source.clone(),
        message: diagnostic.message.clone(),
        tags: (!tags.is_empty()).then_some(tags),
        // The server's token is its own: another's never sees it.
        data: match diagnostic.server {
            Some(owner) if owner != at.server => None,
            _ => diagnostic.data.clone(),
        },
        ..Default::default()
    }
}

/// One entry of a reply as a [`CodeAction`]. `sent` are the diagnostics the
/// request carried, as it carried them.
fn convert(
    entry: CodeActionOrCommand,
    at: &Admitted,
    server: ServerId,
    sent: &[lsp_types::Diagnostic],
) -> CodeAction {
    let (raw, bare) = match entry {
        CodeActionOrCommand::Command(command) => (
            lsp_types::CodeAction {
                title: command.title.clone(),
                command: Some(command),
                ..Default::default()
            },
            true,
        ),
        CodeActionOrCommand::CodeAction(action) => (action, false),
    };
    let edits = match raw.edit.clone() {
        Some(edit) => at.decode_workspace_edit(edit),
        None => Ok(Vec::new()),
    };
    let fixed = (raw.diagnostics.iter().flatten())
        .filter(|fixed| {
            sent.iter().any(|sent| {
                (sent.range, &sent.message, &sent.code)
                    == (fixed.range, &fixed.message, &fixed.code)
            })
        })
        .count();
    CodeAction {
        title: raw.title.clone(),
        kind: raw.kind.as_ref().map(|kind| kind.as_str().to_owned()),
        is_preferred: raw.is_preferred == Some(true),
        disabled: raw
            .disabled
            .as_ref()
            .map(|disabled| disabled.reason.clone()),
        diagnostics_fixed: fixed,
        server_name: None,
        payload: Payload {
            by: By::Server {
                server,
                from: (at.document.buffer, at.document.identity),
                bare,
                raw: Arc::new(raw),
            },
            edits,
        },
    }
}

/// An external source's `action`, the `order`th source asked, whose edits
/// are of `at`'s buffer (with its path) at its version.
fn external(
    action: ExternalAction,
    source: Arc<dyn ExternalSource>,
    order: usize,
    at: (BufferId, PathBuf, Version),
) -> CodeAction {
    let (buffer, path, version) = at.clone();
    // A plugin source is named by its plugin id.
    let plugin: Arc<str> = Arc::from(source.name());
    let edits = match action.edits.is_empty() {
        true => Vec::new(),
        false => vec![FileEdits {
            path,
            target: EditTarget::Open {
                buffer,
                version,
                edits: action.edits.clone(),
            },
            operation: None,
            plugin: Some(plugin),
        }],
    };
    CodeAction {
        title: action.title.clone(),
        kind: action.kind.clone(),
        is_preferred: action.is_preferred,
        disabled: action.disabled.clone(),
        diagnostics_fixed: 0,
        server_name: None,
        payload: Payload {
            by: By::External {
                source: Sourced(source),
                action,
                order,
                at,
            },
            edits: Ok(edits),
        },
    }
}

#[cfg(test)]
#[path = "code_action_tests.rs"]
mod tests;
