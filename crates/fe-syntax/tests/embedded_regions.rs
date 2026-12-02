//! The bytes to shade as another language than the text around them
//! ([`Syntax::embedded_regions`]): an injected layer's, unless it's
//! decoration on its host (inline markup, a doc comment's, a regex), or a
//! template language's islands, and not its HTML.
//!
//! `blade_twig_php_shade_islands_not_html`, ignored, loads Blade's, Twig's
//! and PHP's WebAssembly grammars, which only `scripts/build-grammar-wasm.sh
//! blade twig php php_only` builds.

#![cfg(all(
    feature = "html",
    feature = "css",
    feature = "javascript",
    feature = "markdown",
    feature = "rust",
    feature = "json"
))]

use std::path::{Path, PathBuf};

use fe_buffer::Buffer;
use fe_syntax::{GrammarSpec, Language, Syntax, language_by_name, register_language};

/// `text` as `language`, parsed, and highlighted whole until every layer is
/// compiled, so the layers are kept.
fn highlighted(language: &'static Language, text: &str) -> Syntax {
    let mut syntax = Syntax::new(language, Buffer::new(text).current());
    syntax.finish(syntax.parse_job().run());
    loop {
        syntax.highlights(0..text.len());
        let missing = syntax.take_missing_languages();
        if missing.is_empty() {
            return syntax;
        }
        for name in missing {
            language_by_name(name);
        }
    }
}

/// The regions of all of `text` as `language`, each language with the text
/// of its ranges.
fn regions<'a>(language: &'static Language, text: &'a str) -> Vec<(&'static str, Vec<&'a str>)> {
    let syntax = highlighted(language, text);
    (syntax.embedded_regions(0..text.len()).into_iter())
        .map(|region| {
            let texts = region.ranges.iter().map(|range| &text[range.clone()]);
            (region.language, texts.collect())
        })
        .collect()
}

#[test]
fn embedded_regions_skip_decorative_layers() {
    // HTML: a <style>'s CSS and a <script>'s JavaScript, but not the regex
    // literal the JavaScript injects.
    let html = "<p>x</p>\n<style>\np { color: red }\n</style>\n\
                <script>\nconst re = /a+b/;\n</script>\n";
    assert_eq!(
        regions(language_by_name("html").unwrap(), html),
        [
            ("css", vec!["\np { color: red }\n"]),
            ("javascript", vec!["\nconst re = /a+b/;\n"]),
        ]
    );

    // Markdown: each fence's code, a JSON body as an .http request's would
    // be, but not the paragraphs' inline markup (markdown_inline), nor the
    // Rust fence's doc comment (rustdoc, in a comment) or regex.
    let markdown = "# Title\n\nSome *em* and `code`.\n\n\
                    ```json\n{\"a\": [1, 2]}\n```\n\n\
                    ```rust\n/// Says *hi*.\nfn f() { Regex::new(r\"a+\"); }\n```\n";
    let syntax = highlighted(language_by_name("markdown").unwrap(), markdown);
    let kept: Vec<_> = (syntax.injected_nodes(0..markdown.len()).into_iter())
        .map(|node| node.language)
        .collect();
    for language in ["markdown_inline", "rustdoc", "regex"] {
        assert!(kept.contains(&language), "a {language} layer is kept");
    }
    assert_eq!(
        regions(language_by_name("markdown").unwrap(), markdown),
        [
            ("json", vec!["{\"a\": [1, 2]}\n"]),
            (
                "rust",
                vec!["/// Says *hi*.\nfn f() { Regex::new(r\"a+\"); }\n"]
            ),
        ]
    );

    // Only the layers with bytes in the range, cut to it; none in the
    // host's own text.
    let at = html.find("color").unwrap();
    let syntax = highlighted(language_by_name("html").unwrap(), html);
    let near = syntax.embedded_regions(at..at + 5);
    assert_eq!(near.len(), 1);
    assert_eq!(near[0].language, "css");
    assert_eq!(near[0].ranges, vec![at..at + 5]);
    assert_eq!(syntax.embedded_regions(0..8), []);
}

/// Read at run time: the shared target can keep a compile-time path to a
/// deleted snapshot.
fn repository() -> PathBuf {
    Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("../..")
}

