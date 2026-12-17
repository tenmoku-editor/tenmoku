// SPDX-License-Identifier: Apache-2.0

//! What the plugin does with text, and needs no host for: finding the keywords in a file,
//! matching the excluded globs, and the results the panel lists.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

/// The most items listed, over every file.
pub const MAX_ITEMS: usize = 10_000;
/// The most items listed of one file.
pub const MAX_FILE_ITEMS: usize = 1_000;
/// The most characters of an item's text listed.
pub const MAX_LABEL_CHARS: usize = 200;

/// The saved files kept to look in again: more, and everything is.
pub const MAX_SAVED: usize = 500;

/// What changed since the last scan.
#[derive(Debug, Default)]
pub struct Pending {
    all: bool,
    files: BTreeSet<String>,
    /// A scan of these was cancelled or failed: they wait for Refresh or the next change.
    held: bool,
}

impl Pending {
    /// Whether there is something a scan should start for by itself.
    pub fn is_ready(&self) -> bool {
        !self.held && (self.all || !self.files.is_empty())
    }

    /// `files` changed, which releases what was held.
    pub fn add(&mut self, files: impl IntoIterator<Item = String>) {
        self.held = false;
        self.files.extend(files);
        if self.files.len() > MAX_SAVED {
            self.all = true;
        }
        if self.all {
            self.files.clear();
        }
    }

    /// Anything may have changed, which releases what was held.
    pub fn add_all(&mut self) {
        self.held = false;
        self.all = true;
        self.files.clear();
    }

    /// Takes back what a scan of `files`, or of every file, didn't do, and holds it all.
    pub fn hold(&mut self, files: Option<BTreeSet<String>>) {
        match files {
            Some(files) => self.add(files),
            None => self.add_all(),
        }
        self.held = true;
    }

    /// Takes what there is to scan: the files, or none for every file.
    pub fn take(&mut self) -> Option<BTreeSet<String>> {
        let taken = std::mem::take(self);
        (!taken.all).then_some(taken.files)
    }
}

/// One keyword found: where it is, and the text listed for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    /// From 0.
    pub line: u32,
    /// The keyword's bytes in its line.
    pub start: u32,
    pub end: u32,
    /// The line from the keyword on, up to the line's next one.
    pub label: String,
}

/// What a keyword is about, as the editor's own badges group them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Todo,
    Fix,
    Hack,
    Perf,
    Note,
    Test,
    /// A word of the user's own.
    Other,
}

/// What `word` is about.
pub fn kind_of(word: &str) -> Kind {
    match word {
        "TODO" => Kind::Todo,
        "FIX" | "FIXME" | "BUG" | "FIXIT" | "ISSUE" => Kind::Fix,
        "HACK" | "XXX" | "WARN" | "WARNING" => Kind::Hack,
        "PERF" | "OPTIMIZE" | "PERFORMANCE" => Kind::Perf,
        "NOTE" | "INFO" => Kind::Note,
        "TEST" | "TESTING" | "PASSED" | "FAILED" => Kind::Test,
        _ => Kind::Other,
    }
}

