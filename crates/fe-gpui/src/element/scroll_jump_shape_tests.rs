//! Line numbers placed from the plain face's digits rather than shaped,
//! since each row a jump scrolls to has one no frame shaped (T975): what's
//! placed is what shaping gives, and digits that shaping kerns, joins or
//! gives another form beside another digit are shaped.

use fe_display::layout::{StyleRun, TextMeasure};
use gpui::{FontRun, NoopTextSystem, PlatformTextSystem as _, TestAppContext, hsla, px};

use super::*;

/// `text` as GPUI's no-op text system shapes it: a glyph a char, an em
/// apart, as tabular digits are.
fn noop(text: &str) -> LineLayout {
    let run = FontRun {
        len: text.len(),
        font_id: FontId(0),
    };
    NoopTextSystem::new().layout_line(text, px(13.), &[run])
}

/// Each glyph's id, x, y and index.
fn glyphs(layout: &LineLayout) -> Vec<(u32, f32, f32, usize)> {
    (layout.runs.iter())
        .flat_map(|run| &run.glyphs)
        .map(|glyph| {
            let (x, y) = (glyph.position.x.into(), glyph.position.y.into());
            (glyph.id.0, x, y, glyph.index)
        })
        .collect()
}

#[test]
fn placed_numbers_are_laid_out_as_shaped() {
    let digits = Digits::probe(&DIGIT_PAIRS, &noop(&DIGIT_PAIRS)).expect("tabular digits");
    for number in ["0", "7", "42", "1000", "9876543210", "1048576"] {
        let (placed, shaped) = (digits.layout(number).expect("short"), noop(number));
        assert_eq!(glyphs(&placed), glyphs(&shaped), "{number}");
        assert_eq!(
            (placed.width, placed.len, placed.font_size),
            (shaped.width, shaped.len, shaped.font_size),
            "{number}"
        );
        assert_eq!(
            (placed.ascent, placed.descent),
            (shaped.ascent, shaped.descent)
        );
        assert_eq!(placed.runs[0].font_id, shaped.runs[0].font_id);
    }
}

#[test]
fn digits_that_shaping_moves_joins_or_changes_are_shaped() {
    // The second `1` of `11`, the 24th char: pulled toward the first, as a
    // kerning pair would; joined to it, as a ligature; or another glyph, as
    // a contextual form.
    let second_one = 23;
    let changed = |change: &dyn Fn(&mut Vec<gpui::ShapedGlyph>)| {
        let mut layout = noop(&DIGIT_PAIRS);
        change(&mut layout.runs[0].glyphs);
        Digits::probe(&DIGIT_PAIRS, &layout)
    };
    assert!(changed(&|_| {}).is_some());
    assert!(changed(&|glyphs| glyphs[second_one].position.x -= px(0.5)).is_none());
    assert!(changed(&|glyphs| _ = glyphs.remove(second_one)).is_none());
    assert!(changed(&|glyphs| glyphs[second_one].id = GlyphId(999)).is_none());
    assert!(changed(&|glyphs| glyphs[second_one].position.y = px(1.)).is_none());
    // A probe missing a digit can't place it.
    assert!(Digits::probe("0123456788", &noop("0123456788")).is_none());
    assert!(Digits::probe("", &noop("")).is_none());
    // A number longer than the probe is shaped.
    let short = Digits::probe("0123456789", &noop("0123456789")).expect("tabular digits");
    assert!(short.layout("0123456789").is_some());
    assert!(short.layout("01234567890").is_none());
}

#[gpui::test]
fn the_text_area_places_plain_line_numbers(cx: &mut TestAppContext) {
    let (_, cx) = cx.add_window_view(|_, _| gpui::Empty);
    cx.update(|window, _| {
        let mut styled = StyledShaper::new(Shaper {
            text_system: window.text_system().clone(),
            font: gpui::font("Menlo"),
            font_size: px(14.0),
        });
        let plain = SpanStyle::plain(hsla(0.0, 1.0, 0.5, 1.0));
        let run = |style: &SpanStyle| {
            [StyleRun {
                len: 4,
                style: *style,
            }]
        };
        let placed = styled.shape_digits("1234", &plain);
        let shaped = styled.shape("1234", &run(&plain));
        assert!(
            !Arc::ptr_eq(&placed.layout, &shaped.layout),
            "placed, not shaped"
        );
        assert_eq!(glyphs(&placed.layout), glyphs(&shaped.layout));
        assert_eq!(placed.layout.width, shaped.layout.width);
        let colours = |line: &Line| -> Vec<(u32, Hsla)> {
            (line.decorations.iter())
                .map(|run| (run.len, run.color))
                .collect()
        };
        assert_eq!(colours(&placed), colours(&shaped));
        // In another face, it's shaped.
        let bold = SpanStyle {
            bold: true,
            ..plain
        };
        let placed = styled.shape_digits("1234", &bold);
        let shaped = styled.shape("1234", &run(&bold));
        assert!(Arc::ptr_eq(&placed.layout, &shaped.layout));
    });
}
