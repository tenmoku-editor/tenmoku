//! Plugins' language providers in the workbench's language-server merge: a provider's items
//! after the fake server's, deduped against an equal final one, resolved by the plugin, and
//! nothing followed up after a reload; its definitions inside the open roots, its code actions
//! without their edits and run by the plugin, and its inlay hints resolved by their load alone. The plugin is a stand-in [`LanguagePlugin`] answering
//! what each test sets; its buffers are the one file the test opens. The last tests call a
//! real plugin, running in the host, through its [`LateHandle`](super::super::LateHandle): a
//! call withdrawn while it waits for the plugin, or in its thread's queue, never runs.

use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use fe_buffer::{BufferId, Text, Version};
use fe_command::capability::{Capability, Grants};
use fe_lsp::fake::{InitializeReply, Record, Reply, Script, Scripted, initialize_result};
use fe_lsp::{CompletionItem, CompletionTrigger, LspManager};
use fe_plugin::HostState;
use fe_plugin::fastedit::editor::buffer::TextEdit;
use fe_plugin::fastedit::editor::language::Host;
use fe_plugin::language::{
    At, CodeAction, CompletionKind, CompletionList, Features, HintKind, InlayHint, LanguageCall,
    LanguagePlugin, LanguageReply, Languages, Location, Position, Provider, Queued, Replace,
    Request, State, Wanted, WorkspaceSymbol,
};
use gpui::TestAppContext;
use kiln::core::{
    ApiVersion,
    extension::{ExtensionApi, load_manifest},
};
use kiln_plugin::bindings::Error;
use kiln_plugin::grants::GrantStore;
use kiln_plugin::manifest::{ExtensionOrigin, PluginManifest};
use kiln_plugin::runner::CallError;
use lsp_types::{
    CompletionOptions, PositionEncodingKind, ServerCapabilities,
    request::{Completion, Request as _, ResolveCompletionItem},
};
use serde_json::json;

use super::{PluginBuffers, sources};
use crate::plugin_bridge::Opened;
use crate::tests::lsp::Lsp;

const PLUGIN: &str = "acme.words";
const FILE: &str = "src/words.rs";
/// `va` typed in `main`: the word is bytes 12..14.
const TEXT: &str = "fn main() { va }\n";
const CARET: usize = 14;

/// Answers what the test sets, and keeps the calls it was asked.
#[derive(Default)]
struct Plugin {
    items: Vec<fe_plugin::language::CompletionItem>,
    documentation: Option<String>,
    locations: Vec<Location>,
    actions: Vec<CodeAction>,
    hints: Vec<InlayHint>,
    symbols: Vec<fe_plugin::language::Symbol>,
    tooltip: Option<String>,
    /// Names its symbols, and labels its hints, with the provider asked.
    by_provider: bool,
    calls: Vec<String>,
    /// Told of each call as it starts, which then waits for the gate.
    entered: Option<std::sync::mpsc::Sender<()>>,
    gate: Option<Arc<Mutex<()>>>,
}

impl LanguagePlugin for Plugin {
    fn call_language(
        &mut self,
        call: LanguageCall,
        wanted: &Wanted,
    ) -> Result<Option<LanguageReply>, CallError> {
        if let Some(entered) = &self.entered {
            entered.send(()).ok();
        }
        if let Some(gate) = &self.gate {
            drop(lock(gate));
        }
        if !wanted() {
            return Ok(None);
        }
        Ok(Some(match call {
            LanguageCall::Complete { .. } => {
                self.calls.push("complete".into());
                LanguageReply::Complete(Ok(CompletionList {
                    incomplete: false,
                    items: self.items.clone(),
                }))
            }
            LanguageCall::Resolve { mut item, .. } => {
                self.calls.push(format!("resolve {}", item.label));
                item.documentation = self.documentation.clone();
                LanguageReply::Resolve(Ok(item))
            }
            LanguageCall::Locations { .. } => {
                self.calls.push("locations".into());
                LanguageReply::Locations(Ok(self.locations.clone()))
            }
            LanguageCall::WorkspaceSymbols { query, .. } => {
                self.calls.push(format!("workspace-symbols {query}"));
                let found = (self.locations.iter()).map(|location| WorkspaceSymbol {
                    name: query.clone(),
                    kind: fe_plugin::language::SymbolKind::Function,
                    container: None,
                    location: location.clone(),
                });
                LanguageReply::WorkspaceSymbols(Ok(found.collect()))
            }
            LanguageCall::CodeActions { .. } => {
                self.calls.push("code-actions".into());
                LanguageReply::CodeActions(Ok(self.actions.clone()))
            }
            LanguageCall::RunCommand { id } => {
                self.calls.push(format!("run {id}"));
                LanguageReply::RunCommand(Ok(()))
            }
            LanguageCall::DocumentSymbols { provider, .. } => {
                self.calls.push("document-symbols".into());
                let mut symbols = self.symbols.clone();
                if self.by_provider {
                    symbols.iter_mut().for_each(|s| s.name = provider.clone());
                }
                LanguageReply::DocumentSymbols(Ok(symbols))
            }
            LanguageCall::InlayHints { provider, .. } => {
                self.calls.push("inlay-hints".into());
                let mut hints = self.hints.clone();
                if self.by_provider {
                    hints.iter_mut().for_each(|h| h.label = provider.clone());
                }
                LanguageReply::InlayHints(Ok(hints))
            }
            LanguageCall::ResolveInlayHint { mut hint, .. } => {
                self.calls.push(format!("resolve {}", hint.label));
                hint.tooltip = self.tooltip.clone();
                LanguageReply::ResolveInlayHint(Ok(hint))
            }
            other => unreachable!("{other:?}"),
        }))
    }
}

/// The one open file, as plugins see it: buffer 1 at version 1, in the one root open, the
/// active window's.
struct OneFile {
    buffer: BufferId,
    version: Version,
    root: PathBuf,
    /// Its text.
    text: &'static str,
    /// The files open besides, as the host has them.
    files: Mutex<Vec<(PathBuf, fe_lsp::external::ExternalOpen)>>,
}

