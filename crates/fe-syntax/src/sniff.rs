//! Telling XML and JSON by how a file starts, for files nothing else names,
//! Objective-C from MATLAB in a `.m` file, Puppet from Pascal in a `.pp`
//! one, and a Go template from HTML in a `.html` one.

use crate::language::built_in_name;

/// How much of the text the sniff reads.
const SNIFF_BYTES: usize = 512;

/// The language a buffer's content says it is, for one whose path names no
/// language ([`detect_language`](crate::detect_language) asks only then): XML
/// for an element, after any comments, whose closing tag or a `/>` is in the
/// first [`SNIFF_BYTES`] of `text_start`, but not `<html`; JSON for `{` then
/// `"` or `}`, or `[` then `{`, `"`, a digit, `-` or `]`, past whitespace.
/// Only languages compiled in count. When unsure, `None`.
pub(crate) fn language_name_by_content(text_start: &str) -> Option<&'static str> {
    let head = head(text_start);
    let text = head.trim_start_matches(|c: char| c == '\u{feff}' || c.is_whitespace());
    let language = if is_json(text) {
        "json"
    } else if is_xml(text) {
        "xml"
    } else {
        return None;
    };
    built_in_name(language)
}

/// Which of the two languages that claim `.m` a file's start says it is:
/// `objc` or `matlab`, by the first [`SNIFF_BYTES`] of `text_start`, or `None`
/// when unsure. A line's start, past its indent and any `/* */` comment
/// closed on it, is what counts, and text inside a block comment doesn't: a
/// C one, opened anywhere on a line outside a string (and, once the text
/// looks like MATLAB, before a `%`), or a MATLAB `%{` `%}` one, nested.
///
/// Objective-C when a line starts with a preprocessor directive (`#import`,
/// `#include`, `#define`) or an `@` keyword ([`OBJC_KEYWORDS`]) anywhere, or
/// with a `//` or `/*` comment before any MATLAB marker. Else MATLAB when one
/// starts with a MATLAB marker: `function` declaring one (`function f`,
/// `function y = f(x)`, `function [a, b] = f`, `function[y] = f`),
/// `classdef`, a `%` comment, `clc`, `clear`, `close all`, `format long` or
/// `short` (`clear` also with an option, `clear -all`), an `end` closing an `if`, `for`, `while`, `switch` or `function`
/// opened before it, or `disp(` or `fprintf(` with a `%` format.
pub(crate) fn language_name_for_m_file(text_start: &str) -> Option<&'static str> {
    let head = head(text_start).trim_start_matches('\u{feff}');
    let mut saw_matlab = false;
    let mut opened = false;
    let mut in_c_comment = false;
    // How many `%{` comments the line is in.
    let mut matlab_comments = 0usize;
    for line in head.lines() {
        let mut text = line.trim_start();
        if matlab_comments > 0 {
            match text.trim_end() {
                "%{" => matlab_comments += 1,
                "%}" => matlab_comments -= 1,
                _ => {}
            }
            continue;
        }
        if in_c_comment {
            let Some(end) = text.find("*/") else {
                continue;
            };
            in_c_comment = false;
            text = text[end + 2..].trim_start();
        }
        // Past `/* */` comments closed on this line, to what follows.
        while let Some(comment) = text.strip_prefix("/*") {
            if !saw_matlab {
                return Some("objc");
            }
            match comment.find("*/") {
                Some(end) => text = comment[end + 2..].trim_start(),
                None => {
                    in_c_comment = true;
                    text = "";
                }
            }
        }
        if text.starts_with("//") {
            if !saw_matlab {
                return Some("objc");
            }
            continue;
        }
        if is_objc_line(text) {
            return Some("objc");
        }
        if text.trim_end() == "%{" {
            matlab_comments = 1;
            saw_matlab = true;
            continue;
        }
        let word = leading_word(text);
        let rest = &text[word.len()..];
        if is_matlab_line(text, word, rest, opened) {
            saw_matlab = true;
        }
        if matches!(word, "if" | "for" | "while" | "switch" | "function")
            && rest.starts_with([' ', '\t', '(', '['])
        {
            opened = true;
        }
        // A `%` line is a MATLAB comment, `/*` and all.
        if !in_c_comment && !text.starts_with('%') {
            in_c_comment = c_comment_left_open(text, saw_matlab);
        }
    }
    saw_matlab.then_some("matlab")
}

/// Whether `code`, a line's text, leaves a `/*` comment open at its end: one
/// outside a string, quoted by `"` or `'` with `\` escapes, before any `//`
/// and any MATLAB `%` comment: any `%` when `percent_comments`, else one
/// that isn't C's modulo, which is after an operand in a C-looking statement
/// ([`is_c_statement`]).
fn c_comment_left_open(code: &str, percent_comments: bool) -> bool {
    let modulo_possible = !percent_comments && is_c_statement(code);
    let mut chars = code.chars().peekable();
    let mut quote = None;
    // The last character outside a string and whitespace, whether it ends
    // an operand (`a`, `)`, a string, `a++`), and whether the one before it
    // did, for `++` and `--`.
    let mut last = None;
    let mut operand = false;
    let mut before_last = false;
    while let Some(c) = chars.next() {
        let before = (last, operand, before_last);
        if quote.is_none() && !c.is_whitespace() {
            let ends = c.is_alphanumeric()
                || matches!(c, '_' | ')' | ']' | '"' | '\'')
                || (matches!(c, '+' | '-') && last == Some(c) && before_last);
            before_last = operand;
            operand = ends;
            last = Some(c);
        }
        match (quote, c) {
            (Some(_), '\\') => {
                chars.next();
            }
            (Some(open), c) if c == open => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '%') if !(modulo_possible && before.1) => {
                return false;
            }
            (None, '/') => match chars.peek() {
                Some('/') => return false,
                Some('*') => {
                    chars.next();
                    // A comment between operands is no operand.
                    (last, operand, before_last) = before;
                    // To the comment's `*/`, if it's on this line.
                    let mut star = false;
                    loop {
                        match chars.next() {
                            None => return true,
                            Some('/') if star => break,
                            Some(c) => star = c == '*',
                        }
                    }
                }
                _ => {}
            },
            (None, _) => {}
        }
    }
    false
}

