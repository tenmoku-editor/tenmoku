//! Reading mode in a headless workbench over real files: Rust and Python
//! fixtures' doc comments folded with a block above each, the boilerplate
//! folded, the editor read-only and put back as it was, a reload rebuilt,
//! large files rendered in view, and where it doesn't apply.

#![allow(clippy::single_range_in_vec_init)]

use std::{
    fs,
    ops::RangeInclusive,
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime},
};

use fe_command::{ContextFrame, ContextStack, Invocation};
use fe_gpui::{EditorView, commands::RunCommand};
use fe_project::FsChange;
use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext};

use crate::{
    Workbench,
    tests::{
        find_bar::{draw, editor, opened, pane, run},
        toasts,
    },
    workbench_commands::{
        markdown_preview::DELAY,
        reading_mode::{
            self, Analysis, DocComment, KEYS_ITEM, LARGE_BYTES, LARGE_DOCS, READING_ITEM, TOGGLE,
            analyse, is_reading, rendered,
            test_support::{doc_blocks, follow, give_up, hold, made_folds, rebuild},
        },
    },
};

/// `text` parsed as `language` and analysed, with no editor.
fn analysed(language: &str, text: &str) -> Analysis {
    let language = fe_syntax::language_by_name(language).unwrap();
    let tree = fe_syntax::parse_str(language, text, || false).unwrap();
    analyse(language.name(), &tree, text)
}

struct Reader<'a> {
    _dir: tempfile::TempDir,
    workbench: Entity<Workbench>,
    editor: Entity<EditorView>,
    cx: &'a mut VisualTestContext,
}

impl Reader<'_> {
    /// The folds the editor has, as rows.
    fn folds(&mut self) -> Vec<RangeInclusive<u32>> {
        self.editor.read_with(self.cx, |editor, _| {
            (editor.model().display().folds().iter())
                .map(|fold| fold.start..=fold.end)
                .collect()
        })
    }

    fn made(&mut self) -> Vec<RangeInclusive<u32>> {
        self.cx.update(|_, cx| made_folds(&self.editor, cx))
    }

    fn blocks(&mut self) -> Vec<(u32, u32)> {
        self.cx.update(|_, cx| doc_blocks(&self.editor, cx))
    }

    fn rendered(&mut self) -> Vec<String> {
        self.cx.update(|_, cx| rendered(&self.editor, cx))
    }

    fn reading(&mut self) -> bool {
        self.cx.update(|_, cx| is_reading(&self.editor, cx))
    }

    fn read_only(&mut self) -> bool {
        self.editor
            .read_with(self.cx, |editor, _| editor.is_read_only())
    }

    fn text(&mut self) -> String {
        self.editor
            .read_with(self.cx, |editor, _| editor.model().text().to_string())
    }

    fn toggle(&mut self) {
        run(TOGGLE, self.cx);
        draw(self.cx);
    }

    /// The status bar's items: id and text.
    fn status(&mut self) -> Vec<(String, String)> {
        let bar =
            (self.workbench).read_with(self.cx, |workbench, _| workbench.status_bar().clone());
        self.cx.update(|_, cx| {
            (bar.read(cx).items(cx).into_iter())
                .map(|item| (item.id.to_string(), item.text.to_string()))
                .collect()
        })
    }

    fn status_text(&mut self, id: &str) -> Option<String> {
        (self.status().into_iter()).find_map(|(item, text)| (item == id).then_some(text))
    }
}

/// A workbench on `files`, each written with its text, showing the last
/// as [`Reader::show`] does.
fn reader<'a>(cx: &'a mut TestAppContext, files: &[(&str, &str)]) -> Reader<'a> {
    let (dir, workbench, cx) = opened(cx, files);
    let editor = editor(&pane(&workbench, cx), cx);
    let mut reader = Reader {
        _dir: dir,
        workbench,
        editor,
        cx,
    };
    reader.show(files.last().unwrap().0);
    reader
}

impl Reader<'_> {
    /// Doc comment `ix` and its cover are drawn over all of the source row
    /// at byte `start`.
    fn covers(&mut self, ix: usize, start: usize) {
        let selector: &'static str = format!("reading-cover-{ix}").leak();
        let cover = self.cx.debug_bounds(selector).expect(selector);
        let (from, to) = self.editor.update(self.cx, |editor, _| {
            let text = editor.model().text();
            let row = text.offset_to_point(start).row;
            let end = text.row_start(row) + text.row_to_string(row).trim_end().len();
            (
                editor.caret_bounds_at(start).unwrap(),
                editor.caret_bounds_at(end).unwrap(),
            )
        });
        assert!(cover.contains(&from.center()), "{cover:?} {from:?}");
        assert!(cover.contains(&to.center()), "{cover:?} {to:?}");
    }

    /// Of the row it's on, doc comment `ix`'s last cover is drawn over bytes
    /// `part` alone.
    fn covers_just(&mut self, ix: usize, part: std::ops::Range<usize>) {
        let selector: &'static str = format!("reading-part-{ix}").leak();
        let cover = self.cx.debug_bounds(selector).expect(selector);
        let (from, to) = self.editor.update(self.cx, |editor, _| {
            (
                editor.caret_bounds_at(part.start).unwrap(),
                editor.caret_bounds_at(part.end).unwrap(),
            )
        });
        assert!(
            (cover.left() - from.left()).abs() < gpui::px(1.),
            "{cover:?}"
        );
        assert!(
            (cover.right() - to.left()).abs() < gpui::px(1.),
            "{cover:?}"
        );
        assert!(cover.contains(&gpui::point(cover.left(), from.center().y)));
    }

    /// Shows `name`, focused, its language loaded and parsed.
    fn show(&mut self, name: &str) {
        let path = self._dir.path().join(name);
        let pane = pane(&self.workbench, self.cx);
        (self.cx).update(|window, cx| pane.update(cx, |pane, cx| pane.open(path, window, cx)));
        draw(self.cx);
        self.editor = editor(&pane, self.cx);
        let editor = self.editor.clone();
        (self.cx).update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
        for _ in 0..50 {
            draw(self.cx);
            let parsed = editor.read_with(self.cx, |editor, _| {
                !editor.is_loading_language()
                    && (editor.syntax()).is_none_or(|syntax| {
                        syntax.version() == editor.model().buffer().version()
                            && !syntax.needs_parse()
                    })
            });
            if parsed {
                break;
            }
        }
    }
}

const RUST: &str = "\
//! The crate's docs,
//! on two lines.

/// Adds `a` and `b`.
///
/// Returns their sum.
pub fn add(a: u32, b: u32) -> u32 {
    a + b
}

/**
 * A block doc,
 * starred.
 */
pub struct S;

// A plain comment.
//// Not a doc comment either.
fn b() {}
";

