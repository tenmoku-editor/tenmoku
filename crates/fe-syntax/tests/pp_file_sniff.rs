//! A `.pp` file, which Pascal (`pascal`) and Puppet (`puppet`) both claim,
//! goes to the one its start looks like: Puppet only on a Puppet signal, and
//! Pascal when unsure if it's loaded, else no language from the path. A file
//! whose start surely says a language that isn't loaded is plain, and
//! `sniffed_missing_language` names it. A modeline, `files.associations`, a
//! compound extension's owner and a third claimant registered first still
//! win. The JSON fixture stands in for both grammars.

mod support;

use std::path::Path;

use fe_syntax::{
    detect_language, detect_language_associated, is_sniffed_path, sniff_refuses,
    sniffed_missing_language,
};
use support::lock;

/// Each Puppet signal at least once, and Puppet traps for Pascal's.
const PUPPET: &[&str] = &[
    "class profile::web (\n  String $port = '80',\n) inherits profile::base {\n}\n",
    "class apache {\n}\n",
    "class apache::ssl inherits apache {\n}\n",
    "class ::apache(\n) {}\n",
    "define apache::vhost (\n  Integer $port,\n) {\n}\n",
    "define site {\n}\n",
    "node 'web01.example.com' {\n}\n",
    "node \"db01\", 'db02' inherits base {\n}\n",
    "node default {\n}\n",
    "node /^web\\d+$/ {\n}\n",
    "$port = 80\n",
    "  $::fqdn_copy = $facts['fqdn']\n",
    "  ensure => present,\n",
    "file { '/etc/motd':\n  content => 'hi',\n}\n",
    "service { \"nginx\":\n}\n",
    "package { $packages:\n}\n",
    "apache::vhost { 'example.com':\n}\n",
    "@user { 'deploy':\n}\n",
    "@@file { '/etc/x':\n}\n",
    "include apache\n",
    "include ::apache::mod::ssl, nginx\n",
    "require profile::base\n",
    "contain profile::nginx # last\n",
    "if $facts['os']['family'] == 'RedHat' {\n}\n",
    "unless defined(Package['git']) {\n}\n",
    "case $osfamily {\n  default: {}\n}\n",
    "User <| groups == 'admin' |>\n",
    "function mymod::double(Integer $x) {\n  $x * 2\n}\n",
    // A Puppet 4 function, which Pascal's `function` line isn't.
    "function f(String $x) >> String {\n  $x\n}\n",
    // Weak only: a `#` header, a `/*` comment.
    "# @summary Installs nginx.\n#\n# @param port The port.\n",
    "#\n# Copyright 2026\n#\n",
    "#-- generated\n",
    "/*\n * Licence text.\n */\n",
    // Text in a block comment doesn't count.
    "(*\nprogram Hello;\nbegin\n*)\n$x = 1\n",
    "{\n  procedure Foo;\n}\ninclude foo\n",
    "/* var */ include foo\n",
    "\u{feff}class foo {\n}\n",
    "\n\n    # Indented.\n    include foo\n",
    // Attributes and resources whose first word is a keyword.
    "require => Package['nginx'],\n",
    "  unless => '/usr/bin/test -f /etc/motd',\n",
    "class { 'profile::web': }\n",
    "class { 'apache':\n  default_vhost => false,\n}\n",
    "node => 'web01',\n",
    // Escaped delimiters in node names.
    "node /^web\\/prod$/ {\n}\n",
    "node 'it\\'s' {\n}\n",
    "node \"a\\\"b\" inherits base {\n}\n",
    // Pascal markers in a comment.
    "# example x := 1\ninclude foo\n",
    "$x = 1 # x := 1\n",
    "foo(1) /* begin\nend. */ include foo\n",
    // A class whose last name is a Pascal word, a `{` closed on its line.
    "class profile::do { }\n",
    "class profile::then {\n}\n",
    // Escapes that hide a comment opener.
    "node 'it\\'#s' {\n}\n",
    "node /^web\\// {\n}\n",
    "node /a#b/, /^c\\/\\/d/ inherits base {\n}\n",
    // Code after a comment closed on its line, or on an earlier one.
    "(* note *) include foo\n",
    "/* a\n */ include foo\n",
    // A resource default, its body hidden from Pascal, then a signal.
    "Exec {\n  path => '/bin',\n}\ninclude foo\n",
    // A string with an escaped quote, run on to later lines.
    "notice('it\\'\nbegin\n')\ninclude foo\n",
    // Numbered comments, which aren't character codes.
    "#1 example: x := 1\ninclude foo\n",
    "#$0D example: x := 1\ninclude foo\n",
    // Indented by a space wider than a byte.
    "\u{2003}File {\n owner => 'root',\n}\n",
    "\u{2003}File <| |>\n",
    "\u{2003}File['/x'] -> Service <| |>\n",
];

