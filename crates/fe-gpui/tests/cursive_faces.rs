//! Cursive spans (T2571): a span a theme styles `cursive` is drawn over its
//! row in `editor.cursive_font_family`, scaled so its advance is the code
//! font's, while the row's own layout (its widths, carets and the columns
//! after the span) is the one an italic span would have. With no cursive
//! family, cursive is italic.
//!
//! The bundled Instrument Serif stands in as the cursive family: it's always
//! installed, and its advance isn't Spline Sans Mono's. On macOS the text is
//! shaped with CoreText, so the advances are the fonts' own; elsewhere
//! GPUI's `NoopTextSystem` has one advance for every font, and only what
//! doesn't depend on it is checked.

use fe_buffer::Buffer;
use fe_config::{EditorPalette, FontStyle};
use fe_display::layout::StyleRun;
use fe_editor::EditorModel;
use fe_gpui::{EditorSettings, EditorTheme, EditorView, Faces, SpanStyle, init, text_runs};
use gpui::{Font, FontWeight, Hsla, Pixels, TestAppContext, TextRun, px, size};

#[path = "support/core_text.rs"]
mod core_text;

use core_text::with_app;

const SIZE: f32 = 13.;

/// The family cursive spans are drawn in here.
const CURSIVE: &str = fe_fonts::TITLE;

fn code() -> Font {
    gpui::font(fe_fonts::CODE)
}

fn cursive_font() -> Font {
    Font {
        style: gpui::FontStyle::Italic,
        ..gpui::font(CURSIVE)
    }
}

const RED: Hsla = Hsla {
    h: 0.,
    s: 1.,
    l: 0.5,
    a: 1.,
};

fn style(italic: bool, cursive: bool, bold: bool) -> SpanStyle {
    SpanStyle {
        color: RED,
        italic,
        cursive,
        bold,
        strikethrough: false,
    }
}

fn run(len: usize, style: SpanStyle) -> StyleRun<SpanStyle> {
    StyleRun { len, style }
}

/// The code font's faces, with the cursive family's fitted to them.
fn faces(cx: &mut TestAppContext, cursive: bool) -> Faces {
    cx.update(|cx| {
        let text_system = cx.text_system();
        let faces = Faces::new(text_system, &code(), px(SIZE));
        match cursive {
            true => faces.with_cursive(text_system, &cursive_font(), px(SIZE)),
            false => faces,
        }
    })
}

#[test]
fn cursive_is_scaled_to_the_code_advance() {
    with_app("cursive_is_scaled", |cx| {
        let faces = faces(cx, true);
        let (font, fit) = faces
            .cursive_font(&style(false, true, false))
            .map(|(font, fit)| (font.clone(), fit))
            .expect("fitted");
        assert_eq!(font, cursive_font());
        let (bold, bold_fit) = faces
            .cursive_font(&style(false, true, true))
            .map(|(font, fit)| (font.clone(), fit))
            .expect("fitted");
        assert_eq!(bold_fit, fit);
        // Not cursive, nothing is drawn over the row.
        assert!(faces.cursive_font(&style(true, false, false)).is_none());
        cx.update(|cx| {
            let text_system = cx.text_system();
            let m = |font: &Font, size: Pixels| {
                let id = text_system.resolve_font(font);
                f32::from(text_system.advance(id, size, 'm').expect("an m").width)
            };
            let own = m(&code(), px(SIZE));
            assert!(
                (m(&font, fit) - own).abs() < 0.01,
                "{} at {fit:?}",
                m(&font, fit)
            );
            assert!((m(&bold, fit) - own).abs() < 0.01, "bold");
            #[cfg(target_os = "macos")]
            {
                let id = text_system.resolve_font(&font);
                let family = text_system.get_font_for_id(id).expect("resolved").family;
                assert_eq!(family, CURSIVE);
                assert_ne!(fit, px(SIZE), "Instrument Serif's advance is its own");
            }
        });
    });
}

/// `palette` with `variable` in the cursive face, or with no styles at all.
fn palette(cursive: bool) -> EditorPalette {
    let mut palette = EditorPalette::fastedit_dark().clone();
    palette.styles = match cursive {
        true => vec![("variable".into(), FontStyle::CURSIVE)],
        false => Vec::new(),
    };
    palette
}

