//! Hostile text through the built-in grammars that stay native, whose C
//! external scanners run with the app's rights: a fresh parse, up to
//! [`MAX_EDITS`] edits each with an incremental reparse, then a walk of the
//! whole tree and a highlight of the whole text, injections included only
//! in a language from [`NATIVE`]. Nothing is compared, so the
//! only failures are sanitizer reports, aborts, panics, hangs and running out
//! of memory. Run it with `-timeout=10 -rss_limit_mb=2048` (see README.md).
//!
//! The input is plain bytes, so a text file is a seed as it stands:
//!
//! - with `NATIVE_SCANNER=<language>` set, the grammar is that one and the
//!   whole input is the text; unset, the first byte picks one from
//!   [`NATIVE`], modulo its length, and the rest is the text.
//! - the text ends at the first `0xff` byte, which UTF-8 never holds. What
//!   follows is the edit script: up to [`MAX_EDITS`] records of a start and an
//!   end (`u16` little-endian each, taken modulo the text's length plus one and
//!   moved back to a char boundary), a length byte, and that many bytes of
//!   inserted text. A record cut short ends the script.
//!
//! Bytes are UTF-8 lossily decoded, with `\r\n` and `\r` as `\n`, as a
//! buffer holds them. `crates/fe-syntax/tests/native_scanner_inputs.rs`
//! decodes `fuzz/regressions/native_scanners/` the same way: keep the two in
//! step.

#![no_main]

use std::{ops::Range, sync::OnceLock};

use fe_buffer::{Bias, Buffer, Origin, Text};
use fe_syntax::{HighlightSpan, Syntax, language_by_name, language_names, loaded_language};
use libfuzzer_sys::fuzz_target;

/// The built-in grammars with a C external scanner that stay native, from
/// `docs/decisions/mmtvcy52fr-native-grammars-as-wasm.md` (T2173). The gate
/// test holds the same list.
const NATIVE: [&str; 8] = [
    "css",
    "javascript",
    "just",
    "lua",
    "rust",
    "toml",
    "typescript",
    "tsx",
];

const MAX_TEXT: usize = 64 * 1024;
const MAX_EDITS: usize = 8;
/// Where the text ends and the edit script starts.
const SCRIPT: u8 = 0xff;

fuzz_target!(|data: &[u8]| run(data));

/// The grammar `NATIVE_SCANNER` fixes, if it's set.
fn fixed() -> Option<&'static str> {
    static FIXED: OnceLock<Option<&'static str>> = OnceLock::new();
    *FIXED.get_or_init(|| {
        let name = std::env::var("NATIVE_SCANNER").ok()?;
        let found = NATIVE.iter().find(|native| **native == name);
        Some(found.unwrap_or_else(|| panic!("NATIVE_SCANNER={name} is not one of {NATIVE:?}")))
    })
}

fn run(data: &[u8]) {
    let (name, data) = match fixed() {
        Some(name) => (name, data),
        None => {
            let Some((&first, rest)) = data.split_first() else {
                return;
            };
            (NATIVE[usize::from(first) % NATIVE.len()], rest)
        }
    };
    let language = language_by_name(name).expect("every native grammar is built in");
    let (text, mut script) = match data.iter().position(|&byte| byte == SCRIPT) {
        Some(at) => (&data[..at], &data[at + 1..]),
        None => (data, &[][..]),
    };

    let mut buffer = Buffer::new(&decode(text));
    let mut syntax = Syntax::new(language, buffer.current());
    syntax.finish(syntax.parse_job().run());

    for _ in 0..MAX_EDITS {
        let Some((start, end, insert, rest)) = record(script) else {
            break;
        };
        script = rest;
        let text = buffer.text();
        let start = boundary(text, start);
        let end = boundary(text, end);
        let insert = decode(insert);
        if buffer.len() + insert.len() > MAX_TEXT {
            break;
        }
        buffer.edit([(start.min(end)..start.max(end), insert)], Origin::User);
        syntax.edit(buffer.current());
        syntax.finish(syntax.parse_job().run());
    }

    if let Some(tree) = syntax.tree() {
        // Every node, reading what a consumer of the tree reads.
        let mut cursor = tree.walk();
        'walk: loop {
            let node = cursor.node();
            std::hint::black_box((
                node.kind(),
                node.byte_range(),
                node.start_position(),
                node.is_error(),
                node.is_missing(),
                cursor.field_name(),
            ));
            if cursor.goto_first_child() || cursor.goto_next_sibling() {
                continue;
            }
            while !cursor.goto_next_sibling() {
                if !cursor.goto_parent() {
                    break 'walk;
                }
            }
        }
    }
    highlights(&syntax, 0..buffer.len());
    for name in language_names() {
        assert!(
            NATIVE.contains(&name) || loaded_language(name).is_none(),
            "{name} isn't native, so it is never loaded"
        );
    }
}

/// One edit record from the front of `script`, and the rest of it.
fn record(script: &[u8]) -> Option<(u16, u16, &[u8], &[u8])> {
    let [s0, s1, e0, e1, len, rest @ ..] = script else {
        return None;
    };
    let len = usize::from(*len);
    (rest.len() >= len).then(|| {
        let (insert, rest) = rest.split_at(len);
        (
            u16::from_le_bytes([*s0, *s1]),
            u16::from_le_bytes([*e0, *e1]),
            insert,
            rest,
        )
    })
}

/// Highlights `range`, compiling the injected languages it needs that are in
/// [`NATIVE`]. The rest stay uncompiled, so their injections are skipped and
/// no other grammar's scanner runs: rustdoc's Markdown scanners in a Rust doc
/// comment, say, or bash's in a just recipe. Otherwise `syntax_edits.rs`'s.
fn highlights(syntax: &Syntax, range: Range<usize>) -> Vec<HighlightSpan> {
    loop {
        let spans = syntax.highlights(range.clone());
        let missing: Vec<_> = syntax
            .take_missing_languages()
            .into_iter()
            .filter(|name| NATIVE.contains(name))
            .collect();
        if missing.is_empty() {
            return spans;
        }
        for name in missing {
            language_by_name(name);
        }
    }
}

/// `bytes` as UTF-8 with `\n` line endings, as a buffer holds it, cut to
/// `MAX_TEXT`. A copy of `syntax_edits.rs`'s.
fn decode(bytes: &[u8]) -> String {
    let mut text = String::from_utf8_lossy(bytes)
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let mut len = text.len().min(MAX_TEXT);
    while !text.is_char_boundary(len) {
        len -= 1;
    }
    text.truncate(len);
    text
}

/// An offset into `text` from a raw one, moved back to a char boundary. A
/// copy of `syntax_edits.rs`'s.
fn boundary(text: &Text, raw: u16) -> usize {
    text.clip_offset(usize::from(raw) % (text.len() + 1), Bias::Left)
}