#[gpui::test]
fn rust_doc_comments_fold_and_get_a_reserve_block(cx: &mut TestAppContext) {
    let docs = [
        (0..=1, "The crate's docs,\non two lines."),
        (3..=5, "Adds `a` and `b`.\n\nReturns their sum."),
        (10..=13, "A block doc,\nstarred."),
    ];
    let analysis = analysed("rust", RUST);
    let found: Vec<(RangeInclusive<u32>, &str)> = (analysis.docs.iter())
        .map(|doc| (doc.rows.clone(), doc.markdown.as_str()))
        .collect();
    assert_eq!(found, docs);
    assert!(!(analysis.docs.iter()).any(|doc: &DocComment| doc.before || doc.after));
    // `/*!` and an unstarred block lose their delimiters and indent.
    assert_eq!(
        reading_mode::block_doc_markdown("/*! Inner\n    indented\n      more\n*/"),
        "Inner\nindented\n  more"
    );

    let mut s = reader(cx, &[("lib.rs", RUST)]);
    s.toggle();
    assert!(s.reading());
    let rows: Vec<RangeInclusive<u32>> = docs.iter().map(|(rows, _)| rows.clone()).collect();
    assert_eq!(s.made(), rows);
    assert_eq!(s.folds(), rows);
    let above: Vec<u32> = s.blocks().iter().map(|(above, _)| *above).collect();
    assert_eq!(above, [0, 3, 10]);
    assert!(s.blocks().iter().all(|(_, rows)| *rows >= 1));
    let markdown: Vec<String> = docs.iter().map(|(_, text)| text.to_string()).collect();
    assert_eq!(s.rendered(), markdown);
    // Drawn over the block, measured at the text's width.
    assert!(s.cx.debug_bounds("reading-doc-0").is_some());

    // No row of a comment's source shows, its first among them, nor a
    // one-row comment's; of one sharing a row with code, just the comment.
    let text = "fn zero() {}\n/// One row.\nfn one() {}\n/// Two.\n/// Rows.\nfn two() {}\n\
        /** Beside. */ fn three() {}\nstruct A {\n    a: u8, /// After.\n    /// More.\n    b: u8,\n}\n\
        /** Rows\n and\n more */ fn four() {}\n";
    let around: Vec<(bool, bool)> = (analysed("rust", text).docs.iter())
        .map(|doc| (doc.before, doc.after))
        .collect();
    assert_eq!(
        around,
        [
            (false, false),
            (false, false),
            (false, true),
            (true, false),
            (false, true)
        ]
    );
    fs::write(s._dir.path().join("covers.rs"), text).unwrap();
    s.show("covers.rs");
    s.toggle();
    draw(s.cx);
    assert_eq!(s.folds(), [3..=4, 8..=9, 12..=13]);
    s.covers(0, text.find("/// One row").unwrap());
    s.covers(1, text.find("/// Two").unwrap());
    let beside = text.find("/** Beside").unwrap();
    s.covers_just(2, beside..text.find(" fn three").unwrap());
    let after = text.find("/// After.").unwrap();
    s.covers_just(3, after..after + "/// After.".len());
    let more = text.find(" more */").unwrap();
    s.covers_just(4, more..more + " more */".len());
    // Its source shows with the caret in it, not in the code beside it.
    let caret = |s: &mut Reader, at: usize| {
        s.editor.update(s.cx, |editor, cx| {
            editor.model_mut().set_cursor(at);
            cx.notify();
        });
        draw(s.cx);
        draw(s.cx);
    };
    caret(&mut s, text.find("three").unwrap());
    assert!(s.cx.debug_bounds("reading-part-2").is_some());
    caret(&mut s, beside + 5);
    assert!(s.cx.debug_bounds("reading-part-2").is_none());
    caret(&mut s, 0);
    // A click shows the source, and leaves what's below where it was but
    // for that row; moved off, it's covered again.
    let blocks = s.blocks();
    click(&mut s, "reading-cover-0", 1);
    draw(s.cx);
    assert!(s.cx.debug_bounds("reading-cover-0").is_none());
    assert_eq!(s.blocks()[0], (1, blocks[0].1 + 1));
    s.editor.update(s.cx, |editor, cx| {
        editor.model_mut().set_cursor(0);
        cx.notify();
    });
    draw(s.cx);
    draw(s.cx);
    s.covers(0, text.find("/// One row").unwrap());
    assert_eq!(s.blocks(), blocks);
    // The fold opened by hand, the source is the user's to see.
    s.editor.update(s.cx, |editor, cx| {
        editor.model_mut().unfold_rows(3..=3);
        cx.notify();
    });
    draw(s.cx);
    draw(s.cx);
    assert!(s.cx.debug_bounds("reading-cover-1").is_none());

    // Fields one after another, each with its comment after it: no field's
    // code is folded away, and each comment covers just itself.
    let fields = "struct B {\n    /// First.\n    a: u8, /// Of a.\n    b: u8, /// Of b.\n    /// More of b.\n    c: u8, /// Of c.\n}\n";
    let docs: Vec<(RangeInclusive<u32>, String)> = (analysed("rust", fields).docs.into_iter())
        .map(|doc| (doc.rows, doc.markdown))
        .collect();
    assert_eq!(
        docs,
        [
            (1..=1, "First.".to_owned()),
            (2..=2, "Of a.".to_owned()),
            (3..=4, "Of b.\nMore of b.".to_owned()),
            (5..=5, "Of c.".to_owned()),
        ]
    );
    fs::write(s._dir.path().join("fields.rs"), fields).unwrap();
    s.show("fields.rs");
    s.toggle();
    draw(s.cx);
    draw(s.cx);
    assert_eq!(s.folds(), [3..=4]);
    for field in ["a: u8", "b: u8", "c: u8"] {
        let at = fields.find(field).unwrap();
        let shown = s
            .editor
            .update(s.cx, |editor, _| editor.caret_bounds_at(at + 1));
        let shown = shown.expect(field);
        for ix in 0..4 {
            for name in ["reading-part", "reading-cover"] {
                let selector: &'static str = format!("{name}-{ix}").leak();
                if let Some(cover) = s.cx.debug_bounds(selector) {
                    assert!(!cover.contains(&shown.center()), "{field} under {selector}");
                }
            }
        }
    }
    for (ix, part) in [(1, "/// Of a."), (2, "/// Of b."), (3, "/// Of c.")] {
        let at = fields.find(part).unwrap();
        s.covers_just(ix, at..at + part.len());
    }

    // Two runs of `///` split by a row of code alone are two comments, and
    // the code between them shows (review F20).
    let split = "/// One.\n/// Run.\nconst A: u8 = 1;\n/// Two.\n/// Run.\nfn b() {}\n";
    let docs: Vec<(RangeInclusive<u32>, String)> = (analysed("rust", split).docs.into_iter())
        .map(|doc| (doc.rows, doc.markdown))
        .collect();
    assert_eq!(
        docs,
        [
            (0..=1, "One.\nRun.".to_owned()),
            (3..=4, "Two.\nRun.".to_owned()),
        ]
    );
    fs::write(s._dir.path().join("split.rs"), split).unwrap();
    s.show("split.rs");
    s.toggle();
    draw(s.cx);
    assert_eq!(s.rendered(), ["One.\nRun.", "Two.\nRun."]);
    assert_eq!(s.folds(), [0..=1, 3..=4]);
    let above: Vec<u32> = s.blocks().iter().map(|(above, _)| *above).collect();
    assert_eq!(above, [0, 3]);
    let code = s
        .editor
        .read_with(s.cx, |editor, _| editor.shows_buffer_row(2));
    assert_eq!(code, Some(true));
    let at = split.find("const A").unwrap();
    let shown = s
        .editor
        .update(s.cx, |editor, _| editor.caret_bounds_at(at + 1))
        .unwrap();
    for ix in 0..2 {
        for name in ["reading-part", "reading-cover"] {
            let selector: &'static str = format!("{name}-{ix}").leak();
            if let Some(cover) = s.cx.debug_bounds(selector) {
                assert!(!cover.contains(&shown.center()), "code under {selector}");
            }
        }
    }
}

const PYTHON: &str = r#""""Module docstring."""

import os