/// Draws `text` as `main.js` in `palette`, with Instrument Serif as the
/// cursive family, and gives what `check` makes of the view.
fn drawn<R>(
    cx: &mut TestAppContext,
    palette: &EditorPalette,
    text: &'static str,
    check: impl FnOnce(&EditorView) -> R,
) -> R {
    let settings = EditorSettings {
        cursive_font_family: Some(CURSIVE.into()),
        ..EditorSettings::default()
    };
    let theme = cx.update(|cx| EditorTheme::from_palette(palette, &settings, cx));
    // NoopTextSystem accepts font descriptors but has no installed families
    // to discover. Supply the same face directly to exercise the overlay.
    #[cfg(not(target_os = "macos"))]
    let theme = {
        let mut theme = theme;
        theme.cursive_font = Some(cursive_font());
        theme
    };
    let (view, cx) = cx.add_window_view(move |_, cx| {
        let model = EditorModel::new(Buffer::new(text), Some("main.js".into()));
        EditorView::new(model, theme, cx)
    });
    cx.simulate_resize(size(px(600.), px(300.)));
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    view.read_with(cx, |view, _| {
        assert!(view.syntax().is_some(), "highlighted");
        check(view)
    })
}

#[test]
fn a_cursive_span_keeps_the_grid() {
    with_app("a_cursive_span_keeps_the_grid", |cx| {
        cx.update(init);
        let text = "let x = 1; // note";
        let x = text.find('x').unwrap();
        let (plain, _) = drawn(cx, &palette(false), text, |view| {
            (view.drawn_glyph_xs(0), view.drawn_cursive(0))
        });
        let (styled, cursive) = drawn(cx, &palette(true), text, |view| {
            (view.drawn_glyph_xs(0), view.drawn_cursive(0))
        });
        // `x` alone is drawn over the row, where the row puts it.
        let x_at = |glyphs: &[(usize, f32)]| {
            (glyphs.iter())
                .find(|(index, _)| *index == x)
                .map(|(_, at)| *at)
        };
        let [(at, fit, fonts)] = cursive.as_slice() else {
            panic!("one cursive span: {cursive:?}");
        };
        assert_eq!(Some(*at), x_at(&plain));
        // Every other character where it is with nothing styled.
        let others = |glyphs: &[(usize, f32)]| -> Vec<(usize, f32)> {
            (glyphs.iter().copied())
                .filter(|(index, _)| *index != x)
                .collect()
        };
        // CoreText sums advances in floating point, per font run.
        let (styled, plain) = (others(&styled), others(&plain));
        assert_eq!(plain.len(), text.len() - 1);
        let indexes =
            |glyphs: &[(usize, f32)]| glyphs.iter().map(|(ix, _)| *ix).collect::<Vec<_>>();
        assert_eq!(indexes(&styled), indexes(&plain));
        for ((index, at), (_, plain_at)) in styled.iter().zip(&plain) {
            assert!((at - plain_at).abs() < 0.01, "{index}: {at} not {plain_at}");
        }
        #[cfg(target_os = "macos")]
        cx.update(|cx| {
            let text_system = cx.text_system();
            let [id] = fonts.as_slice() else {
                panic!("one font: {fonts:?}");
            };
            let font = text_system.get_font_for_id(*id).expect("resolved");
            assert_eq!(font.family, CURSIVE, "drawn in the cursive family");
            assert_ne!(*fit, px(SIZE));
        });
        #[cfg(not(target_os = "macos"))]
        let _ = (fit, fonts);
    });
}

/// Each text run's length, weight, whether it's italic, and its features.
fn summary(runs: &[TextRun]) -> Vec<(usize, FontWeight, bool, gpui::FontFeatures)> {
    (runs.iter())
        .map(|run| {
            let italic = run.font.style == gpui::FontStyle::Italic;
            (run.len, run.font.weight, italic, run.font.features.clone())
        })
        .collect()
}

#[test]
fn cursive_draws_italic_without_a_family() {
    with_app("cursive_draws_italic_without_a_family", |cx| {
        let faces = faces(cx, false);
        let text = "let answer = 42; // note";
        let styled = |italic: bool, cursive: bool, bold: bool| {
            [
                run(4, style(false, false, false)),
                run(6, style(italic, cursive, bold)),
                run(text.len() - 10, style(true, false, false)),
            ]
        };
        let mut italic = Vec::new();
        let mut cursive = Vec::new();
        for bold in [false, true] {
            text_runs(text, &styled(true, false, bold), &faces, &mut italic);
            text_runs(text, &styled(false, true, bold), &faces, &mut cursive);
            assert_eq!(cursive, italic, "bold: {bold}");
            assert!(faces.cursive_runs(&cursive).is_empty());
        }
        assert_eq!(
            faces.font(&style(false, true, false)),
            faces.font(&style(true, false, false))
        );
        assert!(faces.cursive_font(&style(false, true, false)).is_none());

        // In the editor, with the family unset, as an italic span.
        cx.update(init);
        let drawn = |cx: &mut TestAppContext, style: FontStyle| {
            let mut palette = EditorPalette::fastedit_dark().clone();
            palette.styles = vec![("variable".into(), style)];
            let theme =
                cx.update(|cx| EditorTheme::from_palette(&palette, &EditorSettings::default(), cx));
            assert_eq!(theme.cursive_font, None);
            let (view, cx) = cx.add_window_view(move |_, cx| {
                let model = EditorModel::new(Buffer::new("let x = 1;"), Some("main.js".into()));
                EditorView::new(model, theme, cx)
            });
            cx.simulate_resize(size(px(600.), px(300.)));
            cx.run_until_parked();
            cx.update(|window, cx| window.draw(cx).clear(cx));
            view.read_with(cx, |view, _| {
                (view.drawn_font_id(4), view.drawn_cursive(0).len())
            })
        };
        let as_cursive = drawn(cx, FontStyle::CURSIVE);
        let as_italic = drawn(cx, FontStyle::ITALIC);
        assert!(as_cursive.0.is_some());
        assert_eq!(as_cursive, as_italic);
        assert_eq!(as_cursive.1, 0, "nothing drawn over the row");
    });
}

