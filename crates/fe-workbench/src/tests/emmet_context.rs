//! Where Emmet expands, and as what ([`syntax_at`]): HTML in an HTML file's
//! text, CSS in a `<style>` and a stylesheet rule's body, JSX in a TSX
//! element's children; nothing in a selector, in code outside JSX, in a
//! template island, a string or a comment, nor with Emmet off or its
//! language left out of `emmet.languages`.
//!
//! Each `|` in a text is a caret, read with the `|`s taken out. The Vue and
//! ERB tests are ignored: their grammars are WebAssembly, which only
//! `scripts/build-grammar-wasm.sh vue erb` builds. Then
//! `cargo nextest run -p fe-workbench --run-ignored all emmet_context`.

use fe_config::settings::EmmetSettings;
use fe_emmet::Syntax;
use gpui::TestAppContext;

use super::embedded_shading::{islands2::load, open, workbench, write};
use crate::emmet::{context_at, syntax_at};
use fe_buffer::Buffer;

const CSS: Option<Syntax> = Some(Syntax::Css);
const HTML: Option<Syntax> = Some(Syntax::Html);
const JSX: Option<Syntax> = Some(Syntax::Jsx);

/// `marked` with its `|`s taken out, and their offsets there.
fn carets(marked: &str) -> (String, Vec<usize>) {
    let mut text = String::new();
    let mut at = Vec::new();
    for piece in marked.split_inclusive('|') {
        match piece.strip_suffix('|') {
            Some(piece) => {
                text.push_str(piece);
                at.push(text.len());
            }
            None => text.push_str(piece),
        }
    }
    (text, at)
}

/// What [`syntax_at`] answers at each caret of `marked`, opened as a file
/// `name` in a workbench, with `settings`.
fn at_carets(
    cx: &mut TestAppContext,
    name: &str,
    marked: &str,
    settings: &EmmetSettings,
) -> Vec<Option<Syntax>> {
    let (text, carets) = carets(marked);
    let dir = tempfile::tempdir().unwrap();
    let (workbench, cx) = workbench(cx, false);
    let editor = open(&workbench, &write(&dir, name, &text), cx);
    editor.read_with(cx, |view, _| {
        assert!(view.syntax().is_some(), "{name} is parsed");
        (carets.iter())
            .map(|&caret| syntax_at(view, caret, settings))
            .collect()
    })
}

#[gpui::test]
fn html_text_style_comment_and_script(cx: &mut TestAppContext) {
    let marked = "<div>\n  ul>li|\n</div>\n\
                  <style>\n  a {\n    m10|\n  }\n</style>\n\
                  <!-- ul>li| -->\n\
                  <p class=\"a|\">x</p>\n\
                  <script>\n  const s = \"ul|\";\n  let a = b|;\n</script>\n";
    assert_eq!(
        at_carets(cx, "a.html", marked, &EmmetSettings::default()),
        [HTML, CSS, None, None, None, None],
        "text, <style>, comment, in a tag, a JS string, JS code"
    );
}

#[gpui::test]
fn css_rule_body_not_selector_or_value(cx: &mut TestAppContext) {
    // tree-sitter-css: a rule's `block`, its `selectors`, a `declaration`.
    let marked = "a {\n  m10|\n}\n\
                  div.item| {\n  color: red;\n  p5|\n}\n\
                  b { color: re|; }\n\
                  c { d:f| }\n\
                  m10|\n\
                  /* m10| */\n\
                  e { margin:10|px; }\n\
                  g { d:f|; }\n";
    assert_eq!(
        at_carets(cx, "a.css", marked, &EmmetSettings::default()),
        [CSS, None, CSS, None, CSS, None, None, None, CSS],
        "a block, a selector, after a declaration, a value, \
         an abbreviation parsed as a declaration, outside a rule, a comment, \
         a compact declaration's value, an abbreviation before its `;`"
    );
}

#[gpui::test]
fn tsx_children_not_code(cx: &mut TestAppContext) {
    let marked = "const a = <div>label[for=a]|</div>;\n\
                  const b = <>\n  <p>x</p>\n  ul>li|\n</>;\n\
                  const c = ul|;\n\
                  const d = <div className=\"x|\">y</div>;\n\
                  const e = <div>{ul|}</div>;\n\
                  const f = \"ul|\";\n";
    assert_eq!(
        at_carets(cx, "a.tsx", marked, &EmmetSettings::default()),
        [JSX, JSX, None, None, None, None],
        "an element's text, a fragment's, code, an attribute, an expression, a string"
    );
}

#[gpui::test]
fn tagged_templates_are_strings(cx: &mut TestAppContext) {
    // JavaScript injects HTML and CSS into `html` and `css` tagged
    // templates, layers inside a JavaScript string.
    let marked = "const t = html`ul>li|`;\nconst u = css`a { m10| }`;\n";
    assert_eq!(
        at_carets(cx, "a.js", marked, &EmmetSettings::default()),
        [None, None]
    );
    // Nested: HTML's <script> JavaScript, and its tagged template's HTML.
    let marked = "<script>\n  const t = html`<p>ul|</p>`;\n</script>\n<p>\n  ul>li|\n</p>\n";
    assert_eq!(
        at_carets(cx, "a.html", marked, &EmmetSettings::default()),
        [None, HTML]
    );
}

