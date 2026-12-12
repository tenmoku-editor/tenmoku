//! A find bar's regex explained part by part ([`explain`]), its error with
//! where in the pattern it is ([`Located`]), the matching rules the bar
//! adds ([`rules`]), and a match's capture groups ([`Pattern::groups_at`])
//! with the replacement's references to groups the pattern lacks
//! ([`missing_groups`]), for the find bar's regex help.
//!
//! The pattern is the `regex` crate's syntax, as [`Pattern::from_query`]
//! takes it with Regex on, parsed with `regex_syntax`'s span-carrying AST.
//! Each [`Part`] is one plain sentence from fe-vim's catalogue.

use std::ops::Range;

use fe_text::Text;
use kiln_l10n::tr;
use regex_syntax::ast::{
    self, Assertion, AssertionKind, Ast, ClassAscii, ClassAsciiKind, ClassBracketed, ClassPerl,
    ClassPerlKind, ClassSet, ClassSetBinaryOpKind, ClassSetItem, ClassUnicode, ClassUnicodeKind,
    ClassUnicodeOpKind, Flag, Flags, FlagsItemKind, GroupKind, RepetitionKind, RepetitionRange,
    Span,
};

use super::{Deadline, Engine, FindQuery, Pattern, replace::Replacement};

/// One part of a pattern, explained.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    /// Its bytes in the pattern. A group, an alternation or a repetition of
    /// more than one thing is a header over the parts inside it, its span
    /// the whole of it.
    pub span: Range<usize>,
    /// How many headers it is under.
    pub depth: u32,
    /// The capture group it heads, if it's a capturing group's header.
    pub group: Option<Group>,
    /// It in a plain sentence, in the active locale.
    pub text: String,
}

/// A capturing group, as a header names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Group {
    Number(u32),
    Named { number: u32, name: String },
}

/// A pattern's error and where it is: `span`, bytes of the pattern.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Located {
    pub message: String,
    pub span: Range<usize>,
}

/// `pattern`'s parts in pattern order, a header before the parts under it;
/// or its first error, as `regex` would refuse it (a syntax error, or a
/// class or property it doesn't know), with where it is.
pub fn explain(pattern: &str) -> Result<Vec<Part>, Located> {
    let located = |message: String, span: &Span| Located {
        message,
        span: span.start.offset..span.end.offset,
    };
    let ast = ast::parse::Parser::new()
        .parse(pattern)
        .map_err(|error| located(error.kind().to_string(), error.span()))?;
    regex_syntax::hir::translate::Translator::new()
        .translate(pattern, &ast)
        .map_err(|error| located(error.kind().to_string(), error.span()))?;
    let mut parts = Vec::new();
    walk(&ast, 0, &mut parts);
    Ok(parts)
}

/// The rules the find bar matches `query`'s pattern by, which no part of it
/// says: one row at a time, case, and whole words.
pub fn rules(query: &FindQuery) -> Vec<String> {
    let mut rules = vec![tr!("vim-regex-rule-rows").into()];
    rules.push(match query.match_case {
        true => tr!("vim-regex-rule-match-case").into(),
        false => tr!("vim-regex-rule-ignore-case").into(),
    });
    if query.whole_word {
        rules.push(tr!("vim-regex-rule-whole-word").into());
    }
    rules
}

fn span_of(span: &Span) -> Range<usize> {
    span.start.offset..span.end.offset
}

fn push(parts: &mut Vec<Part>, span: &Span, depth: u32, text: String) {
    parts.push(Part {
        span: span_of(span),
        depth,
        group: None,
        text,
    });
}