impl PluginBuffers for OneFile {
    fn at(&self, buffer: BufferId, version: Version, _: &Queued) -> Option<(u64, u64, Text)> {
        (buffer == self.buffer && version == self.version).then(|| (1, 1, Text::new(self.text)))
    }

    fn open(&self, _: &Queued) -> Option<Opened> {
        Some(Opened {
            roots: vec![self.root.clone()],
            active: Some(self.root.clone()),
            files: lock(&self.files).clone(),
        })
    }
}

struct Setup {
    s: Lsp,
    root: PathBuf,
    buffers: Arc<OneFile>,
    manager: Arc<Mutex<LspManager>>,
    buffer: BufferId,
    version: Version,
    languages: Languages,
    plugin: Arc<Mutex<Plugin>>,
}

fn lock<T: ?Sized>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A Rust workbench whose server completes without resolving, answering `value`, and the
/// plugin, loaded, its provider for Rust registered as `resolves` says.
fn setup(cx: &mut TestAppContext, resolves: bool) -> Setup {
    let mut init = initialize_result(Some(PositionEncodingKind::UTF8));
    init.capabilities = ServerCapabilities {
        completion_provider: Some(CompletionOptions {
            resolve_provider: Some(false),
            ..CompletionOptions::default()
        }),
        ..init.capabilities
    };
    let script = Script {
        initialize: InitializeReply::Result(Box::new(init)),
        ..Script::default()
    };
    let mut s = Lsp::with_scripts(cx, script, Script::default());
    s.set_trust(true);
    let value = json!({
        "label": "value",
        "kind": 6,
        "textEdit": {
            "range": {
                "start": { "line": 0, "character": 12 },
                "end": { "line": 0, "character": CARET },
            },
            "newText": "value",
        },
    });
    let list = json!({ "isIncomplete": false, "items": [value] });
    (s.fake).set_reply(Completion::METHOD, Scripted::now(Reply::Result(list)));
    fs::write(s.path(FILE), TEXT).unwrap();
    s.open(FILE);
    let uri = s.uri(FILE);
    s.fake
        .wait_for_document(&uri, "didOpen", |r| r.is_some_and(|r| r.open));
    let root = s.root.clone();
    let manager = (s.workbench)
        .read_with(&s.cx, |w, _| w.lsp_manager_at(&root))
        .expect("a manager");
    let (buffer, version) = s.workbench.read_with(&s.cx, |w, cx| {
        let editor = w.active_editor(cx).expect("the file is shown").read(cx);
        let buffer = editor.model().buffer();
        (buffer.id(), buffer.version())
    });
    let languages = Languages::default();
    let plugin = Arc::new(Mutex::new(Plugin::default()));
    load(&languages, &plugin, resolves);
    let buffers = Arc::new(OneFile {
        buffer,
        version,
        root: root.clone(),
        text: TEXT,
        files: Mutex::default(),
    });
    let wait = std::time::Duration::from_secs(10);
    lock(&manager).set_external_sources(sources(&languages, buffers.clone(), wait));
    Setup {
        s,
        root,
        buffers,
        manager,
        buffer,
        version,
        languages,
        plugin,
    }
}

/// A load of the plugin on `languages`, answering through `plugin`, with its provider for
/// Rust registered.
fn load(languages: &Languages, plugin: &Arc<Mutex<Plugin>>, resolves: bool) {
    load_granted(languages, plugin, resolves, &[]);
}

/// As [`load`], granted `more` besides `language` and `buffer.read`.
fn load_granted(
    languages: &Languages,
    plugin: &Arc<Mutex<Plugin>>,
    resolves: bool,
    more: &[Capability],
) {
    let provider = Provider {
        languages: vec!["rust".into()],
        features: Features::COMPLETION
            | Features::DEFINITION
            | Features::WORKSPACE_SYMBOLS
            | Features::CODE_ACTIONS
            | Features::INLAY_HINTS,
        completion_triggers: Vec::new(),
        signature_triggers: Vec::new(),
        resolves_completions: resolves,
    };
    load_providers(languages, plugin, vec![("words", provider)], more);
}

/// A load of the plugin on `languages`, answering through `plugin`, granted `more` besides
/// `language` and `buffer.read`, with `providers` registered.
fn load_providers(
    languages: &Languages,
    plugin: &Arc<Mutex<Plugin>>,
    providers: Vec<(&str, Provider)>,
    more: &[Capability],
) {
    let grants: Grants = [Capability::Language, Capability::BufferRead]
        .into_iter()
        .chain(more.iter().cloned())
        .collect();
    let mut host = HostState {
        language: State::new(PLUGIN, &grants, languages),
        ..HostState::default()
    };
    for (id, provider) in providers {
        Host::register(&mut host, id.into(), provider).unwrap();
    }
    (host.language).bind(plugin.clone());
}

fn word(label: &str, kind: CompletionKind) -> fe_plugin::language::CompletionItem {
    fe_plugin::language::CompletionItem {
        label: label.into(),
        kind,
        detail: None,
        documentation: None,
        filter_text: None,
        sort_text: None,
        text: label.into(),
        replace: Replace::Word,
        additional_edits: Vec::new(),
        snippet: false,
        commit_characters: Vec::new(),
        command: None,
        data: None,
    }
}

impl Setup {
    /// The merged list at the caret.
    fn complete(&self) -> Vec<CompletionItem> {
        let asked = lock(&self.manager).completion(
            self.buffer,
            self.version,
            CARET,
            CompletionTrigger::Invoked,
        );
        let list = futures::executor::block_on(asked).unwrap().expect("a list");
        list.items
    }

    fn resolve(&self, item: CompletionItem) -> CompletionItem {
        let asked = lock(&self.manager).resolve(item);
        futures::executor::block_on(asked).unwrap()
    }

    fn calls(&self) -> Vec<String> {
        lock(&self.plugin).calls.clone()
    }

