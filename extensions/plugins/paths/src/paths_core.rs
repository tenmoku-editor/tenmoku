// SPDX-License-Identifier: Apache-2.0

//! Paths written in string literals, with no host: finding the literals of a line, reading one as
//! a path, and what to complete, open and size. Every path here is a guest path, `/`-separated
//! and absolute (`/C:/work/a.rs` for a Windows host's `C:\work\a.rs`). The filesystem is a
//! [`Files`], the plugin's WASI preopens in the host, so only the open roots can be read.

use std::ops::Range;

/// The most completion entries one answer offers.
pub const MAX_ENTRIES: usize = 500;
/// The most literals of one range that are looked up for inlay hints.
pub const MAX_HINTS: usize = 200;
/// The longest literal, in bytes, read as a path.
const MAX_LITERAL: usize = 1024;

/// What a path names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Found {
    File { size: u64 },
    Folder,
}

/// The files a plugin may read.
pub trait Files {
    /// What `path` names, if it can be read.
    fn stat(&self, path: &str) -> Option<Found>;
    /// The names in folder `path`, and whether each is a folder.
    fn list(&self, path: &str) -> Vec<(String, bool)>;
    /// Where `path` leads, as written in it, if it is a link.
    fn link(&self, path: &str) -> Option<String>;
}

/// A string literal's contents, as bytes of the line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Literal {
    pub contents: Range<usize>,
    /// Just past its closing delimiter; none for one still open at the line's end.
    pub end: Option<usize>,
}

/// How the literal a quote opens is closed.
struct Delimited {
    /// Where the contents start.
    start: usize,
    close: String,
    /// Whether a backslash escapes what follows it.
    escapes: bool,
}

/// The literal that quote `c`, at `at` of `line`, opens: as `language` writes it, raw or not.
/// Raw ones, where a backslash is only itself, are Rust's `r"…"` and `r#"…"#`, C++'s `R"x(…)x"`,
/// C#'s `@"…"`, Go's backticks, and the single quotes of shells, TOML and YAML.
fn delimited(line: &str, at: usize, c: char, language: &str) -> Delimited {
    let mut found = Delimited {
        start: at + 1,
        close: c.to_string(),
        escapes: true,
    };
    let before = &line[..at];
    // Whether `prefix` is a whole word's end, not the tail of a longer name.
    let starts = |prefix: &str| !prefix.ends_with(|c: char| c.is_alphanumeric() || c == '_');
    match (language, c) {
        ("rust", '"') => {
            let unhashed = before.trim_end_matches('#');
            let hashes = before.len() - unhashed.len();
            let raw = (unhashed.strip_suffix('r'))
                .map(|rest| rest.strip_suffix(['b', 'c']).unwrap_or(rest))
                .is_some_and(starts);
            if raw {
                found.close.push_str(&"#".repeat(hashes));
                found.escapes = false;
            }
        }
        ("cpp", '"') if before.ends_with('R') => {
            if let Some(open) = line[at + 1..].find('(') {
                found.close = format!("){}\"", &line[at + 1..at + 1 + open]);
                found.start = at + 2 + open;
                found.escapes = false;
            }
        }
        ("csharp", '"') if before.ends_with('@') || before.ends_with("@$") => {
            found.escapes = false;
        }
        ("go", '`') | ("bash" | "toml" | "yaml", '\'') => found.escapes = false,
        _ => {}
    }
    found
}