/// The words that start a C declaration or statement, which MATLAB's
/// statements don't.
const C_STATEMENT_WORDS: &[&str] = &[
    "int",
    "long",
    "short",
    "char",
    "float",
    "double",
    "unsigned",
    "signed",
    "void",
    "const",
    "static",
    "extern",
    "volatile",
    "register",
    "bool",
    "BOOL",
    "id",
    "NSInteger",
    "NSUInteger",
    "CGFloat",
    "size_t",
    "struct",
    "enum",
    "return",
];

/// MATLAB statements and commands that can be followed by a name.
const MATLAB_WORDS: &[&str] = &[
    "function",
    "classdef",
    "clear",
    "close",
    "format",
    "hold",
    "global",
    "persistent",
    "end",
    "if",
    "for",
    "while",
    "switch",
    "case",
    "else",
    "elseif",
    "disp",
    "fprintf",
    "clc",
];

/// Whether `code` looks like a C statement, not a MATLAB one: it starts with
/// a C type or keyword ([`C_STATEMENT_WORDS`], or a `_t` type), or declares
/// a name, `Type name =`, `Type name[`, `Type *name`.
fn is_c_statement(code: &str) -> bool {
    let code = code.trim_start();
    let word = leading_word(code);
    if C_STATEMENT_WORDS.contains(&word) || (word.len() > 2 && word.ends_with("_t")) {
        // Not a MATLAB assignment to a variable of that name.
        let after = code[word.len()..].trim_start();
        // `return (a) % b` is C; `id(1) = 1` and `id{2} = 1` are not.
        return word == "return"
            || !(after.starts_with(['.', '(', '{'])
                || (after.starts_with('=') && !after.starts_with("==")));
    }
    if word.is_empty() || MATLAB_WORDS.contains(&word) {
        return false;
    }
    let rest = &code[word.len()..];
    let name = rest.trim_start_matches([' ', '\t', '*']);
    if name.len() == rest.len() || !name.starts_with(|c: char| c.is_alphabetic() || c == '_') {
        return false;
    }
    let after = name[leading_word(name).len()..].trim_start();
    rest.trim_start().starts_with('*') || after.starts_with(['=', '['])
}

/// The `@` keywords that start an Objective-C line.
const OBJC_KEYWORDS: &[&str] = &[
    "interface",
    "implementation",
    "protocol",
    "class",
    "end",
    "property",
    "synthesize",
    "autoreleasepool",
    "import",
];

/// The preprocessor directives that start an Objective-C line.
const OBJC_DIRECTIVES: &[&str] = &["import", "include", "define"];

/// A line, past its indent, starting with an Objective-C directive or `@`
/// keyword, the word ending there.
fn is_objc_line(text: &str) -> bool {
    let starts = |prefix: char, words: &[&str]| {
        text.strip_prefix(prefix)
            .is_some_and(|rest| words.contains(&leading_word(rest)))
    };
    starts('#', OBJC_DIRECTIVES) || starts('@', OBJC_KEYWORDS)
}

/// A line, past its indent, starting with a MATLAB marker: see
/// [`language_name_for_m_file`]. `word` is its leading word and `rest` what
/// follows it; `opened` is whether a block was opened before it.
fn is_matlab_line(text: &str, word: &str, rest: &str, opened: bool) -> bool {
    let next_word = || leading_word(rest.trim_start());
    let ends_statement = || {
        let rest = rest.trim_start();
        rest.is_empty() || rest.starts_with([';', ',', '%'])
    };
    if text.starts_with('%') {
        return true;
    }
    match word {
        // A name after a space, which may be an output before ` = `, a `[`
        // list of them, or `=`, as the spec lists them.
        "function" => {
            let after = rest.trim_start();
            after.starts_with(['[', '='])
                || (after.len() < rest.len()
                    && after.starts_with(|c: char| c.is_ascii_alphabetic()))
        }
        "classdef" => rest.starts_with([' ', '\t', '(']),
        "clc" => ends_statement(),
        // `clear`, `clear all`, `clear x y`; not a call or an assignment.
        "clear" => {
            ends_statement()
                || (rest.starts_with([' ', '\t'])
                    && (!next_word().is_empty() || is_clear_option(rest.trim_start())))
        }
        "close" => rest.starts_with([' ', '\t']) && next_word() == "all",
        "format" => rest.starts_with([' ', '\t']) && matches!(next_word(), "long" | "short"),
        "end" => opened && ends_statement(),
        "disp" => rest
            .strip_prefix('(')
            .is_some_and(|args| has_percent_format(args, false)),
        "fprintf" => rest
            .strip_prefix('(')
            .is_some_and(|args| has_percent_format(args, true)),
        _ => false,
    }
}

