//! JetBrains' kotlin-lsp marks every `var` `modification` and every `val`
//! `readonly`, on locals, parameters, properties and Java fields alike
//! (`LSKotlinSemanticTokensProvider`: `symbol.isVal -> READONLY else ->
//! MODIFICATION`). So a Kotlin `var` is underlined like a Rust `mut`, and a
//! plain `val` stays a variable instead of turning into a constant: only a
//! `static` member that is never reassigned is one. Another server's
//! `readonly` still means a constant.
//!
//! The fake server serves Kotlin as kotlin-lsp. It is given the `kt`
//! extension as well as the `kotlin` language, because Kotlin's grammar is
//! an extension by default (T427): without the `kotlin` feature the buffer
//! has no language and routes by its extension instead, so listing both
//! routes the file either way.

use super::*;
use fe_config::settings::LspServerSettings;

/// A `var` local, a `val` local, a `static` `val` member, a `static` `var`
/// member, a `var` property, a function and a parameter, in the order they
/// appear.
const LINE: &str = "var mutated = 0; val fixed = 1; val PINNED = 2; var TICKS = 3; \
                    var shown = 4; fun grown(par: Int)";

/// Two names a server that isn't kotlin-lsp marks `readonly` and `static`.
const RUST_LINE: &str = "const KEPT: u8 = 0; static HELD: u8 = 1;";

/// Reloads `s`'s settings with the fake serving Kotlin as kotlin-lsp, in
/// the user's file too, which a trusted root's are read from.
fn serve_kotlin(s: &mut Lsp) {
    s.write_user_settings(
        "[lsp.servers.kotlin-lsp]\nenabled = true\nlanguages = [\"kotlin\", \"kt\"]\n",
    );
    let mut settings = Settings::default();
    settings.lsp.servers.insert(
        "kotlin-lsp".to_owned(),
        LspServerSettings {
            enabled: true,
            languages: Some(vec!["kotlin".to_owned(), "kt".to_owned()]),
            ..LspServerSettings::default()
        },
    );
    let event = SettingsEvent {
        settings: Arc::new(settings),
        previous: Arc::new(Settings::default()),
        diagnostics: Vec::new(),
    };
    let workbench = s.workbench.clone();
    workbench.update(&mut s.cx, |w, cx| w.reload_settings(&event, cx));
    s.draw();
}

/// The modifier bits of a legend extended with kotlin-lsp's modifiers and
/// rust-analyzer's `mutable`.
struct Bits {
    modification: u32,
    readonly: u32,
    is_static: u32,
}

/// The parent's script with `property` in its token types and those
/// modifiers in its legend: `property`'s index, then the bits.
fn script() -> (Script, u32, Bits) {
    let mut script = super::script();
    let init = match &mut script.initialize {
        InitializeReply::Result(init) => init,
        _ => unreachable!(),
    };
    let Some(SemanticTokensServerCapabilities::SemanticTokensOptions(options)) =
        &mut init.capabilities.semantic_tokens_provider
    else {
        unreachable!()
    };
    let legend = &mut options.legend;
    let property = legend.token_types.len() as u32;
    legend.token_types.push(SemanticTokenType::PROPERTY);
    let bit = |legend: &mut SemanticTokensLegend, modifier: SemanticTokenModifier| {
        let at = legend.token_modifiers.len() as u32;
        legend.token_modifiers.push(modifier);
        1 << at
    };
    let modification = bit(legend, SemanticTokenModifier::MODIFICATION);
    let readonly = bit(legend, SemanticTokenModifier::READONLY);
    let is_static = bit(legend, SemanticTokenModifier::STATIC);
    (
        script,
        property,
        Bits {
            modification,
            readonly,
            is_static,
        },
    )
}

/// `line`'s tokens, encoded: each `(name, type, modifiers)` over the name
/// where it starts, in the order given, which must be the order they
/// appear in.
fn encode(line: &str, tokens: &[(&str, u32, u32)]) -> Vec<u32> {
    let mut data = Vec::new();
    let mut last = 0;
    for (name, kind, modifiers) in tokens {
        let start = line
            .find(name)
            .unwrap_or_else(|| panic!("{name} in {line}"));
        assert!(start >= last, "{name} is out of order");
        data.extend([
            0,
            (start - last) as u32,
            name.len() as u32,
            *kind,
            *modifiers,
        ]);
        last = start;
    }
    data
}

