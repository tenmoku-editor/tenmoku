//! What the view's integration tests share: opening a view in a test
//! window, settling it, and reading bounds.

#![allow(dead_code, reason = "each test binary uses some of these")]

use std::{path::Path, sync::Arc};

use fe_gpui::{EditorPalette, EditorSettings, EditorTheme};
use fe_markdown_view::{MarkdownStyle, MarkdownView};
use gpui::{Bounds, Entity, Pixels, TestAppContext, VisualTestContext};
use kiln_ui::{Theme, UiTheme};

/// The style in the dark or the light theme.
pub(crate) fn style(cx: &mut TestAppContext, dark: bool) -> MarkdownStyle {
    cx.update(|cx| {
        let (palette, ui) = if dark {
            (EditorPalette::fastedit_dark(), UiTheme::default_dark())
        } else {
            (EditorPalette::fastedit_light(), Theme::light().ui_theme())
        };
        let editor = EditorTheme::from_palette(palette, &EditorSettings::default(), cx);
        MarkdownStyle::new(&editor, &ui)
    })
}

/// A view of `markdown`, the file at `doc`, in `style`, in a test window,
/// drawn once whatever it loads has landed.
pub(crate) fn open<'a>(
    cx: &'a mut TestAppContext,
    markdown: &str,
    doc: &Path,
    root: Option<&Path>,
    style: MarkdownStyle,
) -> (Entity<MarkdownView>, &'a mut VisualTestContext) {
    let (view, cx) = open_unsettled(cx, markdown, doc, root, style);
    settle(cx);
    (view, cx)
}

/// As [`open`], drawn once but not waited on: what loads is still loading.
pub(crate) fn open_unsettled<'a>(
    cx: &'a mut TestAppContext,
    markdown: &str,
    doc: &Path,
    root: Option<&Path>,
    style: MarkdownStyle,
) -> (Entity<MarkdownView>, &'a mut VisualTestContext) {
    let document = Arc::new(fe_markdown::parse(markdown));
    let (doc, root) = (doc.to_owned(), root.map(Path::to_owned));
    let (view, cx) =
        cx.add_window_view(move |_, cx| MarkdownView::new(document, doc, root, style, cx));
    cx.update(|window, cx| window.draw(cx).clear(cx));
    (view, cx)
}

pub(crate) fn settle(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
    }
}

pub(crate) fn bounds(cx: &mut VisualTestContext, selector: String) -> Option<Bounds<Pixels>> {
    cx.debug_bounds(selector.leak())
}