/// Each Pascal signal at least once, in any ASCII case, and Pascal traps for
/// Puppet's.
const PASCAL: &[&str] = &[
    "program Hello;\nbegin\n  WriteLn('Hello');\nend.\n",
    "PROGRAM Hello(input, output);\n",
    "unit Foo.Bar;\n\ninterface\n",
    "library MyLib;\n",
    "package MyPkg;\n",
    "uses SysUtils, Classes;\n",
    "Uses\n  SysUtils,\n",
    "uses SysUtils,\n  Classes;\n",
    "interface\n",
    "Implementation\n",
    "begin\n",
    "  begin // main\n",
    "end.\n",
    "  end;\n",
    "procedure Foo;\n",
    "Procedure TFoo.Bar(x: Integer);\n",
    "function Foo(x: Integer): Integer;\n",
    "function Bar: Boolean;\n",
    "constructor TFoo.Create;\n",
    "destructor Destroy; override;\n",
    "{$mode objfpc}{$H+}\n",
    "{$H+}\n",
    "{$I settings.inc}\n",
    "var\n  x: Integer;\n",
    "CONST\n",
    "  x := 1;\n",
    "  Result := 'a' + #13#10;\n",
    // Pascal's `class` and `class(`, which aren't Puppet classes.
    "type\n  TFoo = class(TObject)\n  end;\n",
    "class function Create: TFoo;\nbegin\nend;\n",
    "class procedure Reset; static;\nend;\n",
    "class var Count: Integer;\nend;\n",
    // Character codes, which aren't `#` comments.
    "#13#10\nend;\n",
    "#$0D#$0A\n// done\n",
    // Weak only: `//`, `(*` and closed `{ }` comments.
    "// Copyright 2026\n// Licence text.\n",
    "(* Licence text. *)\n",
    "(*\n  Licence text.\n*)\n",
    "{ Licence text. }\n",
    "{\n  Licence text.\n}\n",
    "{ $x = 1 }\n",
    // Text in a block comment doesn't count.
    "{\n  class foo {\n  include bar\n}\nbegin\n",
    "(* $x = 1\n include foo *)\nprogram P;\n",
    "/*\n  include foo\n*/\nbegin\n",
    "{ note } begin\n",
    // Puppet markers in a comment opened after code, or a line comment.
    "WriteLn('hi'); (*\ninclude foo\n*)\n",
    "// collector <|\nprogram P;\n",
    "// $x = 1\n// include foo\n",
    "x := 1; // class foo {\n",
    "function Foo: Integer; // class foo {\n",
    "  begin { main }\n",
    // Puppet markers in a `{` comment opened after code.
    "WriteLn({ note\ninclude foo\n} 'hi');\nend.\n",
    "WriteLn({ note include foo } 'hi');\nbegin\n",
    "x(\n  { $x = 1\n  file { '/etc/x':\n  }\n);\nend;\n",
    // Pascal's literal `\`, its quotes in step again on later lines.
    "WriteLn('C:\\');\nWriteLn('x');\nend.\n",
    // Weak only: a `{` comment after a statement.
    "WriteLn('hi'); { note\ninclude foo\n}\n",
];