class A:
    """Class docstring.

    More text.
    """

    def m(self):
        """Method docstring."""
        x = 1
        "not a docstring"


def f():
    x = 1
    """Not first either."""
"#;

#[gpui::test]
fn python_docstrings_render_but_plain_strings_do_not(cx: &mut TestAppContext) {
    let analysis = analysed("python", PYTHON);
    let docs: Vec<(RangeInclusive<u32>, &str)> = (analysis.docs.iter())
        .map(|doc| (doc.rows.clone(), doc.markdown.as_str()))
        .collect();
    assert_eq!(
        docs,
        [
            (0..=0, "Module docstring."),
            (6..=9, "Class docstring.\n\nMore text."),
            (12..=12, "Method docstring."),
        ]
    );
    let markdown = |parts: &[&str]| reading_mode::docstring_markdown(parts);
    assert_eq!(markdown(&["b'''bytes'''"]), None);
    assert_eq!(
        markdown(&["r'''Raw\n\tindented\n'''"]).as_deref(),
        Some("Raw\nindented")
    );
    // A raw string's backslashes stay; another's are escapes.
    assert_eq!(markdown(&[r"r'\d+ \n'"]).as_deref(), Some(r"\d+ \n"));
    assert_eq!(
        markdown(&[r"'a\tb \\ \x41\u00e9\101 \q \x4'"]).as_deref(),
        Some("a        b \\ A\u{e9}A \\q \\x4")
    );
    // Literals side by side are one string, and parentheses are nothing; a
    // formatted string is no docstring.
    let forms = concat!(
        "def a():\n    \"hello \" 'world'\n\n",
        "def b():\n    (\"one \"\n     \"two\")\n\n",
        "def c():\n    f\"{name}\"\n\n",
        "def d():\n    \"half \" f\"{name}\"\n\n",
        "def e():\n    \"half \" b\"bytes\"\n",
    );
    let docs: Vec<(RangeInclusive<u32>, String)> = (analysed("python", forms).docs.into_iter())
        .map(|doc| (doc.rows, doc.markdown))
        .collect();
    assert_eq!(
        docs,
        [
            (1..=1, "hello world".to_owned()),
            (4..=5, "one two".to_owned())
        ]
    );

    let mut s = reader(cx, &[("a.py", PYTHON)]);
    s.toggle();
    assert_eq!(s.folds(), [6..=9]);
    // The caret hasn't moved, so even its row's source is covered.
    draw(s.cx);
    s.covers(0, 0);
    s.covers(1, PYTHON.find("\"\"\"Class").unwrap());
    let above: Vec<u32> = s.blocks().iter().map(|(above, _)| *above).collect();
    assert_eq!(above, [0, 6, 12]);
    let rendered = s.rendered();
    assert!(!rendered.iter().any(|doc| doc.contains("not a docstring")));
    assert!(!rendered.iter().any(|doc| doc.contains("Not first")));
}

/// `rows` rows of filler after `head`, so the view scrolls.
fn long(head: &str, rows: usize) -> String {
    let mut text = head.to_owned();
    text.extend((0..rows).map(|n| format!("fn filler_{n}() {{}}\n")));
    text
}

#[gpui::test]
fn toggle_makes_read_only_and_restores_exactly(cx: &mut TestAppContext) {
    let text = long(
        "/// Doc.\n/// More.\nfn a() {\n    one();\n    two();\n}\n",
        200,
    );
    let mut s = reader(cx, &[("a.rs", &text)]);
    // The user's own fold, caret and scroll.
    let caret = text.find("two").unwrap();
    s.editor.update(s.cx, |editor, cx| {
        editor.model_mut().fold_rows(2..=5);
        editor.model_mut().set_cursor(caret);
        editor.set_scroll_top(3., cx);
        cx.notify();
    });
    draw(s.cx);
    let (folds, selection, top) = s.editor.read_with(s.cx, |editor, _| {
        (
            editor.model().display().folds().to_vec(),
            editor.model().primary_selection(),
            editor.scroll_top(),
        )
    });

    s.toggle();
    assert!(s.read_only());
    assert_eq!(s.made(), [0..=1]);
    assert_eq!(
        s.status_text(READING_ITEM).as_deref(),
        Some("Reading"),
        "{:?}",
        s.status()
    );
    // Typed keys edit nothing, and the first says how to edit.
    s.cx.simulate_keystrokes("x y enter");
    draw(s.cx);
    assert_eq!(s.text(), text);
    assert_eq!(
        s.status_text(KEYS_ITEM).as_deref(),
        Some("Reading mode: run Toggle Reading Mode to edit")
    );
    // Moving around while reading, opening the user's fold and making
    // another (review F13).
    s.editor.update(s.cx, |editor, cx| {
        editor.model_mut().set_cursor(0);
        editor.set_scroll_top(0., cx);
        editor.model_mut().unfold_rows(2..=2);
        editor.model_mut().fold_rows(10..=12);
        cx.notify();
    });
    draw(s.cx);
    // Theirs stays open as reading mode builds again.
    s.cx.update(|_, cx| rebuild(&s.editor, cx));
    draw(s.cx);
    assert_eq!(s.folds(), [0..=1, 10..=12]);

    s.toggle();
    assert!(!s.reading());
    assert!(!s.read_only());
    // The one opened is closed again, the one made stays.
    assert_eq!(s.folds(), [2..=5, 10..=12]);
    s.editor.update(s.cx, |editor, cx| {
        editor.model_mut().unfold_rows(10..=12);
        cx.notify();
    });
    let (folds_now, selection_now, top_now) = s.editor.read_with(s.cx, |editor, _| {
        (
            editor.model().display().folds().to_vec(),
            editor.model().primary_selection(),
            editor.scroll_top(),
        )
    });
    assert_eq!(folds_now, folds);
    assert_eq!(selection_now, selection);
    assert_eq!(top_now, top);
    assert_eq!(s.blocks(), []);
    assert_eq!(s.status_text(READING_ITEM), None);

    // The text changed while reading: the caret, in the user's fold opened
    // meanwhile, stays where it is as the fold closes (review F16).
    s.toggle();
    let path = s
        .editor
        .read_with(s.cx, |editor, _| editor.model().path().unwrap().to_owned());
    s.editor.update(s.cx, |editor, cx| {
        editor.model_mut().unfold_rows(2..=2);
        editor.model_mut().set_cursor(caret);
        cx.notify();
    });
    draw(s.cx);
    changed_on_disk(&mut s, &path, &format!("{text}fn added() {{}}\n"));
    let at = s.editor.read_with(s.cx, |editor, _| {
        let model = editor.model();
        (
            model.primary_selection(),
            model.text().offset_to_point(caret).row,
        )
    });
    assert_eq!(at.1, 4);
    s.toggle();
    assert!(!s.reading());
    assert_eq!(s.folds(), [2..=5]);
    let now = s
        .editor
        .read_with(s.cx, |editor, _| editor.model().primary_selection());
    assert_eq!(now, at.0);

    // A file already read-only stays so.
    s.editor
        .update(s.cx, |editor, cx| editor.set_read_only(true, cx));
    s.toggle();
    assert!(s.reading() && s.read_only());
    s.toggle();
    assert!(!s.reading());
    assert!(s.read_only());

    // A split of an editor reading doesn't read, and edits as the editor
    // did before.
    s.editor
        .update(s.cx, |editor, cx| editor.set_read_only(false, cx));
    s.toggle();
    let reading = s.editor.clone();
    run("pane.split_right", s.cx);
    let copy = editor(&pane(&s.workbench, s.cx), s.cx);
    assert_ne!(copy, reading);
    assert!(!s.cx.update(|_, cx| is_reading(&copy, cx)));
    assert!(!copy.read_with(s.cx, |copy, _| copy.is_read_only()));
    assert!(s.reading() && s.read_only());
}