    /// The requests the fake server got of `method`.
    fn server_asked(&self, method: &str) -> usize {
        (self.s.fake.records().iter())
            .filter(|record| matches!(record, Record::Request { method: m, .. } if m == method))
            .count()
    }
}

fn labels(items: &[CompletionItem]) -> Vec<(&str, bool)> {
    (items.iter())
        .map(|item| (item.label.as_str(), item.is_external()))
        .collect()
}

#[gpui::test]
fn plugin_items_merged_after_fake_server_items(cx: &mut TestAppContext) {
    let f = setup(cx, true);
    lock(&f.plugin).items = vec![
        word("vault", CompletionKind::Variable),
        word("vary", CompletionKind::Function),
    ];
    let items = f.complete();
    assert_eq!(
        labels(&items),
        [("value", false), ("vault", true), ("vary", true)]
    );
    // The plugin's edits are the host's span: the word before the caret.
    assert_eq!(items[1].edit.range, 12..CARET);
    assert_eq!(items[1].edit.text, "vault");
    assert_eq!(f.calls(), ["complete"]);
    assert_eq!(f.server_asked(Completion::METHOD), 1);
}

#[gpui::test]
fn final_item_deduped_against_equal_one(cx: &mut TestAppContext) {
    // The plugin's items are final: its `value`, equal to the server's, collapses into it.
    let f = setup(cx, false);
    lock(&f.plugin).items = vec![
        word("value", CompletionKind::Variable),
        word("vault", CompletionKind::Variable),
    ];
    let mut items = f.complete();
    assert_eq!(labels(&items), [("value", false), ("vault", true)]);
    // Final, the surviving one isn't resolved: the plugin isn't asked.
    lock(&f.plugin).documentation = Some("A place for values.".into());
    let vault = items.remove(1);
    let resolved = f.resolve(vault.clone());
    assert_eq!(resolved.documentation, vault.documentation);
    assert_eq!(f.calls(), ["complete"]);
    lock(&f.plugin).documentation = None;
    // Not equal (another kind), it stays, named for the menu to tell apart.
    lock(&f.plugin).items = vec![word("value", CompletionKind::Function)];
    let items = f.complete();
    assert_eq!(labels(&items), [("value", false), ("value", true)]);
    assert_eq!(items[1].server_name.as_deref(), Some(PLUGIN));
    // A provider that resolves its items isn't final: an equal item stays.
    load(&f.languages, &f.plugin, true);
    lock(&f.plugin).items = vec![word("value", CompletionKind::Variable)];
    assert_eq!(labels(&f.complete()), [("value", false), ("value", true)]);
}

#[gpui::test]
fn resolve_goes_to_the_plugin(cx: &mut TestAppContext) {
    let f = setup(cx, true);
    lock(&f.plugin).items = vec![word("vault", CompletionKind::Variable)];
    lock(&f.plugin).documentation = Some("A place for values.".into());
    let item = f.complete().remove(1);
    let resolved = f.resolve(item.clone());
    assert_eq!(
        resolved.documentation.as_deref(),
        Some("A place for values.")
    );
    assert_eq!(resolved.edit, item.edit);
    assert!(resolved.is_external());
    assert_eq!(f.calls(), ["complete", "resolve vault"]);
    // The server never heard of it.
    assert_eq!(f.server_asked(ResolveCompletionItem::METHOD), 0);
}

#[gpui::test]
fn reload_drops_follow_ups(cx: &mut TestAppContext) {
    let f = setup(cx, true);
    lock(&f.plugin).items = vec![word("vault", CompletionKind::Variable)];
    lock(&f.plugin).documentation = Some("A place for values.".into());
    let item = f.complete().remove(1);
    // The plugin reloads: a new load, answering through a new handle.
    let reloaded = Arc::new(Mutex::new(Plugin::default()));
    load(&f.languages, &reloaded, true);
    // The earlier load's item is resolved by neither load: it stays as it was.
    let resolved = f.resolve(item.clone());
    assert_eq!(resolved.documentation, None);
    assert_eq!(f.calls(), ["complete"]);
    assert!(lock(&reloaded).calls.is_empty());
    // The new load answers new requests.
    lock(&reloaded).items = vec![word("vary", CompletionKind::Variable)];
    assert_eq!(labels(&f.complete()), [("value", false), ("vary", true)]);
    assert_eq!(lock(&reloaded).calls, ["complete"]);
}

#[test]
fn dropped_request_never_reaches_the_plugin() {
    // As fe-lsp drops a source's future when its wait runs out: the request waiting in line
    // leaves it, and the plugin is asked only the one under way.
    let languages = Languages::default();
    let plugin = Arc::new(Mutex::new(Plugin::default()));
    load(&languages, &plugin, true);
    let buffer = fe_buffer::Buffer::new(TEXT);
    let (id, version) = (buffer.id(), buffer.version());
    let wait = std::time::Duration::from_secs(10);
    let buffers = Arc::new(OneFile {
        buffer: id,
        version,
        root: PathBuf::from("/"),
        text: TEXT,
        files: Mutex::default(),
    });
    let doc = fe_lsp::external::ExternalDoc {
        buffer: id,
        language: "rust",
    };
    let source = sources(&languages, buffers, wait)
        .sources(&doc, fe_lsp::external::ExternalFeature::Completion)
        .pop()
        .expect("the provider");
    let at = fe_lsp::external::ExternalAt {
        buffer: id,
        version,
        offset: CARET,
    };
    // The first is under way, held in the plugin; the second, made after, waits in line.
    let gate = Arc::new(Mutex::new(()));
    let held = lock(&gate);
    let (entered, entering) = std::sync::mpsc::channel();
    lock(&plugin).entered = Some(entered);
    lock(&plugin).gate = Some(gate.clone());
    let first = source.complete(at, None);
    entering.recv_timeout(wait).expect("the first call");
    let second = source.complete(at, None);
    drop(second);
    drop(held);
    assert!(futures::executor::block_on(first).is_some());
    std::thread::sleep(std::time::Duration::from_millis(50));
    assert_eq!(lock(&plugin).calls, ["complete"]);
}

