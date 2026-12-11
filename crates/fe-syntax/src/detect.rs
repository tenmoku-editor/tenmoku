//! Choosing a language from a buffer's content when its path doesn't decide.
//!
//! What picks a buffer's language, first to last:
//!
//! 1. a language picked for the file and remembered (the host's, ahead of
//!    detection: `fe_gpui`'s language resolver);
//! 2. a [modeline](language_name_for_modeline);
//! 3. the `files.associations` the user's settings or a project's set
//!    ([`FileAssociations`](crate::FileAssociations), whose module has the
//!    rule for which of several patterns wins: a project's before the
//!    user's, then the most specific);
//! 4. the built-in mapping of extensions and file names
//!    ([`language_name_for_path`]), but for a `.m` or `.pp` file, which two
//!    languages share, the one of the two its start looks like, and a
//!    `.html` file whose start looks like a Go template, which is `gohtml`
//!    ([`is_sniffed_path`]);
//! 5. a shebang ([`language_name_for_shebang`]);
//! 6. another first-line marker (`<?xml`, `<?php`, `<!DOCTYPE html`, ...);
//! 7. a sniff of the content, for XML and JSON.

use std::collections::VecDeque;
use std::path::Path;

use crate::language::{built_in_name, language_name_for_path, language_names};
use crate::modeline::language_name_for_modeline;
use crate::sniff::{
    language_name_by_content, language_name_for_html_file, language_name_for_m_file,
    language_name_for_pp_file,
};

/// Interpreter names and the language each one runs.
const INTERPRETERS: &[(&str, &str)] = &[
    ("python", "python"),
    ("sh", "bash"),
    ("bash", "bash"),
    ("zsh", "bash"),
    ("dash", "bash"),
    ("ksh", "bash"),
    ("ash", "bash"),
    ("mksh", "bash"),
    ("yash", "bash"),
    ("pdksh", "bash"),
    ("dtksh", "bash"),
    ("node", "javascript"),
    ("nodejs", "javascript"),
    ("deno", "typescript"),
    ("bun", "typescript"),
    ("ts-node", "typescript"),
    ("ruby", "ruby"),
    ("lua", "lua"),
    ("php", "php"),
    ("make", "make"),
    ("just", "just"),
];

/// The language a `#!` line runs, if its interpreter is known and compiled in,
/// or else one a [registered](crate::register_language) language's
/// [shebangs](crate::GrammarSpec::shebangs) name.
///
/// Only the first line of `first_line` is read. `env` is looked through to the
/// command it runs, past its options and `NAME=value` assignments, so
/// `#!/usr/bin/env -S node --flag` is JavaScript. A version suffix is ignored:
/// `python3.12` is `python`.
pub fn language_name_for_shebang(first_line: &str) -> Option<&'static str> {
    let program = shebang_program(first_line)?;
    built_in_interpreter(&program)
        .map(|(_, language)| language)
        .or_else(|| crate::runtime::name_for_interpreter(&program))
}

/// The base name of the program a `#!` line runs, by the rules
/// [`language_name_for_shebang`] uses: `env` is looked through, past its
/// options, `-S` strings and `NAME=value` assignments, to the command it
/// runs, and an `env` invocation that runs no command is none. The version
/// suffix is kept (`python3.12`).
pub fn shebang_program(first_line: &str) -> Option<String> {
    let line = first_line.lines().next()?.strip_prefix("#!")?.trim_start();
    let (interpreter, args) = line.split_at(line.find(char::is_whitespace).unwrap_or(line.len()));
    let program = match base_name(interpreter) {
        "" => return None,
        "env" => env_command(args)?,
        _ => interpreter.to_owned(),
    };
    Some(base_name(&program).to_owned()).filter(|name| !name.is_empty())
}

/// Whether the interpreter called `interpreter` in a shebang table runs
/// the program whose base name is `program`: the same name, or it with a
/// version suffix.
pub(crate) fn interpreter_matches(interpreter: &str, program: &str) -> bool {
    program
        .strip_prefix(interpreter)
        .is_some_and(is_version_suffix)
}

/// The first of [`INTERPRETERS`] that matches `program`, if its language
/// is compiled in: its name and its language. A registered language of
/// the same name isn't it, and goes by its own shebangs.
fn built_in_interpreter(program: &str) -> Option<(&'static str, &'static str)> {
    let &(interpreter, language) = INTERPRETERS
        .iter()
        .find(|&&(interpreter, _)| interpreter_matches(interpreter, program))?;
    Some((interpreter, built_in_name(language)?))
}

