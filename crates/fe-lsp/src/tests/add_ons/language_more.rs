//! External sources (a plugin's language providers) in the merges of
//! locations, document and workspace symbols, code actions and inlay hints:
//! asked after every server, their answers after the servers', each
//! resolved and run at its source.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use fe_buffer::{BufferId, Version};
use fe_nav::{NavigationProvider, OutlineKind, Readiness, Related};
use futures::FutureExt;
use futures::future::BoxFuture;
use lsp_types::{CodeActionProviderCapability, OneOf, ServerCapabilities, SymbolKind};
use serde_json::{Value, json};

use super::{CSS, Merged, ROOT, TEXT, answer};
use crate::external::{
    ExternalAction, ExternalAt, ExternalDoc, ExternalFeature, ExternalHint, ExternalLocation,
    ExternalSource, ExternalSources, ExternalSymbol, LocationKind,
};
use crate::fake::Reply;
use crate::workspace_edit::EditTarget;
use crate::{DocumentSymbol, Hover, LspError, SignatureHelp};

const DEFINITION: &str = "textDocument/definition";
const REFERENCES: &str = "textDocument/references";
const CODE_ACTION: &str = "textDocument/codeAction";
const INLAY_HINT: &str = "textDocument/inlayHint";
const DOCUMENT_SYMBOL: &str = "textDocument/documentSymbol";
const WORKSPACE_SYMBOL: &str = "workspace/symbol";

/// What the source answers, and what it was asked.
#[derive(Default)]
struct Answers {
    locations: Vec<ExternalLocation>,
    symbols: Option<Vec<DocumentSymbol>>,
    workspace: Vec<ExternalSymbol>,
    actions: Vec<ExternalAction>,
    hints: Vec<ExternalHint>,
    asked: Vec<String>,
    /// Gives no answer at all, to anything.
    silent: bool,
    /// The one feature it provides, if not all.
    only: Option<ExternalFeature>,
}

/// One external source, which every document and root has.
#[derive(Default)]
struct Source(Mutex<Answers>);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Source {
    fn answers(&self) -> MutexGuard<'_, Answers> {
        lock(&self.0)
    }

    fn asked(&self) -> Vec<String> {
        self.answers().asked.clone()
    }

    fn ask(&self, what: String) {
        self.answers().asked.push(what);
    }

    /// What `answer` takes from its answers, or nothing if it's silent.
    fn give<T: Send + 'static>(
        &self,
        answer: impl FnOnce(&Answers) -> Option<T>,
    ) -> BoxFuture<'static, Option<T>> {
        let answers = self.answers();
        let given = if answers.silent {
            None
        } else {
            answer(&answers)
        };
        futures::future::ready(given).boxed()
    }

    fn provides(&self, feature: ExternalFeature) -> bool {
        self.answers().only.is_none_or(|only| only == feature)
    }
}

impl ExternalSource for Source {
    fn name(&self) -> String {
        "plugin".into()
    }

    fn resolves_completions(&self) -> bool {
        false
    }

    fn completion_triggers(&self) -> Vec<String> {
        Vec::new()
    }

    fn signature_triggers(&self) -> Vec<String> {
        Vec::new()
    }

