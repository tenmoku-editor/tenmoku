//! The `fastedit:editor/language` providers' second half: locations, document and workspace
//! symbols, code actions and inlay hints. How the host keeps locations inside the open roots,
//! asks each root apart for workspace symbols, drops code-action edits without `buffer.write`,
//! resolves through an item's owner only, and caps every answer. The plugin is a stand-in
//! [`LanguagePlugin`] answering what each test sets.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use fe_buffer::Text;
use fe_plugin::HostState;
use fe_plugin::fastedit::editor::buffer::TextEdit;
use fe_plugin::fastedit::editor::language::Host;
use fe_plugin::language::{
    At, CodeAction, Features, HintKind, InlayHint, LanguageCall, LanguagePlugin, LanguageReply,
    Languages, Location, LocationKind, MAX_ACTIONS, MAX_HINTS, MAX_ITEM_BYTES, MAX_LOCATIONS,
    Owner, Position, Provider, Queued, Request, Roots, State, Symbol, SymbolKind, Wanted,
    WorkspaceSymbol,
};
use kiln_command::capability::{Capability, FsScope, Grants};
use kiln_plugin::bindings::kiln::extension::types::Range;
use kiln_plugin::paths::Rules;
use kiln_plugin::runner::CallError;

const PLUGIN: &str = "acme.lang";
const TEXT: &str = "fn main() {\n    let é = 1;\n}\n";

/// Answers each call with what the test set, keeping the calls it ran.
#[derive(Default)]
struct Plugin {
    locations: Vec<Location>,
    symbols: Vec<Symbol>,
    workspace: Vec<WorkspaceSymbol>,
    actions: Vec<CodeAction>,
    resolved_action: Option<CodeAction>,
    hints: Vec<InlayHint>,
    tooltip: Option<String>,
    calls: Vec<String>,
}