const RUST_BOILERPLATE: &str = "\
// Copyright 2026 The Authors.
// Licensed under the MIT licence.
// See LICENSE.

use std::fmt;
use std::io;
use std::path::Path;

fn main() {}
";

const PYTHON_BOILERPLATE: &str = r#"# Licensed under the MIT licence.
# Copyright 2026 The Authors.
# All rights reserved.
"""The module."""

import os
import sys
from pathlib import Path


def f():
    pass
"#;

#[gpui::test]
fn boilerplate_folds(cx: &mut TestAppContext) {
    let rust = analysed("rust", RUST_BOILERPLATE);
    assert_eq!((rust.header, rust.imports), (Some(0..=2), Some(4..=6)));
    let python = analysed("python", PYTHON_BOILERPLATE);
    assert_eq!((python.header, python.imports), (Some(0..=2), Some(5..=7)));
    let two = analysed("rust", "use a::b;\nuse c::d;\n\nfn main() {}\n");
    assert_eq!(two.imports, None);
    // A run is of rows one after another: a blank row or a comment ends it.
    for (language, text) in [
        ("rust", "use a::b;\n\nuse c::d;\n\nfn main() {}\n"),
        ("rust", "use a::b;\n// Between.\nuse c::d;\n"),
        ("python", "import a\n\nimport b\n"),
        ("python", "import a\n# Between.\nfrom b import c\n"),
        (
            "javascript",
            "import a from 'a';\n\nconst b = require('b');\n",
        ),
        (
            "typescript",
            "import a from 'a';\n// Between.\nimport b from 'b';\n",
        ),
    ] {
        assert_eq!(analysed(language, text).imports, None, "{language} {text}");
    }
    // A short first run is the first run still.
    for (language, text) in [
        ("python", "import a\n\nimport b\nimport c\nimport d\n"),
        ("rust", "use a;\n\nuse b;\nuse c;\nuse d;\n"),
    ] {
        assert_eq!(analysed(language, text).imports, None, "{language}");
    }
    // A `require` for its effect is an import too, alone or among others.
    for language in ["javascript", "typescript"] {
        for text in [
            "require('a');\nrequire('b');\nrequire('c');\n\nimport d from 'd';\nimport e from 'e';\nimport f from 'f';\n",
            "const a = require('a');\nrequire('b');\nimport c from 'c';\n",
        ] {
            assert_eq!(
                analysed(language, text).imports,
                Some(0..=2),
                "{language} {text}"
            );
        }
        let calls = "start('a');\nstart('b');\nrequire('c').run();\n";
        assert_eq!(analysed(language, calls).imports, None, "{language}");
    }
    // A comment beside an import is part of its run.
    let beside = "import b  # Beside.\nimport c\nimport d\n";
    assert_eq!(analysed("python", beside).imports, Some(0..=2));
    let short = analysed("rust", "// Two rows of\n// header.\n\nfn main() {}\n");
    assert_eq!(short.header, None);
    // Code after an import, on the run's last row, stays shown: the run
    // ends a row before, in each language (review F12).
    for (language, text, run) in [
        ("rust", "use a;\nuse b;\nuse c; fn important() {}\n", None),
        (
            "rust",
            "use a;\nuse b;\nuse c;\nuse d; fn important() {}\n",
            Some(0..=2),
        ),
        (
            "rust",
            "use a;\nuse b;\nuse c::{\n    d,\n}; fn important() {}\n",
            Some(0..=3),
        ),
        (
            "rust",
            "use a;\nuse b;\nuse c;\nuse d; // Beside.\n",
            Some(0..=3),
        ),
        (
            "python",
            "import a\nimport b\nimport c; important()\n",
            None,
        ),
        (
            "python",
            "import a\nimport b\nimport c\nimport d; important()\n",
            Some(0..=2),
        ),
        (
            "javascript",
            "import a from 'a';\nimport b from 'b';\nimport c from 'c';\nimport d from 'd'; important();\n",
            Some(0..=2),
        ),
        (
            "typescript",
            "import a from 'a';\nimport b from 'b';\nconst c = require('c'); important();\n",
            None,
        ),
    ] {
        assert_eq!(analysed(language, text).imports, run, "{language} {text}");
    }
    // As does code after a header's block comment, on its last row.
    let block = "/* Copyright 2026 The Authors.\n * Licensed under the MIT licence.\n * See LICENSE.\n */ fn important() {}\n";
    assert_eq!(analysed("rust", block).header, Some(0..=2));
    let block = "/* Copyright 2026.\n */ fn important() {}\n";
    assert_eq!(analysed("rust", block).header, None);

    let code = "use a;\nuse b;\nuse c;\nuse d; fn important() {}\n";
    let mut s = reader(
        cx,
        &[
            ("code.rs", code),
            ("a.py", PYTHON_BOILERPLATE),
            ("main.rs", RUST_BOILERPLATE),
        ],
    );
    s.show("code.rs");
    s.toggle();
    assert_eq!(s.folds(), [0..=2]);
    let important = s
        .editor
        .read_with(s.cx, |editor, _| editor.shows_buffer_row(3));
    assert_eq!(important, Some(true));

    s.show("a.py");
    s.toggle();
    assert_eq!(s.folds(), [0..=2, 5..=7]);

    s.show("main.rs");
    s.toggle();
    assert_eq!(s.folds(), [0..=2, 4..=6]);
    // The imports opened by hand stay open as reading mode builds again.
    s.editor.update(s.cx, |editor, cx| {
        editor.model_mut().unfold_rows(4..=4);
        cx.notify();
    });
    draw(s.cx);
    s.cx.update(|_, cx| rebuild(&s.editor, cx));
    draw(s.cx);
    assert_eq!(s.folds(), [0..=2]);
    assert_eq!(s.made(), [0..=2]);

    // Imports the user had folded are theirs: opened while reading, they
    // stay open as it builds again, and close again as it ends.
    s.toggle();
    s.editor.update(s.cx, |editor, cx| {
        editor.model_mut().unfold_all();
        editor.model_mut().fold_rows(4..=6);
        cx.notify();
    });
    draw(s.cx);
    s.toggle();
    assert_eq!(s.folds(), [0..=2, 4..=6]);
    assert_eq!(s.made(), [0..=2]);
    s.editor.update(s.cx, |editor, cx| {
        editor.model_mut().unfold_rows(4..=4);
        cx.notify();
    });
    draw(s.cx);
    s.cx.update(|_, cx| rebuild(&s.editor, cx));
    draw(s.cx);
    assert_eq!(s.folds(), [0..=2]);
    s.toggle();
    assert_eq!(s.folds(), [4..=6]);
}

/// Writes `text` to `path` as another program would, and hands the
/// watcher's batch naming it to the workbench, as disk_sync_tests does:
/// its helper is private, so the spec's notes list both to be shared.
fn changed_on_disk(s: &mut Reader, path: &Path, text: &str) {
    static LATER: AtomicU64 = AtomicU64::new(1);
    fs::write(path, text).unwrap();
    let later = Duration::from_secs(10 * LATER.fetch_add(1, Ordering::Relaxed));
    let file = fs::File::options().write(true).open(path).unwrap();
    file.set_modified(SystemTime::now() + later).unwrap();
    let panel = s
        .workbench
        .read_with(s.cx, |workbench, _| workbench.panel().clone());
    let changes = vec![FsChange::Path(path.to_owned())];
    panel.update(s.cx, |panel, cx| panel.apply_fs_changes(&changes, cx));
    draw(s.cx);
}