/// The word `label` starts with.
pub fn keyword_of(label: &str) -> &str {
    label.split(|c| !is_word(c)).next().unwrap_or_default()
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The words looked for.
#[derive(Clone, Debug, Default)]
pub struct Keywords(HashSet<String>);

impl Keywords {
    pub fn new(words: impl IntoIterator<Item = String>) -> Self {
        Self(words.into_iter().collect())
    }

    /// The keywords of `text`, in order and at most [`MAX_FILE_ITEMS`], as the editor's badges
    /// find them in a comment: a whole word followed by `:` or by `(user):`. Linear in the text.
    pub fn scan(&self, text: &str) -> Vec<Hit> {
        let mut hits = Vec::new();
        if self.0.is_empty() {
            return hits;
        }
        for (row, line) in text.split('\n').enumerate() {
            let line = line.strip_suffix('\r').unwrap_or(line);
            let found = self.scan_line(line, MAX_FILE_ITEMS - hits.len());
            for (ix, &(start, end)) in found.iter().enumerate() {
                let until = found.get(ix + 1).map_or(line.len(), |next| next.0);
                hits.push(Hit {
                    line: row as u32,
                    start: start as u32,
                    end: end as u32,
                    label: label(&line[start..until]),
                });
            }
            if hits.len() == MAX_FILE_ITEMS {
                break;
            }
        }
        hits
    }

    /// Where the keywords of `line` are, at most `max`.
    fn scan_line(&self, line: &str, max: usize) -> Vec<(usize, usize)> {
        let mut found = Vec::new();
        // The nearest `)` at or after the offset it was looked for from, kept for the offsets it
        // is still ahead of, so a line of unclosed `TODO(` is read in linear time.
        let mut closing: Option<(usize, Option<usize>)> = None;
        let mut chars = line.char_indices().peekable();
        while let Some((start, c)) = chars.next() {
            if !is_word(c) {
                continue;
            }
            let mut end = start + c.len_utf8();
            while let Some((at, next)) = chars.next_if(|(_, next)| is_word(*next)) {
                end = at + next.len_utf8();
            }
            if !self.0.contains(&line[start..end]) {
                continue;
            }
            let after = if line[end..].starts_with('(') {
                let from = end + 1;
                let close = match closing {
                    Some((looked, close))
                        if looked <= from && close.is_none_or(|close| close >= from) =>
                    {
                        close
                    }
                    _ => {
                        let close = line[from..].find(')').map(|at| from + at);
                        closing = Some((from, close));
                        close
                    }
                };
                match close {
                    Some(close) if close > from => close + 1,
                    _ => continue,
                }
            } else {
                end
            };
            if !line[after..].starts_with(':') {
                continue;
            }
            found.push((start, end));
            if found.len() == max {
                break;
            }
            // Nothing inside a tag is a tag of its own.
            while chars.next_if(|(at, _)| *at <= after).is_some() {}
        }
        found
    }
}

/// `rest` of a line as it is listed: one line of text without a comment's closing.
fn label(rest: &str) -> String {
    let mut text: String = (rest.chars().take(MAX_LABEL_CHARS))
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let mut kept = text.trim_end();
    for closing in ["*/", "-->", "--}}", "#}", "%>"] {
        kept = kept.strip_suffix(closing).unwrap_or(kept).trim_end();
    }
    let len = kept.len();
    text.truncate(len);
    text
}

/// Globs of what is left out, over paths from a project's folder, `/`-separated.
#[derive(Clone, Debug, Default)]
pub struct Globs(Vec<Glob>);

#[derive(Clone, Debug)]
struct Glob {
    /// Its segments; one segment matches a name at any depth.
    segments: Vec<Segment>,
    any_depth: bool,
}

#[derive(Clone, Debug)]
enum Segment {
    /// `**`.
    Folders,
    Literal(String),
    /// With `*` or `?`.
    Pattern(Vec<char>),
}

impl Globs {
    /// The globs `patterns` say; a blank one matches nothing.
    pub fn new<'a>(patterns: impl IntoIterator<Item = &'a str>) -> Self {
        Self(patterns.into_iter().filter_map(Glob::new).collect())
    }

    /// Whether `path` itself is left out, its name or the whole of it: the walk asks this of each
    /// folder before it goes in.
    pub fn match_path(&self, path: &str) -> bool {
        let parts: Vec<&str> = path.split('/').collect();
        self.0.iter().any(|glob| glob.matches(&parts))
    }

    /// Whether `path` or a folder it is in is left out.
    pub fn excludes(&self, path: &str) -> bool {
        (path.match_indices('/').map(|(at, _)| &path[..at]))
            .chain([path])
            .any(|path| self.match_path(path))
    }
}

impl Glob {
    fn new(pattern: &str) -> Option<Self> {
        let pattern = pattern.trim();
        let pattern = pattern.strip_prefix("./").unwrap_or(pattern);
        let anchored = pattern.trim_end_matches('/').contains('/');
        let segments: Vec<Segment> = (pattern.split('/'))
            .filter(|segment| !segment.is_empty())
            .map(|segment| match segment {
                "**" => Segment::Folders,
                _ if segment.contains(['*', '?']) => Segment::Pattern(segment.chars().collect()),
                _ => Segment::Literal(segment.to_owned()),
            })
            .collect();
        (!segments.is_empty()).then_some(Self {
            segments,
            any_depth: !anchored,
        })
    }

    fn matches(&self, parts: &[&str]) -> bool {
        if self.any_depth {
            // One segment, against the name.
            return (parts.last()).is_some_and(|name| self.segments[0].matches(name));
        }
        star(
            self.segments.len(),
            parts.len(),
            |at| matches!(self.segments[at], Segment::Folders),
            |at, part| self.segments[at].matches(parts[part]),
        )
    }
}

impl Segment {
    fn matches(&self, name: &str) -> bool {
        match self {
            Segment::Folders => true,
            Segment::Literal(literal) => literal == name,
            Segment::Pattern(pattern) => {
                let name: Vec<char> = name.chars().collect();
                star(
                    pattern.len(),
                    name.len(),
                    |at| pattern[at] == '*',
                    |at, c| pattern[at] == '?' || pattern[at] == name[c],
                )
            }
        }
    }
}