/// Adds `ast`'s parts at `depth`.
fn walk(ast: &Ast, depth: u32, parts: &mut Vec<Part>) {
    if let Some(text) = atom(ast) {
        push(parts, ast.span(), depth, text);
        return;
    }
    match ast {
        Ast::Flags(set) => {
            let text = tr!("vim-regex-flags", flags = flags(&set.flags)).into();
            push(parts, &set.span, depth, text);
        }
        Ast::Concat(concat) => {
            let mut asts = concat.asts.iter().peekable();
            while let Some(ast) = asts.next() {
                let Ast::Literal(first) = ast else {
                    walk(ast, depth, parts);
                    continue;
                };
                // A run of literals is one part, the text.
                let mut text = String::from(first.c);
                let mut end = first.span.end.offset;
                while let Some(Ast::Literal(next)) = asts.peek() {
                    text.push(next.c);
                    end = next.span.end.offset;
                    asts.next();
                }
                parts.push(Part {
                    span: first.span.start.offset..end,
                    depth,
                    group: None,
                    text: literal(&text),
                });
            }
        }
        Ast::Alternation(alternation) => {
            push(
                parts,
                &alternation.span,
                depth,
                tr!("vim-regex-either").into(),
            );
            for (ix, branch) in alternation.asts.iter().enumerate() {
                if ix > 0 {
                    // The `|` between this branch and the one before.
                    let before = alternation.asts[ix - 1].span().end.offset;
                    parts.push(Part {
                        span: before..branch.span().start.offset,
                        depth: depth + 1,
                        group: None,
                        text: tr!("vim-regex-or").into(),
                    });
                }
                walk(branch, depth + 1, parts);
            }
        }
        Ast::Group(group) => {
            let (text, named) = match &group.kind {
                GroupKind::CaptureIndex(number) => (
                    tr!("vim-regex-group", number = *number).into(),
                    Some(Group::Number(*number)),
                ),
                GroupKind::CaptureName { name, .. } => (
                    tr!(
                        "vim-regex-group-named",
                        number = name.index,
                        name = name.name.as_str()
                    )
                    .into(),
                    Some(Group::Named {
                        number: name.index,
                        name: name.name.clone(),
                    }),
                ),
                GroupKind::NonCapturing(set) if set.items.is_empty() => {
                    (tr!("vim-regex-group-plain").into(), None)
                }
                GroupKind::NonCapturing(set) => (
                    tr!("vim-regex-group-flags", flags = flags(set)).into(),
                    None,
                ),
            };
            parts.push(Part {
                span: span_of(&group.span),
                depth,
                group: named,
                text,
            });
            walk(&group.ast, depth + 1, parts);
        }
        Ast::Repetition(repetition) => {
            let times = times(&repetition.op.kind);
            let text = match repetition.greedy {
                true => tr!("vim-regex-repeated-header", times = times),
                false => tr!("vim-regex-repeated-header-lazy", times = times),
            };
            push(parts, &repetition.span, depth, text.into());
            walk(&repetition.ast, depth + 1, parts);
        }
        // Atoms, said above.
        _ => {}
    }
}

/// The sentence for `ast` if it's one part with nothing under it: a
/// literal, `.`, a class, an assertion, nothing, or a repetition of one of
/// those.
fn atom(ast: &Ast) -> Option<String> {
    Some(match ast {
        Ast::Empty(_) => tr!("vim-regex-nothing").into(),
        Ast::Literal(literal_ast) => literal(&literal_ast.c.to_string()),
        Ast::Dot(_) => tr!("vim-regex-any").into(),
        Ast::Assertion(assertion) => self::assertion(assertion),
        Ast::ClassPerl(class) => perl(class),
        Ast::ClassUnicode(class) => unicode(class),
        Ast::ClassBracketed(class) => bracketed(class),
        Ast::Repetition(repetition) => {
            let what = atom(&repetition.ast)?;
            let times = times(&repetition.op.kind);
            match repetition.greedy {
                true => tr!("vim-regex-repeated", what = what, times = times).into(),
                false => tr!("vim-regex-repeated-lazy", what = what, times = times).into(),
            }
        }
        _ => return None,
    })
}

/// "the text `foo`", with control characters escaped.
fn literal(text: &str) -> String {
    let shown: String = text
        .chars()
        .map(|ch| match ch.is_control() {
            true => ch.escape_debug().to_string(),
            false => ch.to_string(),
        })
        .collect();
    tr!("vim-regex-text", text = shown).into()
}

fn times(kind: &RepetitionKind) -> String {
    match kind {
        RepetitionKind::ZeroOrOne => tr!("vim-regex-times-optional"),
        RepetitionKind::ZeroOrMore => tr!("vim-regex-times-zero-or-more"),
        RepetitionKind::OneOrMore => tr!("vim-regex-times-one-or-more"),
        RepetitionKind::Range(RepetitionRange::Exactly(n)) => {
            tr!("vim-regex-times-exactly", n = *n)
        }
        RepetitionKind::Range(RepetitionRange::AtLeast(n)) => {
            tr!("vim-regex-times-at-least", n = *n)
        }
        RepetitionKind::Range(RepetitionRange::Bounded(min, max)) => {
            tr!("vim-regex-times-between", min = *min, max = *max)
        }
    }
    .into()
}

