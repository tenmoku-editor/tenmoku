//! The `fastedit:editor/language` providers: how the host admits a plugin's completion items
//! without `buffer.write`, checks them again when resolved, caps answers and coalesces calls.
//! The plugin is a stand-in [`LanguagePlugin`] answering what each test sets.

use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use fe_buffer::Text;
use fe_plugin::HostState;
use fe_plugin::fastedit::editor::buffer::TextEdit;
use fe_plugin::fastedit::editor::language::Host;
use fe_plugin::language::{
    At, Cancel, CompletionItem, CompletionKind, CompletionList, Features, Item, LanguageCall,
    LanguagePlugin, LanguageReply, Languages, MAX_ITEM_BYTES, MAX_ITEMS, Owner, Provider, Queued,
    Replace, Request, Signature, Signatures, State, Wanted,
};
use kiln_command::capability::{Capability, Grants};
use kiln_plugin::bindings::kiln::extension::types::Range;
use kiln_plugin::runner::CallError;

const PLUGIN: &str = "words";
/// The caret is after `ba`, in `ba_rest`.
const LINE: &str = "    value.ba_rest(1);";
const CARET: usize = 12;

/// Answers each call with what the test set, telling `calls` of each as it starts. As a host
/// does, it waits its turn (`queue`), then runs the call only if it is still wanted.
struct Plugin {
    list: Vec<CompletionItem>,
    resolved: Option<CompletionItem>,
    signatures: Option<Signatures>,
    /// Held while set: a call waits for it before it is checked, as behind the plugin's other
    /// calls and events.
    queue: Option<Arc<Mutex<()>>>,
    /// Held while set: a call waits for it as it runs.
    gate: Option<Arc<Mutex<()>>>,
    calls: Option<mpsc::Sender<String>>,
    /// How many calls ran.
    ran: usize,
}

impl LanguagePlugin for Plugin {
    fn call_language(
        &mut self,
        call: LanguageCall,
        wanted: &Wanted,
    ) -> Result<Option<LanguageReply>, CallError> {
        if let Some(calls) = &self.calls {
            drop(calls.send(format!("{call:?}")));
        }
        if let Some(queue) = &self.queue {
            drop(queue.lock().unwrap());
        }
        if !wanted() {
            return Ok(None);
        }
        self.ran += 1;
        if let Some(gate) = &self.gate {
            drop(gate.lock().unwrap());
        }
        Ok(Some(match call {
            LanguageCall::Complete { .. } => LanguageReply::Complete(Ok(CompletionList {
                incomplete: false,
                items: self.list.clone(),
            })),
            LanguageCall::Resolve { item, .. } => {
                LanguageReply::Resolve(Ok(self.resolved.clone().map_or(item, Box::new)))
            }
            LanguageCall::SignatureHelp { .. } => {
                LanguageReply::SignatureHelp(Ok(self.signatures.clone()))
            }
            other => unreachable!("{other:?}"),
        }))
    }
}

struct Setup {
    languages: Languages,
    plugin: Arc<Mutex<Plugin>>,
    owner: Owner,
}

/// The plugin, with `grants` beside `language` and `buffer.read`, its one provider `p`
/// registered and bound.
fn setup(grants: &[Capability], list: Vec<CompletionItem>) -> Setup {
    let languages = Languages::default();
    let (plugin, owner) = load(&languages, grants, list);
    Setup {
        languages,
        plugin,
        owner,
    }
}

/// A load of the plugin on `languages`, as [`setup`]'s: its plugin, and its provider's owner.
fn load(
    languages: &Languages,
    grants: &[Capability],
    list: Vec<CompletionItem>,
) -> (Arc<Mutex<Plugin>>, Owner) {
    let mut all = vec![Capability::Language, Capability::BufferRead];
    all.extend_from_slice(grants);
    let grants: Grants = all.into_iter().collect();
    let mut host = HostState {
        language: State::new(PLUGIN, &grants, languages),
        ..HostState::default()
    };
    let provider = Provider {
        languages: vec!["rust".into()],
        features: Features::COMPLETION,
        completion_triggers: vec![".".into()],
        signature_triggers: Vec::new(),
        resolves_completions: true,
    };
    Host::register(&mut host, "p".into(), provider).unwrap();
    let plugin = Arc::new(Mutex::new(Plugin {
        list,
        resolved: None,
        signatures: None,
        queue: None,
        gate: None,
        calls: None,
        ran: 0,
    }));
    host.language.bind(plugin.clone());
    let owner = (languages.providers("rust", Features::COMPLETION))
        .pop()
        .expect("registered")
        .owner;
    (plugin, owner)
}