/// The extension `language`'s module, from `target/grammar-wasm`, registered
/// under its own name.
fn load(language: &str, wasm: &str) -> &'static Language {
    let dir = repository().join("extensions/grammars").join(language);
    let wasm = repository().join("target/grammar-wasm").join(wasm);
    assert!(
        wasm.is_file(),
        "{} doesn't exist: build it with scripts/build-grammar-wasm.sh {language}",
        wasm.display()
    );
    let manifest = std::fs::read_to_string(dir.join("extension.toml")).unwrap();
    register_language(&GrammarSpec {
        language: language.to_owned(),
        wasm,
        highlights: Some(dir.join("highlights.scm")),
        injections: Some(dir.join("injections.scm")),
        earlier_patterns_win: manifest.contains("earlier_patterns_win = true"),
        ..GrammarSpec::default()
    })
    .unwrap_or_else(|error| panic!("{language}: {error}"))
}

#[test]
#[ignore = "needs scripts/build-grammar-wasm.sh blade twig php php_only"]
fn blade_twig_php_shade_islands_not_html() {
    fe_syntax::set_grammar_deadlines(fe_syntax::GrammarDeadlines {
        load: std::time::Duration::from_secs(120),
        ..fe_syntax::GrammarDeadlines::DEFAULT
    });
    load("php_only", "tree-sitter-php-only.wasm");

    // Blade: {{ }}, {!! !!}, @php blocks, directives and their parameters,
    // not the HTML, nor the <script> its HTML holds.
    let blade = load("blade", "tree-sitter-blade.wasm");
    let text = "<ul>\n@foreach ($items as $item)\n  <li>{{ $item->name }}</li>\n\
                @endforeach\n</ul>\n<p>{!! $raw !!}</p>\n\
                <script>let a = 1;</script>\n@php\n$x = 1;\n@endphp\n";
    let found = regions(blade, text);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "blade");
    assert_eq!(
        found[0].1,
        [
            "@foreach ($items as $item)",
            "{{ $item->name }}",
            "@endforeach",
            "{!! $raw !!}",
            "@php\n$x = 1;\n@endphp",
        ]
    );

    // A page whose HTML has no element or text of the usual kind still has
    // its islands: a <script>, a <style>, a doctype, an entity, a comment.
    for page in [
        "<script>let a = 1;</script>\n",
        "<style>p { color: red }</style>\n",
        "<!DOCTYPE html>\n",
        "&amp;\n",
        "<!-- a note -->\n",
    ] {
        let text = format!("{page}{{{{ $x }}}}\n");
        assert_eq!(
            regions(blade, &text),
            [("blade", vec!["{{ $x }}"])],
            "{page:?}"
        );
    }

    // Twig: {{ }}, {% %} and {# #}, not the HTML between them.
    let twig = load("twig", "tree-sitter-twig.wasm");
    let text = "<ul>\n{% for user in users %}\n  <li>{{ user.name }}</li>\n\
                {% endfor %}\n</ul>\n{# a note #}\n<style>p { color: red }</style>\n";
    assert_eq!(
        regions(twig, text),
        [(
            "twig",
            vec![
                "{% for user in users %}",
                "{{ user.name }}",
                "{% endfor %}",
                "{# a note #}",
            ]
        )]
    );

    // PHP: from each <?php to its ?>, less the HTML a block holds, not the
    // HTML around them.
    let php = load("php", "tree-sitter-php.wasm");
    let text = "<h1>Hi</h1>\n<?php if ($x): ?>\n  <p><?= $x ?></p>\n<?php endif; ?>\n\
                <footer></footer>\n";
    assert_eq!(
        regions(php, text),
        [(
            "php",
            vec!["<?php if ($x): ?>", "<?= $x ?>", "<?php endif; ?>"]
        )]
    );
    // A block of code over rows is one island, its blank rows and
    // indentation too.
    let text = "<main>\n<?php\n$x = 1;\n\n    $y = 2; // two\n?>\n</main>\n";
    assert_eq!(
        regions(php, text),
        [("php", vec!["<?php\n$x = 1;\n\n    $y = 2; // two\n?>"])]
    );
    // Long blank runs between an island and the HTML around it are the
    // HTML's, however long.
    let blanks = "\n".repeat(3000);
    let text = format!("<p>x</p>{blanks}<?php echo 1; ?>{blanks}<p>y</p>\n");
    assert_eq!(regions(php, &text), [("php", vec!["<?php echo 1; ?>"])]);
    // A file of code alone has no islands: there's nothing for it to stand
    // out from.
    assert_eq!(regions(php, "<?php\necho 1;\n?>\n"), []);
}
