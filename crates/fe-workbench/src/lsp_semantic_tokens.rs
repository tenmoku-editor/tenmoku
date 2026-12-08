//! Language servers' semantic tokens over the grammar's colours, as VS Code
//! shows them: asked for when a buffer opens on its server, 250 ms after its
//! last edit, and at once when the server asks for a refresh, each time with
//! the previous answer for a delta. `editor.semantic_highlighting` off shows
//! none and asks for none.
//!
//! Each buffer has one [`DecorationSet`] of `Foreground` decorations (and
//! `SyntaxUnderline` ones for the `mutable` and `modification` modifiers,
//! `Strikethrough` ones for `deprecated`), shared
//! by its editors. An answer lands only for the buffer's current version; the
//! decorations already shown follow edits until the next answer.
//!
//! With [rainbow variables](crate::rainbow_variables) on, each `variable` and
//! `parameter` token also gets its name's rainbow colour, over its own, and
//! an underline over it is drawn in that colour too.

use std::{cell::RefCell, collections::HashMap, rc::Rc, sync::Arc, time::Duration};

use fe_buffer::{BufferId, Version};
use fe_editor::decorations::{
    Decoration, DecorationKind, DecorationProvider as _, DecorationSet, ProviderId, Tint,
    rainbow_variable_in,
};
use fe_gpui::EditorView;
use fe_lsp::{Feature, LspError, LspManager, SemanticTokens, ServerId};
use gpui::{App, Context, Entity, EntityId, Task};

use crate::{Workbench, rainbow_variables::rainbow_variables_enabled};

/// How long the buffer holds still before tokens are asked for.
const REST: Duration = Duration::from_millis(250);

/// How long before a request the server wasn't ready for is asked again
/// the first time; it doubles with each ask, up to [`BACKOFF_MAX`].
const BACKOFF: Duration = Duration::from_millis(250);

/// The longest wait between asks a server isn't ready for.
const BACKOFF_MAX: Duration = Duration::from_secs(5);

/// The wait before ask number `attempt` (counting from 1) after a turn-away.
fn backoff(attempt: u32) -> Duration {
    BACKOFF
        .saturating_mul(
            1u32.checked_shl(attempt.saturating_sub(1))
                .unwrap_or(u32::MAX),
        )
        .min(BACKOFF_MAX)
}

type Answer = Result<Option<SemanticTokens>, LspError>;

/// `token_type` with `modifiers`, as the name of a highlight the syntax
/// colours use; `None` for a server's own type, which leaves the grammar's
/// colour. Roslyn's `excludedCode` / `excluded code` (inactive `#if`
/// branches) map to `comment`, so those rows are dimmed. Its XML doc comment
/// types (`xmlDocCommentName` / `xml doc comment - name`, and so on) map to
/// `tag`, `attribute`, `string`, `comment.documentation`, `comment`,
/// `markup.raw`, `escape` and `keyword`, so a doc comment's markup is not
/// left in comment colour.
pub(super) fn highlight_name<M: AsRef<str>>(
    token_type: &str,
    modifiers: &[M],
) -> Option<&'static str> {
    let has = |name: &str| modifiers.iter().any(|m| m.as_ref() == name);
    let builtin = has("defaultLibrary");
    Some(match token_type {
        "namespace" => "module",
        "class" | "struct" | "enum" | "interface" | "type" | "typeParameter" => {
            if builtin {
                "type.builtin"
            } else {
                "type"
            }
        }
        "parameter" => "variable.parameter",
        "variable" => {
            if has("readonly") || has("static") {
                "constant"
            } else {
                "variable"
            }
        }
        "property" | "event" => "property",
        "enumMember" => "constant",
        "function" => {
            if builtin {
                "function.builtin"
            } else {
                "function"
            }
        }
        "method" => "function.method",
        "macro" => "function.macro",
        "decorator" => "attribute",
        "regexp" => "string.special",
        "keyword" => "keyword",
        "comment" => {
            if has("documentation") {
                "comment.documentation"
            } else {
                "comment"
            }
        }
        "excludedCode" | "excluded code" => "comment",
        "xmlDocCommentName" | "xml doc comment - name" => "tag",
        "xmlDocCommentAttributeName" | "xml doc comment - attribute name" => "attribute",
        "xmlDocCommentAttributeValue"
        | "xml doc comment - attribute value"
        | "xmlDocCommentAttributeQuotes"
        | "xml doc comment - attribute quotes" => "string",
        "xmlDocCommentDelimiter"
        | "xml doc comment - delimiter"
        | "xmlDocCommentText"
        | "xml doc comment - text" => "comment.documentation",
        "xmlDocCommentComment" | "xml doc comment - comment" => "comment",
        "xmlDocCommentCDataSection" | "xml doc comment - cdata section" => "markup.raw",
        "xmlDocCommentEntityReference" | "xml doc comment - entity reference" => "escape",
        "xmlDocCommentProcessingInstruction" | "xml doc comment - processing instruction" => {
            "keyword"
        }
        "string" => "string",
        "formatSpecifier" => "string.placeholder",
        "escapeSequence" => "escape",
        "number" => "number",
        "operator" => "operator",
        _ => return None,
    })
}