/// A line laid out as `glyphs`, each its byte index and glyph id.
fn laid_out(len: usize, glyphs: &[(usize, u32)]) -> gpui::LineLayout {
    gpui::LineLayout {
        font_size: px(SIZE),
        width: px(len as f32 * 8.),
        ascent: px(10.),
        descent: px(3.),
        runs: vec![gpui::ShapedRun {
            font_id: gpui::FontId(0),
            glyphs: (glyphs.iter())
                .map(|&(index, id)| gpui::ShapedGlyph {
                    id: gpui::GlyphId(id),
                    position: gpui::point(px(index as f32 * 8.), px(0.)),
                    index,
                    is_emoji: false,
                })
                .collect(),
        }],
        len,
    }
}

/// A cursive span's edge inside a ligature of the plain face moves to the
/// ligature's end, as a face change's does
/// (`a_face_change_inside_a_ligature_moves_to_its_end`), so the span drawn
/// over the row is the run that was kept, not the span as styled. A cursive
/// run is a run of its own beside an italic one, so its edges are seen.
#[test]
fn a_cursive_edge_inside_a_ligature_moves_to_its_end() {
    with_app("a_cursive_edge_inside_a_ligature", |cx| {
        let faces = faces(cx, true);
        let (cursive, fit) = faces
            .cursive_font(&style(false, true, false))
            .map(|(font, fit)| (font.clone(), fit))
            .expect("fitted");
        let own = |ch: char| Some(gpui::GlyphId(ch as u32));
        let (a, b) = ('a' as u32, 'b' as u32);
        // `fi` as one glyph.
        let fi = laid_out(4, &[(0, a), (1, 900), (3, b)]);

        // `af` cursive: to the end of `fi`.
        let spans = [
            run(2, style(false, true, false)),
            run(2, style(false, false, false)),
        ];
        let mut runs = Vec::new();
        text_runs("afib", &spans, &faces, &mut runs);
        assert_eq!(runs.len(), 2);
        assert_eq!(
            faces.cursive_runs(&runs),
            [(0..2, cursive.clone(), fit)],
            "as styled"
        );
        Faces::keep_ligatures("afib", &fi, own, &mut runs);
        assert_eq!(faces.cursive_runs(&runs), [(0..3, cursive.clone(), fit)]);

        // `a` italic and `f` cursive, beside each other: the cursive run is
        // its own, and moves to the end of `fi` too.
        let spans = [
            run(1, style(true, false, false)),
            run(1, style(false, true, false)),
            run(2, style(false, false, false)),
        ];
        text_runs("afib", &spans, &faces, &mut runs);
        let lens: Vec<usize> = runs.iter().map(|run| run.len).collect();
        assert_eq!(lens, [1, 1, 2]);
        Faces::keep_ligatures("afib", &fi, own, &mut runs);
        let lens: Vec<usize> = runs.iter().map(|run| run.len).collect();
        assert_eq!(lens, [1, 2, 1]);
        assert_eq!(faces.cursive_runs(&runs), [(1..3, cursive.clone(), fit)]);
        // Shaped in the italic face, as the row's layout draws it, with a
        // mark of its own.
        let italic = faces.font(&style(true, false, false));
        assert_eq!(runs[1].font.style, italic.style);
        assert_eq!(runs[1].font.family, italic.family);
        assert_ne!(runs[1].font, *italic);
        assert_ne!(summary(&runs)[1], summary(&runs)[0]);

        // Bold cursive is a run of its own beside cursive.
        let spans = [
            run(1, style(false, true, true)),
            run(3, style(false, true, false)),
        ];
        text_runs("afib", &spans, &faces, &mut runs);
        let (bold, _) = faces
            .cursive_font(&style(false, true, true))
            .map(|(font, fit)| (font.clone(), fit))
            .expect("fitted");
        assert_eq!(
            faces.cursive_runs(&runs),
            [(0..1, bold, fit), (1..4, cursive, fit)]
        );
    });
}
