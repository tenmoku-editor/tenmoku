//! What's drawn under or behind a range that has a parameter hint right
//! before it starts at the range's first character, past the hint's pill:
//! a mutable binding's underline, a highlight, a diagnostic's squiggle and
//! the hover link underline.

use std::{cell::RefCell, ops::Range, path::Path, rc::Rc};

use fe_buffer::{Buffer, BufferSnapshot};
use fe_config::{EditorPalette, themes};
use fe_editor::{
    EditorModel,
    decorations::{Decoration, DecorationKind, DecorationProvider, Tint, overlaps},
    diagnostics::{Diagnostic, Severity},
};
use fe_gpui::{
    DrawnAnnotations, DrawnPill, EditorSettings, EditorTheme, EditorView, InlayHint, InlayHintKind,
    init_with_keymap,
};
use fe_keymap::{DEFAULT_KEYMAP_PATH, DEFAULT_MACOS, Keymap, KeymapLayer};
use fe_test_support::draw;
use gpui::{
    Bounds, Entity, Focusable as _, Modifiers, Pixels, TestAppContext, VisualTestContext, point, px,
};
use kiln_core::theme::ThemeData;

const TEXT: &str = "fn main() {\n    read(at);\n}\n";

/// The variable the hint sits right before.
fn variable() -> Range<usize> {
    let start = TEXT.find("at)").expect("in TEXT");
    start..start + 2
}

struct Fixed(Vec<Decoration>);

impl DecorationProvider for Fixed {
    fn decorations(&self, _: &BufferSnapshot, range: Range<usize>, out: &mut Vec<Decoration>) {
        out.extend(
            (self.0.iter())
                .filter(|item| overlaps(&item.range, &range))
                .cloned(),
        );
    }
}

/// A focused Rust editor on [`TEXT`] in Yohen, with `decorations` and an
/// `offset:` parameter hint before [`variable`], `cmd-click` bound.
fn editor(
    decorations: Vec<Decoration>,
    cx: &mut TestAppContext,
) -> (Entity<EditorView>, &mut VisualTestContext) {
    let (default, _) = KeymapLayer::parse(Path::new(DEFAULT_KEYMAP_PATH), DEFAULT_MACOS, None);
    let source =
        "[[bindings]]\nkeys = \"cmd-click\"\ncommand = \"test.jump\"\ncontext = \"editor\"\n";
    let (layer, _) = KeymapLayer::parse(Path::new("keymap.toml"), source, None);
    let keymap = Keymap::from_layers(vec![default.expect("parses"), layer.expect("parses")]);
    cx.update(|cx| init_with_keymap(cx, keymap));
    let yohen = ThemeData::from_file(&themes::find("yohen").expect("Yohen ships").file());
    let (palette, _) = EditorPalette::for_theme(&yohen);
    let (view, cx) = cx.add_window_view(move |_, cx| {
        let mut model = EditorModel::new(Buffer::new(TEXT), Some("main.rs".into()));
        model.add_decoration_provider(Rc::new(RefCell::new(Fixed(decorations))));
        let theme = EditorTheme::from_palette(&palette, &EditorSettings::default(), cx);
        EditorView::new(model, theme, cx)
    });
    cx.update(|window, cx| {
        window.activate_window();
        window.focus(&view.focus_handle(cx), cx);
    });
    view.update(cx, |view, cx| {
        let version = view.model().snapshot().version();
        let hint = InlayHint {
            offset: variable().start,
            label: "offset:".into(),
            kind: Some(InlayHintKind::Parameter),
            padding_left: false,
            padding_right: true,
            data: None,
            tooltip: None,
            edits: Vec::new(),
        };
        view.set_inlay_hints(version, vec![hint]);
        cx.notify();
    });
    draw(cx);
    (view, cx)
}

fn annotations(view: &Entity<EditorView>, cx: &mut VisualTestContext) -> DrawnAnnotations {
    draw(cx);
    view.read_with(cx, |view, _| {
        view.drawn_annotations().expect("drawn").clone()
    })
}

fn pill(drawn: &DrawnAnnotations) -> &DrawnPill {
    let [pill] = &drawn.inlay_hints[..] else {
        panic!("assertion failed: one pill: {:?}", drawn.inlay_hints);
    };
    pill
}