/// The doc comments of `many.rs`, four rows each, in view: with a row laid
/// out, or rendered with their block on screen.
fn in_view(s: &mut Reader) -> Vec<String> {
    in_view_of(s, |n| format!("Doc {n}.\nMore.\nRows."))
}

/// [`in_view`], for doc comments that read `markdown` of their number.
fn in_view_of(s: &mut Reader, markdown: impl Fn(u32) -> String) -> Vec<String> {
    let rendered = s.rendered();
    s.editor.read_with(s.cx, |editor, _| {
        let blocks: Vec<&String> = (editor.reserved_blocks().iter())
            .filter(|block| block.bounds.intersects(&block.clip))
            .filter_map(|block| rendered.get((block.id & u64::from(u32::MAX)) as usize))
            .collect();
        (0..=LARGE_DOCS as u32)
            .map(|n| (n, markdown(n)))
            .filter(|(n, doc)| {
                (4 * n..4 * n + 3).any(|row| editor.shows_buffer_row(row) == Some(true))
                    || blocks.contains(&doc)
            })
            .map(|(_, doc)| doc)
            .collect()
    })
}

#[gpui::test]
fn rebuilds_on_external_edit_and_caps_large_files(cx: &mut TestAppContext) {
    assert_eq!((LARGE_BYTES, LARGE_DOCS), (1 << 20, 2_000));
    let before = "/// One.\n/// Doc.\nfn one() {}\n";
    let many: String = (0..=LARGE_DOCS)
        .map(|n| format!("/// Doc {n}.\n/// More.\n/// Rows.\nfn f{n}() {{}}\n"))
        .collect();
    // Over a MiB with two doc comments, a MiB apart.
    let mut big = long("/// Top.\n/// Doc.\nfn top() {}\n", 60_000);
    assert!(big.len() > LARGE_BYTES);
    big.push_str("/// Bottom.\n/// Doc.\nfn bottom() {}\n");
    let mut s = reader(
        cx,
        &[("big.rs", &big), ("many.rs", &many), ("a.rs", before)],
    );
    s.toggle();
    assert_eq!(s.rendered(), ["One.\nDoc."]);
    let path = s
        .editor
        .read_with(s.cx, |editor, _| editor.model().path().unwrap().to_owned());
    let after = "fn zero() {}\n/// One.\n/// Doc.\nfn one() {}\n/// Two.\n/// Docs.\nfn two() {}\n";
    changed_on_disk(&mut s, &path, after);
    assert_eq!(s.text(), after);
    // Quiet for the delay, and the reparse caught up.
    for _ in 0..3 {
        s.cx.executor().advance_clock(DELAY);
        draw(s.cx);
    }
    assert!(s.reading());
    assert!(s.read_only());
    assert_eq!(s.rendered(), ["One.\nDoc.", "Two.\nDocs."]);
    assert_eq!(s.made(), [1..=2, 4..=5]);
    assert_eq!(s.folds(), [1..=2, 4..=5]);
    let above: Vec<u32> = s.blocks().iter().map(|(above, _)| *above).collect();
    assert_eq!(above, [1, 4]);

    // Over the size, only those in view render (review F15).
    s.show("big.rs");
    s.toggle();
    assert_eq!(s.rendered(), ["Top.\nDoc."]);
    let last = s
        .editor
        .read_with(s.cx, |editor, _| editor.model().text().row_count() - 2);
    s.editor.update(s.cx, |editor, cx| {
        editor.scroll_to_buffer_line(last as f32 - 3., cx)
    });
    for _ in 0..4 {
        draw(s.cx);
    }
    assert_eq!(s.rendered(), ["Bottom.\nDoc."]);
    s.toggle();

    // Over the count, likewise: those in view, and none off it.
    s.show("many.rs");
    s.toggle();
    for _ in 0..4 {
        draw(s.cx);
    }
    let shown = s.rendered();
    assert_eq!(shown[0], "Doc 0.\nMore.\nRows.");
    assert_eq!(shown, in_view(&mut s));
    assert!(s.made().len() == shown.len());
    // Those a fold of the user's hides aren't in view (review F15).
    s.editor.update(s.cx, |editor, cx| {
        editor.model_mut().fold_rows(3..=11);
        cx.notify();
    });
    for _ in 0..4 {
        draw(s.cx);
    }
    let shown = s.rendered();
    assert!(
        !shown.contains(&"Doc 1.\nMore.\nRows.".to_owned()),
        "{shown:?}"
    );
    assert!(
        !shown.contains(&"Doc 2.\nMore.\nRows.".to_owned()),
        "{shown:?}"
    );
    assert!(
        shown.contains(&"Doc 3.\nMore.\nRows.".to_owned()),
        "{shown:?}"
    );
    assert_eq!(shown, in_view(&mut s));
    s.editor.update(s.cx, |editor, cx| {
        editor.model_mut().unfold_rows(3..=3);
        cx.notify();
    });
    for _ in 0..4 {
        draw(s.cx);
    }
    assert_eq!(s.rendered(), in_view(&mut s));
    // Scrolled far down by the host, those there render instead.
    let there = 4000.;
    s.editor
        .update(s.cx, |editor, cx| editor.scroll_to_buffer_line(there, cx));
    let top = |s: &mut Reader| {
        s.editor
            .update(s.cx, |editor, _| editor.top_buffer_line().unwrap())
    };
    for _ in 0..4 {
        draw(s.cx);
    }
    let shown = s.rendered();
    assert!(!shown.is_empty(), "{}", shown.len());
    assert_eq!(shown, in_view(&mut s));
    // In view, with the view where it was scrolled to.
    let doc = there as u32 / 4 + 1;
    assert!(
        shown.contains(&format!("Doc {doc}.\nMore.\nRows.")),
        "{there} {shown:?}"
    );
    assert!(
        (top(&mut s) - there).abs() < 0.01,
        "{there} {}",
        top(&mut s)
    );
    assert!(!shown.contains(&"Doc 0.\nMore.\nRows.".to_owned()));
    assert_eq!(s.blocks().len(), shown.len());
    // A scroll made before that settles is kept, not undone.
    s.cx.update(|_, cx| hold(&s.editor, 4000., cx));
    s.editor
        .update(s.cx, |editor, cx| editor.scroll_to_buffer_line(2000., cx));
    for _ in 0..6 {
        draw(s.cx);
    }
    assert!((top(&mut s) - 2000.).abs() < 0.01, "{}", top(&mut s));
    // As is the user's, by the wheel.
    s.cx.update(|_, cx| hold(&s.editor, 2000., cx));
    let at = s.editor.read_with(s.cx, |editor, _| editor.scroll_top());
    let middle = s.cx.update(|window, _| window.bounds().size);
    s.cx.simulate_event(gpui::ScrollWheelEvent {
        position: gpui::point(middle.width / 2., middle.height / 2.),
        delta: gpui::ScrollDelta::Lines(gpui::point(0., -10.)),
        ..Default::default()
    });
    for _ in 0..6 {
        draw(s.cx);
    }
    let now = s.editor.read_with(s.cx, |editor, _| editor.scroll_top());
    assert!(now > at + 5., "{at} {now}");
    // Held only until it settles: the next scroll stays too.
    s.editor
        .update(s.cx, |editor, cx| editor.scroll_to_buffer_line(4008., cx));
    for _ in 0..4 {
        draw(s.cx);
    }
    assert!((top(&mut s) - 4008.).abs() < 0.01, "{}", top(&mut s));
    assert_eq!(s.rendered(), in_view(&mut s));
    // A view made shorter renders fewer: none it no longer shows (review
    // F15).
    let before = s.rendered().len();
    s.cx.simulate_resize(gpui::size(gpui::px(800.), gpui::px(200.)));
    for _ in 0..8 {
        draw(s.cx);
    }
    let shown = s.rendered();
    assert!(
        !shown.is_empty() && shown.len() < before,
        "{before} {shown:?}"
    );
    assert_eq!(shown, in_view(&mut s));
    s.toggle();

    // Over the language's parse limit, with no tree: it reads, read-only,
    // with nothing rendered or folded, and the status bar says why (the
    // Known limit, follow-up T921).
    let rust = fe_syntax::language_by_name("rust").unwrap();
    let huge = [
        "// Copyright 2026 Someone.\n// Licensed under MIT.\n// SPDX-License-Identifier: MIT\n",
        "use a::b;\nuse c::d;\nuse e::f;\n",
        "/// Head.\n/// Doc.\nfn head() {}\n",
        &"fn f() {}\n".repeat(rust.parse_limit() / 10 + 1),
        "/// Bottom.\n/// Doc.\nfn bottom() {}\n",
    ]
    .concat();
    assert!(huge.len() > rust.parse_limit());
    fs::write(s._dir.path().join("huge.rs"), &huge).unwrap();
    s.show("huge.rs");
    s.toggle();
    for _ in 0..4 {
        draw(s.cx);
    }
    let whole = s.editor.read_with(s.cx, |editor, _| {
        editor.syntax().map(|syntax| syntax.tree().is_some())
    });
    assert_eq!(whole, Some(false));
    assert!(s.reading() && s.read_only());
    assert_eq!(s.rendered(), [] as [String; 0]);
    assert_eq!(s.made(), [] as [RangeInclusive<u32>; 0]);
    assert_eq!(s.blocks(), []);
    assert_eq!(
        s.status_text(READING_ITEM).as_deref(),
        Some("Reading: too long to render doc comments")
    );
    // Scrolled to a comment, still nothing.
    let bottom = huge[..huge.find("/// Bottom").unwrap()]
        .matches('\n')
        .count();
    s.editor.update(s.cx, |editor, cx| {
        editor.scroll_to_buffer_line(bottom as f32 - 3., cx)
    });
    for _ in 0..6 {
        draw(s.cx);
    }
    assert_eq!(s.rendered(), [] as [String; 0]);
    assert_eq!(s.made(), [] as [RangeInclusive<u32>; 0]);
    s.toggle();
    assert!(!s.reading() && !s.read_only());
    assert_eq!(s.status_text(READING_ITEM), None);
}