/// JetBrains' kotlin-lsp, whose `readonly` marks a `val`, not a constant.
const KOTLIN_LSP: &str = "kotlin-lsp";

/// As [`highlight_name`], for a token from the server named `server`.
///
/// kotlin-lsp marks every `val` `readonly` and every `var` `modification`,
/// for locals, parameters, properties and Java fields alike
/// (`LSKotlinSemanticTokensProvider`: `symbol.isVal -> READONLY else ->
/// MODIFICATION`). Its `readonly` therefore says "never reassigned", not
/// "constant": an ordinary `val` local stays a variable, and a constant is
/// only a `static` member it doesn't also mark `modification`. The provider
/// sends nothing that tells a `const val` from a `val`, so a non-static one
/// stays a variable too. Every other server keeps today's mapping, where
/// `readonly` or `static` on a variable is a constant.
pub(super) fn highlight_name_on<M: AsRef<str>>(
    server: Option<&str>,
    token_type: &str,
    modifiers: &[M],
) -> Option<&'static str> {
    let name = highlight_name(token_type, modifiers);
    if server != Some(KOTLIN_LSP) || token_type != "variable" || name != Some("constant") {
        return name;
    }
    let has = |want: &str| modifiers.iter().any(|m| m.as_ref() == want);
    if has("static") && !has("modification") {
        name
    } else {
        Some("variable")
    }
}

/// The name of the server `buffer`'s tokens come from, as its spec names
/// it: the instance `server` among the document's configured servers.
fn provider_name(manager: &LspManager, buffer: BufferId, server: ServerId) -> Option<String> {
    (manager.route_servers(buffer).into_iter())
        .find(|route| route.placed == Some(server))
        .map(|route| route.name)
}

struct Slot {
    set: Rc<RefCell<DecorationSet>>,
    /// Each editor of the buffer, with its registration of `set`.
    editors: HashMap<EntityId, (Entity<EditorView>, ProviderId)>,
    server: ServerId,
    /// The version last seen, to ask again when it changes.
    seen: Option<Version>,
    /// The latest answer, for a delta.
    previous: Option<SemanticTokens>,
    /// Tokens shown with their `property` tokens unchecked for keys, as no
    /// editor's grammar had parsed their version yet, and that version.
    /// Shown again once one has. Kept apart from `previous`, which a retry
    /// clears.
    keys_unchecked: Option<(Version, SemanticTokens)>,
    task: Option<Task<()>>,
    /// Whether a slow server has been logged for the buffer since its last
    /// answer.
    slow_logged: bool,
    /// Whether an answer's decorations show.
    shown: bool,
    /// Whether rainbow variables were on when the tokens shown were last
    /// coloured: a change recolours them where they are ([`recoloured`]).
    rainbow: bool,
}

/// Every shown buffer's tokens.
#[derive(Default)]
pub(super) struct Slots {
    slots: HashMap<BufferId, Slot>,
}

impl Slots {
    fn unregister(slot: &Slot, cx: &mut Context<Workbench>) {
        for (editor, id) in slot.editors.values() {
            editor.update(cx, |view, cx| {
                view.model_mut().remove_decoration_provider(*id);
                cx.notify();
            });
        }
    }
}