fn item(label: &str, replace: Replace) -> CompletionItem {
    CompletionItem {
        label: label.into(),
        kind: CompletionKind::Method,
        detail: None,
        documentation: None,
        filter_text: None,
        sort_text: None,
        text: label.into(),
        replace,
        additional_edits: Vec::new(),
        snippet: false,
        commit_characters: Vec::new(),
        command: None,
        data: None,
    }
}

fn range(range: std::ops::Range<usize>) -> Range {
    Range {
        start: range.start as u64,
        end: range.end as u64,
    }
}

/// A request of `owner` in line now, waiting at most 10 s.
fn queue(languages: &Languages, owner: &Owner, request: Request) -> Queued {
    languages.queue(owner, request, Instant::now() + Duration::from_secs(10))
}

const AT: At = At {
    buffer: 1,
    version: 1,
    offset: CARET as u64,
};

/// What `queued` is answered, its items counted.
fn complete_queued(languages: &Languages, queued: Queued) -> Option<usize> {
    let text = Text::new(LINE);
    let answer = languages.complete(queued, AT, &text, None);
    answer.unwrap().map(|list| list.items.len())
}

fn complete_as(languages: &Languages, owner: &Owner) -> Vec<Item> {
    let text = Text::new(LINE);
    let queued = queue(languages, owner, Request::Complete);
    (languages.complete(queued, AT, &text, None))
        .unwrap()
        .unwrap()
        .items
}

fn complete(setup: &Setup) -> Vec<Item> {
    complete_as(&setup.languages, &setup.owner)
}

fn resolve(languages: &Languages, item: &Item) -> Item {
    languages.resolve(queue(languages, &item.owner, Request::Resolve), item)
}

fn labels(items: &[Item]) -> Vec<&str> {
    items.iter().map(|item| item.item.label.as_str()).collect()
}

#[test]
fn language_edit_span_whole_line_dropped_without_write() {
    let whole = item("whole", Replace::Range(range(0..LINE.len())));
    let kept = item("kept", Replace::Word);
    let setup = setup(&[], vec![whole.clone(), kept.clone()]);
    assert_eq!(labels(&complete(&setup)), ["kept"]);
    // With the grant, a range holding the caret is the plugin's to choose.
    let setup = setup_with_write(vec![whole, kept]);
    let items = complete(&setup);
    assert_eq!(labels(&items), ["whole", "kept"]);
    assert_eq!(items[0].edit.range, 0..LINE.len());
}

fn setup_with_write(list: Vec<CompletionItem>) -> Setup {
    setup(&[Capability::BufferWrite], list)
}

#[test]
fn language_edit_word_after_caret_dropped_without_write() {
    // `ba_rest`, the caret in it: replacing the rest of the word, or all of it, is a write.
    let after = item("after", Replace::Range(range(CARET..17)));
    let word = item("word", Replace::Range(range(10..17)));
    let elsewhere = item("elsewhere", Replace::Range(range(0..4)));
    let setup = setup(&[], vec![after, word, elsewhere]);
    assert!(complete(&setup).is_empty());
}

#[test]
fn language_host_span_kept_without_write() {
    let named = item("named", Replace::Range(range(10..CARET)));
    let word = item("word", Replace::Word);
    let setup = setup(&[], vec![named, word]);
    let items = complete(&setup);
    assert_eq!(labels(&items), ["named", "word"]);
    // The host's span: `ba`, the word chars before the caret.
    for item in &items {
        assert_eq!(item.edit.range, 10..CARET);
        assert_eq!(&LINE[item.edit.range.clone()], "ba");
    }
}

#[test]
fn language_empty_range_at_caret_kept_without_write() {
    let named = item("named", Replace::Range(range(CARET..CARET)));
    let caret = item("caret", Replace::Caret);
    let elsewhere = item("elsewhere", Replace::Range(range(4..4)));
    let setup = setup(&[], vec![named, caret, elsewhere]);
    let items = complete(&setup);
    assert_eq!(labels(&items), ["named", "caret"]);
    assert!(items.iter().all(|item| item.edit.range == (CARET..CARET)));
}