#[gpui::test]
fn off_or_left_out_of_languages(cx: &mut TestAppContext) {
    let marked = "<div>\n  ul>li|\n</div>\n";
    let off = EmmetSettings {
        enabled: false,
        ..EmmetSettings::default()
    };
    assert_eq!(at_carets(cx, "a.html", marked, &off), [None]);

    let mut without_html = EmmetSettings::default();
    without_html.languages.retain(|language| language != "html");
    assert_eq!(at_carets(cx, "b.html", marked, &without_html), [None]);
}

#[gpui::test]
fn a_language_the_user_adds_is_html(cx: &mut TestAppContext) {
    let marked = "<a>\n  ul>li|\n</a>\n";
    assert_eq!(
        at_carets(cx, "a.xml", marked, &EmmetSettings::default()),
        [None]
    );
    let mut with_xml = EmmetSettings::default();
    with_xml.languages.push("xml".to_owned());
    assert_eq!(at_carets(cx, "b.xml", marked, &with_xml), [HTML]);
}

#[gpui::test]
#[ignore = "needs scripts/build-grammar-wasm.sh vue"]
fn vue_style_island_and_text(cx: &mut TestAppContext) {
    load("vue", "tree-sitter-vue.wasm", "sample.vue");
    let marked = "<template>\n  <p>{{ ul| }}</p>\n  ul>li|\n</template>\n\
                  <style>\n  a {\n    m10|\n  }\n</style>\n";
    assert_eq!(
        at_carets(cx, "a.vue", marked, &EmmetSettings::default()),
        [None, HTML, CSS],
        "{{ }}, the template's text, <style>"
    );
}

#[gpui::test]
#[ignore = "needs scripts/build-grammar-wasm.sh erb"]
fn erb_island_and_text(cx: &mut TestAppContext) {
    load("erb", "tree-sitter-embedded-template.wasm", "sample.erb");
    let marked = "<p><% ul| %></p>\n<%= li| %>\nul>li|\n";
    assert_eq!(
        at_carets(cx, "a.erb", marked, &EmmetSettings::default()),
        [None, None, HTML],
        "<% %>, <%= %>, the text"
    );
}

/// PHP's HTML is its own `text`; the rest is code, a file of code alone
/// too, where no island is found. PHP is built in only with the `php`
/// feature: `cargo nextest run -p fe-workbench --features php emmet_context`.
#[cfg(feature = "php")]
#[gpui::test]
fn php_code_is_not_html(cx: &mut TestAppContext) {
    let settings = EmmetSettings::default();
    assert_eq!(at_carets(cx, "a.php", "<?php\nul|;\n", &settings), [None]);
    let marked = "<p>\n  ul>li|\n</p>\n<?php\necho 1;\nul|;\n";
    assert_eq!(at_carets(cx, "b.php", marked, &settings), [HTML, None]);
}

/// `text` as `language`, its tree parsed but nothing highlighted.
fn parsed(language: &str, buffer: &Buffer) -> fe_syntax::Syntax {
    let language = fe_syntax::language_by_name(language).unwrap();
    let mut syntax = fe_syntax::Syntax::new(language, buffer.current());
    syntax.finish(syntax.parse_job().run());
    syntax
}

#[test]
fn an_injected_grammar_not_compiled_yet_is_none_till_it_is() {
    // A test run by nextest has its own process, so nothing has compiled
    // CSS.
    if fe_syntax::loaded_language("css").is_some() {
        return;
    }
    let (text, carets) = carets("<style>\n  a {\n    m10|\n  }\n</style>\n");
    let buffer = Buffer::new(&text);
    let syntax = parsed("html", &buffer);
    assert_eq!(context_at(&syntax, buffer.text(), carets[0]), None);
    let missing = syntax.take_missing_languages();
    assert!(missing.contains(&"css"), "{missing:?}");
    for name in missing {
        fe_syntax::language_by_name(name);
    }
    assert_eq!(context_at(&syntax, buffer.text(), carets[0]), CSS);
}

#[test]
fn an_edit_is_read_from_injected_layers_parsed_since() {
    fe_syntax::language_by_name("css").unwrap();
    // Highlighted, so the CSS layer is kept, then the abbreviation typed
    // into the rule and the host reparsed: the layer, edited but not yet
    // reparsed, is reparsed before it's read.
    let (before, carets) = carets("<style>\n  a {\n    |\n  }\n</style>\n<p>x</p>\n");
    let mut buffer = Buffer::new(&before);
    let mut syntax = parsed("html", &buffer);
    // A query cut short gets more time the next time it's asked for.
    assert!(
        (0..8).any(|_| syntax.checked_highlights(0..before.len()).complete),
        "highlighting never finished"
    );
    buffer.edit([(carets[0]..carets[0], "m10")], fe_buffer::Origin::User);
    syntax.edit(buffer.current());
    syntax.finish(syntax.parse_job().run());
    assert!(!syntax.needs_parse());
    assert_eq!(context_at(&syntax, buffer.text(), carets[0] + 3), CSS);
}

/// PHP's HTML, which its tree leaves unparsed, is read as HTML.
#[cfg(feature = "php")]
#[gpui::test]
fn php_html_has_its_comments_scripts_and_styles(cx: &mut TestAppContext) {
    let marked = "<?php echo 1; ?>\n<!-- ul| -->\n<p class=\"a|\">x</p>\n\
                  <script>\n  let a = b|;\n</script>\n\
                  <style>\n  a {\n    m10|\n  }\n</style>\n<p>\n  ul>li|\n</p>\n";
    assert_eq!(
        at_carets(cx, "a.php", marked, &EmmetSettings::default()),
        [None, None, None, CSS, HTML]
    );
}