impl Workbench {
    /// Whether `buffer` shows a language server's semantic tokens: an
    /// answer has landed for it from the server providing them now.
    pub(crate) fn shows_semantic_tokens(&self, buffer: BufferId) -> bool {
        self.lsp.semantic_highlighting_on.get()
            && (self.lsp.semantic_tokens.slots.get(&buffer)).is_some_and(|slot| slot.shown)
    }

    /// Brings each buffer's tokens up to date with its version and server:
    /// run by [`Self::sync_lsp`] after each draw.
    pub(super) fn sync_semantic_tokens(&mut self, cx: &mut Context<Self>) {
        let on = self.lsp.semantic_highlighting_on.get();
        let rainbow = rainbow_variables_enabled(self);
        let manager = self.lsp.manager.clone();
        let mut wanted: HashMap<BufferId, (ServerId, Vec<Entity<EditorView>>)> = HashMap::new();
        if on && let Some(manager) = manager.clone() {
            for editor in self.open_editors(cx) {
                let buffer = editor.read(cx).model().buffer().id();
                // The provider (§5): one server's tokens, whose legend they're
                // in. A change of provider retires the old one's.
                let provider = super::lock(&manager).provider_of(buffer, Feature::SemanticTokens);
                let Some(server) = provider else {
                    continue;
                };
                wanted
                    .entry(buffer)
                    .or_insert((server, Vec::new()))
                    .1
                    .push(editor);
            }
        }
        let gone: Vec<BufferId> = (self.lsp.semantic_tokens.slots.iter())
            .filter(|(buffer, slot)| {
                wanted
                    .get(buffer)
                    .is_none_or(|(server, _)| *server != slot.server)
            })
            .map(|(buffer, _)| *buffer)
            .collect();
        for buffer in gone {
            if let Some(slot) = self.lsp.semantic_tokens.slots.remove(&buffer) {
                Slots::unregister(&slot, cx);
            }
        }
        for (buffer, (server, editors)) in wanted {
            let slot = self
                .lsp
                .semantic_tokens
                .slots
                .entry(buffer)
                .or_insert_with(|| Slot {
                    set: Rc::new(RefCell::new(DecorationSet::new())),
                    editors: HashMap::new(),
                    server,
                    seen: None,
                    previous: None,
                    keys_unchecked: None,
                    task: None,
                    slow_logged: false,
                    shown: false,
                    rainbow,
                });
            let ids: Vec<EntityId> = editors.iter().map(|e| e.entity_id()).collect();
            slot.editors.retain(|id, _| ids.contains(id));
            for editor in &editors {
                if slot.editors.contains_key(&editor.entity_id()) {
                    continue;
                }
                // A split copies its original's providers: drop ours, to
                // register once.
                let copied: Vec<ProviderId> = slot.editors.values().map(|(_, id)| *id).collect();
                let set = slot.set.clone();
                let id = editor.update(cx, |view, _| {
                    for id in copied {
                        view.model_mut().remove_decoration_provider(id);
                    }
                    view.model_mut().add_decoration_provider(set)
                });
                slot.editors
                    .insert(editor.entity_id(), (editor.clone(), id));
            }
            let name = (manager.as_ref())
                .and_then(|manager| provider_name(&super::lock(manager), buffer, slot.server));
            Self::check_keys(slot, name.as_deref(), rainbow, cx);
            if slot.rainbow != rainbow {
                slot.rainbow = rainbow;
                Self::recolour(slot, rainbow, cx);
            }
            let version = editors[0].read(cx).model().snapshot().version();
            if slot.seen == Some(version) {
                continue;
            }
            // The tokens shown follow the edit until the answer for it lands;
            // a name edited meanwhile takes its new name's colour now, as an
            // answer that never comes can't give it.
            if rainbow && slot.shown {
                Self::recolour(slot, true, cx);
            }
            let first = slot.seen.is_none();
            slot.seen = Some(version);
            let delay = if first { Duration::ZERO } else { REST };
            self.ask_semantic_tokens_in(buffer, delay, 0, cx);
        }
    }

    /// Asks again, at once, for every buffer on `server`.
    pub(super) fn refresh_semantic_tokens(&mut self, server: ServerId, cx: &mut Context<Self>) {
        let buffers: Vec<BufferId> = (self.lsp.semantic_tokens.slots.iter())
            .filter(|(_, slot)| slot.server == server)
            .map(|(buffer, _)| *buffer)
            .collect();
        for buffer in buffers {
            self.ask_semantic_tokens_in(buffer, Duration::ZERO, 0, cx);
        }
    }