#[test]
fn language_additional_edits_dropped_without_write() {
    let mut import = item("import", Replace::Word);
    import.additional_edits = vec![TextEdit {
        range: range(0..0),
        text: "use x;\n".into(),
    }];
    let setup = setup(&[], vec![import.clone(), item("plain", Replace::Word)]);
    assert_eq!(labels(&complete(&setup)), ["plain"]);
    let setup = setup_with_write(vec![import]);
    let items = complete(&setup);
    assert_eq!(items[0].additional_edits.len(), 1);
    assert_eq!(items[0].additional_edits[0].range, 0..0);
}

#[test]
fn language_resolve_widening_falls_back() {
    let mut answered = item("ba_x", Replace::Word);
    answered.data = Some("1".into());
    let setup = setup(&[], vec![answered.clone()]);
    let listed = complete(&setup).remove(0);
    let resolve = |resolved: CompletionItem| {
        setup.plugin.lock().unwrap().resolved = Some(resolved);
        resolve(&setup.languages, &listed)
    };
    // A resolve that only documents it is taken.
    let mut documented = answered.clone();
    documented.documentation = Some("docs".into());
    let taken = resolve(documented);
    assert_eq!(taken.item.documentation.as_deref(), Some("docs"));
    assert_eq!(taken.edit, listed.edit);
    // One that widens its edit to the whole line falls back to the item as answered.
    let mut widened = answered.clone();
    widened.documentation = Some("wider".into());
    widened.replace = Replace::Range(range(0..LINE.len()));
    let fallen = resolve(widened);
    assert_eq!(fallen.item, answered);
    assert_eq!(fallen.edit, listed.edit);
    // So does one that gains additional edits.
    let mut imports = answered.clone();
    imports.additional_edits = vec![TextEdit {
        range: range(0..0),
        text: "use x;\n".into(),
    }];
    let fallen = resolve(imports);
    assert_eq!(fallen.item, answered);
    assert!(fallen.additional_edits.is_empty());
}

#[test]
fn language_answer_capped_and_large_items_dropped() {
    let mut list: Vec<CompletionItem> = (0..MAX_ITEMS + 5)
        .map(|n| item(&format!("ba{n}"), Replace::Word))
        .collect();
    list[0].documentation = Some("x".repeat(fe_plugin::language::MAX_ITEM_BYTES));
    let setup = setup(&[], list);
    let items = complete(&setup);
    assert_eq!(items.len(), MAX_ITEMS - 1);
    assert_eq!(items[0].item.label, "ba1");
}

#[test]
fn language_newer_request_replaces_the_one_waiting() {
    let setup = setup(&[], vec![item("ba_x", Replace::Word)]);
    let gate = Arc::new(Mutex::new(()));
    let held = gate.lock().unwrap();
    let (calls, called) = mpsc::channel();
    {
        let mut plugin = setup.plugin.lock().unwrap();
        plugin.gate = Some(gate.clone());
        plugin.calls = Some(calls);
    }
    let setup = Arc::new(setup);
    let ask = || {
        let setup = setup.clone();
        let queued = queue(&setup.languages, &setup.owner, Request::Complete);
        std::thread::spawn(move || complete_queued(&setup.languages, queued))
    };
    // The first is under way, held in the plugin.
    let first = ask();
    called.recv_timeout(Duration::from_secs(10)).unwrap();
    // A second waits behind it, until a third replaces it: it answers nothing.
    let second = ask();
    let third = ask();
    assert_eq!(second.join().unwrap(), None);
    drop(held);
    assert_eq!(first.join().unwrap(), Some(1));
    assert_eq!(third.join().unwrap(), Some(1));
    // Two calls reached the plugin, not three.
    called.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(called.try_recv().is_err());
}