#[track_caller]
fn assert_past(piece: &Bounds<Pixels>, pill: &DrawnPill) {
    assert!(
        piece.left() >= pill.bounds.right(),
        "assertion failed: {piece:?} starts under the hint {:?}",
        pill.bounds
    );
}

#[gpui::test]
fn a_parameter_hint_before_a_mutable_variable_is_not_underlined(cx: &mut TestAppContext) {
    let underline = Decoration::new(
        variable(),
        DecorationKind::SyntaxUnderline("variable.rainbow.1".into()),
        Tint::Muted,
    );
    let highlight = Decoration::new(variable(), DecorationKind::Highlight, Tint::Muted);
    let (view, cx) = editor(vec![underline, highlight], cx);
    let drawn = annotations(&view, cx);
    let [(underline, ..)] = &drawn.underlines[..] else {
        panic!("assertion failed: one underline: {:?}", drawn.underlines);
    };
    assert_past(underline, pill(&drawn));
    let [(highlight, _)] = &drawn.highlights[..] else {
        panic!("assertion failed: one highlight: {:?}", drawn.highlights);
    };
    assert_past(highlight, pill(&drawn));
    assert_eq!(underline.right(), highlight.right());
}

#[gpui::test]
fn a_squiggle_after_a_parameter_hint_starts_at_its_first_character(cx: &mut TestAppContext) {
    let (view, cx) = editor(Vec::new(), cx);
    view.update(cx, |view, cx| {
        let version = view.model().snapshot().version();
        let items = vec![(variable(), Diagnostic::new(Severity::Error, "moved"))];
        assert!(
            view.model_mut()
                .apply_diagnostics(1u32, (1, 1), version, items, Some((1, 1)))
        );
        cx.notify();
    });
    let drawn = annotations(&view, cx);
    let [(squiggle, _, true)] = &drawn.underlines[..] else {
        panic!("assertion failed: one squiggle: {:?}", drawn.underlines);
    };
    assert_past(squiggle, pill(&drawn));
}

#[gpui::test]
fn a_hover_link_underline_after_a_parameter_hint_starts_at_its_first_character(
    cx: &mut TestAppContext,
) {
    let (view, cx) = editor(Vec::new(), cx);
    let drawn = annotations(&view, cx);
    let pill = pill(&drawn).clone();
    // Of its second character: at its first, `drawn_color` reads the hint's.
    let variable_color = view.read_with(cx, |view, _| view.drawn_color(variable().start + 1));
    // Over the variable's second character.
    let over = view.update(cx, |view, _| {
        let caret = view.caret_bounds_at(variable().start + 1).expect("in view");
        point(caret.left() + px(1.), caret.center().y)
    });
    cx.simulate_mouse_move(over, None, Modifiers::command());
    draw(cx);
    assert_eq!(
        view.read_with(cx, |view, _| view.hover_range()),
        Some(variable())
    );
    // The 1 px quad under the hint's row, right of the hint's left edge.
    let found: Vec<_> = cx.update(|window, _| {
        let scale = window.scale_factor();
        (window.painted_quads().into_iter())
            .filter(|quad| (quad.bounds.size.height.0 - scale).abs() < 0.01)
            .filter(|quad| {
                let (x, y) = (quad.bounds.origin.x.0, quad.bounds.origin.y.0);
                x >= f32::from(pill.bounds.left()) * scale - 1.
                    && y > f32::from(pill.bounds.top()) * scale
                    && y < f32::from(pill.bounds.bottom() + px(4.)) * scale
            })
            .map(|quad| (quad.bounds.origin.x.0 / scale, quad.background))
            .collect()
    });
    let [(left, color)] = found[..] else {
        panic!("assertion failed: one hover underline: {found:?}");
    };
    assert!(
        px(left) >= pill.bounds.right(),
        "assertion failed: {left} starts under the hint {:?}",
        pill.bounds
    );
    let variable_color = variable_color.expect("drawn");
    assert_ne!(variable_color, pill.text.color);
    assert_eq!(color, gpui::Background::from(variable_color));
}
