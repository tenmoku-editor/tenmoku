// SPDX-License-Identifier: Apache-2.0

//! Path helpers that app crates would otherwise each keep a copy of:
//! canonicalising without failing, and working out `.` and `..` by the
//! spelling alone.
//!
//! On Windows [`platform::canonicalize`] keeps a UNC verbatim path verbatim,
//! where `dunce` strips it; Windows CI covers that.

use std::path::{Component, Path, PathBuf};

use crate::platform;

/// `path` canonicalised (symlinks resolved, in its user-facing form), or as
/// given when it can't be, such as a file that doesn't exist.
pub fn canonical_or_self(path: &Path) -> PathBuf {
    platform::canonicalize(path).unwrap_or_else(|_| path.to_owned())
}

/// `path` with its nearest existing ancestor canonicalised and the missing
/// tail put back as written. For a path that exists this is its canonical
/// form; for one that doesn't, it still agrees with the canonical form of its
/// siblings (a root reached through `/var` vs `/private/var`).
pub fn canonical_existing_prefix(path: &Path) -> PathBuf {
    let mut tail = Vec::new();
    let mut ancestor = path;
    loop {
        if let Ok(canonical) = platform::canonicalize(ancestor) {
            let mut out = canonical;
            out.extend(tail.iter().rev());
            return out;
        }
        match (ancestor.parent(), ancestor.file_name()) {
            (Some(parent), Some(name)) => {
                tail.push(name);
                ancestor = parent;
            }
            _ => return path.to_owned(),
        }
    }
}

/// `path` with `.` and `..` taken out, as written: nothing is read from disk.
/// A `..` that has nothing to pop is kept when `path` is relative and dropped
/// at a root.
pub fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                } else if !out.has_root() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// `rel` under `root` with its `.` and `..` worked out, or `None` if it
/// leaves `root` or isn't relative.
pub fn resolve_beneath(root: &Path, rel: &str) -> Option<PathBuf> {
    let mut resolved = root.to_path_buf();
    let mut depth = 0_usize;
    for component in Path::new(rel).components() {
        match component {
            Component::Normal(name) => {
                resolved.push(name);
                depth += 1;
            }
            Component::CurDir => {}
            Component::ParentDir => {
                depth = depth.checked_sub(1)?;
                resolved.pop();
            }
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(resolved)
}
