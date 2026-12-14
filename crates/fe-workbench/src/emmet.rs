//! Emmet: Expand Abbreviation. The abbreviation before the caret
//! (`ul>li.item*3`, `m10`) expanded by `fe_emmet` and inserted through the
//! editor's snippet engine, its tabstops walked with Tab. Whether it's HTML,
//! JSX or CSS, or nothing, is read from where the caret is ([`syntax_at`]):
//! CSS inside a `<style>`, HTML inside JSX's children, and nothing inside a
//! template island, a string or a comment. `[emmet]` turns it off or
//! chooses the languages.

use std::ops::Range;

use fe_config::settings::EmmetSettings;
use fe_editor::snippet::Snippet;
use fe_emmet::{Options, SelfClosing, Syntax};
use fe_gpui::EditorView;
use fe_syntax::InjectedNode;
use fe_text::Text;
use gpui::{App, Entity};
use kiln_l10n::tr;

use crate::{
    spell_ranges::{is_comment_kind, is_string_kind},
    workbench::toast::{self, Toast},
};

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
/// is all before the caret, but for its `;`, with no space in it: an
/// abbreviation that parses as one, as `d:f` does, not `margin:10|px;`'s
/// value. `text` reads the buffer's bytes.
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
                if before.contains(char::is_whitespace) || !matches!(after.trim(), "" | ";") {
                    return false;
                }
            }
            _ => {}
        }
    }
    false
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
/// `hello`). `false`, saying so, with nothing to expand: more than one
/// caret, a selection, no abbreviation or nowhere Emmet works
/// ([`syntax_at`]); or the editor read-only.
pub(crate) fn expand(editor: &Entity<EditorView>, cx: &mut App) -> bool {
    if editor.read(cx).is_read_only() {
        toast::show(cx, Toast::info(tr!("workbench-editor-emmet-read-only")));
        return false;
    }
    let settings = (cx.try_global::<kiln::GlobalSettings<fe_config::Settings>>())
        .map(|global| global.settings().emmet.clone())
        .unwrap_or_default();
    let Some((range, snippet)) = expansion_at_caret(editor.read(cx), &settings) else {
        toast::show(cx, Toast::info(tr!("workbench-editor-emmet-nothing")));
        return false;
    };
    editor.update(cx, |view, cx| {
        view.model_mut().insert_snippet(range, &snippet);
        cx.notify();
    });
    true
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
    let text = model.text();
    let row_start = text.row_start(text.offset_to_point(caret).row);
    let before = text.slice_to_string(row_start..caret);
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
    let snippet = Snippet::parse(&expansion.snippet);
    Some((row_start + found.start..caret, snippet))
}
