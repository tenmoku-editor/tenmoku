//! Emmet: Expand Abbreviation. The abbreviation before the caret
//! (`ul>li.item*3`, `m10`) expanded by `fe_emmet` and inserted through the
//! editor's snippet engine, its tabstops walked with Tab. Whether it's HTML,
//! JSX or CSS, or nothing, is read from where the caret is ([`syntax_at`]):
//! CSS inside a `<style>`, HTML inside JSX's children, and nothing inside a
//! template island, a string or a comment. `[emmet]` turns it off or
//! chooses the languages, each window by its own settings.
//!
//! Wrapping text in an abbreviation is [`crate::emmet_wrap`].
//!
//! The completion menu offers it too ([`completions`], with
//! `emmet.completions` on).
//!
//! Tab expands it too (`emmet.expand_or_tab`, with `emmet.tab` on): the
//! keymap binds it where an editor has the `emmet` key context flag, which
//! [`sync`] keeps on the editors whose language is in `emmet.languages`.

use std::{collections::HashMap, ops::Range, rc::Rc};

use fe_buffer::{BufferId, Version};
use fe_command::Invocation;
use fe_config::settings::EmmetSettings;
use fe_editor::{
    completion::{CompletionItem, CompletionList},
    snippet::Snippet,
    word_completion::is_word_char,
};
use fe_emmet::{Options, SelfClosing, Syntax};
use fe_gpui::{EditorView, commands::RunCommand};
use fe_syntax::InjectedNode;
use fe_text::Text;
use gpui::{App, Context, Entity, EntityId, Global, Subscription, WeakEntity, Window};
use kiln_l10n::tr;

use crate::{
    Workbench,
    extension_snippets::{SNIPPET_GROUP, documented, editor_asked_in},
    pane::{Pane, Tab},
    spell_ranges::{is_comment_kind, is_string_kind},
    workbench::toast::{self, Toast},
};

/// The key context flag of an editor whose Tab may expand an abbreviation.
const FLAG: &str = "emmet";

/// What's kept for the app: each window's `[emmet]`, and the editors
/// flagged by it.
#[derive(Default)]
struct Emmet {
    /// By workbench, as [`settings_given`] was told them.
    windows: HashMap<EntityId, EmmetSettings>,
    editors: HashMap<EntityId, Watched>,
}

impl Global for Emmet {}

/// An editor whose flag follows its language and its window's settings.
struct Watched {
    editor: WeakEntity<EditorView>,
    pane: EntityId,
    workbench: Option<EntityId>,
    _subscriptions: [Subscription; 2],
}

/// Before `pane` draws: has the flag of each of its editors followed. Cheap
/// when they all are.
pub(crate) fn sync(pane: &Pane, cx: &mut Context<Pane>) {
    let id = cx.entity_id();
    let kept = cx.try_global::<Emmet>();
    let new: Vec<Entity<EditorView>> = (pane.tabs().iter())
        .filter_map(Tab::editor)
        .filter(|editor| {
            kept.and_then(|kept| kept.editors.get(&editor.entity_id()))
                .is_none_or(|watched| watched.pane != id || watched.workbench.is_none())
        })
        .cloned()
        .collect();
    if !new.is_empty() {
        cx.defer(move |cx| follow(id, new, cx));
    }
}

/// Follows `editors`, those of the pane `pane`.
fn follow(pane: EntityId, editors: Vec<Entity<EditorView>>, cx: &mut App) {
    let workbench = (cx.windows().into_iter())
        .filter_map(|window| window.downcast::<Workbench>())
        .filter_map(|window| window.entity(cx).ok())
        .find(|workbench| {
            (workbench.read(cx).panes(cx).iter()).any(|shown| shown.entity_id() == pane)
        })
        .map(|workbench| workbench.entity_id());
    for editor in editors {
        let id = editor.entity_id();
        match cx.default_global::<Emmet>().editors.get_mut(&id) {
            Some(watched) => {
                watched.pane = pane;
                watched.workbench = workbench;
            }
            None => {
                // Its language is told by a notify: detected, chosen, or
                // that of the name it was saved under.
                let observed = cx.observe(&editor, |editor, cx| flag(&editor, cx));
                let released = cx.observe_release(&editor, move |_, cx| {
                    cx.default_global::<Emmet>().editors.remove(&id);
                });
                let watched = Watched {
                    editor: editor.downgrade(),
                    pane,
                    workbench,
                    _subscriptions: [observed, released],
                };
                cx.default_global::<Emmet>().editors.insert(id, watched);
            }
        }
        flag(&editor, cx);
    }
}