/// Whether `text` starts with a `clear` option, `-` and a letter.
fn is_clear_option(text: &str) -> bool {
    text.strip_prefix('-')
        .is_some_and(|option| option.starts_with(|c: char| c.is_ascii_alphabetic()))
}

/// A MATLAB format in the arguments `args` of `disp(` or `fprintf(`: a
/// double-quoted string first, or first in a `sprintf(` first, or a
/// single-quoted string with a `%` in it anywhere in the call. For
/// `fprintf(`, `c_char_literals` says, one after the first argument that is
/// a C character literal, one character or a `\` and one (`'%'`, `'\%'`),
/// doesn't count: C's first argument is a stream, as in
/// `fprintf(stderr, "%c", '%')`. Only the call counts: the scan ends at its
/// `)`, or at a comment (`%`, `//`, `/*`) outside a string, and skips
/// double-quoted ones.
fn has_percent_format(args: &str, c_char_literals: bool) -> bool {
    let first = args.trim_start();
    let first = first.strip_prefix("sprintf(").unwrap_or(first).trim_start();
    if first
        .strip_prefix('"')
        .is_some_and(|string| double_quoted(string).contains('%'))
    {
        return true;
    }
    let mut depth = 0usize;
    let mut first_argument = true;
    // Where the first argument starts, as an offset in `args`.
    let first_at = args.len() - first.len();
    let mut chars = args.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        match c {
            '"' => {
                while let Some((_, c)) = chars.next() {
                    match c {
                        '\\' => {
                            chars.next();
                        }
                        '"' if chars.next_if(|&(_, c)| c == '"').is_none() => break,
                        _ => {}
                    }
                }
            }
            '\'' => {
                // C's `'\''`: an escape and a closing quote.
                let mut ahead = chars.clone().map(|(_, c)| c);
                if c_char_literals
                    && !first_argument
                    && ahead.next() == Some('\\')
                    && ahead.next().is_some()
                    && ahead.next() == Some('\'')
                    // Not the start of a longer MATLAB string, `'\'' %d'`:
                    // the argument ends there, or no `'` closes one.
                    && {
                        let rest: String = ahead.collect();
                        rest.trim_start().is_empty()
                            || rest.trim_start().starts_with([',', ')'])
                            || !rest.contains('\'')
                    }
                {
                    chars.nth(2);
                    continue;
                }
                let mut string = String::new();
                while let Some((_, c)) = chars.next() {
                    if c == '\'' && chars.next_if(|&(_, c)| c == '\'').is_none() {
                        break;
                    }
                    string.push(c);
                }
                let len = string.chars().count();
                let char_literal = c_char_literals
                    && !first_argument
                    && (len == 1 || (len == 2 && string.starts_with('\\')));
                // C's first argument is a stream: a format there is the
                // whole of it.
                let whole = at == first_at
                    && chars
                        .clone()
                        .map(|(_, c)| c)
                        .find(|c| !c.is_whitespace())
                        .is_none_or(|c| matches!(c, ',' | ')'));
                let stream = c_char_literals && first_argument && !whole;
                if string.contains('%') && !char_literal && !stream {
                    return true;
                }
            }
            ',' if depth == 0 => first_argument = false,
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => match depth.checked_sub(1) {
                Some(outer) => depth = outer,
                None => return false,
            },
            '%' => return false,
            '/' if matches!(chars.peek(), Some((_, '/' | '*'))) => return false,
            _ => {}
        }
    }
    false
}

/// The text of a MATLAB double-quoted string, from just after its opening
/// `"` in `string`, to its end or the end of `string`: `""` is a `"` in it.
fn double_quoted(string: &str) -> String {
    let mut text = String::new();
    let mut chars = string.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '"' && chars.next_if_eq(&'"').is_none() {
            break;
        }
        text.push(c);
    }
    text
}