/// The string literals of one `line` of `language`, read from its start: a quote opens one, and
/// its closing delimiter, unescaped unless the literal is raw, closes it. Where `'` writes a
/// character and not a string, a character literal is skipped whole, so that `'"'` opens nothing.
pub fn literals(line: &str, language: &str) -> Vec<Literal> {
    let characters = matches!(
        language,
        "rust" | "c" | "cpp" | "csharp" | "go" | "java" | "kotlin" | "swift"
    );
    let mut found = Vec::new();
    let mut next = 0;
    while let Some(c) = line[next..].chars().next() {
        let at = next;
        next += c.len_utf8();
        if c == '\'' && characters {
            let mut inside = line[next..].chars();
            let length = match (inside.next(), inside.next(), inside.next()) {
                (Some('\\'), Some(escaped), Some('\'')) => Some(2 + escaped.len_utf8()),
                (Some(one), Some('\''), _) => Some(1 + one.len_utf8()),
                _ => None,
            };
            next += length.unwrap_or(0);
            continue;
        }
        if !matches!(c, '"' | '\'' | '`') {
            continue;
        }
        let literal = delimited(line, at, c, language);
        let mut inside = line[literal.start..].char_indices();
        let mut closed = None;
        while let Some((offset, c)) = inside.next() {
            if c == '\\' && literal.escapes {
                inside.next();
            } else if line[literal.start + offset..].starts_with(&literal.close) {
                closed = Some(literal.start + offset);
                break;
            }
        }
        let end = closed.map(|closed| closed + literal.close.len());
        found.push(Literal {
            contents: literal.start..closed.unwrap_or(line.len()),
            end,
        });
        next = end.unwrap_or(line.len());
    }
    found
}

/// Whether `text` starts a drive path: `C:\`, `C:\\` or `C:/`.
fn drive(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'/' | b'\\')
}

/// Whether `name` is a drive, as a guest path's first name: `C:`.
fn is_drive(name: &str) -> bool {
    matches!(name.as_bytes(), [letter, b':'] if letter.is_ascii_alphabetic())
}

/// A literal's contents as written, read as a path with `/` for every separator, or `None` for
/// one that isn't a path. A doubled backslash is an escaped separator. A single one is a
/// separator only in a path that starts as Windows writes one (`.\`, `..\`, `C:\`), as a raw
/// string has it; anywhere else it is an escape, such as `\n`.
pub fn separated(written: &str) -> Option<String> {
    if written.len() > MAX_LITERAL || written.contains("://") {
        return None;
    }
    let windows = drive(written) || written.starts_with(".\\") || written.starts_with("..\\");
    let mut path = String::with_capacity(written.len());
    let mut chars = written.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if chars.next_if_eq(&'\\').is_none() && !windows {
                    return None;
                }
                path.push('/');
            }
            c if c.is_control() => return None,
            c => path.push(c),
        }
    }
    Some(path)
}

/// The folder `file`, a guest path, is in.
fn folder_of(file: &str) -> Option<&str> {
    let (folder, _) = file.rsplit_once('/')?;
    Some(if folder.is_empty() { "/" } else { folder })
}

/// The most links followed to resolve one path.
const MAX_LINKS: usize = 40;

/// A guest path being walked, a name at a time.
struct Walk<'a, F> {
    files: &'a F,
    parts: Vec<String>,
    /// How many of the parts `..` never removes: a Windows path's drive.
    floor: usize,
    links: usize,
}

impl<F: Files> Walk<'_, F> {
    fn path(&self) -> String {
        format!("/{}", self.parts.join("/"))
    }

    fn follow(&mut self, path: &str) -> Option<()> {
        path.split('/').try_for_each(|part| match part {
            "" | "." => Some(()),
            ".." => self.up(),
            part => {
                self.parts.push(part.to_owned());
                Some(())
            }
        })
    }

    /// `..`, as the filesystem means it: the folder holding the folder reached, which for a
    /// link is the one holding what it leads to. None from what isn't a folder, from a link
    /// to an absolute path (the preopens follow none), or above the root or the drive. In a
    /// link's target `\` separates only on a Windows path; anywhere else it is part of a name.
    fn up(&mut self) -> Option<()> {
        if self.parts.len() <= self.floor || self.files.stat(&self.path()) != Some(Found::Folder) {
            return None;
        }
        while let Some(target) = self.files.link(&self.path()) {
            self.links += 1;
            // A walk with a drive for its floor is of a Windows host's path.
            let windows = self.floor > 0;
            let target = if windows {
                target.replace('\\', "/")
            } else {
                target
            };
            if self.links > MAX_LINKS || target.starts_with('/') || windows && drive(&target) {
                return None;
            }
            self.parts.pop();
            self.follow(&target)?;
        }
        (self.parts.len() > self.floor).then(|| {
            self.parts.pop();
        })
    }
}