    fn complete(
        &self,
        _: ExternalAt,
        _: Option<String>,
    ) -> BoxFuture<'static, Option<crate::external::ExternalList>> {
        futures::future::ready(None).boxed()
    }

    fn resolve(
        &self,
        item: crate::external::ExternalItem,
    ) -> BoxFuture<'static, crate::external::ExternalItem> {
        futures::future::ready(item).boxed()
    }

    fn run_command(
        &self,
        _: crate::external::ExternalItem,
    ) -> BoxFuture<'static, Result<(), LspError>> {
        futures::future::ready(Ok(())).boxed()
    }

    fn hover(&self, _: ExternalAt) -> BoxFuture<'static, Option<Hover>> {
        futures::future::ready(None).boxed()
    }

    fn signature_help(
        &self,
        _: ExternalAt,
        _: Option<String>,
    ) -> BoxFuture<'static, Option<SignatureHelp>> {
        futures::future::ready(None).boxed()
    }

    fn locations(
        &self,
        kind: LocationKind,
        _: ExternalAt,
    ) -> BoxFuture<'static, Option<Vec<ExternalLocation>>> {
        self.ask(format!("{kind:?}"));
        self.give(|answers| Some(answers.locations.clone()))
    }

    fn document_symbols(
        &self,
        _: BufferId,
        _: Version,
    ) -> BoxFuture<'static, Option<Vec<DocumentSymbol>>> {
        self.ask("symbols".into());
        self.give(|answers| answers.symbols.clone())
    }

    fn workspace_symbols(
        &self,
        root: &Path,
        query: &str,
    ) -> BoxFuture<'static, Option<Vec<ExternalSymbol>>> {
        self.ask(format!("workspace {} {query}", root.display()));
        self.give(|answers| Some(answers.workspace.clone()))
    }

    fn code_actions(
        &self,
        _: (BufferId, Version),
        _: Range<usize>,
        _: Vec<crate::Diagnostic>,
    ) -> BoxFuture<'static, Option<Vec<ExternalAction>>> {
        self.ask("actions".into());
        self.give(|answers| Some(answers.actions.clone()))
    }

    fn resolve_action(&self, mut action: ExternalAction) -> BoxFuture<'static, ExternalAction> {
        self.ask(format!("resolve {}", action.title));
        action.edits = vec![(5..6, "c".into())];
        action.resolves = false;
        futures::future::ready(action).boxed()
    }

    fn run_action_command(
        &self,
        action: ExternalAction,
    ) -> BoxFuture<'static, Result<(), LspError>> {
        self.ask(format!("run {}", action.command.unwrap_or_default()));
        futures::future::ready(Ok(())).boxed()
    }

    fn inlay_hints(
        &self,
        _: (BufferId, Version),
        _: Range<usize>,
    ) -> BoxFuture<'static, Option<Vec<ExternalHint>>> {
        self.ask("hints".into());
        self.give(|answers| Some(answers.hints.clone()))
    }

    fn resolve_hint(&self, mut hint: ExternalHint) -> BoxFuture<'static, ExternalHint> {
        self.ask(format!("resolve {}", hint.label));
        hint.tooltip = Some("resolved".into());
        futures::future::ready(hint).boxed()
    }
}

/// The source, for every document and root.
struct Sources(Arc<Source>);

impl ExternalSources for Sources {
    fn sources(
        &self,
        _: &ExternalDoc<'_>,
        feature: ExternalFeature,
    ) -> Vec<Arc<dyn ExternalSource>> {
        let source: Arc<dyn ExternalSource> = self.0.clone();
        (self.0.provides(feature))
            .then_some(source)
            .into_iter()
            .collect()
    }

    fn root_sources(&self, _: &Path, feature: ExternalFeature) -> Vec<Arc<dyn ExternalSource>> {
        let source: Arc<dyn ExternalSource> = self.0.clone();
        (self.0.provides(feature))
            .then_some(source)
            .into_iter()
            .collect()
    }

    fn provides(&self, _: &str, feature: ExternalFeature) -> bool {
        self.0.provides(feature)
    }
}

/// The primary `css` providing what `css` adds, the add-on `vars` nothing,
/// and the source.
fn merged(css: impl FnOnce(&mut ServerCapabilities)) -> (Merged, Arc<Source>) {
    let m = Merged::new(css, |_| {});
    let source = Arc::new(Source::default());
    m.manager()
        .set_external_sources(Arc::new(Sources(source.clone())));
    (m, source)
}

/// A location the source gives: row `row`'s first character of `name`
/// under [`ROOT`].
fn external(name: &str, row: u32) -> ExternalLocation {
    ExternalLocation {
        path: PathBuf::from(ROOT).join(name),
        start: (row, 0),
        end: (row, 1),
        open: None,
    }
}

#[test]
fn external_locations_follow_the_servers_deduped() {
    let (m, source) = merged(|c| {
        c.definition_provider = Some(OneOf::Left(true));
        c.references_provider = Some(OneOf::Left(true));
    });
    m.reply("css", DEFINITION, Reply::Result(json!([m.at(1)])));
    m.reply("css", REFERENCES, Reply::Result(json!([m.at(1)])));
    // Row 1 is the server's too; row 0 is the source's own. Past the
    // text, or off a char boundary, a location is dropped.
    let past = ExternalLocation {
        start: (0, 9),
        end: (0, 9),
        ..external("a.css", 0)
    };
    source.answers().locations = vec![external("a.css", 1), external("a.css", 0), past];
    assert_eq!(m.definitions(), [5..6, 0..1]);
    assert_eq!(m.references(), [0..1, 5..6]);
    assert_eq!(source.asked(), ["Definition", "References"]);
}