const COMMANDS: &str = include_str!("../../../kiln/crates/kiln-plugin/tests/fixtures/commands.wat");
/// The fixture's plugin: its `hello` command logs, and it has no `language-handler`.
const TOOL: &str = "acme.tool";

/// The commands fixture, granted its `commands` and the language capabilities, running in the
/// host; its files in `dir`. Its hosted plugin.
fn running_tool(
    cx: &mut TestAppContext,
    dir: &Path,
) -> Arc<Mutex<crate::plugin_host::HostedPlugin>> {
    use crate::plugin_host::{PluginHost, PluginState, plugin_states};
    // Plugins run on threads of their own.
    cx.executor().allow_parking();
    let ext = dir.join("extensions").join(TOOL);
    fs::create_dir_all(&ext).unwrap();
    fs::write(ext.join("plugin.wasm"), COMMANDS).unwrap();
    fs::write(
        ext.join("extension.toml"),
        format!(
            "id = \"{TOOL}\"\nname = \"{TOOL}\"\nversion = \"1.0.0\"\nlicense = \"MIT\"\n\n\
             [engine]\ntenmoku = \"1.1\"\n\n\
             [contributes.plugin]\nwasm = \"plugin.wasm\"\ncapabilities = [\"commands\"]\n"
        ),
    )
    .unwrap();
    let grants: Grants = [Capability::parse("commands").unwrap()]
        .into_iter()
        .collect();
    GrantStore::new(dir.join("state").join(crate::plugin_host::GRANTS_FILE))
        .grant(TOOL, (1, 0, 0), &grants, &[], false)
        .unwrap();
    let api = ExtensionApi {
        app: fe_config::paths::app_id().short,
        version: ApiVersion { major: 1, minor: 1 },
        reserved: Vec::new(),
        kinds: vec![crate::plugin_host::plugin_kind()],
        allowed_licenses: None,
        only_kinds: None,
    };
    let (manifest, diagnostics) = load_manifest(&ext, &api);
    let manifest = manifest.unwrap_or_else(|| panic!("{diagnostics:#?}"));
    let plugin = PluginManifest::from_extension(&manifest, ExtensionOrigin::User)
        .unwrap()
        .unwrap();
    let found = crate::plugin_host::Found::new(&manifest, Ok(plugin));
    let (state, cache) = (dir.join("state"), dir.join("cache"));
    cx.update(|cx| {
        fe_gpui::init(cx);
        crate::init(cx);
        crate::plugin_host::set_plugin_dirs(cx, state, cache);
        crate::plugin_host::set_preview(cx, true);
        cx.global_mut::<PluginHost>().limits.call_deadline = Duration::from_secs(30);
        crate::plugin_host::set_plugins(cx, vec![found]);
    });
    let until = Instant::now() + Duration::from_secs(30);
    loop {
        cx.run_until_parked();
        let running = cx.update(|cx| {
            (plugin_states(cx).iter())
                .any(|info| info.id == TOOL && info.state == PluginState::Running)
        });
        if running {
            break;
        }
        assert!(Instant::now() < until, "the plugin didn't load");
        std::thread::sleep(Duration::from_millis(5));
    }
    cx.update(|cx| {
        let host = cx.global::<PluginHost>();
        let loaded = host.slots.get(TOOL).and_then(|slot| slot.loaded.as_ref());
        loaded.expect("running").plugin.clone()
    })
}

/// `hosted` as a load's providers are asked: a [`LateHandle`](super::super::LateHandle) set to
/// it, bound on `languages` with a Rust provider registered. Its owner.
fn bound_tool(
    languages: &Languages,
    hosted: &Arc<Mutex<crate::plugin_host::HostedPlugin>>,
) -> fe_plugin::language::Owner {
    let late = super::super::LateHandle::default();
    late.set(hosted);
    let grants: Grants = [Capability::Language, Capability::BufferRead]
        .into_iter()
        .collect();
    let mut host = HostState {
        language: State::new(TOOL, &grants, languages),
        ..HostState::default()
    };
    let provider = Provider {
        languages: vec!["rust".into()],
        features: Features::COMPLETION,
        completion_triggers: Vec::new(),
        signature_triggers: Vec::new(),
        resolves_completions: false,
    };
    Host::register(&mut host, "words".into(), provider).unwrap();
    host.language.bind(Arc::new(Mutex::new(late)));
    let registered = languages.providers("rust", Features::COMPLETION).pop();
    registered.expect("registered").owner
}

/// What `queued` is answered: a completion at the caret, its items counted.
fn complete_tool(languages: &Languages, queued: Queued) -> Result<Option<usize>, String> {
    let at = At {
        buffer: 1,
        version: 1,
        offset: CARET as u64,
    };
    let answer = languages.complete(queued, at, &Text::new(TEXT), None);
    answer.map(|list| list.map(|list| list.items.len()))
}

#[gpui::test]
fn withdrawn_while_waiting_for_the_hosted_plugin_runs_nothing(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let hosted = running_tool(cx, dir.path());
    let languages = Languages::default();
    let owner = bound_tool(&languages, &hosted);
    let queue = |wait: Duration| languages.queue(&owner, Request::Complete, Instant::now() + wait);
    let ask = |queued: Queued| {
        let languages = languages.clone();
        std::thread::spawn(move || complete_tool(&languages, queued))
    };
    // Asked, the call reaches the plugin, which has no handler.
    let reached = complete_tool(&languages, queue(Duration::from_secs(30))).unwrap_err();
    assert!(reached.contains("Unimplemented"), "{reached}");
    // Another call holds the hosted plugin: each of these waits for it, and is withdrawn
    // meanwhile. Its future dropped:
    let held = lock(&hosted);
    let queued = queue(Duration::from_secs(30));
    let cancel = queued.cancel_on_drop();
    let asking = ask(queued);
    std::thread::sleep(Duration::from_millis(50));
    drop(cancel);
    drop(held);
    assert_eq!(asking.join().unwrap(), Ok(None));
    // Its deadline passed:
    let held = lock(&hosted);
    let asking = ask(queue(Duration::from_millis(50)));
    std::thread::sleep(Duration::from_millis(100));
    drop(held);
    assert_eq!(asking.join().unwrap(), Ok(None));
    // Its plugin unloaded:
    let held = lock(&hosted);
    let asking = ask(queue(Duration::from_secs(30)));
    std::thread::sleep(Duration::from_millis(50));
    languages.unload(TOOL);
    drop(held);
    assert_eq!(asking.join().unwrap(), Ok(None));
}