/// The built-in language that a program some registered `interpreter`
/// matches could go to instead: one whose interpreter in [`INTERPRETERS`]
/// matches a program name `interpreter` matches too. Only languages
/// compiled in count, as only their names, extensions and file names do.
pub(crate) fn built_in_interpreter_clash(interpreter: &str) -> Option<&'static str> {
    INTERPRETERS.iter().find_map(|&(built_in, language)| {
        // Both match some name only if one is the other with something a
        // version suffix can start with after it, digits and dots that a
        // final digit makes a suffix.
        let (short, long) = if built_in.len() <= interpreter.len() {
            (built_in, interpreter)
        } else {
            (interpreter, built_in)
        };
        let rest = long.strip_prefix(short)?;
        if !is_version_suffix(&format!("{rest}0")) {
            return None;
        }
        built_in_name(language)
    })
}

/// The language VS Code's `firstLine` patterns pick for the first line of
/// `first_line`, if it is compiled in or [registered](crate::register_language):
/// `<?xml`, `<svg` or `<!doctype svg` anywhere on the line is XML,
/// `#cloud-config` at its start is YAML, and an Emacs
/// `-*- mode: shell-script -*-` line is shell, all case-sensitive; `<?php` at
/// its start is PHP, and `<!DOCTYPE html` or `<html`, in any ASCII case, at its
/// start is HTML. A start may follow whitespace.
fn language_name_for_first_line(first_line: &str) -> Option<&'static str> {
    let line = first_line.lines().next()?;
    let start = line.trim_start_matches(is_js_space);
    // The opening markers first, so a line that starts as PHP or HTML and
    // has `<svg` or `<?xml` further on isn't XML, unless that's the one
    // compiled in.
    let candidates = [
        ("php", start.starts_with("<?php")),
        ("html", is_html_line(start)),
        ("xml", is_xml_line(line)),
        ("yaml", line.starts_with("#cloud-config")),
        ("bash", is_shell_mode_line(line)),
    ];
    candidates
        .into_iter()
        .filter(|&(_, marked)| marked)
        .find_map(|(language, _)| language_names().find(|&compiled| compiled == language))
}

/// A character JavaScript's regex `\s` matches: Rust's whitespace, but with
/// U+FEFF in and U+0085 out.
fn is_js_space(c: char) -> bool {
    c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}')
}

fn is_xml_line(line: &str) -> bool {
    line.contains("<?xml") || line.contains("<svg") || has_doctype_svg(line)
}

/// `<!DOCTYPE html` or `<html`, ignoring ASCII case, at the start of `start`,
/// the tag's name ending there: `<htmlx` isn't HTML.
fn is_html_line(start: &str) -> bool {
    let tag_ends = |rest: &str| !rest.starts_with(|c: char| c.is_alphanumeric() || c == '-');
    if let Some(rest) = strip_prefix_ignore_case(start, "<html") {
        return tag_ends(rest);
    }
    strip_prefix_ignore_case(start, "<!doctype").is_some_and(|rest| {
        let html = rest.trim_start_matches(is_js_space);
        html.len() < rest.len() && strip_prefix_ignore_case(html, "html").is_some_and(tag_ends)
    })
}

/// `text` after `prefix`, an ASCII prefix matched ignoring ASCII case.
fn strip_prefix_ignore_case<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let head = text.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &text[prefix.len()..])
}

/// `<!doctype`, whitespace, then `svg`.
fn has_doctype_svg(line: &str) -> bool {
    line.match_indices("<!doctype").any(|(at, doctype)| {
        let rest = &line[at + doctype.len()..];
        let svg = rest.trim_start_matches(is_js_space);
        svg.len() < rest.len() && svg.starts_with("svg")
    })
}

/// `^#\s*-\*-[^*]*mode:\s*shell-script[^*]*-\*-`.
fn is_shell_mode_line(line: &str) -> bool {
    let Some(rest) = line.strip_prefix('#') else {
        return false;
    };
    let Some(rest) = rest.trim_start_matches(is_js_space).strip_prefix("-*-") else {
        return false;
    };
    let Some((body, after)) = rest.split_once('*') else {
        return false;
    };
    let Some(body) = body.strip_suffix('-') else {
        return false;
    };
    after.starts_with('-')
        && body.match_indices("mode:").any(|(at, mode)| {
            body[at + mode.len()..]
                .trim_start_matches(is_js_space)
                .starts_with("shell-script")
        })
}