#[test]
fn language_follow_ups_dropped_after_reload() {
    let setup = setup(&[], vec![item("ba_x", Replace::Word)]);
    let listed = complete(&setup).remove(0);
    // A new load attaches: the item's owner is gone.
    let grants: Grants = [Capability::Language, Capability::BufferRead]
        .into_iter()
        .collect();
    let _reloaded = State::new(PLUGIN, &grants, &setup.languages);
    assert!(!setup.languages.is_current(&listed.owner));
    let mut documented = item("ba_x", Replace::Word);
    documented.documentation = Some("docs".into());
    setup.plugin.lock().unwrap().resolved = Some(documented);
    assert_eq!(resolve(&setup.languages, &listed).item.documentation, None);
}

/// The plugin's calls, as they start.
fn watch(plugin: &Arc<Mutex<Plugin>>) -> mpsc::Receiver<String> {
    let (calls, called) = mpsc::channel();
    plugin.lock().unwrap().calls = Some(calls);
    called
}

#[test]
fn language_unload_while_waiting_for_the_plugin_asks_nothing() {
    let setup = setup(&[], vec![item("ba_x", Replace::Word)]);
    let called = watch(&setup.plugin);
    // Another call holds the plugin: this one waits for it.
    let busy = setup.plugin.lock().unwrap();
    let queued = queue(&setup.languages, &setup.owner, Request::Complete);
    let languages = setup.languages.clone();
    let asked = std::thread::spawn(move || complete_queued(&languages, queued));
    std::thread::sleep(Duration::from_millis(50));
    setup.languages.unload(PLUGIN);
    drop(busy);
    assert_eq!(asked.join().unwrap(), None);
    assert!(called.try_recv().is_err(), "the unloaded load was asked");
}

#[test]
fn language_reply_dropped_when_unloaded_while_running() {
    let setup = setup(&[], vec![item("ba_x", Replace::Word)]);
    let listed = complete(&setup).remove(0);
    let gate = Arc::new(Mutex::new(()));
    let held = gate.lock().unwrap();
    let called = watch(&setup.plugin);
    let mut documented = item("ba_x", Replace::Word);
    documented.documentation = Some("docs".into());
    {
        let mut plugin = setup.plugin.lock().unwrap();
        plugin.gate = Some(gate.clone());
        plugin.resolved = Some(documented);
    }
    let queued = queue(&setup.languages, &listed.owner, Request::Resolve);
    let (languages, item) = (setup.languages.clone(), listed.clone());
    let resolving = std::thread::spawn(move || languages.resolve(queued, &item));
    called.recv_timeout(Duration::from_secs(10)).unwrap();
    // The plugin is unloaded while it resolves: what it answers is no one's.
    setup.languages.unload(PLUGIN);
    drop(held);
    let resolved = resolving.join().unwrap();
    assert_eq!(resolved.item.documentation, None);
    assert_eq!(resolved.edit, listed.edit);
}

#[test]
fn language_stale_follow_up_leaves_new_load_waiting() {
    let setup = setup(&[], vec![item("ba_x", Replace::Word)]);
    let stale = complete(&setup).remove(0);
    let stale_called = watch(&setup.plugin);
    // The plugin reloads; the new load's item resolves with documentation, held in the plugin.
    let (plugin, owner) = load(&setup.languages, &[], vec![item("ba_y", Replace::Word)]);
    let current = complete_as(&setup.languages, &owner).remove(0);
    let gate = Arc::new(Mutex::new(()));
    let held = gate.lock().unwrap();
    let called = watch(&plugin);
    let mut documented = item("ba_y", Replace::Word);
    documented.documentation = Some("docs".into());
    {
        let mut plugin = plugin.lock().unwrap();
        plugin.gate = Some(gate.clone());
        plugin.resolved = Some(documented);
    }
    let spawn = |queued: Queued| {
        let (languages, item) = (setup.languages.clone(), current.clone());
        std::thread::spawn(move || languages.resolve(queued, &item))
    };
    let first = spawn(queue(&setup.languages, &owner, Request::Resolve));
    called.recv_timeout(Duration::from_secs(10)).unwrap();
    // The new load's second resolve waits behind the first.
    let second = spawn(queue(&setup.languages, &owner, Request::Resolve));
    // The old load's follow-up reaches nothing, and doesn't replace it.
    let stale_resolved = resolve(&setup.languages, &stale);
    assert_eq!(stale_resolved.item.documentation, None);
    drop(held);
    assert_eq!(
        first.join().unwrap().item.documentation.as_deref(),
        Some("docs")
    );
    assert_eq!(
        second.join().unwrap().item.documentation.as_deref(),
        Some("docs")
    );
    assert!(stale_called.try_recv().is_err(), "the old load was asked");
}