#[gpui::test]
fn a_call_is_checked_again_on_the_plugins_thread(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let hosted = running_tool(cx, dir.path());
    let late = super::super::LateHandle::default();
    late.set(&hosted);
    let mut handle = late;
    let calls = || {
        [
            LanguageCall::RunCommand {
                id: "acme.tool.hello".into(),
            },
            LanguageCall::Complete {
                provider: "words".into(),
                at: At {
                    buffer: 1,
                    version: 1,
                    offset: 0,
                },
                trigger: None,
            },
        ]
    };
    // Wanted, each reaches the guest: the command runs, the completion has no handler.
    let always: Wanted = Arc::new(|| true);
    let answers: Vec<_> = (calls().into_iter())
        .map(|call| handle.call_language(call, &always).unwrap())
        .collect();
    assert!(
        matches!(answers[0], Some(LanguageReply::RunCommand(Ok(())))),
        "{answers:?}"
    );
    assert!(
        matches!(
            answers[1],
            Some(LanguageReply::Complete(Err(Error::Unimplemented(_))))
        ),
        "{answers:?}"
    );
    // Withdrawn by the time its turn comes on the plugin's thread, after whatever was queued
    // there before it (events, other calls): neither runs.
    let checked_there = Arc::new(AtomicBool::new(false));
    let checked = checked_there.clone();
    let until_its_turn: Wanted = Arc::new(move || {
        let there = std::thread::current().name() == Some(&format!("plugin {TOOL}"));
        checked.fetch_or(there, Ordering::SeqCst);
        !there
    });
    for call in calls() {
        assert_eq!(handle.call_language(call, &until_its_turn).unwrap(), None);
    }
    assert!(checked_there.load(Ordering::SeqCst));
}

/// A location in [`FILE`] under `root`, on row 0 from byte `start` to `end`.
fn in_file(root: &Path, start: u32, end: u32) -> Location {
    Location {
        path: root.join(FILE).to_str().expect("a UTF-8 path").into(),
        start: Position {
            line: 0,
            byte: start,
        },
        end: Position { line: 0, byte: end },
    }
}

#[gpui::test]
fn plugin_definitions_inside_the_open_root(cx: &mut TestAppContext) {
    use fe_nav::NavigationProvider as _;
    let f = setup(cx, true);
    let outside = Location {
        path: f
            .root
            .parent()
            .unwrap()
            .join("other.rs")
            .to_str()
            .unwrap()
            .into(),
        ..in_file(&f.root, 0, 2)
    };
    // `main`, and a place outside the one root open, which is dropped.
    lock(&f.plugin).locations = vec![in_file(&f.root, 3, 7), outside];
    let lsp = fe_lsp::LspNavigation::new(Arc::downgrade(&f.manager), &f.root);
    let request = fe_nav::NavRequest {
        root: f.root.clone(),
        rel: PathBuf::from(FILE),
        language: Some("rust"),
        text: Text::new(TEXT),
        offset: 4,
        buffer: Some((f.buffer, f.version)),
    };
    let found = lsp.definitions(&request, &AtomicBool::new(false)).unwrap();
    let found: Vec<_> = (found.items.iter())
        .map(|item| (item.location.rel.clone(), item.location.range.clone()))
        .collect();
    assert_eq!(found, [(PathBuf::from(FILE), 3..7)]);
    assert_eq!(f.calls(), ["locations"]);
}

#[gpui::test]
fn plugin_code_actions_lose_their_edits_without_buffer_write(cx: &mut TestAppContext) {
    let f = setup(cx, true);
    let edit = TextEdit {
        range: kiln_plugin::bindings::kiln::extension::types::Range { start: 3, end: 7 },
        text: "start".into(),
    };
    let action = |title: &str, command: Option<&str>| CodeAction {
        title: title.into(),
        kind: None,
        preferred: false,
        disabled: None,
        edits: vec![edit.clone()],
        command: command.map(Into::into),
        data: None,
    };
    let fix = format!("{PLUGIN}.fix");
    lock(&f.plugin).actions = vec![action("rename", None), action("fix", Some(&fix))];
    let asked = lock(&f.manager).code_actions(f.buffer, f.version, 0..TEXT.len(), Vec::new());
    let actions = futures::executor::block_on(asked).unwrap();
    let titles: Vec<_> = (actions.iter())
        .map(|action| (action.title.as_str(), action.is_external()))
        .collect();
    assert_eq!(titles, [("fix", true)]);
    // Kept for its command, without the edits.
    let edits = lock(&f.manager).code_action_edits(&actions[0]).unwrap();
    assert!(edits.is_empty());
    let ran = lock(&f.manager).run_code_action_command(&actions[0]);
    futures::executor::block_on(ran).unwrap();
    assert_eq!(f.calls(), ["code-actions".to_owned(), format!("run {fix}")]);
}