/// Sets or clears `editor`'s flag.
fn flag(editor: &Entity<EditorView>, cx: &mut App) {
    let workbench = (cx.try_global::<Emmet>())
        .and_then(|kept| kept.editors.get(&editor.entity_id())?.workbench);
    let settings = settings_of(workbench, cx);
    let on = settings.enabled
        && settings.tab
        && (editor.read(cx).syntax()).is_some_and(|syntax| {
            let language = syntax.language().name();
            settings.languages.iter().any(|name| name == language)
        });
    editor.update(cx, |view, cx| view.set_key_context_flag(FLAG, on, cx));
}

/// The `[emmet]` of `workbench`'s window: the app's until it's given its
/// root's.
pub(crate) fn settings_of(workbench: Option<EntityId>, cx: &App) -> EmmetSettings {
    let given = workbench.and_then(|id| cx.try_global::<Emmet>()?.windows.get(&id));
    given.cloned().unwrap_or_else(|| {
        (cx.try_global::<kiln::GlobalSettings<fe_config::Settings>>())
            .map(|global| global.settings().emmet.clone())
            .unwrap_or_default()
    })
}

/// The window's settings, as given it or reloaded: its editors' flags follow.
pub(crate) fn settings_given(settings: &EmmetSettings, cx: &mut Context<Workbench>) {
    let id = cx.entity_id();
    let kept = cx.default_global::<Emmet>();
    if kept.windows.get(&id) == Some(settings) {
        return;
    }
    if kept.windows.insert(id, settings.clone()).is_none() {
        cx.on_release(move |_, cx| {
            cx.default_global::<Emmet>().windows.remove(&id);
        })
        .detach();
    }
    let editors: Vec<Entity<EditorView>> = (cx.global::<Emmet>().editors.values())
        .filter(|watched| watched.workbench == Some(id))
        .filter_map(|watched| watched.editor.upgrade())
        .collect();
    for editor in editors {
        flag(&editor, cx);
    }
}

/// A node on the way up from the caret: its kind and bytes.
struct Up {
    kind: String,
    range: Range<usize>,
}

/// What Emmet expands at the caret `offset` in `view`'s buffer, read from
/// its tree: `None` where it expands nothing. Off, the buffer's language not
/// in `settings.languages`, or a tree that isn't the buffer's latest:
/// `None`; otherwise as [`context_at`] says.
pub(crate) fn syntax_at(
    view: &EditorView,
    offset: usize,
    settings: &EmmetSettings,
) -> Option<Syntax> {
    if !settings.enabled {
        return None;
    }
    let syntax = view.syntax()?;
    let language = syntax.language().name();
    if !settings.languages.iter().any(|name| name == language) {
        return None;
    }
    if syntax.version() != view.model().snapshot().version() {
        return None;
    }
    context_at(syntax, view.model().text(), offset)
}

/// What Emmet writes around the bytes `range` of `view`'s text: [`syntax_at`]
/// before it, at its end, after it, and then inside it, at the first text
/// that follows a tag's `>` (a selection of whole elements has a tag at
/// each end, and the byte before or after may be one too). The first
/// answer wins.
pub(crate) fn syntax_around(
    view: &EditorView,
    range: Range<usize>,
    settings: &EmmetSettings,
) -> Option<Syntax> {
    let text = view.model().text();
    let len = text.len();
    let mut offsets = vec![range.start, range.end];
    if range.end < len {
        offsets.push(range.end + 1);
    }
    let bytes = text.slice_to_string(range.clone()).into_bytes();
    let inside = (1..bytes.len()).find(|&at| bytes[at - 1] == b'>' && bytes[at] != b'<');
    offsets.extend(inside.map(|at| range.start + at + 1));
    offsets
        .into_iter()
        .find_map(|offset| syntax_at(view, offset, settings))
}