/// The guest path that `path`, `/`-separated as [`separated`] gives it, names when written in
/// the file at guest path `file`. A relative path starts at the file's folder. A drive path is
/// the guest's form of it, `C:/work` as `/C:/work`. Any other absolute path names nothing: only
/// relative paths are read. The answer has no `.` or `..`: each `..` is resolved in `files`, so
/// that it means what it does there, through links too, and names nothing after a name that
/// isn't a folder. Other links are left in the path.
pub fn resolve(files: &impl Files, file: &str, path: &str) -> Option<String> {
    let mut walk = Walk {
        files,
        parts: Vec::new(),
        floor: 0,
        links: 0,
    };
    let rest = if drive(path) {
        walk.parts
            .push(format!("{}:", path[..1].to_ascii_uppercase()));
        walk.floor = 1;
        &path[3..]
    } else if path.starts_with('/') {
        return None;
    } else {
        let folder = folder_of(file)?.strip_prefix('/')?;
        walk.follow(folder)?;
        // A drive is as far up as a Windows path goes.
        walk.floor = usize::from(walk.parts.first().is_some_and(|part| is_drive(part)));
        path
    };
    walk.follow(rest)?;
    Some(walk.path())
}

/// `text`'s line holding `offset`: where it starts, and the line without its end.
fn line_at(text: &str, offset: usize) -> (usize, &str) {
    let start = text[..offset].rfind('\n').map_or(0, |at| at + 1);
    let end = text[offset..]
        .find('\n')
        .map_or(text.len(), |at| offset + at);
    let line = &text[start..end];
    (start, line.strip_suffix('\r').unwrap_or(line))
}

/// The literal of `text` that `offset` is in, or at either end of: its contents' range in
/// `text`.
pub fn literal_at(text: &str, offset: usize, language: &str) -> Option<Range<usize>> {
    if offset > text.len() || !text.is_char_boundary(offset) {
        return None;
    }
    let (start, line) = line_at(text, offset);
    let at = offset - start;
    (literals(line, language).into_iter())
        .map(|literal| literal.contents)
        .find(|contents| contents.start <= at && at <= contents.end)
        .map(|contents| start + contents.start..start + contents.end)
}

/// One name to offer at the caret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The file's or folder's whole name.
    pub name: String,
    /// What replaces the word before the caret to make it.
    pub insert: String,
    pub folder: bool,
    /// Its guest path.
    pub path: String,
}