/// Which of the two languages that claim `.pp` a file's start says it is:
/// `puppet` or `pascal`, by the first [`SNIFF_BYTES`] of `text_start`, or
/// `None` when unsure.
///
/// One tokenizer ([`PpLexer`]) reads the text for both languages, so each
/// character is code, a string or a comment for both: text in a comment or
/// string of either language neither opens a string or comment nor counts as
/// a signal. Pascal's signals ([`pascal_line`]) are looked for in a line's
/// code; Puppet's ([`puppet_line`]) in its code and the strings opened on it
/// (comments and strings from earlier lines read as spaces, so what follows
/// a comment's end may still start a line), and a collector
/// ([`has_collector`]) anywhere in its code. The first line with a strong
/// signal decides, Puppet's checked first; with none, weak signals of one
/// side only do (see [`PpLexer`]). Puppet's words are matched exactly,
/// Pascal's in any ASCII case.
///
/// A text with `\'` is read with Pascal's literal `\`, as in
/// `WriteLn('C:\'); x := 1;`, if that reading is plausible: each `'` it
/// closes that Puppet's escapes wouldn't is followed on its line by `)`,
/// `]`, `;`, `,` or `+`, and no string is left open at the end of what's
/// read. Else with Puppet's `\` escapes, so the contents of a string like
/// `notice('it\'` then `begin`, closed or past what's read, aren't signals.
///
/// Known limits:
/// - a `{` after `(`, `,` or `[` is a comment that says neither language,
///   so a Puppet hash there hides its body: `create_resources('file', {`
///   then `'/tmp/x' => {},` then `})` is unsure;
/// - a `{` after a name that isn't one of [`PASCAL_BRACE_WORDS`] opens a
///   Puppet block, so a Pascal comment there is code: `end else {` then
///   `include foo` then `}` is Puppet;
/// - a `{` that starts a line is a Pascal comment, so a Puppet `class foo`
///   with its `{` on the next line, the body in that comment, is Pascal;
/// - a `#` then a digit with no code before it on its line, or spaced from
///   code that doesn't expect a value (see [`PpLexer`]), is a comment that
///   says neither language, so a Pascal line of character codes says
///   nothing.
pub(crate) fn language_name_for_pp_file(text_start: &str) -> Option<&'static str> {
    let head = head(text_start).trim_start_matches('\u{feff}');
    let lines: Vec<Vec<char>> = head.lines().map(|line| line.chars().collect()).collect();
    let read = |literal: bool| {
        let mut lexer = PpLexer {
            literal,
            ..PpLexer::default()
        };
        let classes: Vec<Vec<Lexed>> = lines.iter().map(|line| lexer.line(line)).collect();
        (lexer, classes)
    };
    let (mut lexer, mut classes) = read(false);
    if head.contains("\\'") {
        let (literal, literal_classes) = read(true);
        if !literal.implausible && !matches!(literal.open, PpOpen::String(_)) {
            (lexer, classes) = (literal, literal_classes);
        }
    }
    for (chars, classes) in lines.iter().zip(classes) {
        let mut puppet_text = String::with_capacity(chars.len());
        let mut code = String::with_capacity(chars.len());
        for (&c, class) in chars.iter().zip(classes) {
            puppet_text.push(if matches!(class, Lexed::Code | Lexed::Text) {
                c
            } else {
                ' '
            });
            code.push(if class == Lexed::Code { c } else { ' ' });
        }
        if puppet_line(puppet_text.trim_start()) || has_collector(&code) {
            return Some("puppet");
        }
        if pascal_line(code.trim_start()) {
            return Some("pascal");
        }
    }
    match (lexer.weak_puppet, lexer.weak_pascal) {
        (true, false) => Some("puppet"),
        (false, true) => Some("pascal"),
        _ => None,
    }
}

/// What [`PpLexer`] reads a character as.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Lexed {
    Code,
    /// In a string (or a Puppet regex) opened on this line.
    Text,
    /// In a Puppet string opened on an earlier line.
    CarriedText,
    Comment,
}

/// What [`PpLexer`] is in at a line's end, carried to the next.
#[derive(Clone, Copy, PartialEq, Default, Debug)]
enum PpOpen {
    #[default]
    Code,
    /// A string quoted by this character (or a Puppet `/regex/`).
    String(char),
    /// Puppet's `/* */` comment.
    Block,
    /// Pascal's `(* *)` comment.
    Paren,
    /// Pascal's `{ }` comment, and whether it's a weak Pascal signal once
    /// its `}` is read.
    Brace { says_pascal: bool },
}

/// Pascal words after which a `{` opens a comment, not a Puppet block, in
/// any ASCII case.
const PASCAL_BRACE_WORDS: &[&str] = &[
    "begin", "end", "then", "do", "of", "repeat", "try", "finally", "except", "var", "const",
    "type",
];

/// The one reading of a `.pp` file's text for both Puppet and Pascal, line by
/// line, carrying comments and Puppet's strings from line to line:
///
/// - Puppet's `#` comment to the line's end, unless the `#` starts Pascal
///   character codes ([`is_char_code`]) after code on its line, either
///   touching it or after one of `([,+-=<>:`, as in `WriteLn(#13);` or
///   `'a' + #$0D;`, which are code;
/// - Pascal's `//` comment to the line's end;
/// - Puppet's `/* */` and Pascal's `(* *)` comments;
/// - a `{` (not a `{$` directive) opens a Pascal `{ }` comment, unless what
///   comes before it on its line opens a Puppet block or hash there: a name
///   (not one of [`PASCAL_BRACE_WORDS`]), a string or regex, `)`, `]`, `:`,
///   `=`, `>` or `|`, as in `class x {`, `File {`, `node 'x' {`,
///   `if ($x) {`, `default: {` or `=> {`;
/// - strings quoted by `'` or `"`, with Puppet's `\` escapes, or, when
///   [`Self::literal`], with `\` literal in `'` strings opened on their line
///   (Pascal's `'C:\'`);
/// - a Puppet `/regex/`, on its line, after `node`, `=~`, `!~`, `,`, `(` or
///   `[`.
///
/// It notes the weak signals, which are comments: for Puppet a `#` comment
/// (`#` then whitespace, `@`, `=`, `-` or the line's end) with no code before
/// it on its line, or a `/*` comment; for Pascal a `//` comment with no code
/// before it, a `(*` comment, or a `{ }` comment once its `}` is read (an
/// unclosed `{` could be Puppet's, so a long licence block leaves the file
/// unsure), unless it's after `(`, `,` or `[`, where it could be a Puppet
/// hash.
#[derive(Default)]
struct PpLexer {
    open: PpOpen,
    /// Whether `\` is literal in `'` strings opened on their line, as in
    /// Pascal, rather than escaping, as in Puppet.
    literal: bool,
    /// Set when [`Self::literal`] closed a string where Pascal wouldn't.
    implausible: bool,
    weak_puppet: bool,
    weak_pascal: bool,
}