/// How many times [`context_at`] asks for the caret's row's highlights: a
/// query cut short gets more time each time, up to its cap.
const HIGHLIGHT_ASKS: usize = 4;

/// What Emmet expands at the caret `offset` in `text`, which `syntax` has
/// been told of, whatever the settings. The node read is the one before the
/// caret (the abbreviation's last byte), or at it at the text's start.
///
/// - A tree not reparsed since the last edit, or highlighting of the
///   caret's row that doesn't finish (an injected grammar not compiled yet,
///   a query out of time): `None`. Highlighting it is what parses the
///   injected layers there at this version.
/// - In a string or a comment, of the buffer's language or of any layer
///   there (an `html` tagged template's text is a JavaScript string):
///   `None`.
/// - The innermost injected layer at the caret decides: CSS, SCSS and Less
///   are [`Syntax::Css`], HTML [`Syntax::Html`], JavaScript and TSX
///   [`Syntax::Jsx`] in a JSX element's children, and anything else `None`.
/// - With no layer there, a template language's island (Vue's `{{ }}`,
///   ERB's `<% %>`) is `None`, as is the caret while islands are still
///   being looked for, or where the language's HTML isn't ([`host_text`]);
///   otherwise the buffer's own language decides as a layer's does, any
///   language not named above being HTML.
/// - PHP's HTML, which its tree leaves unparsed, is read as HTML
///   ([`in_php_html`]).
/// - In HTML, inside a tag: `None`.
/// - CSS only where a declaration starts, inside a rule's block: not in a
///   selector or a declaration's value.
pub(crate) fn context_at(syntax: &fe_syntax::Syntax, text: &Text, offset: usize) -> Option<Syntax> {
    if syntax.needs_parse() {
        return None;
    }
    let probe = offset.saturating_sub(1);
    if probe >= text.len() {
        return None;
    }
    let row = text.offset_to_point(probe).row;
    let rows = text.row_start(row)..text.row_start(row) + text.row_len(row) as usize;
    if !(0..HIGHLIGHT_ASKS).any(|_| syntax.checked_highlights(rows.clone()).complete) {
        return None;
    }
    let nodes = syntax.injected_nodes(probe..probe + 1);
    let host = host_nodes(syntax, probe)?;
    let kinds = (host.iter().map(|node| node.kind.as_str()))
        .chain(nodes.iter().map(|node| node.kind.as_str()));
    if kinds
        .into_iter()
        .any(|kind| is_string_kind(kind) || is_comment_kind(kind))
    {
        return None;
    }
    let (language, up, layer) = match innermost_layer(&nodes) {
        Some((language, up)) => (language, up, true),
        None => {
            let islands = syntax.checked_embedded_regions(probe..probe + 1);
            if !islands.complete || !islands.regions.is_empty() {
                return None;
            }
            (syntax.language().name(), host, false)
        }
    };
    match language {
        "css" | "scss" | "less" => {
            css_at_declaration_start(&up, |range| text.slice_to_string(range), offset)
                .then_some(Syntax::Css)
        }
        "javascript" | "tsx" => in_jsx_children(&up).then_some(Syntax::Jsx),
        // A layer of a language Emmet doesn't write, as a <script>'s
        // TypeScript or ERB's Ruby.
        _ if layer && language != "html" => None,
        _ if !layer && !host_text(language, &up) => None,
        "php" if !layer => in_php_html(syntax, text, offset),
        // HTML, a template language's text, or a language the user added.
        _ => outside_tags(&up).then_some(Syntax::Html),
    }
}