fn assertion(assertion: &Assertion) -> String {
    match assertion.kind {
        AssertionKind::StartLine => tr!("vim-regex-start-line"),
        AssertionKind::EndLine => tr!("vim-regex-end-line"),
        AssertionKind::StartText => tr!("vim-regex-start-text"),
        AssertionKind::EndText => tr!("vim-regex-end-text"),
        AssertionKind::WordBoundary => tr!("vim-regex-word-boundary"),
        AssertionKind::NotWordBoundary => tr!("vim-regex-not-word-boundary"),
        AssertionKind::WordBoundaryStart | AssertionKind::WordBoundaryStartAngle => {
            tr!("vim-regex-word-start")
        }
        AssertionKind::WordBoundaryEnd | AssertionKind::WordBoundaryEndAngle => {
            tr!("vim-regex-word-end")
        }
        AssertionKind::WordBoundaryStartHalf => tr!("vim-regex-word-start-half"),
        AssertionKind::WordBoundaryEndHalf => tr!("vim-regex-word-end-half"),
    }
    .into()
}

fn perl(class: &ClassPerl) -> String {
    match (&class.kind, class.negated) {
        (ClassPerlKind::Digit, false) => tr!("vim-regex-digit"),
        (ClassPerlKind::Digit, true) => tr!("vim-regex-not-digit"),
        (ClassPerlKind::Space, false) => tr!("vim-regex-space"),
        (ClassPerlKind::Space, true) => tr!("vim-regex-not-space"),
        (ClassPerlKind::Word, false) => tr!("vim-regex-word"),
        (ClassPerlKind::Word, true) => tr!("vim-regex-not-word"),
    }
    .into()
}

fn unicode(class: &ClassUnicode) -> String {
    let name = match &class.kind {
        ClassUnicodeKind::OneLetter(letter) => letter.to_string(),
        ClassUnicodeKind::Named(name) => name.clone(),
        ClassUnicodeKind::NamedValue { op, name, value } => {
            let op = match op {
                ClassUnicodeOpKind::Colon => ":",
                ClassUnicodeOpKind::Equal => "=",
                ClassUnicodeOpKind::NotEqual => "!=",
            };
            format!("{name}{op}{value}")
        }
    };
    match class.negated {
        false => tr!("vim-regex-unicode", class = name),
        true => tr!("vim-regex-not-unicode", class = name),
    }
    .into()
}

fn ascii(class: &ClassAscii) -> String {
    let name = match class.kind {
        ClassAsciiKind::Alnum => "alnum",
        ClassAsciiKind::Alpha => "alpha",
        ClassAsciiKind::Ascii => "ascii",
        ClassAsciiKind::Blank => "blank",
        ClassAsciiKind::Cntrl => "cntrl",
        ClassAsciiKind::Digit => "digit",
        ClassAsciiKind::Graph => "graph",
        ClassAsciiKind::Lower => "lower",
        ClassAsciiKind::Print => "print",
        ClassAsciiKind::Punct => "punct",
        ClassAsciiKind::Space => "space",
        ClassAsciiKind::Upper => "upper",
        ClassAsciiKind::Word => "word",
        ClassAsciiKind::Xdigit => "xdigit",
    };
    match class.negated {
        false => tr!("vim-regex-ascii", class = name),
        true => tr!("vim-regex-not-ascii", class = name),
    }
    .into()
}

/// "one character of: `a` to `z`, a digit".
fn bracketed(class: &ClassBracketed) -> String {
    let items = set(&class.kind);
    match class.negated {
        false => tr!("vim-regex-set", items = items),
        true => tr!("vim-regex-not-set", items = items),
    }
    .into()
}

/// What a bracketed class's set holds, as a list.
fn set(set: &ClassSet) -> String {
    match set {
        ClassSet::Item(item) => self::item(item),
        ClassSet::BinaryOp(op) => {
            let (left, right) = (self::set(&op.lhs), self::set(&op.rhs));
            match op.kind {
                ClassSetBinaryOpKind::Intersection => {
                    tr!("vim-regex-set-and", left = left, right = right)
                }
                ClassSetBinaryOpKind::Difference => {
                    tr!("vim-regex-set-minus", left = left, right = right)
                }
                ClassSetBinaryOpKind::SymmetricDifference => {
                    tr!("vim-regex-set-either", left = left, right = right)
                }
            }
            .into()
        }
    }
}