/// How many rows of the one reserved block on screen are above the view's
/// top and below its bottom, if it fills the view.
fn around_view(s: &mut Reader) -> Option<(f32, f32)> {
    s.editor.read_with(s.cx, |editor, _| {
        let block =
            (editor.reserved_blocks().iter()).find(|block| block.bounds.intersects(&block.clip))?;
        let above = block.clip.top() - block.bounds.top();
        let below = block.bounds.bottom() - block.clip.bottom();
        let line = block.clip.size.height / editor.viewport_rows()?.1 as f32;
        (above >= gpui::px(0.) && below >= gpui::px(0.)).then_some((above / line, below / line))
    })
}

#[gpui::test]
fn a_block_filling_the_view_is_all_that_is_in_it(cx: &mut TestAppContext) {
    let short = |n: usize| format!("/// Doc {n}.\n/// More.\n/// Rows.\nfn f{n}() {{}}\n");
    let lines: String = (0..60).map(|n| format!("/// Line {n}.\n///\n")).collect();
    let before: String = (0..20).map(short).collect();
    let after: String = (20..=LARGE_DOCS).map(short).collect();
    let text = format!("{before}{lines}fn long() {{}}\n{after}");
    let mut s = reader(cx, &[("many.rs", &text)]);
    // Short, so the expanded comment is several views tall.
    s.cx.simulate_resize(gpui::size(gpui::px(800.), gpui::px(300.)));
    s.toggle();
    let settle = |s: &mut Reader| {
        for _ in 0..8 {
            draw(s.cx);
        }
    };
    // Just above the long comment's first row, its block's end in view.
    let row = before.matches('\n').count();
    s.editor.update(s.cx, |editor, cx| {
        editor.scroll_to_buffer_line(row as f32, cx)
    });
    settle(&mut s);
    s.editor.update(s.cx, |editor, cx| {
        editor.set_scroll_top(editor.scroll_top() - 3., cx)
    });
    settle(&mut s);
    let ix = (s.rendered().iter())
        .position(|doc| doc.starts_with("Line 0."))
        .unwrap();
    let selector: &'static str = format!("reading-more-{ix}").leak();
    click(&mut s, selector, 1);
    settle(&mut s);
    // Into the middle of the expanded block, taller than the view.
    s.editor.update(s.cx, |editor, cx| {
        editor.set_scroll_top(editor.scroll_top() + 40., cx)
    });
    settle(&mut s);
    let around = around_view(&mut s).expect("the block fills the view");
    let shown = s.rendered();
    assert_eq!(shown.len(), 1, "{shown:?}");
    assert!(shown[0].starts_with("Line 0."), "{shown:?}");
    assert_eq!(s.blocks().len(), 1);
    // Still expanded, and the view where it was in it, through a rebuild
    // that drops the comments above.
    assert!(s.blocks()[0].1 > reading_mode::MAX_ROWS);
    s.cx.update(|_, cx| rebuild(&s.editor, cx));
    settle(&mut s);
    assert_eq!(s.rendered(), shown);
    let now = around_view(&mut s).expect("still in the block");
    assert!(
        (now.0 - around.0).abs() < 0.01 && (now.1 - around.1).abs() < 0.01,
        "{around:?} {now:?}"
    );
    // Scrolled below the block and rebuilt before a frame shows it: the
    // block, where the last frame had it, isn't taken for the view.
    let row = row as f32;
    s.cx.update(|_, cx| {
        s.editor
            .update(cx, |editor, cx| editor.scroll_to_buffer_line(row, cx));
        rebuild(&s.editor, cx);
        let shown = rendered(&s.editor, cx);
        assert!(shown.len() > 1, "{shown:?}");
    });
    settle(&mut s);
    assert_eq!(around_view(&mut s), None);
    let top = s
        .editor
        .update(s.cx, |editor, _| editor.top_buffer_line().unwrap());
    assert!((top - row).abs() < 0.01, "{row} {top}");
}