/// Whether the host nodes `up` of a buffer in `language`, with no injected
/// layer there, are its HTML rather than its code. A template language
/// whose HTML is an injected `html` layer has none here, so this is its
/// code. One whose HTML is its own nodes, those its injections query
/// captures as `@template.text`, has its code wherever they aren't, even
/// where no island was found, as in a file of code alone, which has none.
/// Any other language's text is its HTML.
fn host_text(language: &str, up: &[Up]) -> bool {
    let text_kinds: &[&str] = match language {
        "erb" | "ejs" | "twig" | "handlebars" | "jinja" | "razor" | "gohtml" => return false,
        "php" => &["text"],
        "blade" => &[
            "element",
            "script_element",
            "style_element",
            "text",
            "doctype",
            "entity",
        ],
        _ => return true,
    };
    up.iter()
        .any(|node| text_kinds.contains(&node.kind.as_str()))
}

/// The largest PHP file whose HTML is read: it's parsed at each expansion.
const MAX_PHP: usize = 1024 * 1024;

/// [`context_at`] in the HTML of a PHP file: its `text` nodes parsed as
/// HTML, the rest blanked, so comments, `<script>`s and `<style>`s are what
/// they are in an HTML file.
fn in_php_html(syntax: &fe_syntax::Syntax, text: &Text, offset: usize) -> Option<Syntax> {
    if text.len() > MAX_PHP {
        return None;
    }
    let source = text.slice_to_string(0..text.len());
    let mut html: String = (source.chars())
        .map(|c| match c {
            '\n' => "\n".to_owned(),
            c => " ".repeat(c.len_utf8()),
        })
        .collect();
    let mut cursor = syntax.tree()?.walk();
    'tree: loop {
        let node = cursor.node();
        if node.kind() == "text" {
            html.replace_range(node.byte_range(), &source[node.byte_range()]);
        }
        if cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                break 'tree;
            }
        }
    }
    let buffer = fe_buffer::Buffer::new(&html);
    let language = fe_syntax::language_by_name("html")?;
    let mut parsed = fe_syntax::Syntax::new(language, buffer.current());
    parsed.finish(parsed.parse_job().run());
    let context = context_at(&parsed, buffer.text(), offset);
    // A `<style>`'s CSS not compiled yet: compiled now, and read again.
    let missing = parsed.take_missing_languages();
    if missing.is_empty() {
        return context;
    }
    for name in missing {
        fe_syntax::language_by_name(name);
    }
    context_at(&parsed, buffer.text(), offset)
}

/// The language and the nodes, innermost first, of the innermost injected
/// layer among `nodes` (as [`fe_syntax::Syntax::injected_nodes`] lists them
/// at one byte): the one whose tree's root spans the least.
fn innermost_layer(nodes: &[InjectedNode]) -> Option<(&'static str, Vec<Up>)> {
    // Each layer's nodes start at its root, the one with no parent, and go
    // down to the deepest, each the parent of the next.
    let mut layers: Vec<Range<usize>> = Vec::new();
    for (ix, node) in nodes.iter().enumerate() {
        if node.parent.is_none() {
            layers.push(ix..ix + 1);
        } else if let Some(layer) = layers.last_mut() {
            layer.end = ix + 1;
        }
    }
    let layer = (layers.into_iter()).min_by_key(|layer| nodes[layer.start].range.len())?;
    let language = nodes[layer.start].language;
    let mut up = Vec::new();
    let mut at = Some(layer.end - 1);
    while let Some(ix) = at {
        let node = &nodes[ix];
        up.push(Up {
            kind: node.kind.clone(),
            range: node.range.clone(),
        });
        at = node.parent;
    }
    Some((language, up))
}

