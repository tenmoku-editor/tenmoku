//! JSON-lines and logfmt styling with the key roles, and structured
//! detection.

use fe_logstyle::{
    CAP, Entry, Head, Level, LineFacts, LineStyler, Span, Styler, detect, names, sample_lines,
};

fn style(styler: &Styler, line: &str) -> (Vec<(String, &'static str)>, LineFacts) {
    let mut out: Vec<Span> = Vec::new();
    let facts = styler.style(line.as_bytes(), &mut out);
    let tokens = out
        .iter()
        .map(|s| {
            (
                line[s.range.start as usize..s.range.end as usize].to_owned(),
                s.name,
            )
        })
        .collect();
    (tokens, facts)
}

fn owned(tokens: &[(&str, &'static str)]) -> Vec<(String, &'static str)> {
    tokens.iter().map(|(t, n)| (t.to_string(), *n)).collect()
}

#[test]
fn json_keys_values_and_literals() {
    let line = r#"{"a":"x\"y","n":-1.5e3,"ok":true,"none":null,"list":[1,"s",false]}"#;
    let (tokens, facts) = style(&Styler::JsonLines, line);
    assert_eq!(
        tokens,
        owned(&[
            (r#""a""#, names::KEY),
            (r#""x\"y""#, names::STRING),
            (r#""n""#, names::KEY),
            ("-1.5e3", names::NUMBER),
            (r#""ok""#, names::KEY),
            ("true", names::LITERAL),
            (r#""none""#, names::KEY),
            ("null", names::LITERAL),
            (r#""list""#, names::KEY),
            ("1", names::NUMBER),
            (r#""s""#, names::STRING),
            ("false", names::LITERAL),
        ])
    );
    assert_eq!(
        facts,
        LineFacts {
            head: Head::Start,
            level: None
        }
    );
}

#[test]
fn json_key_roles() {
    let line = concat!(
        r#"{"@timestamp":"2024-03-05T14:22:01Z","log.level":"WARN","msg":"slow disk","#,
        r#""logger":"app.db","caller":"db.go:12","error":"timeout","#,
        r#""trace_id":"4bf92f35","span_id":"00f067aa","ts":1709648521,"other":"v"}"#
    );
    let (tokens, facts) = style(&Styler::JsonLines, line);
    let values: Vec<_> = tokens
        .iter()
        .filter(|(_, n)| *n != names::KEY)
        .cloned()
        .collect();
    assert_eq!(
        values,
        owned(&[
            (r#""2024-03-05T14:22:01Z""#, names::TIMESTAMP),
            (r#""WARN""#, names::LEVEL_WARNING),
            (r#""app.db""#, names::SOURCE),
            (r#""db.go:12""#, names::SOURCE),
            (r#""timeout""#, names::LEVEL_ERROR),
            (r#""4bf92f35""#, names::ID),
            (r#""00f067aa""#, names::ID),
            ("1709648521", names::TIMESTAMP),
            (r#""v""#, names::STRING),
        ]),
        "the message is plain"
    );
    assert_eq!(facts.level, Some(Level::Warning));
    for (key, level) in [
        ("level", Level::Error),
        ("lvl", Level::Debug),
        ("severity", Level::Fatal),
    ] {
        let word = format!("{level:?}").to_lowercase();
        let line = format!(r#"{{"{key}":"{word}"}}"#);
        assert_eq!(
            style(&Styler::JsonLines, &line).1.level,
            Some(level),
            "{line}"
        );
    }
}

#[test]
fn only_top_level_keys_have_roles() {
    let line = r#"{"ctx":{"level":"error","time":"x"},"level":"info"}"#;
    let (tokens, facts) = style(&Styler::JsonLines, line);
    assert!(tokens.contains(&(r#""error""#.into(), names::STRING)));
    assert!(tokens.contains(&(r#""x""#.into(), names::STRING)));
    assert!(tokens.contains(&(r#""info""#.into(), names::LEVEL_INFO)));
    assert_eq!(facts.level, Some(Level::Info));
}

#[test]
fn a_broken_json_line_is_styled_then_generic() {
    let line = r#"{"level":"error","n":1, oops 10.0.0.1 "x""#;
    let (tokens, facts) = style(&Styler::JsonLines, line);
    assert_eq!(
        tokens,
        owned(&[
            (r#""level""#, names::KEY),
            (r#""error""#, names::LEVEL_ERROR),
            (r#""n""#, names::KEY),
            ("1", names::NUMBER),
            ("10.0.0.1", names::ADDRESS),
            (r#""x""#, names::STRING),
        ])
    );
    assert_eq!(
        facts,
        LineFacts {
            head: Head::Unknown,
            level: Some(Level::Error)
        }
    );

    // Not an object at all: the generic pass.
    let (tokens, facts) = style(&Styler::JsonLines, "\tat Foo.bar(Foo.java:12)");
    assert_eq!(tokens, owned(&[("12", names::NUMBER)]));
    assert_eq!(facts.head, Head::Continuation);
}

#[test]
fn logfmt_pairs_and_roles() {
    let line = concat!(
        r#"time=2024-03-05T14:22:01Z level=warn msg="disk slow" caller=db.go:12 "#,
        r#"err="timeout after 5s" trace_id=4bf92f35 path="/var/x" n=42 ok=true addr=10.0.0.1"#
    );
    let (tokens, facts) = style(&Styler::Logfmt, line);
    assert_eq!(
        tokens,
        owned(&[
            ("time", names::KEY),
            ("2024-03-05T14:22:01Z", names::TIMESTAMP),
            ("level", names::KEY),
            ("warn", names::LEVEL_WARNING),
            ("msg", names::KEY),
            ("caller", names::KEY),
            ("db.go:12", names::SOURCE),
            ("err", names::KEY),
            (r#""timeout after 5s""#, names::LEVEL_ERROR),
            ("trace_id", names::KEY),
            ("4bf92f35", names::ID),
            ("path", names::KEY),
            (r#""/var/x""#, names::STRING),
            ("n", names::KEY),
            ("42", names::NUMBER),
            ("ok", names::KEY),
            ("addr", names::KEY),
            ("10.0.0.1", names::ADDRESS),
        ])
    );
    assert_eq!(
        facts,
        LineFacts {
            head: Head::Start,
            level: Some(Level::Warning)
        }
    );
}

#[test]
fn logfmt_text_around_pairs_is_generic() {
    let line = r#"2024-03-05 14:22:01 ERROR db: level=info a="b c" lost"#;
    let (tokens, facts) = style(&Styler::Logfmt, line);
    assert_eq!(
        tokens,
        owned(&[
            ("2024-03-05 14:22:01", names::TIMESTAMP),
            ("ERROR", names::LEVEL_ERROR),
            ("level", names::KEY),
            ("info", names::LEVEL_INFO),
            ("a", names::KEY),
            (r#""b c""#, names::STRING),
        ])
    );
    // The level key wins over the level word; the timestamp makes it a head.
    assert_eq!(
        facts,
        LineFacts {
            head: Head::Start,
            level: Some(Level::Info)
        }
    );

    let (_, facts) = style(&Styler::Logfmt, "  a=1 b=2");
    assert_eq!(facts.head, Head::Continuation, "two pairs, indented");
}

fn lines(text: &str) -> Vec<&[u8]> {
    sample_lines(text.as_bytes(), true)
}

#[test]
fn json_lines_are_detected() {
    let text = concat!(
        r#"{"time":"2024-03-05T14:22:01Z","level":"info","msg":"a"}"#,
        "\n",
        r#"{"time":"2024-03-05T14:22:02Z","level":"warn","msg":"b"}"#,
        "\n",
        "not json\n",
        "  {\"msg\":\"indented\"}\n",
    );
    for entry in [Entry::ByName, Entry::ByContent] {
        assert_eq!(detect(&lines(text), entry), Some(Styler::JsonLines));
    }
}

#[test]
fn logfmt_is_detected() {
    let text = concat!(
        "time=2024-03-05T14:22:01Z level=info msg=start\n",
        "time=2024-03-05T14:22:02Z level=warn msg=\"slow disk\" took=3s\n",
        "a stray line\n",
    );
    for entry in [Entry::ByName, Entry::ByContent] {
        assert_eq!(detect(&lines(text), entry), Some(Styler::Logfmt));
    }
}

#[test]
fn half_the_lines_must_match() {
    let text = "{\"a\":1}\nplain\nplain\n";
    assert_eq!(detect(&lines(text), Entry::ByName), Some(Styler::Generic));
    assert_eq!(detect(&lines(text), Entry::ByContent), None);
}

#[test]
fn entry_by_content_needs_a_matching_first_line() {
    let text = "# header\n{\"a\":1}\n{\"b\":2}\n";
    assert_eq!(detect(&lines(text), Entry::ByContent), None);
    assert_eq!(detect(&lines(text), Entry::ByName), Some(Styler::JsonLines));
}

#[test]
fn prose_and_code_are_not_structured() {
    let text = concat!(
        "fn main() {\n",
        "    let a = 1; let b = 2; let c = 3;\n",
        "}\n",
        "Some prose, with a=b in it.\n",
    );
    assert_eq!(detect(&lines(text), Entry::ByContent), None);
    let source = include_str!("../src/structured.rs");
    assert_eq!(detect(&lines(source), Entry::ByContent), None);
}

#[test]
fn a_json_line_past_the_cap_is_not_scored_whole() {
    let long = format!("{{\"msg\":\"{}\"}}\n", "x".repeat(CAP));
    let text = long.repeat(3);
    assert_eq!(detect(&lines(&text), Entry::ByContent), None);
}

#[test]
fn malformed_objects_are_not_whole() {
    for line in [
        "{]",
        "{1,2}",
        r#"{"level" "error"}"#,
        r#"{"a":1,}"#,
        r#"{"a":}"#,
        r#"{"a":1}}"#,
        r#"{"a":1 "b":2}"#,
        r#"{"a":01}"#,
        r#"{"a":1.}"#,
        r#"{"a":1e}"#,
        r#"{"a":"\q"}"#,
        r#"{"a":"\u12"}"#,
        "{\"a\":\"\x01\"}",
        r#"{"a":[1,]}"#,
        r#"{"a":[1}"#,
        "{,}",
        r#"{"a" 1}"#,
        r#"{"a":tru}"#,
        r#"{"a":1}x"#,
    ] {
        let (_, facts) = style(&Styler::JsonLines, line);
        assert_ne!(facts.head, Head::Start, "{line}");
        let text = format!("{line}\n{line}\n{line}\n");
        assert_eq!(detect(&lines(&text), Entry::ByContent), None, "{line}");
    }
}

#[test]
fn valid_objects_with_every_token_are_whole() {
    let line = r#" {"a":"\u00e9\n\"","b":[],"c":{},"d":-0.5E+2,"e":[{"f":null}],"g":0} "#;
    let (_, facts) = style(&Styler::JsonLines, line);
    assert_eq!(facts.head, Head::Start);
    let text = format!("{line}\n").repeat(3);
    assert_eq!(
        detect(&lines(&text), Entry::ByContent),
        Some(Styler::JsonLines)
    );
}

#[test]
fn a_malformed_object_is_generic_from_where_it_fails() {
    let line = r#"{"level" "error"} 10.0.0.1"#;
    let (tokens, facts) = style(&Styler::JsonLines, line);
    assert_eq!(
        tokens,
        owned(&[
            (r#""level""#, names::KEY),
            (r#""error""#, names::STRING),
            ("10.0.0.1", names::ADDRESS),
        ])
    );
    assert_eq!(
        facts,
        LineFacts {
            head: Head::Unknown,
            level: None
        }
    );
}