#[gpui::test]
fn every_width_change_reconciles_the_comments_in_view(cx: &mut TestAppContext) {
    let words = "Words that wrap differently as the text gets narrower or wider. ".repeat(3);
    let words = words.trim_end();
    let many: String = (0..=LARGE_DOCS)
        .map(|n| format!("/// Doc {n}. {words}\n/// More.\n/// Rows.\nfn f{n}() {{}}\n"))
        .collect();
    let mut s = reader(cx, &[("many.rs", &many)]);
    s.toggle();
    let mut counts = Vec::new();
    // More changes than the builds allowed in a row, at the same top and
    // height.
    for width in [1600., 400.].into_iter().cycle().take(14) {
        s.cx.simulate_resize(gpui::size(gpui::px(width), gpui::px(600.)));
        for _ in 0..8 {
            draw(s.cx);
        }
        let shown = s.rendered();
        let wanted = in_view_of(&mut s, |n| format!("Doc {n}. {words}\nMore.\nRows."));
        assert_eq!(shown, wanted, "at {width}, after {counts:?}");
        counts.push(shown.len());
    }
    // The widths do show different comments.
    assert_ne!(
        counts[counts.len() - 2],
        counts[counts.len() - 1],
        "{counts:?}"
    );
}

#[gpui::test]
fn a_late_parse_still_renders(cx: &mut TestAppContext) {
    let text = "/// One.\n/// Doc.\nfn one() {}\n";
    let mut s = reader(cx, &[("a.rs", text)]);
    s.toggle();
    let edit = |s: &mut Reader, more: &str| {
        // The buffer's ahead of its parse until the editor hears of it.
        s.editor.update(s.cx, |editor, _| {
            editor.model_mut().set_cursor(0);
            editor.model_mut().insert(more);
        });
    };
    // Given up on, it builds once the parse is there.
    let late = s.cx.update(|_, cx| {
        s.editor.update(cx, |editor, _| {
            editor
                .model_mut()
                .insert("/// Zero.\n/// Doc.\nfn zero() {}\n");
        });
        give_up(&s.editor, cx)
    });
    assert!(late);
    s.editor.update(s.cx, |_, cx| cx.notify());
    for _ in 0..4 {
        draw(s.cx);
    }
    assert_eq!(s.rendered(), ["Zero.\nDoc.", "One.\nDoc."]);

    // And an edit after it gave up builds too.
    let late = s.cx.update(|_, cx| {
        s.editor.update(cx, |editor, _| {
            editor.model_mut().insert("// plain\n");
        });
        give_up(&s.editor, cx)
    });
    assert!(late);
    edit(&mut s, "/// New.\n/// Doc.\nfn new() {}\n");
    s.editor.update(s.cx, |_, cx| cx.notify());
    for _ in 0..4 {
        s.cx.executor().advance_clock(DELAY);
        draw(s.cx);
    }
    assert_eq!(s.rendered()[0], "New.\nDoc.");
}

#[gpui::test]
fn heading_links_scroll_to_the_heading(cx: &mut TestAppContext) {
    let filler: String = (0..30).map(|n| format!("/// Line {n}.\n///\n")).collect();
    let code: String = (0..100).map(|n| format!("fn f{n}() {{}}\n")).collect();
    let text = format!(
        "/// [Down](#deep) and [over](#far).\n///\n{filler}/// # Deep\n///\n/// Text.\nfn a() {{}}\n{code}/// # Far\n///\n/// Away.\nfn b() {{}}\n{code}"
    );
    let mut s = reader(cx, &[("a.rs", &text)]);
    s.toggle();
    draw(s.cx);
    let top = |s: &mut Reader| s.editor.read_with(s.cx, |editor, _| editor.scroll_top());
    assert_eq!(top(&mut s), 0.);
    // Past the rows shown of its own comment, which is shown whole.
    s.cx.update(|_, cx| follow(&s.editor, 0, "deep", cx));
    for _ in 0..3 {
        draw(s.cx);
    }
    let deep = top(&mut s);
    assert!(s.blocks()[0].1 > reading_mode::MAX_ROWS);
    assert!(deep > 30. && deep < s.blocks()[0].1 as f32, "{deep}");
    // Another comment's, out of view.
    s.cx.update(|_, cx| follow(&s.editor, 0, "Far", cx));
    for _ in 0..3 {
        draw(s.cx);
    }
    assert!(top(&mut s) > deep + 90., "{}", top(&mut s));
    assert!(s.cx.debug_bounds("reading-doc-1").is_some());
    // A distant one of a large file, not rendered till it's followed to.
    let many: String = (0..=LARGE_DOCS)
        .map(|n| match n {
            1500 => "/// Text.\n///\n/// # Distant\n///\n/// There.\nfn there() {}\n".to_owned(),
            n => format!("/// Doc {n}.\n/// More.\n/// Rows.\nfn f{n}() {{}}\n"),
        })
        .collect();
    fs::write(s._dir.path().join("many.rs"), &many).unwrap();
    s.show("many.rs");
    s.toggle();
    draw(s.cx);
    assert!(!s.rendered().iter().any(|doc| doc.contains("Distant")));
    s.cx.update(|_, cx| follow(&s.editor, 0, "distant", cx));
    for _ in 0..12 {
        draw(s.cx);
    }
    let at = s.rendered().iter().position(|doc| doc.contains("Distant"));
    let doc =
        s.cx.debug_bounds(format!("reading-doc-{}", at.unwrap()).leak())
            .unwrap();
    // The heading at the top of the view: its comment starts above it.
    let view = s.cx.update(|_, cx| {
        let editor = s.editor.read(cx);
        editor.reserved_blocks()[0].clip
    });
    assert!(
        doc.top() < view.top() && doc.bottom() > view.top(),
        "{doc:?} {view:?}"
    );
    // One there's none of goes nowhere.
    let before = top(&mut s);
    s.cx.update(|_, cx| follow(&s.editor, 0, "none", cx));
    draw(s.cx);
    assert_eq!(top(&mut s), before);
}

#[gpui::test]
fn vim_says_how_to_edit_on_the_first_edit_refused(cx: &mut TestAppContext) {
    let mut s = reader(cx, &[("a.rs", "/// Doc.\nfn a() {}\nfn b() {}\n")]);
    s.cx.update(|_, cx| fe_gpui::set_vim_enabled(cx, true));
    draw(s.cx);
    s.toggle();
    s.cx.simulate_keystrokes("j j w");
    draw(s.cx);
    assert_eq!(s.status_text(KEYS_ITEM), None);
    s.cx.simulate_keystrokes("x");
    draw(s.cx);
    assert_eq!(
        s.status_text(KEYS_ITEM).as_deref(),
        Some("Reading mode: run Toggle Reading Mode to edit")
    );
    assert_eq!(s.text(), "/// Doc.\nfn a() {}\nfn b() {}\n");
}

/// Runs Toggle Reading Mode as if from a peek's editor.
fn toggle_in_peek(cx: &mut VisualTestContext) {
    let context: ContextStack = ["workbench", "editor", crate::peek::KEY_CONTEXT]
        .into_iter()
        .map(ContextFrame::new)
        .collect();
    let run = RunCommand(Invocation::of(TOGGLE).unwrap().context(context));
    cx.update(|window, cx| window.dispatch_action(Box::new(run), cx));
    draw(cx);
}