/// The host tree's nodes with a byte at `probe`, innermost first.
fn host_nodes(syntax: &fe_syntax::Syntax, probe: usize) -> Option<Vec<Up>> {
    let tree = syntax.tree()?;
    let mut up = Vec::new();
    let mut at = tree.root_node().descendant_for_byte_range(probe, probe + 1);
    while let Some(node) = at {
        up.push(Up {
            kind: node.kind().to_owned(),
            range: node.byte_range(),
        });
        at = node.parent();
    }
    Some(up)
}

/// Whether the caret, at `offset` among the CSS nodes `up`, is where a
/// declaration starts inside a rule's block (tree-sitter-css's `block`):
/// not in its `selectors`, nor in a `declaration`, unless the declaration
/// is all before the caret, but for its `;`, with no space in it, and names
/// no property in full: an abbreviation that parses as one, as `d:f` does,
/// not `margin:10|px;`'s or `margin:10px|;`'s value. `text` reads the
/// buffer's bytes.
fn css_at_declaration_start(
    up: &[Up],
    text: impl Fn(Range<usize>) -> String,
    offset: usize,
) -> bool {
    for node in up {
        match node.kind.as_str() {
            "block" => return true,
            "selectors" => return false,
            "declaration" => {
                let before = text(node.range.start..offset);
                let after = text(offset..node.range.end.max(offset));
                if before.contains(char::is_whitespace)
                    || !matches!(after.trim(), "" | ";")
                    || (before.split_once(':')).is_some_and(|(name, _)| is_property(name))
                {
                    return false;
                }
            }
            _ => {}
        }
    }
    false
}

/// The CSS properties of one word. Emmet can't be asked: it takes `top` for
/// `transition-property`, and `margin` for `margin-inline`.
const WORD_PROPERTIES: &[&str] = &[
    "all",
    "animation",
    "appearance",
    "background",
    "border",
    "bottom",
    "clear",
    "clip",
    "color",
    "columns",
    "contain",
    "container",
    "content",
    "cursor",
    "direction",
    "display",
    "fill",
    "filter",
    "flex",
    "float",
    "font",
    "gap",
    "grid",
    "height",
    "hyphens",
    "inset",
    "isolation",
    "left",
    "margin",
    "mask",
    "offset",
    "opacity",
    "order",
    "orphans",
    "outline",
    "overflow",
    "padding",
    "perspective",
    "position",
    "quotes",
    "resize",
    "right",
    "rotate",
    "scale",
    "src",
    "stroke",
    "top",
    "transform",
    "transition",
    "translate",
    "visibility",
    "widows",
    "width",
    "zoom",
];

/// Whether `name` is a CSS property written in full rather than an
/// abbreviation: no abbreviation has a `-` before its `:`.
fn is_property(name: &str) -> bool {
    name.contains('-') || WORD_PROPERTIES.contains(&name.to_ascii_lowercase().as_str())
}

/// Whether the JavaScript or TSX nodes `up` are in a JSX element's or
/// fragment's children: its text or between its children, not its tags nor
/// a `{ }` expression in it.
fn in_jsx_children(up: &[Up]) -> bool {
    for node in up {
        match node.kind.as_str() {
            "jsx_element" | "jsx_fragment" => return true,
            "jsx_expression"
            | "jsx_opening_element"
            | "jsx_closing_element"
            | "jsx_self_closing_element"
            | "jsx_attribute" => return false,
            _ => {}
        }
    }
    false
}

/// Whether the HTML nodes `up` are outside a tag: in text, not between
/// `<` and `>`.
fn outside_tags(up: &[Up]) -> bool {
    !up.iter().any(|node| {
        matches!(
            node.kind.as_str(),
            "start_tag" | "end_tag" | "self_closing_tag" | "erroneous_end_tag"
        )
    })
}

/// `emmet.expand_abbreviation` in `editor`: the abbreviation before its one
/// caret replaced by its expansion, in one undo step, the first tabstop
/// selected. A bare word only if Emmet knows it (`div`, `lorem`, `m10`, not
/// `hello`). Says so with nothing to expand: more than one caret, a
/// selection, no abbreviation or nowhere Emmet works ([`syntax_at`]); or the
/// editor read-only.
pub(crate) fn expand(editor: &Entity<EditorView>, settings: &EmmetSettings, cx: &mut App) {
    if editor.read(cx).is_read_only() {
        toast::show(cx, Toast::info(tr!("workbench-editor-emmet-read-only")));
    } else if !try_expand(editor, settings, cx) {
        toast::show(cx, Toast::info(tr!("workbench-editor-emmet-nothing")));
    }
}