/// The language for a buffer, as [`detect_language`] picks it from its start
/// alone.
pub fn detect_language_name(path: Option<&Path>, text_start: &str) -> Option<&'static str> {
    detect_language(path, text_start, "")
}

/// The language for a buffer: the one a [modeline](language_name_for_modeline)
/// in `text_start` or `text_end` names, else the path's if it names one (but
/// for a `.m` file the path gives `objc` or `matlab`, whichever of the two
/// `text_start` looks like, `objc` when unsure, if that one is loaded; and
/// for a `.pp` file the path gives `pascal` or `puppet`, whichever of the two
/// it looks like, `pascal` when unsure, if that one is loaded, else none from
/// the path, so Puppet takes one only on a Puppet signal; and for a `.html`
/// file `gohtml` if it looks like a Go template and that one is loaded, else
/// the path's), else the shebang
/// or other first-line marker in `text_start`, else XML or JSON by how the
/// text starts. A path with an extension no language claims, or none, leaves
/// it to the content, as no path does. A `.m` or `.pp` file whose start
/// surely says a language that isn't loaded ([`sniffed_missing_language`])
/// has none: it's plain until that one is installed. A `.html` file keeps
/// `html` meanwhile. Pass the first few
/// hundred bytes and the last kilobyte or so, from a line start, not the
/// whole buffer.
pub fn detect_language(
    path: Option<&Path>,
    text_start: &str,
    text_end: &str,
) -> Option<&'static str> {
    detect_language_associated(path, None, text_start, text_end)
}

/// The language for a buffer as [`detect_language`] picks it, but with
/// `associated`, the language `files.associations` give its path
/// ([`FileAssociations::language_for`](crate::FileAssociations::language_for)),
/// after a modeline and before the path's own.
pub fn detect_language_associated(
    path: Option<&Path>,
    associated: Option<&'static str>,
    text_start: &str,
    text_end: &str,
) -> Option<&'static str> {
    if let Some(language) = language_name_for_modeline(text_start, text_end).or(associated) {
        return Some(language);
    }
    let plain = |path| {
        sniffed(path).is_some_and(|sniffed| {
            sniffed.plain_when_missing && missing_language(sniffed, path, text_start).is_some()
        })
    };
    if path.is_some_and(plain) {
        return None;
    }
    path.and_then(|path| {
        language_name_for_path(path).and_then(|by_path| sniffed_language(path, by_path, text_start))
    })
    .or_else(|| language_name_for_shebang(text_start))
    .or_else(|| language_name_for_first_line(text_start))
    .or_else(|| language_name_by_content(text_start))
}

/// What a file's start says when its path's language is one of the two that
/// share its extension.
enum Unsure {
    /// The first language, if loaded, else the path's.
    FirstElsePath,
    /// The first language, if loaded, else none from the path: detection
    /// carries on to the shebang, first line and content. The second
    /// language takes a file only on its own signal.
    FirstElseNone,
}

