//! fastedit's language server client (docs/decisions/lsp-client.md).
//!
//! - [`LspManager`] starts a server for a [`ServerSpec`] and a workspace
//!   root, each on its own thread named `fe-lsp <name>`, running async-lsp's
//!   main loop and an actor that owns the session under
//!   `async_io::block_on`. No tokio, smol or other executor.
//! - A [`ServerLauncher`] hands it the server's byte streams
//!   ([`ServerIo`]), on that thread. [`LocalLauncher`] spawns a local
//!   process in its own process group; a host may pass its own to sandbox,
//!   proxy or refuse servers.
//! - Results leave in two ways, neither tied to an executor: request
//!   futures ([`LspManager::request`]) that are `Send` and may be awaited
//!   anywhere, and an `FnMut(LspEvent) + Send` sink called on server
//!   threads.
//! - Every timeout is measured on an injected [`Clock`].
//! - [`LspManager::open`] picks a document's server by its language, from
//!   built-in specs, specs extensions contribute
//!   ([`LspManager::set_extension_specs`], each made by
//!   [`extension_spec`]), the user's `[lsp]` settings
//!   ([`LspManager::update_settings`]) and specs the host registers
//!   ([`LspManager::register_spec`]), and starts one instance per (server,
//!   workspace root) the first time a document needs it.
//! - Documents are synced from the buffer's own events: the host hands
//!   [`LspManager::open`] a `fe_buffer::Subscription`, and the server's
//!   thread drains it ([`LspManager::changed`] nudges it to).
//! - A server that crashes restarts as a new session, within a rolling
//!   budget; its status events say where it is, from `Starting` through
//!   `Ready` to `Restarting(n)` or `Stopped`. Every reply says whether an
//!   empty result is final ([`Reply`]).
//! - A server's `textDocument/publishDiagnostics` are decoded on its
//!   thread against the text it was published for, and so are the replies
//!   to `textDocument/diagnostic`, which open documents are pulled with
//!   when the server advertises `diagnosticProvider` (or, for
//!   typescript-language-server, to tsserver's own diagnostic requests:
//!   [`PullDiagnostics`]). Both lists reach the
//!   sink together as [`LspEvent::Diagnostics`] in byte ranges, with
//!   [`LspEvent::DiagnosticsCleared`] when the document closes or the
//!   session ends.
//! - [`LspManager::hover`] asks for a [`Hover`] at an offset of an open
//!   buffer: its text, and its range in that buffer's version.
//! - [`LspManager::lean_goal`] asks Lean 4's server for the [`LeanGoal`] at
//!   an offset of an open buffer: the tactic goals there, else the term's
//!   expected type ([`lean_goal`]).
//! - [`LspManager::inlay_hints`] asks for the [`InlayHint`]s in a byte range of
//!   an open buffer, and [`LspManager::resolve_inlay_hint`] fills in a hint's
//!   tooltip and edits.
//! - [`LspManager::document_links`] asks for an open buffer's
//!   [`DocumentLink`]s, and [`LspManager::resolve_document_link`] fills in
//!   a link's target.
//! - [`LspManager::document_colors`] asks for the [`ColorInformation`]s an
//!   open buffer's text spells, and [`LspManager::color_presentations`] for
//!   the [`ColorPresentation`]s that write one.
//! - [`LspManager::semantic_tokens`] asks for an open buffer's
//!   [`SemanticTokens`], in full or as a delta of the last ones: byte
//!   ranges of the buffer's version, with the names the server's legend
//!   gives their types and modifiers.
//! - [`LspManager::completion`] asks for [`Completions`] at an offset of
//!   an open buffer, as edits in that buffer's version, and
//!   [`LspManager::resolve`] fills in an item's documentation.
//! - Workspace edits (a rename's, a code action's, or a server's
//!   `workspace/applyEdit`, which reaches the sink as
//!   [`LspEvent::ApplyEdit`]) are decoded into [`FileEdits`]: byte edits
//!   of the version the server has of each open file, and LSP edits for
//!   the host to place in each closed one ([`workspace_edit`]).
//! - [`rename`], [`code_action`], [`formatting`] and [`signature_help`]
//!   hold those features.
//! - [`LspManager::execute_command_at`] has the server running for a root
//!   run one of its own commands (`workspace/executeCommand`), with its
//!   reply as JSON; [`LspManager::set_jdtls_bundles`] gives jdtls bundles
//!   to load, such as java-debug's.
//! - A server of Python's runs in the project's Python environment
//!   ([`python_env`]): its bin first on the `PATH`, its interpreter in the
//!   server's settings.
//! - [`LspNavigation`] answers fe-nav's go-to-definition, references and
//!   workspace symbols from a manager's servers, once each is ready.
//!
//! Two facts for a host embedding fe-lsp:
//!
//! - async-io starts its reactor thread lazily, and async-process starts an
//!   `async-process` thread lazily, the first time a server needs them.
//! - On macOS (anything but Linux and Windows), async-process reaps
//!   children through a `SIGCHLD` handler, which async-signal registers with
//!   `signal-hook-registry`. tokio uses the same registry, so a tokio host's
//!   handler and fe-lsp's chain rather than clobber each other.
//!
//! No public item names an async-lsp type, so the client underneath can be
//! replaced without changing this API.
//!
//! This crate must never depend on GPUI.