#[test]
fn language_resolved_item_checked_as_assembled() {
    // With buffer.write: the item replaces the span, 10..12.
    let answered = item("ba_x", Replace::Word);
    let setup = setup_with_write(vec![answered.clone()]);
    let listed = complete(&setup).remove(0);
    assert_eq!(listed.edit.range, 10..CARET);
    let resolve_to = |resolved: CompletionItem| {
        setup.plugin.lock().unwrap().resolved = Some(resolved);
        resolve(&setup.languages, &listed)
    };
    // Answered alone, an empty edit at the caret and an edit of 10..11 are apart; with the
    // item's own edit, 10..12, they overlap: the item stays as answered.
    let mut overlapping = answered.clone();
    overlapping.replace = Replace::Caret;
    overlapping.additional_edits = vec![TextEdit {
        range: range(10..11),
        text: "x".into(),
    }];
    let fallen = resolve_to(overlapping);
    assert_eq!(fallen.item, answered);
    assert!(fallen.additional_edits.is_empty());
    // A resolve whose own text is small passes alone; its documentation beside the item's
    // large text is over the size limit.
    let mut large = item("ba_x", Replace::Word);
    large.text = "x".repeat(MAX_ITEM_BYTES / 2 + 1);
    let setup = setup_with_write(vec![large.clone()]);
    let listed = complete(&setup).remove(0);
    let mut documented = large.clone();
    documented.text = String::new();
    documented.documentation = Some("d".repeat(MAX_ITEM_BYTES / 2));
    setup.plugin.lock().unwrap().resolved = Some(documented);
    let fallen = resolve(&setup.languages, &listed);
    assert_eq!(fallen.item, large);
}

#[test]
fn language_order_taken_when_queued() {
    let setup = setup(&[], vec![item("ba_x", Replace::Word)]);
    let called = watch(&setup.plugin);
    // Queued in order, run in reverse: the newer one is asked, the older one isn't.
    let older = queue(&setup.languages, &setup.owner, Request::Complete);
    let newer = queue(&setup.languages, &setup.owner, Request::Complete);
    assert_eq!(complete_queued(&setup.languages, newer), Some(1));
    assert_eq!(complete_queued(&setup.languages, older), None);
    called.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(called.try_recv().is_err());
}

#[test]
fn language_cancelled_or_late_request_never_asked() {
    let setup = setup(&[], vec![item("ba_x", Replace::Word)]);
    let gate = Arc::new(Mutex::new(()));
    let held = gate.lock().unwrap();
    let called = watch(&setup.plugin);
    setup.plugin.lock().unwrap().gate = Some(gate.clone());
    let languages = setup.languages.clone();
    let first = queue(&languages, &setup.owner, Request::Complete);
    let first = std::thread::spawn(move || complete_queued(&languages, first));
    called.recv_timeout(Duration::from_secs(10)).unwrap();
    // One waiting behind it past its deadline answers nothing, at its deadline.
    let late = (setup.languages).queue(
        &setup.owner,
        Request::Complete,
        Instant::now() + Duration::from_millis(50),
    );
    assert_eq!(complete_queued(&setup.languages, late), None);
    // One cancelled while it waits stops waiting.
    let waiting = queue(&setup.languages, &setup.owner, Request::Complete);
    let cancel = waiting.cancel_on_drop();
    let languages = setup.languages.clone();
    let waiting = std::thread::spawn(move || complete_queued(&languages, waiting));
    std::thread::sleep(Duration::from_millis(20));
    drop(cancel);
    assert_eq!(waiting.join().unwrap(), None);
    // One cancelled before it runs isn't asked either.
    let dropped = queue(&setup.languages, &setup.owner, Request::Complete);
    drop(dropped.cancel_on_drop());
    drop(held);
    assert_eq!(first.join().unwrap(), Some(1));
    assert_eq!(complete_queued(&setup.languages, dropped), None);
    assert!(called.try_recv().is_err(), "a withdrawn request was asked");
}