/// An extension a file's content picks one of two languages for.
struct Sniffed {
    /// Matched in any ASCII case.
    extension: &'static str,
    /// The two; the first is taken when the sniff is unsure, if loaded.
    languages: [&'static str; 2],
    /// One of `languages` from the text's start, or `None` when unsure.
    sniff: fn(&str) -> Option<&'static str>,
    unsure: Unsure,
    /// Whether a file whose start surely says a language that isn't loaded
    /// is plain until it is, rather than taking the other.
    plain_when_missing: bool,
}

/// The extensions a file's content decides between two languages for:
/// `.m` between Objective-C and MATLAB, Objective-C when unsure (it wins the
/// tie, user decision 11-26), and `.pp` between Pascal and Puppet, Pascal
/// when unsure (user decision 12-01); and `.html` between HTML and Go's
/// `html/template` (`gohtml`), HTML unless it surely is one.
const SNIFFED: [Sniffed; 3] = [
    Sniffed {
        extension: "m",
        languages: ["objc", "matlab"],
        sniff: language_name_for_m_file,
        unsure: Unsure::FirstElsePath,
        plain_when_missing: true,
    },
    Sniffed {
        extension: "pp",
        languages: ["pascal", "puppet"],
        sniff: language_name_for_pp_file,
        unsure: Unsure::FirstElseNone,
        plain_when_missing: true,
    },
    Sniffed {
        extension: "html",
        languages: ["html", "gohtml"],
        sniff: language_name_for_html_file,
        unsure: Unsure::FirstElsePath,
        plain_when_missing: false,
    },
];

/// Whether `language` is compiled in or registered.
fn is_loaded(language: &str) -> bool {
    language_names().any(|loaded| loaded == language)
}

/// The language for the file at `path`, which its path gives `by_path`: for a
/// [sniffed](SNIFFED) file the path gives to one of its two languages, the
/// one of them its start says it is, or the first when unsure, if that one is
/// loaded; else `by_path`, or, for `.pp`, nothing. Else `by_path`, as for a
/// file a compound extension ending in a sniffed one (`special.m`) is
/// claimed for: its owner keeps it.
fn sniffed_language(path: &Path, by_path: &'static str, text_start: &str) -> Option<&'static str> {
    let Some(sniffed) = sniffed(path).filter(|sniffed| sniffed.languages.contains(&by_path)) else {
        return Some(by_path);
    };
    let wanted = (sniffed.sniff)(text_start).unwrap_or(sniffed.languages[0]);
    if is_loaded(wanted) {
        return Some(wanted);
    }
    match sniffed.unsure {
        Unsure::FirstElsePath => Some(by_path),
        Unsure::FirstElseNone => None,
    }
}

/// The language a `.m` file's start surely says it is, `objc` or `matlab`
/// ([its sniff](language_name_for_m_file)), when that one isn't loaded
/// (compiled in or registered): the grammar to offer for it, and why
/// [`detect_language`] leaves it plain rather than give it the other.
///
/// None for a file whose extension isn't `m` (in any ASCII case), one a
/// compound extension ending in `.m` is claimed for (`special.m`), one whose
/// path a language other than those two claims, content that could be
/// either, or a language that's loaded. [`sniffed_missing_language`] is the
/// same for `.pp` files too.
pub fn m_file_missing_language(path: &Path, text_start: &str) -> Option<&'static str> {
    let sniffed = sniffed(path).filter(|sniffed| sniffed.extension == "m")?;
    missing_language(sniffed, path, text_start)
}

/// The language a [sniffed](is_sniffed_path) file's start surely says it is
/// when that one isn't loaded: for `.m`, as [`m_file_missing_language`]; for
/// `.pp`, `puppet` or `pascal` by [its sniff](language_name_for_pp_file); for
/// `.html`, `gohtml` by [its sniff](language_name_for_html_file). It's the
/// grammar to offer for the file, and why [`detect_language`] leaves a `.m`
/// or `.pp` file plain (a `.html` one stays `html`).
///
/// None for a file that isn't sniffed, one whose path a language other than
/// the two claims, content that could be either, or a language that's
/// loaded.
pub fn sniffed_missing_language(path: &Path, text_start: &str) -> Option<&'static str> {
    missing_language(sniffed(path)?, path, text_start)
}

fn missing_language(sniffed: &Sniffed, path: &Path, text_start: &str) -> Option<&'static str> {
    if language_name_for_path(path).is_some_and(|by_path| !sniffed.languages.contains(&by_path)) {
        return None;
    }
    let wanted = (sniffed.sniff)(text_start)?;
    (!is_loaded(wanted)).then_some(wanted)
}

/// Whether a file at `path` has its language picked by its content: its
/// extension, in any ASCII case, is `m`, `pp` or `html`, and no compound
/// extension ending in it is claimed for it.
pub fn is_sniffed_path(path: &Path) -> bool {
    sniffed(path).is_some()
}

/// Whether a [sniffed](is_sniffed_path) file's content rules out `language`,
/// though its extension is claimed for it: true for a `.pp` file when
/// `language` is `puppet` and its start doesn't [say](language_name_for_pp_file)
/// Puppet, as Puppet takes a `.pp` file only on a Puppet signal.
pub fn sniff_refuses(path: &Path, language: &str, text_start: &str) -> bool {
    sniffed(path).is_some_and(|sniffed| {
        matches!(sniffed.unsure, Unsure::FirstElseNone)
            && language == sniffed.languages[1]
            && (sniffed.sniff)(text_start) != Some(sniffed.languages[1])
    })
}