/// `emmet.expand_or_tab` in `editor`: [`expand`], saying nothing, and where
/// that has nothing to expand, or in a snippet whose stops Tab walks,
/// `editor.tab`, run as `invocation` was.
pub(crate) fn expand_or_tab(
    editor: &Entity<EditorView>,
    settings: &EmmetSettings,
    invocation: Option<Invocation>,
    window: &mut Window,
    cx: &mut App,
) {
    let view = editor.read(cx);
    let free = !view.is_read_only() && !view.model().in_snippet();
    if free && try_expand(editor, settings, cx) {
        return;
    }
    let Ok(mut tab) = Invocation::of("editor.tab") else {
        return;
    };
    if let Some(invocation) = invocation {
        tab.actor = invocation.actor;
        tab.source = invocation.source;
        tab.context = invocation.context;
    }
    window.dispatch_action(Box::new(RunCommand(tab)), cx);
}

/// Expands the abbreviation before `editor`'s one caret; `false` with none.
fn try_expand(editor: &Entity<EditorView>, settings: &EmmetSettings, cx: &mut App) -> bool {
    let Some((range, snippet)) = expansion_at_caret(editor.read(cx), settings) else {
        return false;
    };
    editor.update(cx, |view, cx| view.insert_snippet(range, &snippet, cx))
}

/// The abbreviation before `view`'s one caret, and what it expands to.
fn expansion_at_caret(
    view: &EditorView,
    settings: &EmmetSettings,
) -> Option<(Range<usize>, Snippet)> {
    let model = view.model();
    let selections = model.selections();
    let [selection] = &selections[..] else {
        return None;
    };
    if !selection.range.is_empty() {
        return None;
    }
    let caret = selection.head();
    let syntax = syntax_at(view, caret, settings)?;
    let (range, _, snippet) = expansion_before(view, caret, syntax)?;
    Some((range, Snippet::parse(&snippet)))
}

/// The abbreviation ending at byte `offset` of `view`'s text, where Emmet
/// reads `syntax`: its range, itself, and its expansion in the snippet
/// grammar. A bare word only if Emmet knows it.
fn expansion_before(
    view: &EditorView,
    offset: usize,
    syntax: Syntax,
) -> Option<(Range<usize>, String, String)> {
    let text = view.model().text();
    let row_start = text.row_start(text.offset_to_point(offset).row);
    let before = text.slice_to_string(row_start..offset);
    let found = fe_emmet::extract(&before, syntax)?;
    let bare = (found.abbreviation.chars())
        .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | ':' | '!'));
    if bare && !fe_emmet::is_known(&found.abbreviation, syntax) {
        return None;
    }
    let options = Options {
        syntax,
        self_closing: SelfClosing::Html,
    };
    let expansion = fe_emmet::expand(&found.abbreviation, &options).ok()?;
    let range = row_start + found.start..offset;
    Some((range, found.abbreviation, expansion.snippet))
}

/// The most of an expansion a completion item shows as its documentation.
const MAX_DOCUMENTATION: usize = 4 * 1024;