impl PpLexer {
    /// How the line whose characters are `chars` reads.
    fn line(&mut self, chars: &[char]) -> Vec<Lexed> {
        let mut out = Vec::with_capacity(chars.len());
        // The line's code so far, the rest as spaces.
        let mut code = String::with_capacity(chars.len());
        // The last character of code before, a string or regex reading as
        // its quote.
        let mut last = None;
        let mut carried = matches!(self.open, PpOpen::String(_));
        let mut at = 0;
        while at < chars.len() {
            let (c, next) = (chars[at], chars.get(at + 1).copied());
            let mut class = Lexed::Comment;
            let mut width = 1;
            match self.open {
                PpOpen::Block | PpOpen::Paren => {
                    let closer = if self.open == PpOpen::Block { '/' } else { ')' };
                    if c == '*' && next == Some(closer) {
                        width = 2;
                        self.open = PpOpen::Code;
                    }
                }
                PpOpen::Brace { says_pascal } => {
                    if c == '}' {
                        self.weak_pascal |= says_pascal;
                        self.open = PpOpen::Code;
                    }
                }
                PpOpen::String(close) => {
                    class = if carried {
                        Lexed::CarriedText
                    } else {
                        Lexed::Text
                    };
                    let escapes = !(self.literal && close == '\'' && !carried);
                    if c == '\\' && next.is_some() && escapes {
                        width = 2;
                    } else if c == close {
                        let backslashes = chars[..at].iter().rev().take_while(|&&c| c == '\\');
                        if !escapes && backslashes.count() % 2 == 1 {
                            let after = chars[at + 1..].iter().find(|c| !c.is_whitespace());
                            self.implausible |= !after.is_some_and(|&c| ")];,+".contains(c));
                        }
                        self.open = PpOpen::Code;
                        carried = false;
                        last = Some('\'');
                    }
                }
                PpOpen::Code => {
                    let code_before = last.is_some();
                    let value_may_start = last.is_some_and(|last| {
                        !chars[at - 1].is_whitespace() || "([,+-=<>:".contains(last)
                    });
                    if c == '#' && !(value_may_start && is_char_code(&chars[at..])) {
                        self.weak_puppet |= !code_before && is_hash_comment(next);
                        width = chars.len() - at;
                    } else if c == '/' && next == Some('/') {
                        self.weak_pascal |= !code_before;
                        width = chars.len() - at;
                    } else if c == '/' && next == Some('*') {
                        self.weak_puppet = true;
                        width = 2;
                        self.open = PpOpen::Block;
                    } else if c == '(' && next == Some('*') {
                        self.weak_pascal = true;
                        width = 2;
                        self.open = PpOpen::Paren;
                    } else if c == '{' && next != Some('$') && !opens_puppet_block(last, &code) {
                        let says_pascal = !matches!(last, Some('(' | ',' | '['));
                        self.open = PpOpen::Brace { says_pascal };
                    } else if matches!(c, '\'' | '"') || (c == '/' && regex_may_start(&code)) {
                        class = Lexed::Text;
                        self.open = PpOpen::String(c);
                    } else {
                        class = Lexed::Code;
                        if !c.is_whitespace() {
                            last = Some(c);
                        }
                    }
                }
            }
            for _ in 0..width {
                out.push(class);
                code.push(if class == Lexed::Code { c } else { ' ' });
            }
            at += width;
        }
        // A regex ends with its line.
        if self.open == PpOpen::String('/') {
            self.open = PpOpen::Code;
        }
        out
    }
}

/// Whether the `#` that `text` starts with, after code on its line, starts
/// Pascal character codes: one or more of `#` then digits or `#$` then hex
/// digits, then, past spaces, the line's end, `)`, `;`, `,`, `+`, `]` or `'`.
fn is_char_code(mut text: &[char]) -> bool {
    let mut codes = 0;
    while let ['#', rest @ ..] = text {
        let (digits, rest): (fn(&char) -> bool, &[char]) = match rest {
            ['$', rest @ ..] => (char::is_ascii_hexdigit, rest),
            _ => (char::is_ascii_digit, rest),
        };
        let len = rest.iter().take_while(|c| digits(c)).count();
        if len == 0 {
            return false;
        }
        text = &rest[len..];
        codes += 1;
    }
    let next = text.iter().find(|c| !c.is_whitespace());
    codes > 0 && next.is_none_or(|c| ");,+]'".contains(*c))
}

/// Whether a `{` after the line's code `code`, whose last character is
/// `last` (a string or regex reading as `'`), opens a Puppet block or hash
/// (see [`PpLexer`]).
fn opens_puppet_block(last: Option<char>, code: &str) -> bool {
    match last {
        Some(c) if is_word_char(c) => {
            let code = code.trim_end();
            let start = code.trim_end_matches(|c: char| is_word_char(c) || c == ':' || c == '$');
            let word = &code[start.len()..];
            !(PASCAL_BRACE_WORDS.iter()).any(|pascal| pascal.eq_ignore_ascii_case(word))
        }
        Some(c) => "'\")]:=>|".contains(c),
        None => false,
    }
}

/// Whether a `/` after `before`, the line's code so far, starts a Puppet
/// regex: after `node`, `=~`, `!~`, `,`, `(` or `[`.
fn regex_may_start(before: &str) -> bool {
    let before = before.trim_end();
    before.ends_with(['~', ',', '(', '['])
        || before
            .strip_suffix("node")
            .is_some_and(|start| !start.ends_with(is_word_char))
}

