//! A `.html` file whose start surely is Go's `html/template` is `gohtml` once
//! that's loaded; every other `.html` file, Angular's, Vue's, Handlebars',
//! Mustache's and Jinja's among them, stays `html`. A modeline and
//! `files.associations` still win. The JSON fixture stands in for the
//! grammar. Also T2380's carried `.pp` cases, which share the sniff's module.

#![cfg(feature = "html")]

mod support;

use std::path::Path;
use std::time::{Duration, Instant};

use fe_syntax::{
    detect_language, detect_language_associated, is_sniffed_path, sniffed_missing_language,
};
use support::lock;

const GO: &[&str] = &[
    "{{define \"x\"}}<p>hi</p>{{end}}\n",
    "{{range .Items}}<li>{{.Name}}</li>{{end}}\n",
    "{{- template \"base\" . -}}\n",
    "{{/* note */}}\n<p></p>\n",
    "{{- /* note */ -}}\n",
    "<h1>{{ .Title }}</h1>\n",
    "<p>{{$.Site}}</p>\n",
    "{{ $total := len .Items }}\n",
    "{{range $i, $item := .Items}}{{end}}\n",
    "{{ block \"footer\" . }}{{ end }}\n",
    "{{ if gt .Total 0 }}<p></p>{{ else }}{{ end }}\n",
    "{{ if eq $a 1 }}x{{ end }}\n",
    "{{ with . }}x{{ end }}\n",
    "{{ $i, $x := 1 }}\n",
    "<!DOCTYPE html>\n<html>\n<body>{{template \"nav\" .}}</body>\n</html>\n",
];

const NOT_GO: &[&str] = &[
    // Angular.
    "<p *ngFor=\"let user of users\">{{ user.name }}</p>\n",
    "<p>{{ start }} to {{ end }}</p>\n",
    "<p>{{ .5 + x }} {{ -count }} {{ $implicit }}</p>\n",
    // Vue.
    "<div v-if=\"ok\">{{ msg }}</div>\n",
    "<p>{{ $t('hello') }} {{ $store.state.count }}</p>\n",
    // Handlebars.
    "{{#each items}}<li>{{this}}</li>{{/each}}\n",
    "{{> partial}}\n",
    "{{#if a}}{{else}}{{/if}}\n",
    "{{!-- note --}}\n{{.}} {{../name}} {{./name}}\n",
    "{{#with a}}{{.name}}{{/with}}\n",
    // Jinja and Django.
    "{% for x in xs %}{{ x }}{% endfor %}\n",
    "{%- if a -%}\n{{- x -}}\n{% endif %}\n",
    "{# note #}\n{{ .x }}\n",
    "<p>{{- name -}}</p>\n",
    "{{ range }} {{ end }}\n",
    "{{ range (3) }} {{ end }}\n",
    "{{ range or fallback }} {{ end }}\n",
    "{{ if not in xs }}{{ end }}\n",
    "{{ with x }}{{ end }}\n",
    "{{ range .5 }}{{ end }}\n",
    "<p>\n{{- end -}}\n",
    "{{ with }}{{ end -}}\n",
    "{{ if + 1 }}{{ end }}\n",
    "<p>{{ $a, $b }}</p>\n",
    // Mustache.
    "{{#list}}{{name}}{{/list}}\n",
    "{{^list}}none{{/list}}\n",
    "{{{ raw }}}\n",
    // Plain.
    "<!DOCTYPE html>\n<html><body><p>Hi.</p></body></html>\n",
    "<style>a{b:c}}</style>\n",
    "",
];

fn registered(languages: &[(&str, &[&str])]) {
    support::registered(&["gohtml", "puppet", "pascal"], languages);
}

fn detect(path: &str, text: &str) -> Option<&'static str> {
    detect_language(Some(Path::new(path)), text, "")
}

fn missing(path: &str, text: &str) -> Option<&'static str> {
    sniffed_missing_language(Path::new(path), text)
}