#[test]
fn external_workspace_symbols_asked_with_the_root() {
    let (m, source) = merged(|_| {});
    m.reply("css", WORKSPACE_SYMBOL, Reply::Result(json!([])));
    // A file no server has open is read from disk.
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("b.css");
    std::fs::write(&file, TEXT).unwrap();
    let symbol = |name: &str, row: u32| ExternalSymbol {
        name: name.into(),
        kind: SymbolKind::FUNCTION,
        container: None,
        location: ExternalLocation {
            path: file.clone(),
            start: (row, 0),
            end: (row, 1),
            open: None,
        },
    };
    // A repeat of one is listed once.
    source.answers().workspace = vec![symbol("bee", 1), symbol("bee", 1), symbol("ant", 0)];
    let found = (m.lsp)
        .workspace_symbols("bee", 10, &AtomicBool::new(false))
        .unwrap();
    let bees: Vec<_> = (found.iter())
        .filter(|symbol| symbol.name == "bee")
        .map(|symbol| (symbol.location.rel.clone(), symbol.location.range.clone()))
        .collect();
    assert_eq!(bees, [(file.clone(), 5..6)]);
    assert_eq!(
        source.asked(),
        [format!("workspace {} bee", Path::new(ROOT).display())]
    );
}

#[test]
fn external_document_symbols_only_without_a_providing_server() {
    let symbols = vec![DocumentSymbol::new("a".into(), OutlineKind::Class, 0..4)];
    let (m, source) = merged(|_| {});
    source.answers().symbols = Some(symbols.clone());
    let (id, version) = m.id();
    let found = answer(m.manager().document_symbols(id, version)).unwrap();
    assert_eq!(found, Some(symbols.clone()));
    assert_eq!(source.asked(), ["symbols"]);

    // A server that provides them is the only one asked.
    let (m, source) = merged(|c| c.document_symbol_provider = Some(OneOf::Left(true)));
    source.answers().symbols = Some(symbols);
    m.reply("css", DOCUMENT_SYMBOL, Reply::Result(json!([])));
    let (id, version) = m.id();
    let found = answer(m.manager().document_symbols(id, version)).unwrap();
    assert_eq!(found, Some(Vec::new()));
    assert!(source.asked().is_empty());
}

fn action(title: &str, edits: Vec<(Range<usize>, &str)>, command: Option<&str>) -> ExternalAction {
    ExternalAction {
        title: title.into(),
        kind: None,
        is_preferred: false,
        disabled: None,
        edits: (edits.into_iter())
            .map(|(range, text)| (range, text.to_owned()))
            .collect(),
        command: command.map(Into::into),
        resolves: false,
        data: Arc::new(()),
    }
}

#[test]
fn external_code_actions_follow_and_resolve_and_run_at_their_source() {
    let (m, source) = merged(|c| {
        c.code_action_provider = Some(CodeActionProviderCapability::Simple(true));
    });
    let edit = json!({ "changes": { m.uri.as_str(): [{
        "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 1 } },
        "newText": "x",
    }] } });
    m.reply(
        "css",
        CODE_ACTION,
        Reply::Result(json!([{ "title": "same", "edit": edit }, { "title": "server" }])),
    );
    let mut lazy = action("lazy", Vec::new(), Some("plugin.fix"));
    lazy.resolves = true;
    source.answers().actions = vec![
        // Equal to the server's, and final: it collapses into it.
        action("same", vec![(0..1, "x")], None),
        action("own", vec![(0..1, "y")], None),
        lazy,
    ];
    let (id, version) = m.id();
    let actions = answer(
        m.manager()
            .code_actions(id, version, 0..TEXT.len(), Vec::new()),
    )
    .unwrap();
    let titles: Vec<_> = (actions.iter())
        .map(|action| (action.title.as_str(), action.is_external()))
        .collect();
    assert_eq!(
        titles,
        [
            ("same", false),
            ("server", false),
            ("own", true),
            ("lazy", true)
        ]
    );
    // Its edits are of the request's buffer, at its version.
    let edits = m.manager().code_action_edits(&actions[2]).unwrap();
    assert_eq!(edits.len(), 1);
    assert_eq!(
        edits[0].target,
        EditTarget::Open {
            buffer: id,
            version,
            edits: vec![(0..1, "y".into())],
        }
    );
    // A final one isn't resolved; one that resolves is, by its source.
    let own = answer(m.manager().resolve_code_action(&actions[2])).unwrap();
    assert!(m.manager().code_action_edits(&own).is_ok());
    let lazy = answer(m.manager().resolve_code_action(&actions[3])).unwrap();
    let edits = m.manager().code_action_edits(&lazy).unwrap();
    assert!(
        matches!(&edits[0].target, EditTarget::Open { edits, .. } if *edits == [(5..6, "c".to_owned())])
    );
    assert_eq!(lazy.title, "lazy");
    answer(m.manager().run_code_action_command(&lazy)).unwrap();
    assert_eq!(
        source.asked(),
        ["actions", "resolve lazy", "run plugin.fix"]
    );
    // The server heard of none of them.
    assert_eq!(m.f.asked("css", "codeAction/resolve"), Vec::<Value>::new());
}