/// The completion at byte `offset` of `buffer` at its `version`: the
/// abbreviation before it expanded, one item, where Emmet applies in one of
/// `workbench`'s editors ([`syntax_at`], by the window's `[emmet]`) and
/// `emmet.completions` is on. Incomplete wherever it applies, with an item or
/// none, so that typing on asks again (`di` to `div`, `li` to `li*3`), and
/// with a tree not yet reparsed, which may apply.
pub(crate) fn completions(
    cx: &mut App,
    workbench: &WeakEntity<Workbench>,
    buffer: BufferId,
    version: Version,
    offset: usize,
) -> CompletionList {
    let mut list = CompletionList::default();
    let Some(editor) = editor_asked_in(cx, workbench, buffer, version, offset) else {
        return list;
    };
    let settings = settings_of(Some(workbench.entity_id()), cx);
    if !settings.completions {
        return list;
    }
    let view = editor.read(cx);
    let Some(syntax) = syntax_at(view, offset, &settings) else {
        list.is_incomplete = settings.enabled
            && view.syntax().is_some_and(|syntax| {
                let language = syntax.language().name();
                syntax.version() != view.model().snapshot().version()
                    && settings.languages.iter().any(|name| name == language)
            });
        return list;
    };
    list.is_incomplete = true;
    let Some((range, abbreviation, snippet)) = expansion_before(view, offset, syntax) else {
        return list;
    };
    list.items
        .push(completion_item(syntax, range, abbreviation, snippet));
    list
}

/// What marks Emmet's item, as its `data`.
struct Offered;

/// The chars of an abbreviation that are part of no word: each ends a menu's
/// session.
const OPERATORS: &str = ">+*.#{}[]()^:!-@$%=";

/// Whether `text`, typed with a menu on `items`, asks again
/// ([`fe_gpui::CompletionProvider::asks_again`]): the abbreviation Emmet's
/// item is for goes on.
pub(crate) fn asks_again(items: &[CompletionItem], text: &str) -> bool {
    let mut chars = text.chars();
    let operator = chars.next().is_some_and(|c| OPERATORS.contains(c)) && chars.next().is_none();
    operator
        && items
            .iter()
            .any(|item| item.data.as_ref().is_some_and(|data| data.is::<Offered>()))
}

/// The group of an item that goes first, which [`merge`] makes its own.
const FIRST_GROUP: u8 = 0;

/// Adds `emmet`'s [`completions`] to `list`, the other sources'. The menu
/// ranks by group before how well an item matches, and a server's items are
/// in the first one, so with an item to go first every other drops a group.
pub(crate) fn merge(list: &mut CompletionList, emmet: CompletionList) {
    if emmet.items.iter().any(|item| item.group == FIRST_GROUP) {
        for item in &mut list.items {
            item.group = item.group.saturating_add(1);
        }
    }
    list.items.extend(emmet.items);
    list.is_incomplete |= emmet.is_incomplete;
}

/// The item replacing `range`, `abbreviation`, with `snippet`. One with an
/// operator, or a CSS value, goes first; a bare word after a server's items,
/// with the snippets.
fn completion_item(
    syntax: Syntax,
    range: Range<usize>,
    abbreviation: String,
    snippet: String,
) -> CompletionItem {
    let operator = abbreviation.contains(['>', '+', '*', '.', '#', '{', '[', '^', '('])
        || syntax == Syntax::Css && abbreviation.contains(|c: char| c == ':' || c.is_ascii_digit());
    let word_len: usize = (abbreviation.chars().rev())
        .take_while(|&c| is_word_char(c))
        .map(char::len_utf8)
        .sum();
    let word = &abbreviation[abbreviation.len() - word_len..];
    let language = match syntax {
        Syntax::Html => "html",
        Syntax::Jsx => "tsx",
        Syntax::Css => "css",
    };
    let parsed = Snippet::parse(&snippet);
    let expanded = parsed.text();
    let shown = &expanded[..expanded.floor_char_boundary(MAX_DOCUMENTATION)];
    CompletionItem {
        filter_text: Some(word.to_owned()),
        label: abbreviation,
        kind: Some("snippet".to_owned()),
        detail: Some(tr!("workbench-editor-emmet-completion").into()),
        documentation: documented(shown, Some(language)),
        group: if operator { FIRST_GROUP } else { SNIPPET_GROUP },
        edit: (range, snippet),
        snippet: true,
        data: Some(Rc::new(Offered)),
        ..CompletionItem::default()
    }
}
