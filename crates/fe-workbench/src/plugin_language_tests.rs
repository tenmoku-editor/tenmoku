//! Plugins' language providers in the workbench's language-server merge: a provider's items
//! after the fake server's, deduped against an equal final one, resolved by the plugin, and
//! nothing followed up after a reload. The plugin is a stand-in [`LanguagePlugin`] answering
//! what each test sets; its buffers are the one file the test opens. The last tests call a
//! real plugin, running in the host, through its [`LateHandle`](super::super::LateHandle): a
//! call withdrawn while it waits for the plugin, or in its thread's queue, never runs.

use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use fe_buffer::{BufferId, Text, Version};
use fe_command::capability::{Capability, Grants};
use fe_lsp::fake::{InitializeReply, Record, Reply, Script, Scripted, initialize_result};
use fe_lsp::{CompletionItem, CompletionTrigger, LspManager};
use fe_plugin::HostState;
use fe_plugin::fastedit::editor::language::Host;
use fe_plugin::language::{
    At, CompletionKind, CompletionList, Features, LanguageCall, LanguagePlugin, LanguageReply,
    Languages, Provider, Queued, Replace, Request, State, Wanted,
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
            other => unreachable!("{other:?}"),
        }))
    }
}

/// The one open file, as plugins see it: buffer 1 at version 1.
struct OneFile {
    buffer: BufferId,
    version: Version,
}

impl PluginBuffers for OneFile {
    fn at(&self, buffer: BufferId, version: Version, _: &Queued) -> Option<(u64, u64, Text)> {
        (buffer == self.buffer && version == self.version).then(|| (1, 1, Text::new(TEXT)))
    }
}

struct Setup {
    s: Lsp,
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
    let buffers = Arc::new(OneFile { buffer, version });
    let wait = std::time::Duration::from_secs(10);
    lock(&manager).set_external_sources(sources(&languages, buffers, wait));
    Setup {
        s,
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
    let grants: Grants = [Capability::Language, Capability::BufferRead]
        .into_iter()
        .collect();
    let mut host = HostState {
        language: State::new(PLUGIN, &grants, languages),
        ..HostState::default()
    };
    let provider = Provider {
        languages: vec!["rust".into()],
        features: Features::COMPLETION,
        completion_triggers: Vec::new(),
        signature_triggers: Vec::new(),
        resolves_completions: resolves,
    };
    Host::register(&mut host, "words".into(), provider).unwrap();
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