fn hint(offset: usize, label: &str, resolves: bool) -> ExternalHint {
    ExternalHint {
        offset,
        label: label.into(),
        kind: None,
        tooltip: None,
        padding_left: false,
        padding_right: false,
        resolves,
        data: Arc::new(()),
    }
}

#[test]
fn external_inlay_hints_merge_by_offset_and_resolve_at_their_source() {
    let (m, source) = merged(|c| c.inlay_hint_provider = Some(OneOf::Left(true)));
    let server = json!({ "position": { "line": 0, "character": 1 }, "label": "css" });
    m.reply("css", INLAY_HINT, Reply::Result(json!([server])));
    source.answers().hints = vec![hint(1, "after", true), hint(0, "first", false)];
    let (id, version) = m.id();
    let hints = answer(m.manager().inlay_hints(id, version, 0..TEXT.len()))
        .unwrap()
        .unwrap();
    let shown: Vec<_> = (hints.iter())
        .map(|hint| (hint.offset, hint.label.as_str(), hint.is_external()))
        .collect();
    assert_eq!(
        shown,
        [(0, "first", true), (1, "css", false), (1, "after", true)]
    );
    // One that resolves is resolved by its source; a final one isn't.
    let resolved = answer(m.manager().resolve_inlay_hint(hints[2].clone())).unwrap();
    assert_eq!(resolved.tooltip.as_deref(), Some("resolved"));
    let first = answer(m.manager().resolve_inlay_hint(hints[0].clone())).unwrap();
    assert_eq!(first, hints[0]);
    assert_eq!(source.asked(), ["hints", "resolve after"]);
    assert_eq!(m.f.asked("css", "inlayHint/resolve"), Vec::<Value>::new());
}

#[test]
fn a_source_that_gives_no_answer_has_failed() {
    // Nothing provides any of it but the source, which says nothing.
    let (m, source) = merged(|_| {});
    source.answers().silent = true;
    let found = m.lsp.definitions(&m.request(0), &AtomicBool::new(false));
    assert!(found.is_err(), "{:?}", found.map(|found| found.items.len()));
    let (id, version) = m.id();
    let actions = answer(
        m.manager()
            .code_actions(id, version, 0..TEXT.len(), Vec::new()),
    );
    assert!(
        actions.is_err(),
        "{:?}",
        actions.map(|actions| actions.len())
    );
    let hints = answer(m.manager().inlay_hints(id, version, 0..TEXT.len()));
    assert!(
        hints.is_err(),
        "{:?}",
        hints.map(|hints| hints.map(|hints| hints.len()))
    );
    let symbols = answer(m.manager().document_symbols(id, version));
    assert!(
        symbols.is_err(),
        "{:?}",
        symbols.map(|symbols| symbols.map(|s| s.len()))
    );
    // A server's empty list isn't final while the source said nothing.
    m.reply("css", WORKSPACE_SYMBOL, Reply::Result(json!([])));
    let found = m.lsp.workspace_symbols("bee", 10, &AtomicBool::new(false));
    assert!(found.is_err(), "{:?}", found.map(|found| found.len()));
}

#[test]
fn a_source_of_related_locations_alone_is_ready_and_asked() {
    let kinds = [
        (Related::Declaration, LocationKind::Declaration),
        (Related::TypeDefinition, LocationKind::TypeDefinition),
        (Related::Implementation, LocationKind::Implementation),
    ];
    for (related, kind) in kinds {
        let (m, source) = merged(|_| {});
        source.answers().only = Some(ExternalFeature::Locations(kind));
        source.answers().locations = vec![external("a.css", 1)];
        assert_eq!(m.lsp.readiness(Some(CSS)), Readiness::Ready, "{kind:?}");
        let found = (m.lsp)
            .related(related, &m.request(0), &AtomicBool::new(false))
            .unwrap();
        let ranges: Vec<_> = (found.items.iter())
            .map(|item| item.location.range.clone())
            .collect();
        assert_eq!(ranges, vec![5..6], "{kind:?}");
        assert_eq!(source.asked(), [format!("{kind:?}")]);
    }
}