/// The [`SNIFFED`] entry for `path`'s extension, in any ASCII case, unless a
/// compound extension ending in it is claimed for the file.
fn sniffed(path: &Path) -> Option<&'static Sniffed> {
    let extension = path.extension()?;
    let sniffed =
        (SNIFFED.iter()).find(|sniffed| extension.eq_ignore_ascii_case(sniffed.extension))?;
    let file_name = path.file_name()?.to_str()?;
    crate::runtime::compound_owners(file_name)
        .is_empty()
        .then_some(sniffed)
}

/// What an `env` option takes after it.
#[derive(Clone, Copy)]
enum Takes {
    Nothing,
    /// The rest of its word, or else the next argument.
    Operand,
    /// Only a value attached with `=`; long options only.
    OptionalValue,
    /// An operand that `env` splits into further arguments (`-S`).
    SplitString,
    /// Nothing, and `env` then runs no command: `-0` refuses one, and
    /// `--help` and `--version` exit.
    NoCommand,
}

/// GNU `env`'s long options. Like `getopt_long`, any unambiguous prefix of a
/// name selects it.
const ENV_LONG_OPTIONS: &[(&str, Takes)] = &[
    ("argv0", Takes::Operand),
    ("block-signal", Takes::OptionalValue),
    ("chdir", Takes::Operand),
    ("debug", Takes::Nothing),
    ("default-signal", Takes::OptionalValue),
    ("help", Takes::NoCommand),
    ("ignore-environment", Takes::Nothing),
    ("ignore-signal", Takes::OptionalValue),
    ("list-signal-handling", Takes::Nothing),
    ("null", Takes::NoCommand),
    ("split-string", Takes::SplitString),
    ("unset", Takes::Operand),
    ("version", Takes::NoCommand),
];

fn env_long_option(name: &str) -> Option<Takes> {
    if let Some(&(_, takes)) = ENV_LONG_OPTIONS.iter().find(|&&(n, _)| n == name) {
        return Some(takes);
    }
    let mut matches = ENV_LONG_OPTIONS
        .iter()
        .filter(|&&(n, _)| n.starts_with(name));
    let &(_, takes) = matches.next()?;
    matches.next().is_none().then_some(takes)
}

/// `env`'s short options: GNU's, plus BSD's `-P altpath`.
fn env_short_option(c: char) -> Option<Takes> {
    match c {
        'i' | 'v' => Some(Takes::Nothing),
        '0' => Some(Takes::NoCommand),
        'a' | 'C' | 'P' | 'u' => Some(Takes::Operand),
        'S' => Some(Takes::SplitString),
        _ => None,
    }
}

/// `env`'s arguments on a shebang line: the line's words, until `-S` takes the
/// rest of the line and splits it into the arguments that follow.
struct EnvArgs<'a> {
    line: &'a str,
    split: VecDeque<String>,
}

impl EnvArgs<'_> {
    fn next(&mut self) -> Option<String> {
        if let Some(arg) = self.split.pop_front() {
            return Some(arg);
        }
        let line = self.line.trim_start();
        let (word, rest) = line.split_at(line.find(char::is_whitespace).unwrap_or(line.len()));
        self.line = rest;
        (!word.is_empty()).then(|| word.to_owned())
    }

    /// Splits a `-S` operand into the next arguments. `attached` is the text
    /// joined to the option in its word; from the line, the operand runs on to
    /// the end of it. `None` where `env` would reject the string.
    fn split_string(&mut self, attached: Option<&str>) -> Option<()> {
        let operand = match attached {
            Some(attached) => format!("{attached}{}", self.line),
            None if self.split.is_empty() => self.line.to_owned(),
            None => self.split.pop_front()?,
        };
        self.line = "";
        for word in split_string(&operand)?.into_iter().rev() {
            self.split.push_front(word);
        }
        Some(())
    }
}