impl LanguagePlugin for Plugin {
    fn call_language(
        &mut self,
        call: LanguageCall,
        wanted: &Wanted,
    ) -> Result<Option<LanguageReply>, CallError> {
        if !wanted() {
            return Ok(None);
        }
        Ok(Some(match call {
            LanguageCall::Locations { .. } => {
                self.calls.push("locations".into());
                LanguageReply::Locations(Ok(self.locations.clone()))
            }
            LanguageCall::DocumentSymbols { .. } => {
                self.calls.push("document-symbols".into());
                LanguageReply::DocumentSymbols(Ok(self.symbols.clone()))
            }
            LanguageCall::WorkspaceSymbols { root, .. } => {
                self.calls.push(format!("workspace-symbols {root}"));
                LanguageReply::WorkspaceSymbols(Ok(self.workspace.clone()))
            }
            LanguageCall::CodeActions { .. } => {
                self.calls.push("code-actions".into());
                LanguageReply::CodeActions(Ok(self.actions.clone()))
            }
            LanguageCall::ResolveCodeAction { action, .. } => {
                self.calls.push(format!("resolve {}", action.title));
                let resolved = self.resolved_action.clone().map_or(action, Box::new);
                LanguageReply::ResolveCodeAction(Ok(resolved))
            }
            LanguageCall::InlayHints { .. } => {
                self.calls.push("inlay-hints".into());
                LanguageReply::InlayHints(Ok(self.hints.clone()))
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

fn lock<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn everything() -> Features {
    Features::DEFINITION
        | Features::REFERENCES
        | Features::DOCUMENT_SYMBOLS
        | Features::WORKSPACE_SYMBOLS
        | Features::CODE_ACTIONS
        | Features::INLAY_HINTS
}

/// A load of the plugin on `languages`, with `grants` beside `language` and `buffer.read`, its
/// provider `p` registered for Rust and bound: the plugin, and the provider's owner.
fn load(languages: &Languages, grants: &[Capability]) -> (Arc<Mutex<Plugin>>, Owner) {
    let mut all = vec![Capability::Language, Capability::BufferRead];
    all.extend_from_slice(grants);
    let grants: Grants = all.into_iter().collect();
    let mut host = HostState {
        language: State::new(PLUGIN, &grants, languages),
        ..HostState::default()
    };
    let provider = Provider {
        languages: vec!["rust".into()],
        features: everything(),
        completion_triggers: Vec::new(),
        signature_triggers: Vec::new(),
        resolves_completions: false,
    };
    Host::register(&mut host, "p".into(), provider).unwrap();
    let plugin = Arc::new(Mutex::new(Plugin::default()));
    host.language.bind(plugin.clone());
    let owner = (languages.providers("rust", everything()).pop())
        .expect("registered")
        .owner;
    (plugin, owner)
}

fn queue(languages: &Languages, owner: &Owner, request: Request) -> Queued {
    languages.queue(owner, request, Instant::now() + Duration::from_secs(10))
}

fn at(offset: u64) -> At {
    At {
        buffer: 1,
        version: 1,
        offset,
    }
}

fn location(path: &str, line: u32) -> Location {
    Location {
        path: path.into(),
        start: Position { line, byte: 0 },
        end: Position { line, byte: 2 },
    }
}

/// Root `/work/a` (and `/work/b`), spelt as Unix spells paths, whatever the host.
fn roots(open: &[&str]) -> Roots {
    Roots {
        open: open.iter().map(PathBuf::from).collect(),
        rules: Rules::Unix,
    }
}

fn range(start: u64, end: u64) -> Range {
    Range { start, end }
}

fn action(title: &str, edits: Vec<TextEdit>, command: Option<&str>) -> CodeAction {
    CodeAction {
        title: title.into(),
        kind: Some("quickfix".into()),
        preferred: false,
        disabled: None,
        edits,
        command: command.map(Into::into),
        data: None,
    }
}

fn edit(start: u64, end: u64, text: &str) -> TextEdit {
    TextEdit {
        range: range(start, end),
        text: text.into(),
    }
}

fn hint(offset: u64, label: &str, data: Option<&str>) -> InlayHint {
    InlayHint {
        offset,
        label: label.into(),
        kind: HintKind::Type,
        tooltip: None,
        pad_left: true,
        pad_right: false,
        data: data.map(Into::into),
    }
}

#[test]
fn locations_outside_open_roots_are_dropped() {
    let languages = Languages::default();
    let (plugin, owner) = load(&languages, &[]);
    lock(&plugin).locations = vec![
        location("/work/a/src/main.rs", 1),
        // Beside the root, under another, or only spelt like it.
        location("/work/b/lib.rs", 2),
        location("/work/ab/lib.rs", 3),
        location("/work/a/../b/lib.rs", 4),
        location("/work/a/./lib.rs", 5),
        // Not absolute.
        location("src/main.rs", 6),
        location("/work/a", 7),
    ];
    let queued = queue(&languages, &owner, Request::Definition);
    let found = (languages.locations(
        queued,
        LocationKind::Definition,
        at(3),
        &roots(&["/work/a"]),
    ))
    .unwrap()
    .expect("an answer");
    let kept: Vec<_> = (found.iter())
        .map(|found| (found.path.clone(), found.start.line))
        .collect();
    assert_eq!(
        kept,
        [
            (PathBuf::from("/work/a/src/main.rs"), 1),
            (PathBuf::from("/work/a"), 7)
        ]
    );
    // With no root open, none is kept.
    let queued = queue(&languages, &owner, Request::References);
    let found = languages.locations(queued, LocationKind::References, at(3), &roots(&[]));
    assert_eq!(found.unwrap(), Some(Vec::new()));
    // A range whose end is before its start is dropped too.
    let mut backwards = location("/work/a/src/main.rs", 2);
    backwards.end = Position { line: 1, byte: 9 };
    lock(&plugin).locations = vec![backwards];
    let queued = queue(&languages, &owner, Request::Definition);
    let found = languages.locations(
        queued,
        LocationKind::Definition,
        at(3),
        &roots(&["/work/a"]),
    );
    assert_eq!(found.unwrap(), Some(Vec::new()));
}

fn workspace_symbol(name: &str, path: &str) -> WorkspaceSymbol {
    WorkspaceSymbol {
        name: name.into(),
        kind: SymbolKind::Function,
        container: None,
        location: location(path, 0),
    }
}

#[test]
fn workspace_symbols_two_roots_searched_separately() {
    let languages = Languages::default();
    let reads = Capability::FsRead(FsScope::Workspace);
    let (plugin, owner) = load(&languages, &[reads]);
    // The plugin answers what it knows of both roots, whichever it is asked about.
    lock(&plugin).workspace = vec![
        workspace_symbol("in_a", "/work/a/src/a.rs"),
        workspace_symbol("in_b", "/work/b/src/b.rs"),
        workspace_symbol("elsewhere", "/elsewhere/c.rs"),
    ];
    let open = roots(&["/work/a", "/work/b"]);
    let deadline = Instant::now() + Duration::from_secs(10);
    // Both asked at once: neither request replaces the other.
    let first = languages.queue_in(&owner, Request::WorkspaceSymbols, "/work/a", deadline);
    let second = languages.queue_in(&owner, Request::WorkspaceSymbols, "/work/b", deadline);
    let names = |found: Option<Vec<fe_plugin::language::Found>>| -> Vec<(String, PathBuf)> {
        (found.expect("an answer").into_iter())
            .map(|found| (found.name, found.location.path))
            .collect()
    };
    let in_a = languages.workspace_symbols(first, Path::new("/work/a"), "in", &open, false);
    let in_b = languages.workspace_symbols(second, Path::new("/work/b"), "in", &open, true);
    assert_eq!(
        names(in_a.unwrap()),
        [("in_a".to_owned(), PathBuf::from("/work/a/src/a.rs"))]
    );
    assert_eq!(
        names(in_b.unwrap()),
        [("in_b".to_owned(), PathBuf::from("/work/b/src/b.rs"))]
    );
    assert_eq!(
        lock(&plugin).calls,
        ["workspace-symbols /work/a", "workspace-symbols /work/b"]
    );
    // A root that isn't open is never asked about.
    let queued = languages.queue_in(&owner, Request::WorkspaceSymbols, "/elsewhere", deadline);
    let found = languages.workspace_symbols(queued, Path::new("/elsewhere"), "in", &open, true);
    assert_eq!(found.unwrap(), None);
    assert_eq!(lock(&plugin).calls.len(), 2);

    // Without an `fs` grant, only the active window's root is asked.
    let (plugin, owner) = load(&languages, &[]);
    lock(&plugin).workspace = vec![workspace_symbol("in_b", "/work/b/src/b.rs")];
    let queued = languages.queue_in(&owner, Request::WorkspaceSymbols, "/work/a", deadline);
    let found = languages.workspace_symbols(queued, Path::new("/work/a"), "in", &open, false);
    assert_eq!(found.unwrap(), None);
    let queued = languages.queue_in(&owner, Request::WorkspaceSymbols, "/work/b", deadline);
    let found = languages.workspace_symbols(queued, Path::new("/work/b"), "in", &open, true);
    assert_eq!(names(found.unwrap()).len(), 1);
    assert_eq!(lock(&plugin).calls, ["workspace-symbols /work/b"]);
}

/// The actions `owner` answers for the whole text.
fn code_actions(languages: &Languages, owner: &Owner) -> Vec<fe_plugin::language::Action> {
    let queued = queue(languages, owner, Request::CodeActions);
    let text = Text::new(TEXT);
    (languages.code_actions(queued, (1, 1), 0..TEXT.len(), Vec::new(), &text))
        .unwrap()
        .expect("an answer")
}

#[test]
fn code_action_edits_dropped_without_buffer_write() {
    let languages = Languages::default();
    let (plugin, owner) = load(&languages, &[]);
    let own = format!("{PLUGIN}.fix");
    lock(&plugin).actions = vec![
        // Edits alone: dropped, there is nothing left to do.
        action("rename", vec![edit(3, 7, "start")], None),
        // Edits and its own command: kept, to run the command, without the edits.
        action("fix", vec![edit(3, 7, "start")], Some(&own)),
        // Another's command isn't run: dropped with its edits.
        action("theirs", vec![edit(3, 7, "start")], Some("other.fix")),
        // Nothing to write: kept as it is.
        action("explain", Vec::new(), Some(&own)),
    ];
    let actions = code_actions(&languages, &owner);
    let kept: Vec<_> = (actions.iter())
        .map(|a| {
            (
                a.action.title.as_str(),
                a.edits.len(),
                a.action.command.is_some(),
            )
        })
        .collect();
    assert_eq!(kept, [("fix", 0, true), ("explain", 0, true)]);

    // An action answered with data and no edits resolves; its resolved edits are dropped too,
    // and the action is kept with its command.
    let mut lazy = action("lazy", Vec::new(), Some(&own));
    lazy.data = Some("1".into());
    lock(&plugin).actions = vec![lazy];
    lock(&plugin).resolved_action = Some(action("lazy", vec![edit(3, 7, "start")], Some(&own)));
    let lazy = code_actions(&languages, &owner).remove(0);
    assert!(lazy.resolves());
    let resolved = (languages)
        .resolve_code_action(queue(&languages, &owner, Request::ResolveCodeAction), &lazy);
    assert_eq!(lock(&plugin).calls.last().unwrap(), "resolve lazy");
    assert!(resolved.edits.is_empty());
    assert_eq!(resolved.action.command.as_deref(), Some(own.as_str()));
    // Resolved without a command of its own, it can't gain edits: it is left as answered.
    lock(&plugin).resolved_action = Some(action("lazy", vec![edit(3, 7, "start")], None));
    let resolved =
        languages.resolve_code_action(queue(&languages, &owner, Request::ResolveCodeAction), &lazy);
    assert!(resolved.edits.is_empty());
    assert_eq!(resolved.action.command.as_deref(), Some(own.as_str()));

    // With `buffer.write`, the edits are kept, sorted, in bytes of the text; one off a char
    // boundary or overlapping another drops its action.
    let (plugin, owner) = load(&languages, &[Capability::BufferWrite]);
    lock(&plugin).actions = vec![
        action("rename", vec![edit(20, 22, "x"), edit(3, 7, "start")], None),
        action("split", vec![edit(21, 22, "x")], None),
        action("overlap", vec![edit(3, 7, "a"), edit(5, 9, "b")], None),
    ];
    let actions = code_actions(&languages, &owner);
    assert_eq!(actions.len(), 1);
    let edits: Vec<_> = (actions[0].edits.iter())
        .map(|edit| (edit.range.clone(), edit.text.as_str()))
        .collect();
    assert_eq!(edits, [(3..7, "start"), (20..22, "x")]);
    // A resolved one gains its edits.
    let mut lazy = action("lazy", Vec::new(), None);
    lazy.data = Some("1".into());
    lock(&plugin).actions = vec![lazy];
    lock(&plugin).resolved_action = Some(action("lazy", vec![edit(3, 7, "start")], None));
    let lazy = code_actions(&languages, &owner).remove(0);
    let resolved =
        languages.resolve_code_action(queue(&languages, &owner, Request::ResolveCodeAction), &lazy);
    assert_eq!(resolved.edits.len(), 1);
    assert!(!resolved.resolves());
}

#[test]
fn inlay_hint_resolved_by_owner_never_after_reload() {
    let languages = Languages::default();
    let (plugin, owner) = load(&languages, &[]);
    lock(&plugin).hints = vec![hint(22, ": i32", Some("é")), hint(9, "()", None)];
    lock(&plugin).tooltip = Some("An integer.".into());
    let hints = |owner: &Owner| {
        let queued = queue(&languages, owner, Request::InlayHints);
        let text = Text::new(TEXT);
        (languages.inlay_hints(queued, (1, 1), 0..TEXT.len(), &text))
            .unwrap()
            .expect("an answer")
    };
    let resolve = |owner: &Owner, hint: &fe_plugin::language::Hint| {
        languages.resolve_inlay_hint(queue(&languages, owner, Request::ResolveInlayHint), hint)
    };
    let found = hints(&owner);
    assert_eq!(found.len(), 2);
    let (typed, final_one) = (&found[0], &found[1]);
    // Resolved by its owner: its tooltip filled, where it shows unchanged.
    let resolved = resolve(&owner, typed);
    assert_eq!(resolved.hint.tooltip.as_deref(), Some("An integer."));
    assert_eq!(
        (resolved.offset, resolved.hint.label.as_str()),
        (22, ": i32")
    );
    // A hint with no data is final: the plugin isn't asked.
    assert_eq!(resolve(&owner, final_one), *final_one);
    assert_eq!(lock(&plugin).calls, ["inlay-hints", "resolve : i32"]);

    // The plugin reloads: a new load, with the same provider.
    let (reloaded, new_owner) = load(&languages, &[]);
    lock(&reloaded).tooltip = Some("From the new load.".into());
    assert_ne!(new_owner, owner);
    // The earlier load's hint is resolved by neither load, whichever owner asks.
    assert_eq!(resolve(&owner, typed), *typed);
    assert_eq!(resolve(&new_owner, typed), *typed);
    assert_eq!(lock(&plugin).calls, ["inlay-hints", "resolve : i32"]);
    assert!(lock(&reloaded).calls.is_empty());
    // The new load's own hints resolve as ever.
    lock(&reloaded).hints = vec![hint(22, ": i32", Some("é"))];
    let fresh = hints(&new_owner).remove(0);
    let resolved = resolve(&new_owner, &fresh);
    assert_eq!(resolved.hint.tooltip.as_deref(), Some("From the new load."));
}

#[test]
fn hints_off_the_text_or_range_are_dropped() {
    let languages = Languages::default();
    let (plugin, owner) = load(&languages, &[]);
    // 21 is inside `é`; 40 is past the text; 2 is outside the range; one has no label.
    lock(&plugin).hints = vec![
        hint(21, "x", None),
        hint(40, "x", None),
        hint(2, "x", None),
        hint(22, "", None),
        hint(22, ": i32", None),
    ];
    let queued = queue(&languages, &owner, Request::InlayHints);
    let found = languages.inlay_hints(queued, (1, 1), 12..TEXT.len(), &Text::new(TEXT));
    let offsets: Vec<_> = (found.unwrap().unwrap().iter()).map(|h| h.offset).collect();
    assert_eq!(offsets, [22]);
}

fn symbol(name: &str, range: Range, parent: Option<u32>) -> Symbol {
    Symbol {
        name: name.into(),
        kind: SymbolKind::Function,
        detail: None,
        selection: range,
        range,
        parent,
    }
}

#[test]
fn document_symbols_keep_parents_before_children() {
    let languages = Languages::default();
    let (plugin, owner) = load(&languages, &[]);
    lock(&plugin).symbols = vec![
        symbol("main", range(0, 29), None),
        // Off a char boundary: dropped, and its child with it.
        symbol("bad", range(21, 22), Some(0)),
        symbol("orphan", range(16, 17), Some(1)),
        // Its parent after it: dropped.
        symbol("early", range(16, 17), Some(4)),
        symbol("e", range(16, 22), Some(0)),
        // Not inside its parent: dropped.
        symbol("outside", range(0, 2), Some(4)),
    ];
    let queued = queue(&languages, &owner, Request::DocumentSymbols);
    let found = languages.document_symbols(queued, 1, 1, &Text::new(TEXT));
    let kept: Vec<_> = (found.unwrap().unwrap().into_iter())
        .map(|symbol| (symbol.name, symbol.parent))
        .collect();
    assert_eq!(kept, [("main".to_owned(), None), ("e".to_owned(), Some(0))]);
}

#[test]
fn answers_are_capped_per_request() {
    let languages = Languages::default();
    let (plugin, owner) = load(&languages, &[Capability::BufferWrite]);
    lock(&plugin).locations = vec![location("/work/a/x.rs", 0); MAX_LOCATIONS + 5];
    let queued = queue(&languages, &owner, Request::Definition);
    let found = languages.locations(
        queued,
        LocationKind::Definition,
        at(0),
        &roots(&["/work/a"]),
    );
    assert_eq!(found.unwrap().unwrap().len(), MAX_LOCATIONS);

    lock(&plugin).actions = vec![action("fix", vec![edit(0, 2, "x")], None); MAX_ACTIONS + 1];
    assert_eq!(code_actions(&languages, &owner).len(), MAX_ACTIONS);

    // Too many hints are cut; one too large is dropped.
    let mut hints = vec![hint(19, ": i32", None); MAX_HINTS + 1];
    hints[0].tooltip = Some("x".repeat(MAX_ITEM_BYTES));
    lock(&plugin).hints = hints;
    let queued = queue(&languages, &owner, Request::InlayHints);
    let found = languages.inlay_hints(queued, (1, 1), 0..TEXT.len(), &Text::new(TEXT));
    assert_eq!(found.unwrap().unwrap().len(), MAX_HINTS - 1);

    // So is an action over its byte cap.
    let huge = "x".repeat(fe_plugin::language::MAX_ACTION_BYTES);
    lock(&plugin).actions = vec![action("huge", vec![edit(0, 2, &huge)], None)];
    assert!(code_actions(&languages, &owner).is_empty());
}
