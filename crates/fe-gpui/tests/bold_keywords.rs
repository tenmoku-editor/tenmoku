//! Bold keywords in Yohen (T2582): the theme styles `keyword` bold, so `fn`
//! and `return` are drawn in the code font's bold face, in the keyword's
//! colour. The bold face has the regular face's advance, so the text after a
//! bold keyword keeps the grid.
//!
//! On macOS the text is shaped with CoreText, so the advances are the fonts'
//! own; elsewhere GPUI's `NoopTextSystem` has one advance for every font.

use fe_buffer::Buffer;
use fe_config::{EditorPalette, themes::find};
use fe_editor::EditorModel;
use fe_gpui::{EditorSettings, EditorTheme, EditorView, SpanStyle, init};
use gpui::{TestAppContext, px, size};
use kiln_core::theme::ThemeData;

#[path = "support/core_text.rs"]
mod core_text;

use core_text::with_app;

const TEXT: &str = "fn main() { return 1; }";

fn yohen() -> EditorPalette {
    let theme = find("yohen").expect("Yohen is bundled");
    let (palette, warnings) = EditorPalette::for_theme(&ThemeData::from_file(&theme.file()));
    assert_eq!(warnings, [] as [String; 0]);
    palette
}

/// What the last frame drew of [`TEXT`] as `main.rs` in `palette`: each
/// span's style, each glyph's x, the regular advance and whether the
/// keywords were drawn in a bold face.
struct Drawn {
    spans: Vec<(std::ops::Range<usize>, SpanStyle)>,
    xs: Vec<(usize, f32)>,
    advance: f32,
    #[cfg(target_os = "macos")]
    bold_faces: [bool; 2],
}

fn drawn(cx: &mut TestAppContext, palette: &EditorPalette) -> Drawn {
    let theme = cx.update(|cx| EditorTheme::from_palette(palette, &EditorSettings::default(), cx));
    let advance = cx.update(|cx| {
        let text_system = cx.text_system();
        let id = text_system.resolve_font(&theme.font());
        let advance = text_system.advance(id, theme.font_size, 'm');
        f32::from(advance.expect("an m").width)
    });
    let (view, cx) = cx.add_window_view(move |_, cx| {
        let model = EditorModel::new(Buffer::new(TEXT), Some("main.rs".into()));
        EditorView::new(model, theme, cx)
    });
    cx.simulate_resize(size(px(600.), px(300.)));
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let (spans, xs, fonts) = view.read_with(cx, |view: &EditorView, _| {
        assert!(view.syntax().is_some(), "highlighted");
        let fonts = ["fn", "return"].map(|word| view.drawn_font_id(TEXT.find(word).unwrap()));
        (
            view.styled_spans(0..TEXT.len()),
            view.drawn_glyph_xs(0),
            fonts,
        )
    });
    #[cfg(not(target_os = "macos"))]
    assert!(fonts.iter().all(Option::is_some), "both keywords are drawn");
    #[cfg(target_os = "macos")]
    let bold_faces = cx.update(|_, cx| {
        fonts.map(|id| {
            let id = id.expect("the keyword is drawn");
            let font = cx.text_system().get_font_for_id(id).expect("resolved");
            font.weight == gpui::FontWeight::BOLD
        })
    });
    Drawn {
        spans,
        xs,
        advance,
        #[cfg(target_os = "macos")]
        bold_faces,
    }
}

/// The style of the span covering `word`'s first byte.
fn style_of(drawn: &Drawn, word: &str) -> SpanStyle {
    let at = TEXT.find(word).unwrap();
    (drawn.spans.iter())
        .find(|(range, _)| range.contains(&at))
        .map(|(_, style)| *style)
        .unwrap_or_else(|| panic!("{word} is styled: {:?}", drawn.spans))
}

#[test]
fn keywords_are_bold_in_their_colour_and_keep_the_grid() {
    with_app("bold_keywords", |cx| {
        cx.update(init);
        let palette = yohen();
        let bold = drawn(cx, &palette);
        let mut unstyled = palette.clone();
        unstyled.styles.clear();
        let plain = drawn(cx, &unstyled);

        for word in ["fn", "return"] {
            let (styled, unstyled) = (style_of(&bold, word), style_of(&plain, word));
            assert!(styled.bold, "{word} is bold");
            assert!(!unstyled.bold, "{word} is regular without the table");
            assert_eq!(styled.color, unstyled.color, "{word} keeps its colour");
        }
        assert_eq!(
            style_of(&bold, "fn").color,
            style_of(&bold, "return").color,
            "both in the keyword colour"
        );
        #[cfg(target_os = "macos")]
        assert_eq!(bold.bold_faces, [true, true], "drawn in the bold face");

        // Every character, the ones after `fn` and `return` too, at its
        // column times the regular advance.
        assert_eq!(bold.xs.len(), TEXT.len(), "{:?}", bold.xs);
        for (index, x) in &bold.xs {
            let column = *index as f32 * bold.advance;
            assert!((x - column).abs() < 0.01, "{index}: {x} not {column}");
        }
    });
}