/// Words after Pascal's `class` that aren't a Puppet class's name:
/// `class function`, `class var`, `class of`, ...
const PASCAL_CLASS_WORDS: &[&str] = &[
    "function",
    "procedure",
    "constructor",
    "destructor",
    "operator",
    "property",
    "var",
    "helper",
    "abstract",
    "sealed",
    "of",
];

/// A line's code, past its indent, with a strong Puppet signal: `class
/// <name>` then `{`, `(` or `inherits` (not [`PASCAL_CLASS_WORDS`], in any
/// ASCII case); `define <name>` then `(` or `{`; `node` then quoted names,
/// `default` or a `/regex/`, then `{` or `inherits`; `$name =` (not `==`, `=>`
/// or `=~`); `include`, `require` or `contain` then a class name and no `;`;
/// `if $`, `unless `, or `case $` on a line ending `{`; `function <name>(` on
/// a line ending `{`; and, whatever word the line starts with, an attribute
/// (`<word> =>`) or a resource (`<type> { '<title>':`, or `"<title>":` or
/// `$var:`, virtual or exported too).
fn puppet_line(text: &str) -> bool {
    puppet_statement(text) || is_attribute(text) || is_resource(text)
}

/// The keyword-led part of [`puppet_line`].
fn puppet_statement(text: &str) -> bool {
    let word = leading_word(text);
    let rest = &text[word.len()..];
    let after = rest.trim_start();
    let spaced = after.len() < rest.len();
    let ends_block = text.trim_end().ends_with('{');
    let opens = |text: &str| text.starts_with('{') || leading_word(text) == "inherits";
    match word {
        "class" if spaced => {
            let name = class_name(after);
            let tail = after[name.len()..].trim_start();
            !name.is_empty()
                && !(PASCAL_CLASS_WORDS.iter()).any(|word| word.eq_ignore_ascii_case(name))
                && (tail.starts_with('(') || opens(tail))
        }
        "define" if spaced => {
            let name = class_name(after);
            !name.is_empty() && after[name.len()..].trim_start().starts_with(['(', '{'])
        }
        "node" if spaced => node_names_end(after).is_some_and(opens),
        "include" | "require" | "contain" if spaced => {
            let name = class_name(after);
            let tail = after[name.len()..].trim_start();
            !name.is_empty() && !text.contains(';') && (tail.is_empty() || tail.starts_with(','))
        }
        "if" if spaced => is_puppet_variable(after),
        "unless" => spaced,
        "case" if spaced => is_puppet_variable(after) && ends_block,
        "function" if spaced => {
            let name = class_name(after);
            !name.is_empty() && after[name.len()..].starts_with('(') && ends_block
        }
        "" if text.starts_with('$') => variable_end(text).is_some_and(|rest| {
            let rest = rest.trim_start();
            rest.starts_with('=') && !rest[1..].starts_with(['=', '>', '~'])
        }),
        _ => false,
    }
}

/// Whether a line's code `code` has a Puppet collector anywhere in it, as
/// in `User <| |>` or `File['/x'] -> Service <<| |>>`: a type, then `<|` or
/// `<<|`.
fn has_collector(code: &str) -> bool {
    code.match_indices("<|").any(|(at, _)| {
        let before = code[..at].strip_suffix('<').unwrap_or(&code[..at]);
        let before = before.trim_end();
        let start = before.trim_end_matches(|c: char| is_word_char(c) || c == ':');
        let kind = &before[start.len()..];
        !kind.is_empty() && class_name(kind) == kind && !start.ends_with('$')
    })
}

/// A Puppet attribute: a word, then `=>`.
fn is_attribute(text: &str) -> bool {
    let word = leading_word(text);
    !word.is_empty() && text[word.len()..].trim_start().starts_with("=>")
}

/// A Puppet class or function name: letters, digits, `_` and `::`, from a
/// letter, `_` or `::`.
fn class_name(text: &str) -> &str {
    if !(text.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') || text.starts_with("::"))
    {
        return "";
    }
    let mut end = 0;
    while end < text.len() {
        let rest = &text[end..];
        if rest.starts_with("::") {
            end += 2;
        } else if rest.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_') {
            end += 1;
        } else {
            break;
        }
    }
    &text[..end]
}

/// Whether `text` starts with a Puppet variable: `$` then a lowercase
/// letter or `::`.
fn is_puppet_variable(text: &str) -> bool {
    text.strip_prefix('$').is_some_and(|name| {
        name.starts_with(|c: char| c.is_ascii_lowercase()) || name.starts_with("::")
    })
}

/// What follows the Puppet variable `text` starts with, if it does.
fn variable_end(text: &str) -> Option<&str> {
    if !is_puppet_variable(text) {
        return None;
    }
    Some(&text[1 + class_name(&text[1..]).len()..])
}

/// What follows the node names `text` starts with, past whitespace: quoted
/// names, `default` or `/regex/`, separated by commas.
fn node_names_end(mut text: &str) -> Option<&str> {
    loop {
        text = if let Some(quoted) = text.strip_prefix(['\'', '"']) {
            quoted_end(quoted, text.as_bytes()[0] as char)?
        } else if let Some(regex) = text.strip_prefix('/') {
            quoted_end(regex, '/')?
        } else if leading_word(text) == "default" {
            &text["default".len()..]
        } else {
            return None;
        };
        text = text.trim_start();
        match text.strip_prefix(',') {
            Some(more) => text = more.trim_start(),
            None => return Some(text),
        }
    }
}