/// The command `env` runs, given its arguments on a shebang line: the first
/// one after its options and `NAME=value` assignments. `None` if it runs
/// nothing, or if it would reject its arguments.
fn env_command(args: &str) -> Option<String> {
    let mut args = EnvArgs {
        line: args,
        split: VecDeque::new(),
    };
    let mut command = loop {
        let arg = args.next()?;
        if arg == "--" {
            break args.next()?;
        } else if let Some(long) = arg.strip_prefix("--") {
            let (name, value) = match long.split_once('=') {
                Some((name, value)) => (name, Some(value)),
                None => (long, None),
            };
            match (env_long_option(name)?, value) {
                (Takes::NoCommand, _) | (Takes::Nothing, Some(_)) => return None,
                (Takes::Operand, None) => {
                    args.next()?;
                }
                (Takes::SplitString, value) => args.split_string(value)?,
                _ => {}
            }
        } else if let Some(cluster) = arg.strip_prefix('-').filter(|c| !c.is_empty()) {
            for (i, c) in cluster.char_indices() {
                let attached = &cluster[i + c.len_utf8()..];
                match env_short_option(c)? {
                    Takes::NoCommand => return None,
                    Takes::Nothing | Takes::OptionalValue => continue,
                    Takes::Operand if attached.is_empty() => {
                        args.next()?;
                    }
                    Takes::Operand => {}
                    Takes::SplitString => {
                        args.split_string(Some(attached).filter(|a| !a.is_empty()))?
                    }
                }
                break;
            }
        } else {
            break arg;
        }
    };
    // A lone `-` after the options means `-i`.
    if command == "-" {
        command = args.next()?;
    }
    while command.contains('=') {
        command = args.next()?;
    }
    Some(command)
}

/// Splits an `env -S` string by GNU `env`'s rules. Whitespace outside quotes
/// separates words. Single quotes keep their text as is but for `\\` and `\'`.
/// Elsewhere a backslash escapes one character: `\_` separates words outside
/// double quotes and is a space inside them, and `\c` ends the string, as does
/// an unquoted `#` that starts a word. `${NAME}` is kept unexpanded, since the
/// script's environment is unknown. `None` where `env` rejects the string.
fn split_string(text: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let (mut single, mut double) = (false, false);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        let quoted = single || double;
        let literal = match c {
            '\'' if !double => {
                single = !single;
                word.get_or_insert_default();
                continue;
            }
            '"' if !single => {
                double = !double;
                word.get_or_insert_default();
                continue;
            }
            ' ' | '\t' | '\n' | '\x0b' | '\x0c' | '\r' if !quoted => {
                words.extend(word.take());
                continue;
            }
            '#' if !quoted && word.is_none() => break,
            '\\' if single && !matches!(chars.peek(), Some('\\' | '\'')) => '\\',
            '\\' => match chars.next()? {
                '_' if double => ' ',
                '_' => {
                    words.extend(word.take());
                    continue;
                }
                'c' if double => return None,
                'c' => break,
                'f' => '\x0c',
                'n' => '\n',
                'r' => '\r',
                't' => '\t',
                'v' => '\x0b',
                escaped @ ('"' | '#' | '$' | '\'' | '\\') => escaped,
                _ => return None,
            },
            '$' if !single => {
                if chars.next()? != '{' {
                    return None;
                }
                let word = word.get_or_insert_default();
                word.push_str("${");
                let mut name_len = 0;
                loop {
                    match chars.next()? {
                        '}' if name_len > 0 => break,
                        c if c == '_'
                            || c.is_ascii_alphabetic()
                            || (c.is_ascii_digit() && name_len > 0) =>
                        {
                            word.push(c);
                            name_len += 1;
                        }
                        _ => return None,
                    }
                }
                word.push('}');
                continue;
            }
            c => c,
        };
        word.get_or_insert_default().push(literal);
    }
    if single || double {
        return None;
    }
    words.extend(word);
    Some(words)
}

/// Nothing, or dot-separated numbers such as `3` or `3.12`.
fn is_version_suffix(suffix: &str) -> bool {
    suffix.is_empty()
        || suffix
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
}

fn base_name(program: &str) -> &str {
    program.rsplit('/').next().unwrap_or(program)
}

#[cfg(all(test, feature = "python", feature = "bash", feature = "javascript"))]
mod tests {
    use super::*;

