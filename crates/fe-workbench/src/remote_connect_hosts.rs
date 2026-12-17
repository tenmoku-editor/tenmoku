//! The Host field's suggestions in the Open Remote sheet (docs/designs/
//! remote-development.md § 2.1): the hosts of Open Recent's remote entries,
//! most recent first; the concrete `Host` names in `~/.ssh/config`, with
//! their `HostName`; then the hosts typed before ([`TypedHistory`]). Each
//! host is listed once, with the source that listed it first
//! ([`Source`]). [`parse_host`] says which values are ssh hosts.

// Part 3's Host step is the caller.
#![allow(dead_code)]

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use crate::coverage::glob_match;
use fe_config::recent::{ProjectLocation, RecentList};
use kiln_core::platform::{WriteOptions, write_atomic};

/// The most typed hosts kept.
pub(crate) const TYPED_CAP: usize = 50;

/// How deep `Include` is followed.
const INCLUDE_DEPTH: usize = 8;

/// Where a suggestion comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    Recent,
    SshConfig,
    Typed,
}

/// One suggested host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Suggestion {
    /// What goes in the field: `neon`, `me@box:2222`.
    pub host: String,
    /// The `HostName` the ssh config gives it, if it does.
    pub hostname: Option<String>,
    pub source: Source,
}

/// A concrete `Host` name in an ssh config.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ConfigHost {
    pub name: String,
    pub hostname: Option<String>,
}

/// The concrete hosts in the ssh config at `config`, in file order, with
/// each `Include` read where it stands (a relative one from `config`'s
/// directory, `~/` from the home directory, globs expanded). A name with
/// `*`, `?` or a leading `!` is a pattern and left out. A missing or
/// unreadable file has no hosts.
pub(crate) fn config_hosts(config: &Path) -> Vec<ConfigHost> {
    let base = config.parent().unwrap_or(Path::new(".")).to_owned();
    let mut parse = Parse::default();
    read_config(config, &base, 0, &mut parse);
    parse.out
}

/// What reading a config builds, carried through `Include`s as if their
/// lines stood where the `Include` does.
#[derive(Default)]
struct Parse {
    out: Vec<ConfigHost>,
    /// The concrete names of the current `Host` line, which a `HostName`
    /// applies to; empty before any, after a `Match`, or for patterns only.
    active: Vec<String>,
    stack: Vec<PathBuf>,
}

fn read_config(file: &Path, base: &Path, depth: usize, parse: &mut Parse) {
    let Ok(text) = fs::read_to_string(file) else {
        return;
    };
    if parse.stack.iter().any(|seen| seen == file) {
        return;
    }
    parse.stack.push(file.to_owned());
    for line in text.lines() {
        let Some((keyword, value)) = split_keyword(line) else {
            continue;
        };
        match keyword.to_ascii_lowercase().as_str() {
            "host" => {
                parse.active.clear();
                for name in words(value) {
                    if is_pattern(&name) {
                        continue;
                    }
                    if !parse.out.iter().any(|h| h.name == name) {
                        parse.out.push(ConfigHost {
                            name: name.clone(),
                            hostname: None,
                        });
                    }
                    parse.active.push(name);
                }
            }
            "match" => parse.active.clear(),
            "hostname" => {
                if let Some(target) = words(value).into_iter().next() {
                    for name in &parse.active {
                        if let Some(host) = parse.out.iter_mut().find(|h| &h.name == name) {
                            host.hostname.get_or_insert_with(|| target.clone());
                        }
                    }
                }
            }
            "include" if depth < INCLUDE_DEPTH => {
                for pattern in words(value) {
                    for path in expand_include(&pattern, base) {
                        read_config(&path, base, depth + 1, parse);
                    }
                }
            }
            _ => {}
        }
    }
    parse.stack.pop();
}

/// `Keyword value` or `Keyword=value`, without comments; `None` for a
/// blank or comment line.
fn split_keyword(line: &str) -> Option<(&str, &str)> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let end = line.find(|c: char| c.is_whitespace() || c == '=')?;
    let value = line[end..].trim_start_matches(|c: char| c.is_whitespace() || c == '=');
    Some((&line[..end], value.trim()))
}

/// The words of a value, split on whitespace, with double quotes grouping
/// and a `#` starting a comment.
fn words(value: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut any = false;
    for c in value.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            '#' if !quoted => break,
            c if c.is_whitespace() && !quoted => {
                if any {
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            c => {
                cur.push(c);
                any = true;
            }
        }
    }
    if any {
        out.push(cur);
    }
    out
}

fn is_pattern(name: &str) -> bool {
    name.starts_with('!') || name.contains(['*', '?'])
}