#[test]
fn go_templates_are_gohtml_once_loaded() {
    let _lock = lock();
    registered(&[("gohtml", &["gohtml"])]);
    for text in GO {
        for path in ["a.html", "views/Index.HTML"] {
            assert_eq!(detect(path, text), Some("gohtml"), "{text:?}");
            assert_eq!(missing(path, text), None, "{text:?}");
        }
        assert_eq!(detect("a.htm", text), Some("html"), "{text:?}");
    }
    assert!(is_sniffed_path(Path::new("a.html")));
}

#[test]
fn other_templates_and_plain_pages_stay_html() {
    let _lock = lock();
    for languages in [&[][..], &[("gohtml", &["gohtml"][..])]] {
        registered(languages);
        for text in NOT_GO {
            assert_eq!(detect("a.html", text), Some("html"), "{text:?}");
            assert_eq!(missing("a.html", text), None, "{text:?}");
        }
    }
}

#[test]
fn the_gohtml_sample_sniffs_as_gohtml() {
    let _lock = lock();
    registered(&[]);
    let sample = support::grammar_file("gohtml/test/sample.gohtml");
    assert_eq!(missing("a.html", &sample), Some("gohtml"));
}

#[test]
fn without_gohtml_a_go_template_stays_html_and_names_it() {
    let _lock = lock();
    registered(&[]);
    for text in GO {
        assert_eq!(detect("a.html", text), Some("html"), "{text:?}");
        assert_eq!(missing("a.html", text), Some("gohtml"), "{text:?}");
    }
}

#[test]
fn a_modeline_or_an_association_still_wins() {
    let _lock = lock();
    registered(&[("gohtml", &["gohtml"])]);
    let path = Some(Path::new("a.html"));
    assert_eq!(
        detect_language(path, GO[0], "<!-- vim: set ft=html: -->\n"),
        Some("html")
    );
    assert_eq!(
        detect_language_associated(path, Some("html"), GO[0], ""),
        Some("html")
    );
    assert_eq!(
        detect_language_associated(path, Some("gohtml"), NOT_GO[0], ""),
        Some("gohtml")
    );
}

#[test]
fn hostile_braces_detect_quickly() {
    let _lock = lock();
    registered(&[("gohtml", &["gohtml"])]);
    for unit in ["{{", "{", "}}", "{{ ", "{{- ", "{{$a", "{{end ", "{{}"] {
        let row = unit.repeat(64 * 1024 / unit.len());
        // The fastest of a few, so a busy machine doesn't fail it.
        let took = (0..5)
            .map(|_| {
                let started = Instant::now();
                assert_eq!(detect("a.html", &row), Some("html"), "{unit:?}");
                started.elapsed()
            })
            .min()
            .expect("five samples");
        assert!(took < Duration::from_millis(50), "{unit:?} took {took:?}");
    }
}

/// T2380 F2 and F3: string and trailing comment contents aren't signals.
#[test]
fn pp_string_and_comment_contents_are_not_evidence() {
    let _lock = lock();
    registered(&[]);
    let long = format!("notice('it\\'\nbegin\n{}')\n", "x\n".repeat(400));
    assert_ne!(missing("a.pp", &long), Some("pascal"));
    let comment = "WriteLn('C:\\'); x := 1;\n(* '\ninclude foo\n*)\nend.\n";
    assert_eq!(missing("a.pp", comment), Some("pascal"));
    for code in ["#1", "#$0D"] {
        let text = format!("notice('x') {code}, x := 1\ninclude foo\n");
        assert_eq!(missing("a.pp", &text), Some("puppet"), "{text:?}");
    }
    for text in [
        "s := 'a'#13#10; x := 1;\n",
        "WriteLn('a' + #$0D); x := 1;\n",
    ] {
        assert_eq!(missing("a.pp", text), Some("pascal"), "{text:?}");
    }
}