/// Neither language's signals, or weak ones of both: Pascal when it's loaded.
const UNSURE: &[&str] = &[
    "",
    "\n\n",
    "foo\n",
    "WriteLn('hi');\n",
    "#13#10\n",
    "#$0D#$0A\n",
    "class function Create: TFoo;\n",
    "TFoo = class(TObject)\n",
    "class(TObject)\n",
    "if x then\n",
    "case x of\n",
    "include foo;\n",
    "Include(Flags, fBold);\n",
    "$FF\n",
    "# a comment\n// another\n",
    // Pascal's class words in any case.
    "class ABSTRACT(TObject)\n",
    "class Sealed(TFoo)\n",
    "class FUNCTION Create: TFoo;\n",
    // Markers in strings or trailing comments.
    "notice(\"a\\\" := b\")\n",
    "notice('x') # a := b\n",
    "WriteLn('a'); // User <| |>\n",
    "s = '<|'\n",
    // Escaped quotes in Puppet's single-quoted strings.
    "notice('it\\'s := text')\n",
    "notice('it\\'s <| text')\n",
    // Markers in a Puppet string with an escaped quote, run on to later
    // lines.
    "notice('a\\'\nx := 1\n')\n",
    // Character codes at a line's start, which could be a numbered comment.
    "#13 x := 1\n",
    // Weak signals of both sides on one line, or a block comment then a
    // line comment.
    "/* header */ // Pascal header\n",
    "(* header *) # Puppet header\n",
    "/*\n header */ // Pascal header\n",
    "(*\n header *) # Puppet header\n",
    "{ header } # Puppet header\n",
    // A collector in a `{` comment, which could be a Puppet hash after `(`.
    "WriteLn({ <| } 'x');\n",
];

/// `extensions/grammars/puppet/test/sample.pp`.
fn puppet_sample() -> String {
    support::grammar_file("puppet/test/sample.pp")
}

/// Registers stand-ins for `languages`, each with its extensions, in order,
/// after withdrawing any registered by an earlier test.
fn registered(languages: &[(&str, &[&str])]) {
    support::registered(&["puppet", "pascal", "ppthird"], languages);
}

fn detect(path: &str, text: &str) -> Option<&'static str> {
    detect_language(Some(Path::new(path)), text, "")
}

fn missing(path: &str, text: &str) -> Option<&'static str> {
    sniffed_missing_language(Path::new(path), text)
}

fn assert_all(path: &str, texts: &[&str], want: Option<&str>) {
    for text in texts {
        assert_eq!(detect(path, text), want, "{path} {text:?}");
    }
}

fn assert_missing(path: &str, texts: &[&str], want: Option<&str>) {
    for text in texts {
        assert_eq!(missing(path, text), want, "{path} {text:?}");
    }
}

/// With neither loaded, the missing language is the sniff's own answer.
#[test]
fn each_signal_and_trap_sniffs_as_its_language() {
    let _lock = lock();
    registered(&[]);
    assert_missing("a.pp", PUPPET, Some("puppet"));
    assert_missing("a.pp", PASCAL, Some("pascal"));
    assert_missing("a.pp", UNSURE, None);
    // A `{` licence block not closed in what's read could be Puppet's.
    let long = format!(
        "{{\n{}}}\nbegin\n",
        "  Licence text, line after line.\n".repeat(20)
    );
    assert_eq!(missing("a.pp", &long), None);
    // Only the first few hundred bytes are read.
    let late = format!("{}include foo\n", "\n".repeat(600));
    assert_eq!(missing("a.pp", &late), None);
}