/// The names that finish the path typed before `offset`, in a literal of `text`, the file at
/// guest path `file`: the entries of the folder written so far, folders first. Nothing until the
/// path has a separator. Whether more were left out than [`MAX_ENTRIES`] comes with them: those
/// left out are the ones the word before the caret matches least.
///
/// The editor replaces only the word before the caret (letters, digits and `_`) for a plugin
/// that can't write, so an entry must begin with what was typed of its name before that word,
/// such as `my-` of `my-fi`, and inserts the rest.
pub fn complete(
    files: &impl Files,
    file: &str,
    text: &str,
    offset: usize,
    language: &str,
) -> (Vec<Entry>, bool) {
    let none = (Vec::new(), false);
    let Some(literal) = literal_at(text, offset, language) else {
        return none;
    };
    let typed = &text[literal.start..offset];
    let Some(path) = separated(typed) else {
        return none;
    };
    let Some((written, name)) = path.rsplit_once('/') else {
        return none;
    };
    // The separator stays on the folder, so `C:/` is a drive path still. A path that starts
    // with it is absolute.
    let folder = match written {
        "" => return none,
        written => format!("{written}/"),
    };
    let Some(folder) = resolve(files, file, &folder) else {
        return none;
    };
    let word: usize = (name.chars().rev())
        .take_while(|&c| c.is_alphanumeric() || c == '_')
        .map(char::len_utf8)
        .sum();
    let kept = &name[..name.len() - word];
    let mut entries: Vec<Entry> = (files.list(&folder).into_iter())
        .filter(|(entry, _)| !entry.starts_with('.') || name.starts_with('.'))
        .filter(|(entry, _)| !entry.contains(['\\', '"', '\'', '`']))
        .filter(|(entry, _)| !entry.chars().any(char::is_control))
        .filter_map(|(entry, is_folder)| {
            let insert = entry.strip_prefix(kept)?.to_owned();
            (!insert.is_empty()).then(|| Entry {
                path: format!("{}/{entry}", folder.trim_end_matches('/')),
                name: entry,
                insert,
                folder: is_folder,
            })
        })
        .collect();
    entries.sort_by(|a, b| (!a.folder, &a.name).cmp(&(!b.folder, &b.name)));
    let more = entries.len() > MAX_ENTRIES;
    if more {
        // Cut by what is typed, so that typing on brings a name back. The sort is stable.
        let word = &name[name.len() - word..];
        entries.sort_by_cached_key(|entry| unlikeness(&entry.insert, word));
        entries.truncate(MAX_ENTRIES);
    }
    (entries, more)
}

/// How badly `name` matches `word`, ignoring case: 0 if it starts with it, 1 if it has its
/// characters in order, as the editor's menu still takes them, else 2.
fn unlikeness(name: &str, word: &str) -> u8 {
    let (name, word) = (name.to_lowercase(), word.to_lowercase());
    if name.starts_with(&word) {
        return 0;
    }
    let mut rest = name.chars();
    let ordered = word.chars().all(|wanted| rest.any(|c| c == wanted));
    if ordered { 1 } else { 2 }
}

/// The file that the literal at `offset` of `text`, the file at guest path `file`, names.
pub fn definition(
    files: &impl Files,
    file: &str,
    text: &str,
    offset: usize,
    language: &str,
) -> Option<String> {
    let literal = literal_at(text, offset, language)?;
    let path = separated(&text[literal])?;
    if path.is_empty() {
        return None;
    }
    let path = resolve(files, file, &path)?;
    matches!(files.stat(&path), Some(Found::File { .. })).then_some(path)
}

/// A literal naming a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sized {
    /// Just past the literal's closing quote, in the text.
    pub offset: usize,
    /// The file's guest path.
    pub path: String,
    pub size: u64,
}

/// The files named by the closed literals of `text`, the file at guest path `file`, whose end is
/// in `range`: those written with a separator, so that a word that happens to be a file's name
/// is left alone. At most [`MAX_HINTS`] literals are looked up.
pub fn sizes(
    files: &impl Files,
    file: &str,
    text: &str,
    range: Range<usize>,
    language: &str,
) -> Vec<Sized> {
    let mut found = Vec::new();
    let mut looked = 0;
    let mut start = 0;
    for line in text.split_inclusive('\n') {
        let next = start + line.len();
        if next > range.start && start < range.end {
            for literal in literals(line.trim_end_matches(['\n', '\r']), language) {
                let Some(offset) = literal.end.map(|end| start + end) else {
                    continue;
                };
                if !range.contains(&offset) || looked == MAX_HINTS {
                    continue;
                }
                let Some(path) = separated(&line[literal.contents]) else {
                    continue;
                };
                if !path.contains('/') {
                    continue;
                }
                let Some(path) = resolve(files, file, &path) else {
                    continue;
                };
                looked += 1;
                if let Some(Found::File { size }) = files.stat(&path) {
                    found.push(Sized { offset, path, size });
                }
            }
        }
        start = next;
    }
    found
}

/// `bytes` as a size to read: `812 B`, `1.5 KB`, `3.0 MB`.
pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    // What would round to 1024.0 is the next unit's 1.0.
    while value >= 1023.95 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}