mod clock;
pub mod code_action;
mod code_lens;
mod completion;
mod custom;
mod diagnostics;
mod document;
mod document_color;
pub mod document_highlight;
mod document_link;
pub mod document_symbol;
mod encoding;
mod event;
mod execute_command;
pub mod external;
mod file_operations;
pub mod folding_range;
pub mod formatting;
mod glob;
pub mod hierarchy;
mod hover;
mod identity;
mod inlay_hint;
pub mod l10n;
mod launcher;
pub mod lean_goal;
pub mod linked_editing;
mod manager;
mod navigation;
mod notify;
mod pull;
mod python_env;
mod readiness;
mod registration;
mod registry;
pub mod rename;
mod requests;
mod restart;
mod router;
mod rust_analyzer_defaults;
mod semantic_tokens;
mod server;
pub mod signature_help;
mod tsserver;
mod watched_files;
pub mod workspace_edit;

#[cfg(any(test, feature = "test-support"))]
#[path = "tests/fake.rs"]
pub mod fake;

#[cfg(test)]
mod tests;

#[cfg(any(test, feature = "test-support"))]
pub use clock::ManualClock;
pub use clock::{Clock, SystemClock};
pub use code_action::{CodeAction, Payload};
pub use code_lens::CodeLens;
pub use completion::{
    CompletionEdit, CompletionItem, CompletionTrigger, Completions, kind_label, kind_name,
};
pub use custom::is_builtin_server;
pub use diagnostics::{
    Diagnostic, DiagnosticTag, FileDiagnostic, Related, Severity, decode_file_diagnostics,
};
pub use document::{Admitted, Opened, SentDocument, SentVersion};
pub use document_color::{ColorInformation, ColorPresentation};
pub use document_highlight::{DocumentHighlight, HighlightKind};
pub use document_link::DocumentLink;
pub use document_symbol::DocumentSymbol;
pub use encoding::{PositionEncoding, from_lsp, to_lsp};
pub use event::{
    LspError, LspEvent, MessageReply, Notice, Refresh, ServerHealth, ServerId, ServerProgress,
    ServerStatus, Unavailable, WorkProgress,
};
pub use folding_range::{FoldKind, FoldingRange};
pub use hierarchy::{CallEdge, HierarchyItem};
pub use hover::Hover;
pub use identity::{IncarnationId, SessionId};
pub use inlay_hint::{InlayHint, InlayHintKind};
pub use launcher::{
    ExitInfo, LOGIN_SHELL_TIMEOUT, LaunchCancel, LocalLauncher, LoginPath, PullDiagnostics,
    ReadinessMode, ServerIo, ServerLauncher, ServerProcess, ServerSpec, UnversionedDiagnostics,
};
pub use lean_goal::{LeanGoal, LeanSession, TermGoal};
pub use linked_editing::LinkedEditing;
pub use lsp_types::FileChangeType;
pub use manager::{
    DEFAULT_MAX_FILE_BYTES, Feature, JdtlsBundles, KillSwitch, LspManager, Owner, RouteServer,
    RunningServer,
};
pub use navigation::LspNavigation;
pub use python_env::{PythonEnv, PythonEnvChoice, find_python_env, python_env, serves_python};
pub use registry::{BundlesRefused, effective_spec, extension_spec, server_root};
pub use requests::{ORPHANS_MAX, Reply};
pub use semantic_tokens::{SemanticToken, SemanticTokens};
pub use signature_help::{Signature, SignatureContext, SignatureHelp, SignatureTrigger};
pub use workspace_edit::{
    ApplyClaim, ApplyReply, EditTarget, FileEdits, OperationId, decode_closed,
};