/// The files `pattern` names: `~/` from the home directory, a relative path
/// from `base`, `*`, `?` and `[..]` matching within one path component.
fn expand_include(pattern: &str, base: &Path) -> Vec<PathBuf> {
    let path = match pattern.strip_prefix("~/") {
        Some(rest) => match std::env::var_os("HOME") {
            Some(home) => PathBuf::from(home).join(rest),
            None => return Vec::new(),
        },
        None if Path::new(pattern).is_absolute() => PathBuf::from(pattern),
        None => base.join(pattern),
    };
    let mut paths = vec![PathBuf::new()];
    for part in path.components() {
        let part = part.as_os_str().to_string_lossy().into_owned();
        let mut next = Vec::new();
        for dir in &paths {
            if part.contains(['*', '?', '[']) {
                let pattern_chars: Vec<char> = part.chars().collect();
                let dir_path = if dir.as_os_str().is_empty() {
                    PathBuf::from(".")
                } else {
                    dir.clone()
                };
                let mut names: Vec<String> = fs::read_dir(&dir_path)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .filter_map(|e| e.file_name().into_string().ok())
                    .filter(|name| {
                        let name: Vec<char> = name.chars().collect();
                        glob_match(&pattern_chars, &name)
                    })
                    .collect();
                names.sort();
                next.extend(names.into_iter().map(|name| dir.join(name)));
            } else {
                next.push(dir.join(&part));
            }
        }
        paths = next;
    }
    paths.retain(|p| p.is_file());
    paths
}

/// The suggestions: recent hosts (as `recent` lists them, most recent
/// first), then the hosts of the ssh config at `config`, then `typed`; each
/// host once.
pub(crate) fn suggestions(
    recent: &RecentList,
    config: &Path,
    typed: &TypedHistory,
) -> Vec<Suggestion> {
    let mut out: Vec<Suggestion> = Vec::new();
    let config = config_hosts(config);
    let mut add = |host: String, source: Source| {
        if !out.iter().any(|s| s.host == host) {
            let hostname = config.iter().find(|h| h.name == host);
            out.push(Suggestion {
                hostname: hostname.and_then(|h| h.hostname.clone()),
                host,
                source,
            });
        }
    };
    for location in &recent.folders {
        if let ProjectLocation::Remote { host, .. } = location {
            add(host.to_string(), Source::Recent);
        }
    }
    for host in &config {
        add(host.name.clone(), Source::SshConfig);
    }
    for host in &typed.hosts {
        add(host.clone(), Source::Typed);
    }
    out
}

/// The hosts the user connected to by typing, newest first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct TypedHistory {
    pub hosts: Vec<String>,
}

impl TypedHistory {
    /// `<state_dir>/typed-hosts.txt`.
    pub(crate) fn path() -> Option<PathBuf> {
        fe_config::paths::state_dir().map(|dir| dir.join("typed-hosts.txt"))
    }

    /// The list at `path`, one host a line; a missing or unreadable file is
    /// an empty list.
    pub(crate) fn load(path: &Path) -> Self {
        let text = fs::read_to_string(path).unwrap_or_default();
        let hosts = text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .take(TYPED_CAP)
            .map(str::to_owned)
            .collect();
        Self { hosts }
    }

    /// Puts `host` first, once, and drops what is past the cap.
    pub(crate) fn record(&mut self, host: &str) {
        self.hosts.retain(|h| h != host);
        self.hosts.insert(0, host.to_owned());
        self.hosts.truncate(TYPED_CAP);
    }

    pub(crate) fn save(&self, path: &Path) -> io::Result<()> {
        let mut text = self.hosts.join("\n");
        text.push('\n');
        let options = WriteOptions {
            create_dirs: true,
            ..WriteOptions::default()
        };
        write_atomic(path, text.as_bytes(), options)
    }
}

/// What a valid Host value is: the ssh destination and, for an `ssh://`
/// location, the folder it names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Entered {
    /// `[user@]host[:port]`.
    pub host: String,
    /// The folder of an `ssh://` form, for the Folder step.
    pub folder: Option<String>,
}

/// The Host field's refusal, "Not an ssh host"; part 3's Host step words it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NotSshHost;

/// Reads what was typed in the Host field: `neon`, `me@box`, `me@box:2222`
/// or `ssh://me@box:2222/srv/app`. A space, nothing, or another scheme is
/// [`NotSshHost`].
pub(crate) fn parse_host(text: &str) -> Result<Entered, NotSshHost> {
    let text = text.trim();
    if text.is_empty() || text.contains(char::is_whitespace) {
        return Err(NotSshHost);
    }
    if text.contains("://") {
        return match ProjectLocation::parse(text) {
            Ok(ProjectLocation::Remote { host, path }) => Ok(Entered {
                host: host.to_string(),
                folder: Some(path.to_string()),
            }),
            _ => Err(NotSshHost),
        };
    }
    fe_config::recent::HostId::ssh(text)
        .map(|host| Entered {
            host: host.to_string(),
            folder: None,
        })
        .map_err(|_| NotSshHost)
}