#[test]
fn language_empty_collections_count_toward_size() {
    // Many empty additional edits, with buffer.write: each counts.
    let mut edits = item("edits", Replace::Word);
    edits.additional_edits = (0..MAX_ITEM_BYTES / 8)
        .map(|_| TextEdit {
            range: range(0..0),
            text: String::new(),
        })
        .collect();
    // An empty commit character isn't one; many single ones count.
    let mut empty = item("empty", Replace::Word);
    empty.commit_characters = vec![String::new()];
    let mut many = item("many", Replace::Word);
    many.commit_characters = vec![".".into(); MAX_ITEM_BYTES / 8];
    let mut one = item("one", Replace::Word);
    one.commit_characters = vec![".".into()];
    let setup = setup_with_write(vec![edits, empty, many, one]);
    assert_eq!(labels(&complete(&setup)), ["one"]);
}

#[test]
fn language_active_signature_follows_filtering() {
    let setup = setup(&[], Vec::new());
    let signature = |label: &str, parameter: std::ops::Range<usize>| Signature {
        label: label.into(),
        documentation: None,
        parameters: vec![range(parameter)],
    };
    let invalid = signature("f()", 0..9);
    let (a, b) = (signature("a(x)", 2..3), signature("b(y)", 2..3));
    let help = |signatures: Vec<Signature>, active: u32| {
        setup.plugin.lock().unwrap().signatures = Some(Signatures {
            signatures,
            active_signature: active,
            active_parameter: Some(0),
        });
        let queued = queue(&setup.languages, &setup.owner, Request::SignatureHelp);
        (setup.languages.signature_help(queued, AT, None))
            .unwrap()
            .unwrap()
    };
    // The chosen one, `a`, moves up when the one before it is dropped.
    let moved = help(vec![invalid.clone(), a.clone(), b.clone()], 1);
    assert_eq!(moved.signatures, [a.clone(), b.clone()]);
    assert_eq!(moved.active_signature, 0);
    assert_eq!(moved.active_parameter, Some(0));
    // The chosen one dropped: the first kept is active, with no parameter.
    let fallen = help(vec![a.clone(), invalid, b.clone()], 1);
    assert_eq!(fallen.signatures, [a.clone(), b.clone()]);
    assert_eq!(fallen.active_signature, 0);
    assert_eq!(fallen.active_parameter, None);
    // Kept in place, it stays active.
    let kept = help(vec![a, b], 1);
    assert_eq!(kept.active_signature, 1);
    assert_eq!(kept.active_parameter, Some(0));
}

#[test]
fn language_withdrawn_in_the_plugins_queue_never_runs() {
    let setup = setup(&[], vec![item("ba_x", Replace::Word)]);
    let called = watch(&setup.plugin);
    let queue = Arc::new(Mutex::new(()));
    setup.plugin.lock().unwrap().queue = Some(queue.clone());
    // Each request reaches the plugin and waits its turn there, behind the plugin's other work;
    // meanwhile it is cancelled, passes its deadline, or its load is unloaded.
    // A way holds the request's cancel until it is answered unless it drops it.
    type Withdraw = Box<dyn FnOnce(&Setup, &mut Option<Cancel>)>;
    let ways: [(Duration, Withdraw); 3] = [
        (
            Duration::from_secs(10),
            Box::new(|_, cancel| *cancel = None),
        ),
        (
            Duration::from_millis(50),
            Box::new(|_, _| std::thread::sleep(Duration::from_millis(100))),
        ),
        (
            Duration::from_secs(10),
            Box::new(|setup, _| setup.languages.unload(PLUGIN)),
        ),
    ];
    for (wait, withdraw) in ways {
        let held = queue.lock().unwrap();
        let queued =
            (setup.languages).queue(&setup.owner, Request::Complete, Instant::now() + wait);
        let mut cancel = Some(queued.cancel_on_drop());
        let languages = setup.languages.clone();
        let asked = std::thread::spawn(move || complete_queued(&languages, queued));
        called.recv_timeout(Duration::from_secs(10)).unwrap();
        withdraw(&setup, &mut cancel);
        drop(held);
        assert_eq!(asked.join().unwrap(), None);
        drop(cancel);
    }
    assert_eq!(setup.plugin.lock().unwrap().ran, 0, "a withdrawn call ran");
}