/// Whether a pattern of `pattern` parts, some of them stars, matches all of `text` parts: going
/// back to the last star alone, so at most `pattern * text` steps.
fn star(
    pattern: usize,
    text: usize,
    is_star: impl Fn(usize) -> bool,
    matches: impl Fn(usize, usize) -> bool,
) -> bool {
    let (mut at, mut seen) = (0, 0);
    let mut back: Option<(usize, usize)> = None;
    while seen < text {
        if at < pattern && is_star(at) {
            back = Some((at, seen));
            at += 1;
        } else if at < pattern && matches(at, seen) {
            at += 1;
            seen += 1;
        } else if let Some((star, taken)) = back {
            back = Some((star, taken + 1));
            at = star + 1;
            seen = taken + 1;
        } else {
            return false;
        }
    }
    (at..pattern).all(is_star)
}

/// A file with items: its root's guest path, and its path from there.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FileKey {
    pub root: String,
    pub path: String,
}

impl FileKey {
    /// The file's guest path.
    pub fn guest_path(&self) -> String {
        format!("{}/{}", self.root.trim_end_matches('/'), self.path)
    }
}

/// One item listed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// Names it in the panel: never another item's, and kept while the same text is in the file.
    pub id: u64,
    pub hit: Hit,
}

/// A file listed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileItems {
    /// Names it in the panel, as [`Item::id`] does an item.
    pub id: u64,
    pub items: Vec<Item>,
}

/// What the scans found, by file in path order.
#[derive(Clone, Debug, Default)]
pub struct Results {
    files: BTreeMap<FileKey, FileItems>,
    items: usize,
    next: u64,
    /// Whether there is more than is kept.
    pub truncated: bool,
}

impl Results {
    /// The number of items.
    pub fn len(&self) -> usize {
        self.items
    }

    pub fn is_empty(&self) -> bool {
        self.items == 0
    }

    pub fn files(&self) -> impl ExactSizeIterator<Item = (&FileKey, &FileItems)> {
        self.files.iter()
    }

    /// The file or item named `id`: its file, and the item, if it is one.
    pub fn find(&self, id: u64) -> Option<(&FileKey, Option<&Item>)> {
        self.files.iter().find_map(|(key, file)| {
            if file.id == id {
                return Some((key, None));
            }
            let item = file.items.iter().find(|item| item.id == id)?;
            Some((key, Some(item)))
        })
    }

    /// Has the whole list be `found`.
    pub fn replace(&mut self, found: Vec<(FileKey, Vec<Hit>)>, truncated: bool) {
        self.truncated = truncated;
        let mut old = std::mem::take(&mut self.files);
        self.items = 0;
        for (key, hits) in found {
            let before = old.remove(&key);
            self.insert(key, hits, before);
        }
    }

    /// Has each of `found`'s files list its hits: no hits, and it isn't listed. All their old
    /// items make room before any new one is kept.
    pub fn update(&mut self, found: Vec<(FileKey, Vec<Hit>)>) {
        let found: Vec<_> = (found.into_iter())
            .map(|(key, hits)| {
                let before = self.files.remove(&key);
                self.items -= before.as_ref().map_or(0, |file| file.items.len());
                (key, hits, before)
            })
            .collect();
        for (key, hits, before) in found {
            self.insert(key, hits, before);
        }
    }

    fn insert(&mut self, key: FileKey, mut hits: Vec<Hit>, before: Option<FileItems>) {
        let room = MAX_ITEMS - self.items;
        if hits.len() > room {
            hits.truncate(room);
            self.truncated = true;
        }
        if hits.is_empty() {
            return;
        }
        // An item whose text is in the file still keeps its id, the first of equals first.
        let mut ids: HashMap<String, VecDeque<u64>> = HashMap::new();
        let id = match before {
            Some(file) => {
                for item in file.items {
                    ids.entry(item.hit.label).or_default().push_back(item.id);
                }
                file.id
            }
            None => self.fresh(),
        };
        self.items += hits.len();
        let items = (hits.into_iter())
            .map(|hit| Item {
                id: (ids.get_mut(&hit.label))
                    .and_then(VecDeque::pop_front)
                    .unwrap_or_else(|| self.fresh()),
                hit,
            })
            .collect();
        self.files.insert(key, FileItems { id, items });
    }

    fn fresh(&mut self) -> u64 {
        self.next += 1;
        self.next
    }
}