/// The `SyntaxUnderline` decorations: bytes and the highlight they are
/// drawn in.
fn underlined(s: &Lsp, editor: &Entity<EditorView>) -> Vec<(std::ops::Range<usize>, String)> {
    editor.read_with(&s.cx, |view, _| {
        let model = view.model();
        let mut found: Vec<_> = (model
            .decorations(0..model.snapshot().text().len())
            .into_iter())
        .filter_map(|item| match item.kind {
            DecorationKind::SyntaxUnderline(name) => Some((item.range, name.to_string())),
            _ => None,
        })
        .collect();
        found.sort_by_key(|(range, _)| range.start);
        found
    })
}

/// `name`'s bytes in `line` with the highlight it is expected in.
fn span(line: &str, name: &str, highlight: &str) -> (std::ops::Range<usize>, String) {
    let start = line.find(name).unwrap();
    (start..start + name.len(), highlight.to_owned())
}

/// `name`'s file open on the fake, focused and drawn, with `data` the
/// answer to the first ask.
fn opened(s: &mut Lsp, name: &str, line: &str, data: Vec<u32>) -> Entity<EditorView> {
    std::fs::write(s.path(name), format!("{line}\n")).unwrap();
    s.fake.set_reply(
        FULL,
        Scripted::now(Reply::Result(json!({ "resultId": "1", "data": data }))),
    );
    s.set_trust(true);
    s.open(name);
    let uri = s.uri(name);
    s.fake
        .wait_for_document(&uri, "didOpen", |r| r.is_some_and(|r| r.open));
    let editor = (s.workbench)
        .read_with(&s.cx, |w, cx| w.active_editor(cx).cloned())
        .unwrap_or_else(|| panic!("{name} is shown"));
    s.cx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
    s.draw();
    s.until("the first ask", |s| {
        s.clock.advance(POLL);
        s.cx.executor().advance_clock(REST);
        !asked(s).is_empty()
    });
    editor
}

#[gpui::test]
fn kotlins_var_is_underlined_and_its_val_stays_a_variable(cx: &mut TestAppContext) {
    let (script, property, bits) = script();
    let mut s = Lsp::with_fake_clock(cx, script, Script::default());
    serve_kotlin(&mut s);
    // `parameter` is 0, `function` 1 and `variable` 2 in the parent's legend.
    let (parameter, function, variable) = (0, 1, 2);
    let data = encode(
        LINE,
        &[
            ("mutated", variable, bits.modification),
            ("fixed", variable, bits.readonly),
            ("PINNED", variable, bits.is_static),
            ("TICKS", variable, bits.is_static | bits.modification),
            ("shown", property, bits.modification),
            ("grown", function, bits.modification),
            ("par", parameter, bits.modification),
        ],
    );
    let editor = opened(&mut s, "src/main.kt", LINE, data);
    s.until("the tokens", |s| painted(s, &editor).len() == 7);

    // The `val` local is a variable, not a constant; the `static` `val`
    // member is one, and the `static` `var` member is not: kotlin-lsp marks
    // what can be reassigned `modification`.
    let at = |name: &str, highlight: &str| span(LINE, name, highlight);
    assert_eq!(
        painted(&s, &editor),
        vec![
            at("mutated", "variable"),
            at("fixed", "variable"),
            at("PINNED", "constant"),
            at("TICKS", "variable"),
            at("shown", "property"),
            at("grown", "function"),
            at("par", "variable.parameter"),
        ]
    );
    // Every `modification` token that holds a value is underlined in its
    // own colour; the function and the two unreassigned names are not.
    assert_eq!(
        underlined(&s, &editor),
        vec![
            at("mutated", "variable"),
            at("TICKS", "variable"),
            at("shown", "property"),
            at("par", "variable.parameter"),
        ]
    );
}

/// Another server's `readonly` and `static` still mean a constant, and
/// neither is underlined: only kotlin-lsp's `readonly` is a `val`. With the
/// settings left alone, `src/main.rs` is on the fake as rust-analyzer, as
/// it is for the rest of this module's tests.
#[gpui::test]
fn another_servers_readonly_variable_is_still_a_constant(cx: &mut TestAppContext) {
    let (script, _, bits) = script();
    let mut s = Lsp::with_fake_clock(cx, script, Script::default());
    let variable = 2;
    let data = encode(
        RUST_LINE,
        &[
            ("KEPT", variable, bits.readonly),
            ("HELD", variable, bits.is_static),
        ],
    );
    let editor = opened(&mut s, "src/main.rs", RUST_LINE, data);
    s.until("the tokens", |s| painted(s, &editor).len() == 2);
    let at = |name: &str, highlight: &str| span(RUST_LINE, name, highlight);
    assert_eq!(
        painted(&s, &editor),
        vec![at("KEPT", "constant"), at("HELD", "constant")]
    );
    assert_eq!(underlined(&s, &editor), vec![]);
}