#[gpui::test]
fn plugin_inlay_hint_resolved_by_its_load_only(cx: &mut TestAppContext) {
    let f = setup(cx, true);
    let hint = InlayHint {
        offset: 14,
        label: ": i32".into(),
        kind: HintKind::Type,
        tooltip: None,
        pad_left: true,
        pad_right: false,
        data: Some("va".into()),
    };
    lock(&f.plugin).hints = vec![hint];
    lock(&f.plugin).tooltip = Some("An integer.".into());
    let hints = |f: &Setup| {
        let asked = lock(&f.manager).inlay_hints(f.buffer, f.version, 0..TEXT.len());
        futures::executor::block_on(asked).unwrap().expect("hints")
    };
    let resolve = |f: &Setup, hint: fe_lsp::InlayHint| {
        let asked = lock(&f.manager).resolve_inlay_hint(hint);
        futures::executor::block_on(asked).unwrap()
    };
    let found = hints(&f);
    assert_eq!(found.len(), 1);
    assert!(found[0].is_external());
    let resolved = resolve(&f, found[0].clone());
    assert_eq!(resolved.tooltip.as_deref(), Some("An integer."));
    // After a reload, the earlier load's hint is resolved by neither load.
    let reloaded = Arc::new(Mutex::new(Plugin::default()));
    load(&f.languages, &reloaded, true);
    lock(&reloaded).tooltip = Some("From the new load.".into());
    let again = resolve(&f, found[0].clone());
    assert_eq!(again, found[0]);
    assert_eq!(f.calls(), ["inlay-hints", "resolve : i32"]);
    assert!(lock(&reloaded).calls.is_empty());
}

/// The definitions a provider gives at `main`, through the workbench's manager: each as
/// (file under the root, range).
fn definitions(f: &Setup) -> Result<Vec<(PathBuf, Range<usize>)>, fe_nav::NavError> {
    use fe_nav::NavigationProvider as _;
    let lsp = fe_lsp::LspNavigation::new(Arc::downgrade(&f.manager), &f.root);
    let request = fe_nav::NavRequest {
        root: f.root.clone(),
        rel: PathBuf::from(FILE),
        language: Some("rust"),
        text: Text::new(TEXT),
        offset: 4,
        buffer: Some((f.buffer, f.version)),
    };
    let found = lsp.definitions(&request, &AtomicBool::new(false))?;
    let found = (found.items.into_iter()).map(|item| (item.location.rel, item.location.range));
    Ok(found.collect())
}

/// `link` made a symlink to `target`.
fn symlink(target: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    if target.is_dir() {
        std::os::windows::fs::symlink_dir(target, link).unwrap();
    } else {
        std::os::windows::fs::symlink_file(target, link).unwrap();
    }
}

#[gpui::test]
fn plugin_locations_through_links_out_of_the_root_are_dropped(cx: &mut TestAppContext) {
    use fe_nav::NavigationProvider as _;
    let f = setup(cx, true);
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("secret.rs"), TEXT).unwrap();
    // A file linked out of the root, and a folder.
    symlink(&outside.path().join("secret.rs"), &f.root.join("secret.rs"));
    symlink(outside.path(), &f.root.join("away"));
    let linked = |rel: &str| Location {
        path: f.root.join(rel).to_str().expect("a UTF-8 path").into(),
        ..in_file(&f.root, 3, 7)
    };
    lock(&f.plugin).locations = vec![
        linked("secret.rs"),
        linked("away/secret.rs"),
        in_file(&f.root, 3, 7),
    ];
    assert_eq!(definitions(&f).unwrap(), [(PathBuf::from(FILE), 3..7)]);
    // Nor are they listed as workspace symbols of the root.
    let lsp = fe_lsp::LspNavigation::new(Arc::downgrade(&f.manager), &f.root);
    let found = lsp
        .workspace_symbols("main", 10, &AtomicBool::new(false))
        .unwrap();
    let found: Vec<_> = found
        .iter()
        .map(|symbol| symbol.location.rel.clone())
        .collect();
    assert_eq!(found, [PathBuf::from(FILE)]);
}

#[gpui::test]
fn plugin_locations_read_in_open_buffers(cx: &mut TestAppContext) {
    let f = setup(cx, true);
    // Open, and never saved: on disk, it isn't there at all.
    let unsaved = f.root.join("src/new.rs");
    let buffer = fe_buffer::Buffer::new("fn é() {}\n");
    let open = fe_lsp::external::ExternalOpen {
        buffer: buffer.id(),
        version: buffer.version(),
        text: buffer.text().clone(),
    };
    lock(&f.buffers.files).push((unsaved.clone(), open));
    lock(&f.plugin).locations = vec![Location {
        path: unsaved.to_str().unwrap().into(),
        ..in_file(&f.root, 3, 5)
    }];
    assert_eq!(
        definitions(&f).unwrap(),
        [(PathBuf::from("src/new.rs"), 3..5)]
    );
}

#[gpui::test]
fn plugin_action_edits_refused_once_its_load_is_gone(cx: &mut TestAppContext) {
    let f = setup(cx, true);
    let reloaded = Arc::new(Mutex::new(Plugin::default()));
    load_granted(&f.languages, &f.plugin, true, &[Capability::BufferWrite]);
    let edit = TextEdit {
        range: kiln_plugin::bindings::kiln::extension::types::Range { start: 3, end: 7 },
        text: "start".into(),
    };
    lock(&f.plugin).actions = vec![CodeAction {
        title: "rename".into(),
        kind: None,
        preferred: false,
        disabled: None,
        edits: vec![edit],
        command: None,
        data: None,
    }];
    let asked = lock(&f.manager).code_actions(f.buffer, f.version, 0..TEXT.len(), Vec::new());
    let actions = futures::executor::block_on(asked).unwrap();
    assert_eq!(actions.len(), 1);
    assert_eq!(
        lock(&f.manager)
            .code_action_edits(&actions[0])
            .unwrap()
            .len(),
        1
    );
    // Reloaded without `buffer.write`: the action offered before is refused, edits and all.
    load(&f.languages, &reloaded, true);
    let edits = lock(&f.manager).code_action_edits(&actions[0]);
    assert!(edits.is_err(), "{edits:?}");
    let resolved = futures::executor::block_on(lock(&f.manager).resolve_code_action(&actions[0]));
    assert!(resolved.is_err(), "{resolved:?}");
}