/// T2380: comment and string contents, Pascal's character codes and
/// backslashes, `{` comments beside Puppet blocks and collectors in a chain
/// each used to pick the wrong language or none. Each is checked with
/// neither, one and both of the two loaded.
#[test]
fn edge_cases_pick_the_written_language() {
    let _lock = lock();
    let cases: &[(&str, &str)] = &[
        // A `{` comment at a line's start, a Puppet block after a type.
        ("{ header } include foo\n", "puppet"),
        ("File {\n owner => 'root',\n}\n", "puppet"),
        // Pascal's backslash doesn't escape its closing quote.
        ("WriteLn('C:\\'); x := 1;\n", "pascal"),
        ("WriteLn('C:\\');\nend.\n", "pascal"),
        // One reading's comment hides its text from the other.
        ("(* don't *)\ninclude foo\n", "puppet"),
        ("/* (* */\nbegin\n", "pascal"),
        ("(* # *) x := 1;\n", "pascal"),
        ("(* # *)\nWriteLn('x'); x := 1;\n", "pascal"),
        // Character codes aren't `#` comments.
        ("WriteLn(#13); x := 1;\n", "pascal"),
        ("WriteLn(#$0D); x := 1;\n", "pascal"),
        // Collectors later in a chain.
        ("File['/tmp/x'] -> Service <| |>\n", "puppet"),
        ("File['/tmp/x'] -> Service <<| |>>\n", "puppet"),
    ];
    for &(text, want) in cases {
        let other = if want == "puppet" { "pascal" } else { "puppet" };
        registered(&[]);
        assert_eq!(missing("a.pp", text), Some(want), "neither {text:?}");
        assert_eq!(detect("a.pp", text), None, "neither {text:?}");
        registered(&[(other, &["pp"])]);
        assert_eq!(missing("a.pp", text), Some(want), "{other} {text:?}");
        assert_ne!(detect("a.pp", text), Some(other), "{other} {text:?}");
        registered(&[(want, &["pp"])]);
        assert_eq!(detect("a.pp", text), Some(want), "{want} {text:?}");
        for order in [[want, other], [other, want]] {
            registered(&[(order[0], &["pp"]), (order[1], &["pp"])]);
            assert_eq!(detect("a.pp", text), Some(want), "{order:?} {text:?}");
            assert_eq!(missing("a.pp", text), None, "{order:?} {text:?}");
        }
        assert_eq!(
            sniff_refuses(Path::new("a.pp"), "puppet", text),
            want == "pascal",
            "{text:?}"
        );
    }
}

#[test]
fn the_puppet_sample_sniffs_as_puppet() {
    let _lock = lock();
    let sample = puppet_sample();
    registered(&[]);
    assert_eq!(missing("a.pp", &sample), Some("puppet"));
    for order in [["puppet", "pascal"], ["pascal", "puppet"]] {
        registered(&[(order[0], &["pp"]), (order[1], &["pp"])]);
        assert_eq!(detect("a.pp", &sample), Some("puppet"), "{order:?}");
    }
}

/// Pascal's own sample, as a `.pp` file.
#[test]
fn the_pascal_sample_sniffs_as_pascal() {
    let _lock = lock();
    let sample = support::grammar_file("pascal/test/sample.pas");
    registered(&[]);
    assert_eq!(missing("a.pp", &sample), Some("pascal"));
    for order in [["puppet", "pascal"], ["pascal", "puppet"]] {
        registered(&[(order[0], &["pp"]), (order[1], &["pp"])]);
        assert_eq!(detect("a.pp", &sample), Some("pascal"), "{order:?}");
    }
}

#[test]
fn with_neither_loaded_a_sure_file_is_plain_and_an_unsure_one_as_today() {
    let _lock = lock();
    registered(&[]);
    assert_all("a.pp", PUPPET, None);
    assert_all("a.pp", PASCAL, None);
    assert_all("a.pp", UNSURE, None);
    // No path language, so detection carries on to the content.
    if cfg!(feature = "json") {
        assert_eq!(detect("a.pp", "[1, 2]\n"), Some("json"));
    }
}

#[test]
fn with_only_puppet_loaded_only_puppet_looking_files_are_puppet() {
    let _lock = lock();
    registered(&[("puppet", &["pp"])]);
    assert_all("a.pp", PUPPET, Some("puppet"));
    assert_all("a.pp", PASCAL, None);
    assert_missing("a.pp", PASCAL, Some("pascal"));
    assert_missing("a.pp", PUPPET, None);
    // Unsure: never Puppet, but the shebang, first line or content.
    assert_missing("a.pp", UNSURE, None);
    for text in UNSURE {
        assert_ne!(detect("a.pp", text), Some("puppet"), "{text:?}");
    }
    assert_eq!(detect("a.pp", "foo\n"), None);
    if cfg!(feature = "json") {
        assert_eq!(detect("a.pp", "[1, 2]\n"), Some("json"));
    }
}