fn item(item: &ClassSetItem) -> String {
    let char = |ch: char| tr!("vim-regex-char", char = ch.escape_debug().to_string()).into();
    match item {
        ClassSetItem::Empty(_) => String::new(),
        ClassSetItem::Literal(literal) => char(literal.c),
        ClassSetItem::Range(range) => tr!(
            "vim-regex-char-range",
            from = char(range.start.c),
            to = char(range.end.c)
        )
        .into(),
        ClassSetItem::Ascii(class) => ascii(class),
        ClassSetItem::Unicode(class) => unicode(class),
        ClassSetItem::Perl(class) => perl(class),
        ClassSetItem::Bracketed(class) => bracketed(class),
        ClassSetItem::Union(union) => (union.items.iter())
            .map(self::item)
            .filter(|item| !item.is_empty())
            .collect::<Vec<_>>()
            .join(", "),
    }
}

/// `(?i)` and the like's flags as words: "ignoring case, with `.` matching
/// line breaks".
fn flags(flags: &Flags) -> String {
    let mut negated = false;
    let mut said = Vec::new();
    for item in &flags.items {
        let flag = match item.kind {
            FlagsItemKind::Negation => {
                negated = true;
                continue;
            }
            FlagsItemKind::Flag(flag) => flag,
        };
        said.push(String::from(match (flag, negated) {
            (Flag::CaseInsensitive, false) => tr!("vim-regex-flag-i"),
            (Flag::CaseInsensitive, true) => tr!("vim-regex-flag-not-i"),
            (Flag::MultiLine, false) => tr!("vim-regex-flag-m"),
            (Flag::MultiLine, true) => tr!("vim-regex-flag-not-m"),
            (Flag::DotMatchesNewLine, false) => tr!("vim-regex-flag-s"),
            (Flag::DotMatchesNewLine, true) => tr!("vim-regex-flag-not-s"),
            (Flag::SwapGreed, false) => tr!("vim-regex-flag-swap-greed"),
            (Flag::SwapGreed, true) => tr!("vim-regex-flag-not-swap-greed"),
            (Flag::Unicode, false) => tr!("vim-regex-flag-unicode"),
            (Flag::Unicode, true) => tr!("vim-regex-flag-not-unicode"),
            (Flag::CRLF, false) => tr!("vim-regex-flag-crlf"),
            (Flag::CRLF, true) => tr!("vim-regex-flag-not-crlf"),
            (Flag::IgnoreWhitespace, false) => tr!("vim-regex-flag-x"),
            (Flag::IgnoreWhitespace, true) => tr!("vim-regex-flag-not-x"),
        }));
    }
    said.join(", ")
}

/// A group a replacement refers to (`$3`, `${3}` or `${name}`), as
/// [`super::replace::Replacement::parse`] reads it with Regex on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reference {
    Number(usize),
    Name(String),
}

/// The groups `template`, a replacement with Regex on, refers to that
/// `pattern` hasn't got, in the template's order, each once: they expand to
/// nothing.
pub fn missing_groups(pattern: &Pattern, template: &str) -> Vec<Reference> {
    let Engine::Regex { regex, .. } = &pattern.engine else {
        return Vec::new();
    };
    let mut missing = Vec::new();
    for reference in Replacement::parse(template, true).references() {
        let found = match &reference {
            Reference::Number(number) => *number < regex.captures_len(),
            Reference::Name(name) => regex.capture_names().any(|n| n == Some(name.as_str())),
        };
        if !found && !missing.contains(&reference) {
            missing.push(reference);
        }
    }
    missing
}

impl Pattern {
    /// The capture groups of the match exactly at `range`, if it's one this
    /// pattern finds ([`Pattern::replacement_at`]'s rule, through the same
    /// [`Pattern::exactly_at`]: a match a search steps over or rejects has
    /// none): each as a replacement names it, `$1` or, named, `${year}`,
    /// with its range in `text`, `None` if it took no part. `None` too if
    /// `deadline` passed first, which it then says, so a host looking in
    /// the background can stop it.
    pub fn groups_at(
        &self,
        text: &Text,
        range: Range<usize>,
        deadline: &Deadline,
    ) -> Option<Vec<(String, Option<Range<usize>>)>> {
        let Engine::Regex { regex, .. } = &self.engine else {
            return None;
        };
        self.exactly_at(text, range, deadline, |matches, start, _| {
            (regex.capture_names().enumerate().skip(1))
                .map(|(number, name)| {
                    let named = match name {
                        Some(name) => format!("${{{name}}}"),
                        None => format!("${number}"),
                    };
                    let at = matches.group(number);
                    (named, at.map(|at| start + at.start..start + at.end))
                })
                .collect()
        })
    }
}