/// Notes, a markdown file no language server is configured for.
const NOTES: &str = "notes.md";
const NOTES_TEXT: &str = "# Notes\n\nSome text.\n";
/// The plugin's one symbol in [`NOTES`], named unlike its heading, which tree-sitter's
/// outline shows until the plugin answers.
const NOTES_SYMBOL: &str = "The plugin's notes";

/// The workbench with [`NOTES`] open and focused, on no server, and the plugin, loaded, its
/// providers for markdown (`md`) and TOML (`toml`) giving definitions, references, document
/// symbols, code actions and inlay hints.
pub(crate) struct Notes {
    pub(crate) s: Lsp,
    /// What answers.
    plugin: Arc<Mutex<Plugin>>,
    languages: Languages,
    buffer: BufferId,
}

impl Notes {
    /// The plugin offers the code action `title` alone, or none.
    pub(crate) fn offer(&self, title: Option<&str>) {
        lock(&self.plugin).actions = (title.into_iter())
            .map(|title| CodeAction {
                title: title.into(),
                kind: None,
                preferred: false,
                disabled: None,
                edits: Vec::new(),
                command: None,
                data: None,
            })
            .collect();
    }

    /// How many times the plugin was asked for code actions.
    pub(crate) fn actions_asked(&self) -> usize {
        let plugin = lock(&self.plugin);
        (plugin.calls.iter())
            .filter(|call| *call == "code-actions")
            .count()
    }

    /// The plugin loads, again if it's loaded.
    pub(crate) fn load(&self) {
        let provider = |language: &str| Provider {
            languages: vec![language.into()],
            features: Features::DEFINITION
                | Features::REFERENCES
                | Features::DOCUMENT_SYMBOLS
                | Features::CODE_ACTIONS
                | Features::INLAY_HINTS,
            completion_triggers: Vec::new(),
            signature_triggers: Vec::new(),
            resolves_completions: false,
        };
        let providers = vec![("md", provider("markdown")), ("toml", provider("toml"))];
        load_providers(&self.languages, &self.plugin, providers, &[]);
    }

    pub(crate) fn unload(&self) {
        self.languages.unload(PLUGIN);
    }
}

pub(crate) fn notes(cx: &mut TestAppContext) -> Notes {
    let mut s = Lsp::with_scripts(cx, Script::default(), Script::default());
    s.set_trust(true);
    fs::write(s.path(NOTES), NOTES_TEXT).unwrap();
    s.open(NOTES);
    let root = s.root.clone();
    let manager = (s.workbench)
        .read_with(&s.cx, |w, _| w.lsp_manager_at(&root))
        .expect("a manager");
    let (buffer, version) = s.workbench.read_with(&s.cx, |w, cx| {
        let editor = w.active_editor(cx).expect("the file is shown").read(cx);
        let buffer = editor.model().buffer();
        (buffer.id(), buffer.version())
    });
    let languages = Languages::default();
    let plugin = Arc::new(Mutex::new(Plugin::default()));
    lock(&plugin).symbols = vec![fe_plugin::language::Symbol {
        name: NOTES_SYMBOL.into(),
        kind: fe_plugin::language::SymbolKind::Module,
        detail: None,
        range: kiln_plugin::bindings::kiln::extension::types::Range { start: 0, end: 7 },
        selection: kiln_plugin::bindings::kiln::extension::types::Range { start: 2, end: 7 },
        parent: None,
    }];
    lock(&plugin).hints = vec![InlayHint {
        offset: 7,
        label: " (h1)".into(),
        kind: HintKind::Other,
        tooltip: None,
        pad_left: false,
        pad_right: false,
        data: None,
    }];
    let buffers = Arc::new(OneFile {
        buffer,
        version,
        root: root.clone(),
        text: NOTES_TEXT,
        files: Mutex::default(),
    });
    let wait = std::time::Duration::from_secs(10);
    lock(&manager).set_external_sources(sources(&languages, buffers, wait));
    let mut notes = Notes {
        s,
        plugin,
        languages,
        buffer,
    };
    notes.load();
    notes.s.draw();
    notes
}

#[gpui::test]
fn plugin_outline_without_a_server(cx: &mut TestAppContext) {
    let Notes { mut s, plugin, .. } = notes(cx);
    s.run("outline.show");
    let panel = (s.workbench).read_with(&s.cx, |w, cx| w.dock().read(cx).outline().clone());
    s.until("the plugin's symbol in place of the heading", |s| {
        panel.read_with(&s.cx, |panel, _| panel.rows()) == [(0, NOTES_SYMBOL.to_owned())]
    });
    assert!(
        lock(&plugin).calls.contains(&"document-symbols".to_owned()),
        "the plugin was asked for the document's symbols"
    );
}

#[gpui::test]
fn plugin_hints_and_actions_without_a_server(cx: &mut TestAppContext) {
    let Notes {
        mut s,
        plugin,
        buffer,
        ..
    } = notes(cx);
    let editor = (s.workbench)
        .read_with(&s.cx, |w, cx| w.active_editor(cx).cloned())
        .expect("notes are shown");
    s.until("the plugin's hint", |s| {
        s.cx.executor().advance_clock(Duration::from_millis(300));
        editor.read_with(&s.cx, |view, _| view.inlay_hints()) == [(7, " (h1)".to_owned())]
    });
    assert!(lock(&plugin).calls.contains(&"inlay-hints".to_owned()));
    let actioner = s
        .workbench
        .read_with(&s.cx, |w, _| w.lsp_code_actioner(buffer));
    assert!(
        actioner.is_some(),
        "a plugin's actions are asked with no server"
    );
}