    /// Has `buffer` ask after `delay`, in place of any request waiting or
    /// in flight; `attempt` counts the asks a not-ready server turned away.
    fn ask_semantic_tokens_in(
        &mut self,
        buffer: BufferId,
        delay: Duration,
        attempt: u32,
        cx: &mut Context<Self>,
    ) {
        let task = cx.spawn(async move |workbench, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let Ok(Some((version, reply))) = workbench.update(cx, |workbench, cx| {
                workbench.send_semantic_tokens(buffer, cx)
            }) else {
                return;
            };
            let answer = reply.await;
            workbench
                .update(cx, |workbench, cx| {
                    workbench.semantic_tokens_landed(buffer, version, attempt, answer, cx)
                })
                .ok();
        });
        if let Some(slot) = self.lsp.semantic_tokens.slots.get_mut(&buffer) {
            slot.task = Some(task);
        }
    }

    #[allow(clippy::type_complexity)]
    fn send_semantic_tokens(
        &mut self,
        buffer: BufferId,
        cx: &mut Context<Self>,
    ) -> Option<(
        Version,
        std::pin::Pin<Box<dyn std::future::Future<Output = Answer> + Send>>,
    )> {
        let manager = self.lsp.manager.clone()?;
        let slot = self.lsp.semantic_tokens.slots.get(&buffer)?;
        let (editor, _) = slot.editors.values().next()?;
        let version = editor.read(cx).model().snapshot().version();
        let reply = super::lock(&manager).semantic_tokens(buffer, version, slot.previous.as_ref());
        Some((version, Box::pin(reply)))
    }

    fn semantic_tokens_landed(
        &mut self,
        buffer: BufferId,
        version: Version,
        attempt: u32,
        answer: Answer,
        cx: &mut Context<Self>,
    ) {
        if !self.lsp.semantic_highlighting_on.get() {
            return;
        }
        let rainbow = rainbow_variables_enabled(self);
        let manager = self.lsp.manager.clone();
        let Some(slot) = self.lsp.semantic_tokens.slots.get_mut(&buffer) else {
            return;
        };
        let tokens = match answer {
            Ok(Some(tokens)) => tokens,
            Ok(None) => return,
            Err(LspError::Retry) => {
                // The server wasn't ready, or reopened the document.
                slot.previous = None;
                // Asked again while the buffer and server are as they were;
                // an edit or another server asks for itself.
                let unchanged = slot.editors.values().next().is_some_and(|(editor, _)| {
                    editor.read(cx).model().snapshot().version() == version
                });
                if !unchanged {
                    return;
                }
                if !std::mem::replace(&mut slot.slow_logged, true) {
                    let server = (self.lsp.manager.as_ref())
                        .and_then(|manager| super::lock(manager).route_of(buffer));
                    log::info!(
                        "semantic tokens: server {server:?} is slow to answer; asking again with backoff"
                    );
                }
                self.ask_semantic_tokens_in(buffer, backoff(attempt + 1), attempt + 1, cx);
                return;
            }
            Err(error) => {
                log::info!("no semantic tokens: {error}");
                return;
            }
        };
        let Some((editor, _)) = slot.editors.values().next().cloned() else {
            return;
        };
        let snapshot = editor.read(cx).model().snapshot().clone();
        // An answer for an older version is dropped.
        if snapshot.version() != version {
            slot.previous = Some(tokens);
            return;
        }
        slot.slow_logged = false;
        let name = (manager.as_ref())
            .and_then(|manager| provider_name(&super::lock(manager), buffer, slot.server));
        let rainbow = rainbow.then(|| snapshot.text());
        let (items, checked) = decorations(
            &tokens,
            &slot.editors,
            version,
            name.as_deref(),
            rainbow,
            cx,
        );
        slot.keys_unchecked = (!checked).then(|| (version, tokens.clone()));
        slot.rainbow = rainbow.is_some();
        slot.previous = Some(tokens);
        slot.set.borrow_mut().apply(&snapshot, version, items);
        slot.shown = true;
        for (editor, _) in slot.editors.values() {
            editor.update(cx, |_, cx| cx.notify());
        }
    }

    /// Rainbow variables turned on or off, or a buffer they're on in edited:
    /// the tokens shown, where they are now, in the colours they now take
    /// ([`recoloured`]), without asking the server, so an answer that never
    /// comes can't leave the old ones, each named by the text it now covers.
    /// Set again only if a colour changed.
    fn recolour(slot: &mut Slot, rainbow: bool, cx: &mut Context<Self>) {
        let Some((editor, _)) = slot.editors.values().next() else {
            return;
        };
        let snapshot = editor.read(cx).model().snapshot().clone();
        let mut shown = Vec::new();
        slot.set
            .borrow()
            .decorations(&snapshot, 0..snapshot.len(), &mut shown);
        if shown.is_empty() {
            return;
        }
        let items = recoloured(shown.clone(), rainbow.then(|| snapshot.text()));
        if items == shown
            || !slot
                .set
                .borrow_mut()
                .apply(&snapshot, snapshot.version(), items)
        {
            return;
        }
        for (editor, _) in slot.editors.values() {
            editor.update(cx, |_, cx| cx.notify());
        }
    }

    /// Shows `slot`'s tokens again if they landed before the grammar had
    /// parsed their version and it now has, so keys leave `property`. An
    /// edit since drops them: the answer for the new version checks keys.
    fn check_keys(slot: &mut Slot, server: Option<&str>, rainbow: bool, cx: &mut Context<Self>) {
        let Some((version, tokens)) = &slot.keys_unchecked else {
            return;
        };
        let version = *version;
        let Some((editor, _)) = slot.editors.values().next() else {
            return;
        };
        let snapshot = editor.read(cx).model().snapshot().clone();
        if snapshot.version() != version {
            slot.keys_unchecked = None;
            return;
        }
        let rainbow = rainbow.then(|| snapshot.text());
        let (items, checked) = decorations(tokens, &slot.editors, version, server, rainbow, cx);
        if !checked {
            return;
        }
        slot.keys_unchecked = None;
        slot.set.borrow_mut().apply(&snapshot, version, items);
        for (editor, _) in slot.editors.values() {
            editor.update(cx, |_, cx| cx.notify());
        }
    }
}