/// A Puppet resource: a lowercase type (`::` allowed), after `@` or `@@` for
/// a virtual or exported one, `{`, then a quoted title or a `$variable`, then
/// `:`.
fn is_resource(text: &str) -> bool {
    let text = text
        .strip_prefix("@@")
        .or_else(|| text.strip_prefix('@'))
        .unwrap_or(text);
    let kind = class_name(text);
    if !kind.starts_with(|c: char| c.is_ascii_lowercase()) {
        return false;
    }
    let Some(title) = text[kind.len()..].trim_start().strip_prefix('{') else {
        return false;
    };
    let title = title.trim_start();
    let rest = if let Some(quoted) = title.strip_prefix(['\'', '"']) {
        let close = title.as_bytes()[0] as char;
        quoted_end(quoted, close)
    } else {
        variable_end(title)
    };
    rest.is_some_and(|rest| {
        let rest = rest.trim_start();
        rest.starts_with(':') && !rest.starts_with("::")
    })
}

/// What follows the string or regex `text` is in, after its closing
/// `close`, past `\` escapes.
fn quoted_end(text: &str, close: char) -> Option<&str> {
    let mut chars = text.char_indices();
    while let Some((at, c)) = chars.next() {
        match c {
            '\\' => {
                chars.next();
            }
            c if c == close => return Some(&text[at + 1..]),
            _ => {}
        }
    }
    None
}

/// Whether a `#` followed by `next` is a weak Puppet signal: `#` then
/// whitespace, `@`, `=`, `-` or the line's end.
fn is_hash_comment(next: Option<char>) -> bool {
    next.is_none_or(|c| c.is_whitespace() || "@=-".contains(c))
}

/// A line's code, past its indent, with a strong Pascal signal, in any ASCII
/// case:
/// `program`, `unit`, `library` or `package` then a name and `;`; `uses`
/// then names; `interface`, `implementation`, `var`, `const` or `type`
/// alone; `begin` alone; `end.`; `end;` alone;
/// `procedure`, `constructor` or `destructor` then a name; `function` then a
/// name on a line ending `;`; a `{$` directive; or a `:=`.
fn pascal_line(text: &str) -> bool {
    let word = leading_word(text).to_ascii_lowercase();
    let rest = &text[word.len()..];
    let after = rest.trim_start();
    let spaced = after.len() < rest.len();
    let alone = rest.trim_end().is_empty();
    let named = || spaced && !leading_word(after).is_empty();
    let pascal = match word.as_str() {
        "program" | "unit" | "library" | "package" => {
            let name_len = after
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '.'))
                .unwrap_or(after.len());
            named() && after[name_len..].trim_start().starts_with([';', '(']) && text.contains(';')
        }
        "uses" => {
            alone
                || named() && {
                    let tail = after[leading_word(after).len()..].trim_start();
                    text.contains(';') || tail.starts_with([',', '.'])
                }
        }
        "interface" | "implementation" | "var" | "const" | "type" => alone,
        "begin" => alone,
        "end" => rest.starts_with('.') || rest.trim_end() == ";",
        "procedure" | "constructor" | "destructor" => named(),
        "function" => named() && text.trim_end().ends_with(';'),
        _ => false,
    };
    pascal || text.starts_with("{$") || text.contains(":=")
}

/// A character of an identifier.
fn is_word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// The identifier `text` starts with, if any.
fn leading_word(text: &str) -> &str {
    let end = text.find(|c: char| !is_word_char(c)).unwrap_or(text.len());
    &text[..end]
}

/// `gohtml` when a `.html` file's start surely is Go's `html/template`, by
/// the first [`SNIFF_BYTES`] of `text_start`, else `None`: it stays HTML.
/// Angular, Vue, Handlebars, Mustache and Jinja pages use `{{ }}` too, so a
/// bare `{{ name }}` never counts.
///
/// `None` when any of those others' own syntax is there: `{%` or `{#`
/// (Jinja, Django), `{{#`, `{{>`, `{{^`, `{{!` or `{{{` (Handlebars,
/// Mustache). Else `gohtml` on one `{{` action, past any `-` trim marker and
/// spaces, that is
///
/// - a comment, `/*`;
/// - a field, `.Name` or `$.Name`;
/// - a variable declared, `$x :=` or `$i, $x :=`;
/// - `define`, `template` or `block` with a quoted name;
/// - `end` after an `if`, `range` or `with` action on a Go value
///   ([`is_go_operand`]), as in `{{ range .Items }}` or `{{ if eq $a 1 }}`.
///   `{{ range }}`, `{{ range (3) }}` and `{{ range or x }}` are expressions
///   elsewhere.
///
/// A trim marker says nothing, as Jinja's is the same, so a lone
/// `{{- end -}}` doesn't count.
pub(crate) fn language_name_for_html_file(text_start: &str) -> Option<&'static str> {
    let head = head(text_start);
    if head.contains("{%") || head.contains("{#") {
        return None;
    }
    let mut opened = false;
    let mut go = false;
    for (at, _) in head.match_indices("{{") {
        let action = &head[at + 2..];
        if action.starts_with(['#', '>', '^', '!', '{']) {
            return None;
        }
        let trimmed = action
            .strip_prefix('-')
            .filter(|rest| rest.starts_with(char::is_whitespace));
        let text = trimmed.unwrap_or(action).trim_start();
        let word = leading_word(text);
        let rest = text[word.len()..].trim_start();
        go |= match word {
            "define" | "template" | "block" => rest.starts_with(['"', '`']),
            "end" => opened && (rest.starts_with("}}") || rest.starts_with("-}}")),
            _ => text.starts_with("/*") || is_go_value(text),
        };
        // `define` and `block` have said it already.
        opened |= matches!(word, "if" | "range" | "with")
            && text[word.len()..].starts_with(char::is_whitespace)
            && is_go_operand(rest);
    }
    go.then_some("gohtml")
}