/// [`NOTES`]' language set to TOML, unedited, once markdown's answers are shown, or, if
/// `outstanding`, while the first is still in the plugin: TOML's provider is asked, and
/// markdown's answers aren't shown for it.
fn switch_language(cx: &mut TestAppContext, outstanding: bool) {
    let Notes { mut s, plugin, .. } = notes(cx);
    s.run("outline.show");
    let panel = (s.workbench).read_with(&s.cx, |w, cx| w.dock().read(cx).outline().clone());
    let editor = (s.workbench)
        .read_with(&s.cx, |w, cx| w.active_editor(cx).cloned())
        .expect("notes are shown");
    let shown = |s: &mut Lsp| {
        s.cx.executor().advance_clock(Duration::from_millis(300));
        let rows = panel.read_with(&s.cx, |panel, _| panel.rows());
        let hints = editor.read_with(&s.cx, |view, _| view.inlay_hints());
        (rows, hints)
    };
    let of = |id: &str| (vec![(0, id.to_owned())], vec![(7, id.to_owned())]);
    let (entered, calls) = std::sync::mpsc::channel();
    let gate = Arc::new(Mutex::new(()));
    let mut held = None;
    {
        let mut plugin = lock(&plugin);
        plugin.by_provider = true;
        if outstanding {
            plugin.entered = Some(entered);
            plugin.gate = Some(gate.clone());
            held = Some(lock(&gate));
        }
    }
    // Asked anew of the plugin as it answers now.
    s.cx.update(|_, cx| editor.update(cx, |view, cx| view.set_language(Some("toml"), cx)));
    s.draw();
    s.cx.update(|_, cx| editor.update(cx, |view, cx| view.set_language(Some("markdown"), cx)));
    s.draw();
    if outstanding {
        s.until("a call into the plugin", |s| {
            shown(s);
            calls.try_recv().is_ok()
        });
    } else {
        s.until("markdown's answers", |s| shown(s) == of("md"));
    }
    s.cx.update(|_, cx| editor.update(cx, |view, cx| view.set_language(Some("toml"), cx)));
    s.draw();
    drop(held);
    s.until("TOML's answers", |s| {
        let (rows, hints) = shown(s);
        assert_ne!(rows, of("md").0);
        assert_ne!(hints, of("md").1);
        (rows, hints) == of("toml")
    });
}

#[gpui::test]
fn plugin_answers_follow_a_language_change(cx: &mut TestAppContext) {
    switch_language(cx, false);
}

#[gpui::test]
fn plugin_answers_outstanding_at_a_language_change_are_dropped(cx: &mut TestAppContext) {
    switch_language(cx, true);
}

#[gpui::test]
fn plugin_symbols_in_any_order_follow_the_caret(cx: &mut TestAppContext) {
    let Notes { mut s, plugin, .. } = notes(cx);
    let symbol = |name: &str, start: u64, end: u64, parent| fe_plugin::language::Symbol {
        name: name.into(),
        kind: fe_plugin::language::SymbolKind::Module,
        detail: None,
        range: kiln_plugin::bindings::kiln::extension::types::Range { start, end },
        selection: kiln_plugin::bindings::kiln::extension::types::Range { start, end },
        parent,
    };
    // Siblings reversed, and each parent's children after both parents.
    lock(&plugin).symbols = vec![
        symbol("second", 9, 20, None),
        symbol("first", 0, 8, None),
        symbol("second_b", 14, 18, Some(0)),
        symbol("first_a", 2, 7, Some(1)),
        symbol("second_a", 9, 13, Some(0)),
    ];
    let editor = (s.workbench)
        .read_with(&s.cx, |w, cx| w.active_editor(cx).cloned())
        .expect("notes are shown");
    // Asked anew.
    for language in ["toml", "markdown"] {
        s.cx.update(|_, cx| editor.update(cx, |view, cx| view.set_language(Some(language), cx)));
        s.draw();
    }
    s.run("outline.show");
    let panel = (s.workbench).read_with(&s.cx, |w, cx| w.dock().read(cx).outline().clone());
    let rows = [
        (0, "first"),
        (1, "first_a"),
        (0, "second"),
        (1, "second_a"),
        (1, "second_b"),
    ];
    let rows = rows.map(|(depth, name)| (depth, name.to_owned()));
    s.until("the symbols by start", |s| {
        panel.read_with(&s.cx, |panel, _| panel.rows()) == rows
    });
    for (caret, names) in [
        (3, ["first", "first_a"]),
        (10, ["second", "second_a"]),
        (15, ["second", "second_b"]),
    ] {
        s.cx.update(|_, cx| {
            editor.update(cx, |view, cx| {
                view.model_mut().set_cursor(caret);
                cx.notify();
            })
        });
        s.draw();
        let crumbs: Vec<String> = (s.workbench).read_with(&s.cx, |w, cx| {
            (w.pane().read(cx).toolbar().symbols.items.iter())
                .map(|(_, name, _)| name.to_string())
                .collect()
        });
        assert_eq!(crumbs, names, "at {caret}");
    }
}

#[gpui::test]
fn plugin_locations_by_an_alias_are_read_in_open_buffers(cx: &mut TestAppContext) {
    let f = setup(cx, true);
    // Modified since it was saved, and named by a link to it; and never saved, named through
    // a link to its folder. Both links stay in the root.
    let (saved, unsaved) = (f.root.join("src/open.rs"), f.root.join("src/new.rs"));
    fs::write(&saved, "x\n").unwrap();
    symlink(&saved, &f.root.join("alias.rs"));
    symlink(&f.root.join("src"), &f.root.join("linked"));
    let buffer = fe_buffer::Buffer::new("fn opened() {}\n");
    let open = fe_lsp::external::ExternalOpen {
        buffer: buffer.id(),
        version: buffer.version(),
        text: buffer.text().clone(),
    };
    lock(&f.buffers.files).extend([(saved, open.clone()), (unsaved, open)]);
    let at = |rel: &str| Location {
        path: f.root.join(rel).to_str().unwrap().into(),
        ..in_file(&f.root, 3, 9)
    };
    lock(&f.plugin).locations = vec![at("alias.rs"), at("linked/new.rs")];
    assert_eq!(
        definitions(&f).unwrap(),
        [
            (PathBuf::from("src/open.rs"), 3..9),
            (PathBuf::from("src/new.rs"), 3..9)
        ]
    );
}