#[gpui::test]
fn unsupported_language_and_markdown_and_diff_do_nothing(cx: &mut TestAppContext) {
    let go = "// Package a.\n// Has docs.\n// Three rows.\npackage a\n\nimport (\n\t\"fmt\"\n\t\"os\"\n)\n";
    let mermaid = "/// A diagram:\n///\n/// ```mermaid\n/// graph TD; A-->B\n/// ```\nfn a() {}\n";
    let mut s = reader(
        cx,
        &[
            ("a.go", go),
            ("m.rs", mermaid),
            ("lib.rs", RUST),
            ("README.md", "# Title\n\n- one\n- two\n- three\n"),
        ],
    );
    // Markdown: Toggle Preview shows it rendered.
    s.toggle();
    assert!(!s.reading() && !s.read_only());
    assert_eq!(
        toasts(&s.workbench, s.cx),
        ["Reading mode doesn't apply to Markdown: use Markdown: Toggle Preview"]
    );

    // A peek's editor, its editor reading or not (review F14).
    s.show("lib.rs");
    s.toggle();
    assert!(s.reading());
    toggle_in_peek(s.cx);
    assert!(s.reading());
    assert!(
        toasts(&s.workbench, s.cx).contains(&"Reading mode isn't available in a peek".to_owned())
    );
    s.toggle();
    toggle_in_peek(s.cx);
    assert!(!s.reading());
    assert!(
        toasts(&s.workbench, s.cx).contains(&"Reading mode isn't available in a peek".to_owned())
    );

    // A diff's side.
    s.editor.update(s.cx, |editor, cx| {
        editor.model_mut().insert("// edited\n");
        cx.notify();
    });
    run("diff.compare_saved", s.cx);
    let side = s.workbench.read_with(s.cx, |workbench, cx| {
        workbench.active_editor(cx).cloned().unwrap()
    });
    assert_ne!(side, s.editor);
    s.cx.update(|window, cx| window.focus(&side.focus_handle(cx), cx));
    draw(s.cx);
    s.toggle();
    assert!(!s.cx.update(|_, cx| is_reading(&side, cx)));
    assert!(
        toasts(&s.workbench, s.cx).contains(&"Reading mode isn't available in a diff".to_owned())
    );

    // A hex viewer and an image viewer: the command runs there to say why
    // it doesn't apply (review F19), as the palette and menus have it.
    let command = s.cx.update(|_, cx| {
        let id = fe_command::CommandId::parse(TOGGLE).unwrap();
        kiln::platform::command_actions::typed_command(&id, cx).unwrap()
    });
    let declared = command.context.unwrap();
    for frame in ["editor", "HexViewer", "ImageViewer"] {
        let stack: ContextStack = ["workbench", "pane", frame]
            .into_iter()
            .map(ContextFrame::new)
            .collect();
        assert!(declared.eval(&stack), "{frame}");
    }
    let dir = s._dir.path().to_owned();
    fs::write(dir.join("bytes.bin"), [0u8, 1, 2, 0, 0xff, 7, 0, 9]).unwrap();
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"/>"#;
    fs::write(dir.join("logo.svg"), svg).unwrap();
    for (name, said) in [
        (
            "bytes.bin",
            "Reading mode isn't available in the hex viewer",
        ),
        (
            "logo.svg",
            "Reading mode isn't available in the image viewer",
        ),
    ] {
        let pane = pane(&s.workbench, s.cx);
        let path = dir.join(name);
        (s.cx).update(|window, cx| pane.update(cx, |pane, cx| pane.open(path, window, cx)));
        draw(s.cx);
        let viewer = pane.read_with(s.cx, |pane, cx| {
            let tab = &pane.tabs()[pane.active().unwrap()];
            assert!(tab.editor().is_none(), "{name}");
            tab.item().item_focus_handle(cx)
        });
        (s.cx).update(|window, cx| window.focus(&viewer, cx));
        draw(s.cx);
        // The toasts before have gone: only so many show at once.
        s.cx.executor().advance_clock(Duration::from_secs(60));
        draw(s.cx);
        s.toggle();
        assert!(!s.cx.update(|_, cx| reading_mode::any_reading(cx)));
        assert_eq!(toasts(&s.workbench, s.cx), [said], "{name}");
    }

    // A language with no doc comments reads with nothing folded.
    s.show("a.go");
    assert_eq!(analysed("go", go), Analysis::default());
    s.toggle();
    assert!(s.reading() && s.read_only());
    assert_eq!(s.folds(), []);
    assert_eq!(s.blocks(), []);

    // A Mermaid fence is code like any other.
    s.show("m.rs");
    s.toggle();
    assert_eq!(
        s.rendered(),
        ["A diagram:\n\n```mermaid\ngraph TD; A-->B\n```"]
    );
    draw(s.cx);
    assert!(s.cx.debug_bounds("reading-doc-0").is_some());
    assert!(s.cx.debug_bounds("md-code-0").is_some());
    assert!(s.cx.debug_bounds("md-diagram-0").is_none());
}

/// Clicks `selector` near its top left, in view, `count` times in a row
/// as a multi-click.
fn click(s: &mut Reader, selector: &'static str, count: usize) {
    let bounds = s.cx.debug_bounds(selector).expect(selector);
    let position = bounds.origin + gpui::point(gpui::px(4.), gpui::px(4.));
    s.cx.simulate_event(gpui::MouseDownEvent {
        button: gpui::MouseButton::Left,
        position,
        modifiers: gpui::Modifiers::none(),
        click_count: count,
        first_mouse: false,
    });
    s.cx.simulate_event(gpui::MouseUpEvent {
        button: gpui::MouseButton::Left,
        position,
        modifiers: gpui::Modifiers::none(),
        click_count: count,
    });
    draw(s.cx);
}

#[gpui::test]
fn long_comments_show_more_and_clicks_find_the_source(cx: &mut TestAppContext) {
    let long_doc: String = (0..60)
        .map(|n| format!("    /// Line {n}.\n    ///\n"))
        .collect();
    let text = format!("fn zero() {{}}\nimpl A {{\n{long_doc}    fn a() {{}}\n}}\n");
    let mut s = reader(cx, &[("b.rs", "fn b() {}\n"), ("a.rs", &text)]);
    s.toggle();
    for _ in 0..3 {
        draw(s.cx);
    }
    // Cut short at the most rows, with a `… more` that shows it whole.
    // the covered row of its source among them.
    assert_eq!(s.blocks(), [(2, reading_mode::MAX_ROWS - 1)]);
    click(&mut s, "reading-more-0", 1);
    draw(s.cx);
    let rows = s.blocks()[0].1;
    assert!(rows > reading_mode::MAX_ROWS, "{rows}");
    assert!(s.cx.debug_bounds("reading-more-0").is_none());

    // A click puts the caret on the comment's first row, past its indent.
    s.editor.update(s.cx, |editor, cx| {
        editor.model_mut().set_cursor(0);
        editor.set_scroll_top(0., cx);
    });
    draw(s.cx);
    click(&mut s, "reading-doc-0", 1);
    let caret = s
        .editor
        .read_with(s.cx, |editor, _| editor.model().primary_selection().range);
    let first = text.find("/// Line 0").unwrap();
    assert_eq!(caret, first..first);
    assert!(s.reading());

    // `Reading` shows while the editor is the active item.
    assert_eq!(s.status_text(READING_ITEM).as_deref(), Some("Reading"));
    let reading = s.editor.clone();
    s.show("b.rs");
    assert_eq!(s.status_text(READING_ITEM), None);
    s.show("a.rs");
    assert_eq!(s.editor, reading);
    assert_eq!(s.status_text(READING_ITEM).as_deref(), Some("Reading"));

    // A double click leaves reading mode there.
    click(&mut s, "reading-doc-0", 2);
    assert!(!s.reading() && !s.read_only());
    let caret = s
        .editor
        .read_with(s.cx, |editor, _| editor.model().primary_selection().range);
    let row = text.find("    /// Line 0").unwrap();
    assert_eq!(caret, row..row);
    assert_eq!(s.folds(), []);
    assert_eq!(s.status_text(READING_ITEM), None);
}