    #[test]
    fn shebangs_pick_the_interpreters_language() {
        let cases = [
            ("#!/usr/bin/python", Some("python")),
            ("#!/usr/bin/env python3", Some("python")),
            ("#!/usr/bin/python3.12 -u", Some("python")),
            ("#!/bin/sh", Some("bash")),
            ("#!/usr/bin/env bash\nset -e", Some("bash")),
            ("#! /bin/zsh -f", Some("bash")),
            ("#!/usr/bin/env node", Some("javascript")),
            ("#!/usr/bin/env -S node --flag", Some("javascript")),
            ("#!/usr/bin/env -S -i FOO=1 python3 -u", Some("python")),
            ("#!/usr/bin/nodejs", Some("javascript")),
            ("#!/usr/bin/env -S \"python3\" -u", Some("python")),
            ("#!/usr/bin/env -S -u FOO python3", Some("python")),
            ("#!/usr/bin/env -S 'node' --flag", Some("javascript")),
            // Signal options take a value only when attached with `=`.
            ("#!/usr/bin/env -S --default-signal python3", Some("python")),
            ("#!/usr/bin/env -S --ignore-signal python3", Some("python")),
            ("#!/usr/bin/env -S --block-signal python3", Some("python")),
            (
                "#!/usr/bin/env -S --default-signal=INT python3",
                Some("python"),
            ),
            // Operands attached, separate, or after `=`; clusters; abbreviations.
            ("#!/usr/bin/env -uFOO python3", Some("python")),
            ("#!/usr/bin/env --unset FOO python3", Some("python")),
            ("#!/usr/bin/env --uns=FOO -C /tmp python3", Some("python")),
            ("#!/usr/bin/env -iS python3 -u", Some("python")),
            ("#!/usr/bin/env -Spython3", Some("python")),
            ("#!/usr/bin/env --split-string=python3 -u", Some("python")),
            ("#!/usr/bin/env -i - FOO=1 python3", Some("python")),
            ("#!/usr/bin/env -- FOO=1 python3", Some("python")),
            // `-S` escapes, quotes, comments and variables.
            ("#!/usr/bin/env -S FOO=\"a\\\"b\" python3", Some("python")),
            ("#!/usr/bin/env -S FOO='a\\'b' python3", Some("python")),
            ("#!/usr/bin/env -S python3\\_-u", Some("python")),
            ("#!/usr/bin/env -S\\_python3", Some("python")),
            ("#!/usr/bin/env -S \"FOO=a\\_b\" python3", Some("python")),
            ("#!/usr/bin/env -S FOO=a\\tb python3", Some("python")),
            ("#!/usr/bin/env -S /opt/${V}/bin/python3 -u", Some("python")),
            ("#!/usr/bin/env -S node # comment", Some("javascript")),
            ("#!/usr/bin/env -S # python3", None),
            ("#!/usr/bin/env -S \\c python3", None),
            ("#!/usr/bin/env -S ${PY} -u", None),
            // What env rejects runs nothing.
            ("#!/usr/bin/env -S 'python3", None),
            ("#!/usr/bin/env -S python3\\q", None),
            ("#!/usr/bin/env -S python3\\", None),
            ("#!/usr/bin/env -S \"a\\cb\" python3", None),
            ("#!/usr/bin/env -S $PY python3", None),
            ("#!/usr/bin/env --ignore python3", None),
            ("#!/usr/bin/env --debug=1 python3", None),
            ("#!/usr/bin/env -x python3", None),
            ("#!/usr/bin/env -i0 python3", None),
            ("#!/usr/bin/env --null python3", None),
            ("#!/usr/bin/env --version python3", None),
            ("#!/usr/bin/env -u", None),
            ("#!/usr/bin/env FOO=1", None),
            // The kernel splits the line on whitespace only.
            ("#!/usr/bin/env \"python3\"", None),
            ("#!/usr/bin/perl", None),
            ("#!/usr/bin/python.", None),
            ("#!/usr/bin/python3..12", None),
            ("#!/usr/bin/python-config", None),
            ("#!/usr/bin/env", None),
            ("#!", None),
        ];
        for (text, want) in cases {
            assert_eq!(language_name_for_shebang(text), want, "{text:?}");
        }
    }

    #[test]
    fn the_path_wins_over_the_shebang() {
        let shebang = "#!/usr/bin/env python3\n";
        assert_eq!(
            detect_language_name(Some(Path::new("run.js")), shebang),
            Some("javascript")
        );
        assert_eq!(
            detect_language_name(Some(Path::new("bin/deploy")), shebang),
            Some("python")
        );
        assert_eq!(detect_language_name(None, shebang), Some("python"));
        assert_eq!(detect_language_name(None, "print(1)\n#!/bin/sh"), None);
        assert_eq!(detect_language_name(None, ""), None);
    }
}