#[test]
fn with_only_pascal_loaded_puppet_looking_files_are_plain() {
    let _lock = lock();
    registered(&[("pascal", &["pp"])]);
    assert_all("a.pp", PUPPET, None);
    assert_missing("a.pp", PUPPET, Some("puppet"));
    assert_all("a.pp", PASCAL, Some("pascal"));
    assert_all("a.pp", UNSURE, Some("pascal"));
    assert_missing("a.pp", PASCAL, None);
    assert_missing("a.pp", UNSURE, None);
}

#[test]
fn with_both_loaded_the_content_decides_in_either_order() {
    let _lock = lock();
    for order in [["puppet", "pascal"], ["pascal", "puppet"]] {
        registered(&[(order[0], &["pp"]), (order[1], &["pp"])]);
        for path in ["a.pp", "manifests/Init.PP"] {
            assert_all(path, PUPPET, Some("puppet"));
            assert_all(path, PASCAL, Some("pascal"));
            assert_all(path, UNSURE, Some("pascal"));
            for text in PUPPET.iter().chain(PASCAL).chain(UNSURE) {
                assert_eq!(missing(path, text), None, "{order:?} {text:?}");
            }
        }
    }
}

#[test]
fn a_modeline_or_an_association_still_wins() {
    let _lock = lock();
    let path = Some(Path::new("a.pp"));
    registered(&[("puppet", &["pp"]), ("pascal", &["pp"])]);
    assert_eq!(
        detect_language(path, PASCAL[0], "# vim: set ft=puppet:\n"),
        Some("puppet")
    );
    assert_eq!(
        detect_language(path, PUPPET[0], "// vim: set ft=pascal:\n"),
        Some("pascal")
    );
    assert_eq!(
        detect_language_associated(path, Some("puppet"), UNSURE[2], ""),
        Some("puppet")
    );
    assert_eq!(
        detect_language_associated(path, Some("pascal"), PUPPET[0], ""),
        Some("pascal")
    );
    // Even while the language the content says isn't loaded.
    registered(&[("puppet", &["pp"])]);
    assert_eq!(
        detect_language_associated(path, Some("puppet"), PASCAL[0], ""),
        Some("puppet")
    );
}

#[test]
fn a_third_claimant_registered_first_keeps_its_path_claim() {
    let _lock = lock();
    registered(&[
        ("ppthird", &["pp"]),
        ("puppet", &["pp"]),
        ("pascal", &["pp"]),
    ]);
    for texts in [PUPPET, PASCAL, UNSURE] {
        assert_all("a.pp", texts, Some("ppthird"));
        assert_missing("a.pp", texts, None);
    }
}

#[test]
fn a_compound_extensions_owner_keeps_its_files() {
    let _lock = lock();
    registered(&[("pascal", &["pp"]), ("ppthird", &["tmpl.pp"])]);
    assert_all("a.tmpl.pp", PUPPET, Some("ppthird"));
    assert_all("a.tmpl.pp", UNSURE, Some("ppthird"));
    assert!(!is_sniffed_path(Path::new("a.tmpl.pp")));
    assert!(!sniff_refuses(Path::new("a.tmpl.pp"), "puppet", UNSURE[2]));
}

#[test]
fn only_a_puppet_signal_lets_puppet_take_a_pp_file() {
    let _lock = lock();
    registered(&[]);
    for (path, sniffed) in [
        ("a.pp", true),
        ("dir/b.PP", true),
        ("a.m", true),
        ("a.p", false),
        ("dir/pp", false),
        ("a.ppx", false),
    ] {
        assert_eq!(is_sniffed_path(Path::new(path)), sniffed, "{path}");
    }
    let refuses = |text: &str| sniff_refuses(Path::new("a.pp"), "puppet", text);
    assert!(PUPPET.iter().all(|text| !refuses(text)));
    assert!(PASCAL.iter().chain(UNSURE).all(|text| refuses(text)));
    // Only Puppet, and only for `.pp`.
    assert!(!sniff_refuses(Path::new("a.pp"), "pascal", PUPPET[0]));
    assert!(!sniff_refuses(Path::new("a.pas"), "puppet", PASCAL[0]));
    assert!(!sniff_refuses(
        Path::new("a.m"),
        "matlab",
        "#import \"Foo.h\"\n"
    ));
}