/// Go template functions that take their operands after a space.
const GO_BUILTINS: &[&str] = &[
    "and", "eq", "ge", "gt", "index", "le", "len", "lt", "ne", "not", "or",
];

/// Whether `text`, what follows `if`, `range` or `with`, is something only
/// Go writes there: `.`, a `.Name` or a `$` variable, alone or as the first
/// operand of one of the [`GO_BUILTINS`].
fn is_go_operand(text: &str) -> bool {
    let is_value = |text: &str| {
        text.starts_with('$')
            || text.strip_prefix('.').is_some_and(|rest| {
                !rest.starts_with(|c: char| c.is_ascii_digit() || c == '.' || c == '/')
            })
    };
    let word = leading_word(text);
    let rest = &text[word.len()..];
    is_value(text)
        || GO_BUILTINS.contains(&word)
            && rest.starts_with(char::is_whitespace)
            && is_value(rest.trim_start())
}

/// Whether a Go template action's `text` starts with a field (`.Name`,
/// `$.Name`) or declares a variable (`$x :=`, `$i, $x :=`).
fn is_go_value(text: &str) -> bool {
    let is_field = |text: &str| {
        text.strip_prefix('.')
            .is_some_and(|name| name.starts_with(|c: char| c.is_alphabetic() || c == '_'))
    };
    let Some(variable) = text.strip_prefix('$') else {
        return is_field(text);
    };
    // `$.Name`, not Vue's `$store.state`.
    if is_field(variable) {
        return true;
    }
    let rest = variable[leading_word(variable).len()..].trim_start();
    // `$i, $x :=`, not a JavaScript comma expression.
    let rest = match rest.strip_prefix(',') {
        Some(next) => match next.trim_start().strip_prefix('$') {
            Some(second) => second[leading_word(second).len()..].trim_start(),
            None => return false,
        },
        None => rest,
    };
    rest.starts_with(":=")
}

/// The first [`SNIFF_BYTES`] of `text`, cut back to a character boundary.
fn head(text: &str) -> &str {
    let mut end = text.len().min(SNIFF_BYTES);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn is_json_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r')
}

fn is_json(text: &str) -> bool {
    let (open, rest) = match text.as_bytes().first() {
        Some(b'{') => (b'{', &text[1..]),
        Some(b'[') => (b'[', &text[1..]),
        _ => return false,
    };
    let Some(next) = rest.trim_start_matches(is_json_space).chars().next() else {
        return false;
    };
    match open {
        b'{' => matches!(next, '"' | '}'),
        _ => matches!(next, '{' | '"' | '-' | ']') || next.is_ascii_digit(),
    }
}

/// An element after any comments, with its closing tag or a `/>` in `head`.
fn is_xml(head: &str) -> bool {
    let mut text = head;
    while let Some(comment) = text.strip_prefix("<!--") {
        let Some(end) = comment.find("-->") else {
            return false;
        };
        text = comment[end + 3..].trim_start();
    }
    let Some(element) = text.strip_prefix('<') else {
        return false;
    };
    let name_len = element
        .find(|c: char| !is_name_char(c))
        .unwrap_or(element.len());
    let name = &element[..name_len];
    if !name.starts_with(|c: char| c.is_alphabetic() || c == '_')
        || name.eq_ignore_ascii_case("html")
        || name_len == element.len()
    {
        return false;
    }
    let after = &element[name_len..];
    after.contains("/>")
        || after.match_indices("</").any(|(at, close)| {
            let rest = &after[at + close.len()..];
            rest.strip_prefix(name)
                .is_some_and(|rest| rest.trim_start().starts_with('>'))
        })
}

/// A character of an XML name after its first.
fn is_name_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | ':')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_head_is_cut_at_a_character_boundary() {
        let text = format!("{}é", "a".repeat(SNIFF_BYTES - 1));
        assert_eq!(head(&text).len(), SNIFF_BYTES - 1);
        assert_eq!(head("ab"), "ab");
    }

    #[test]
    fn xml_needs_a_closing_tag_or_an_empty_element() {
        assert!(is_xml("<a>x</a>"));
        assert!(is_xml("<a><b/></a"));
        assert!(is_xml("<!-- c --> <!--d--><a:b>x</a:b >"));
        assert!(!is_xml("<a>x</ab>"));
        assert!(!is_xml("<a>x"));
        assert!(!is_xml("<!-- c <a/>"));
        assert!(!is_xml("<1a/>"));
        assert!(!is_xml("<HTML><br/></HTML>"));
        assert!(!is_xml("<?xml version=\"1.0\"?><a/>"));
    }

    #[test]
    fn json_is_judged_by_its_first_two_tokens() {
        for text in [
            "{\"a\": 1}",
            "{ }",
            "{\n}",
            "[1]",
            "[ -1]",
            "[]",
            "[{",
            "[\"a\"",
        ] {
            assert!(is_json(text), "{text:?}");
        }
        for text in ["{", "{ a: 1}", "[section]", "[[bin]]", "[ ", "x{}"] {
            assert!(!is_json(text), "{text:?}");
        }
    }
}