/// The decorations of `tokens`, landed for `version` of the buffer of
/// `editors`, with each variable's and parameter's rainbow colour when
/// `rainbow` holds the text of that version, and whether its `property`
/// tokens could be checked for keys:
/// false while no editor's grammar has parsed `version` (one behind another
/// tab isn't drawn, so it doesn't catch up) or the language loads.
///
/// A server's `property` over a name the grammar paints as a key
/// (a data file's key, `string.special.key`) leaves the key's colour; a
/// value or member access stays `property`.
fn decorations(
    tokens: &SemanticTokens,
    editors: &HashMap<EntityId, (Entity<EditorView>, ProviderId)>,
    version: Version,
    server: Option<&str>,
    rainbow: Option<&fe_text::Text>,
    cx: &App,
) -> (Vec<Decoration>, bool) {
    let views = || editors.values().map(|(editor, _)| editor.read(cx));
    // A file too big to parse whole, or one whose parse failed, has nothing
    // to wait for: it has no keys.
    let syntax = views()
        .filter_map(EditorView::syntax)
        .find(|syntax| syntax.version() == version && !syntax.needs_parse());
    let plain = views().all(|view| view.syntax().is_none() && !view.is_loading_language());
    let ready = syntax.is_some() || plain;
    let mut checked = true;
    let mut items: Vec<Decoration> = Vec::new();
    for token in &tokens.tokens {
        let name = highlight_name_on(server, &token.token_type, &token.modifiers);
        let property = name == Some("property");
        checked &= !property || ready;
        let key =
            property && ready && syntax.is_some_and(|syntax| syntax.is_key(token.range.clone()));
        if let Some(name) = name.filter(|_| !key) {
            items.push(Decoration::new(
                token.range.clone(),
                DecorationKind::Foreground(Arc::from(name)),
                Tint::Muted,
            ));
        }
        items.extend(modifier_marks(token.range.clone(), name, &token.modifiers));
    }
    (recoloured(items, rainbow), checked)
}

/// `shown`, a buffer's token decorations as they lie in `text`'s version,
/// with rainbow colours taken off, and given again when `text` is there:
/// each `variable` and `parameter` token's name colour after its own, so it
/// wins, and its underline in that colour. Constants and properties keep
/// theirs.
fn recoloured(shown: Vec<Decoration>, text: Option<&fe_text::Text>) -> Vec<Decoration> {
    let is_rainbow = |name: &str| name.starts_with("variable.rainbow.");
    // Each token's own colour, by range, which its underline goes back to.
    let own: HashMap<std::ops::Range<usize>, Arc<str>> = (shown.iter())
        .filter_map(|item| match &item.kind {
            DecorationKind::Foreground(name) if !is_rainbow(name) => {
                Some((item.range.clone(), name.clone()))
            }
            _ => None,
        })
        .collect();
    let colour = |range: &std::ops::Range<usize>| {
        let own = own.get(range)?;
        matches!(&**own, "variable" | "variable.parameter")
            .then_some(text?)
            .and_then(|text| rainbow_name(text, range.clone()))
    };
    let mut items = Vec::with_capacity(shown.len());
    for mut item in shown {
        match &item.kind {
            DecorationKind::Foreground(name) if is_rainbow(name) => continue,
            DecorationKind::Foreground(_) => {
                let rainbow = colour(&item.range);
                let range = item.range.clone();
                items.push(item);
                if let Some(rainbow) = rainbow {
                    items.push(Decoration::new(
                        range,
                        DecorationKind::Foreground(Arc::from(rainbow)),
                        Tint::Muted,
                    ));
                }
                continue;
            }
            DecorationKind::SyntaxUnderline(name)
                if is_rainbow(name) || own.contains_key(&item.range) =>
            {
                let name = match colour(&item.range) {
                    Some(rainbow) => Arc::from(rainbow),
                    None => own
                        .get(&item.range)
                        .cloned()
                        .unwrap_or_else(|| name.clone()),
                };
                item.kind = DecorationKind::SyntaxUnderline(name);
            }
            _ => {}
        }
        items.push(item);
    }
    items
}

/// The rainbow colour of the variable or parameter at `range` of `text`,
/// named by the text there; none for a range that isn't text's.
fn rainbow_name(text: &fe_text::Text, range: std::ops::Range<usize>) -> Option<&'static str> {
    let fits = !range.is_empty()
        && range.end <= text.len()
        && text.is_char_boundary(range.start)
        && text.is_char_boundary(range.end);
    fits.then(|| rainbow_variable_in(text.chunks_in_range(range)))
}

/// The marks a token's `modifiers` add over its range, `name` being its
/// highlight: as VS Code does, an underline under what rust-analyzer marks
/// `mutable`, in the token's own colour (none maps to the foreground), and a
/// line through what a server marks `deprecated`, in the colour the text is
/// drawn in.
///
/// A token that holds a value (a variable, a parameter or a property) and is
/// marked `modification` is underlined the same way, so kotlin-lsp's `var`
/// is drawn like a Rust `mut`: it marks every one, not only its write sites.
/// A server that sends `modification` at write sites alone will underline
/// those sites, which is accepted.
pub(super) fn modifier_marks<M: AsRef<str>>(
    range: std::ops::Range<usize>,
    name: Option<&str>,
    modifiers: &[M],
) -> Vec<Decoration> {
    let has = |name: &str| modifiers.iter().any(|m| m.as_ref() == name);
    let holds_value = matches!(name, Some("variable" | "variable.parameter" | "property"));
    let mut marks = Vec::new();
    if has("mutable") || (holds_value && has("modification")) {
        let kind = DecorationKind::SyntaxUnderline(Arc::from(name.unwrap_or("")));
        marks.push(Decoration::new(range.clone(), kind, Tint::Muted));
    }
    if has("deprecated") {
        marks.push(Decoration::new(
            range,
            DecorationKind::Strikethrough,
            Tint::Muted,
        ));
    }
    marks
}

#[cfg(test)]
#[path = "lsp_semantic_tokens_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "lsp_semantic_tokens_inactive_tests.rs"]
mod inactive_tests;

#[cfg(test)]
#[path = "lsp_semantic_tokens_xml_doc_tests.rs"]
mod xml_doc_tests;
