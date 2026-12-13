//! Line numbers placed from the plain face's digits rather than shaped,
//! since each row a jump scrolls to has one no frame shaped (T975): what's
//! placed is what shaping gives, and digits that shaping kerns, joins or
//! gives another form beside another digit are shaped.

use fe_display::layout::{StyleRun, TextMeasure};
use gpui::{FontRun, NoopTextSystem, PlatformTextSystem as _, TestAppContext, hsla, px};

use super::*;

#[cfg(target_os = "macos")]
#[path = "../../tests/support/core_text.rs"]
mod core_text;

/// The glyph [`noop`] gives `byte`, a different one for each digit.
fn glyph_of(byte: u8) -> GlyphId {
    GlyphId(u32::from(byte))
}

/// `text`, ASCII, as GPUI's no-op text system shapes it: a glyph a char, an
/// em apart, as tabular digits are. That system gives every digit one glyph,
/// so each gets its own ([`glyph_of`]), and a number placed from the wrong
/// one shows.
fn noop(text: &str) -> LineLayout {
    let run = FontRun {
        len: text.len(),
        font_id: FontId(0),
    };
    let mut layout = NoopTextSystem::new().layout_line(text, px(13.), &[run]);
    for glyph in layout.runs.iter_mut().flat_map(|run| &mut run.glyphs) {
        glyph.id = glyph_of(text.as_bytes()[glyph.index]);
    }
    layout
}

/// Asserts that `placed` is `shaped`, down to each glyph's id and place.
fn assert_laid_out_as(placed: &LineLayout, shaped: &LineLayout, case: &str) {
    assert_eq!(glyphs(placed), glyphs(shaped), "{case}");
    assert_eq!(
        (placed.width, placed.len, placed.font_size),
        (shaped.width, shaped.len, shaped.font_size),
        "{case}"
    );
    assert_eq!(
        (placed.ascent, placed.descent),
        (shaped.ascent, shaped.descent),
        "{case}"
    );
    let fonts = |layout: &LineLayout| -> Vec<FontId> {
        layout.runs.iter().map(|run| run.font_id).collect()
    };
    assert_eq!(fonts(placed), fonts(shaped), "{case}");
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

/// Line numbers with their digits repeated and in every order.
const NUMBERS: [&str; 10] = [
    "0",
    "7",
    "42",
    "24",
    "1000",
    "0001",
    "55555",
    "9876543210",
    "3141592653",
    "1048576",
];

#[test]
fn placed_numbers_are_laid_out_as_shaped() {
    let digits = Digits::probe(&DIGIT_PAIRS, &noop(&DIGIT_PAIRS)).expect("tabular digits");
    for number in NUMBERS {
        let (placed, shaped) = (digits.layout(number).expect("short"), noop(number));
        let ids: Vec<u32> = glyphs(&placed).iter().map(|glyph| glyph.0).collect();
        let want: Vec<u32> = number.bytes().map(|digit| glyph_of(digit).0).collect();
        assert_eq!(ids, want, "{number}");
        assert_laid_out_as(&placed, &shaped, number);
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

/// The same as CoreText shapes them, whose glyphs and advances are the
/// font's own.
#[cfg(target_os = "macos")]
#[test]
fn coretext_places_line_numbers_as_it_shapes_them() {
    core_text::with_app("coretext_line_numbers", |cx| {
        cx.update(|cx| {
            let text_system = Arc::new(gpui::WindowTextSystem::new(cx.text_system().clone()));
            let plain = SpanStyle::plain(hsla(0.0, 1.0, 0.5, 1.0));
            let shaper = |family: &'static str, size: f32| {
                StyledShaper::new(Shaper {
                    text_system: text_system.clone(),
                    font: gpui::font(family),
                    font_size: px(size),
                })
            };
            // Both ways, and whether the number was placed: a number shaped
            // for want of placing is the cached line `shape` gives.
            let both = |styled: &mut StyledShaper, number: &str| {
                let run = [StyleRun {
                    len: number.len(),
                    style: plain,
                }];
                let placed = styled.shape_digits(number, &plain).layout;
                let shaped = styled.shape(number, &run).layout;
                let was_placed = !Arc::ptr_eq(&placed, &shaped);
                (placed, shaped, was_placed)
            };

            // The editor's default font, at its default size and others.
            for size in [13.0, 11.5, 24.0] {
                let mut styled = shaper(fe_fonts::CODE, size);
                for number in NUMBERS {
                    let case = format!("{number} at {size}");
                    let (placed, shaped, was_placed) = both(&mut styled, number);
                    assert!(was_placed, "{case}: shaped");
                    assert_laid_out_as(&placed, &shaped, &case);
                }
                // More digits than the probe has.
                let long = "1234567890".repeat(21);
                let (.., was_placed) = both(&mut styled, &long);
                assert!(!was_placed, "210 digits placed");
            }

            // Georgia's figures are proportional, so its numbers are shaped.
            let mut styled = shaper("Georgia", 13.0);
            for number in NUMBERS {
                let (.., was_placed) = both(&mut styled, number);
                assert!(!was_placed, "{number} placed in Georgia");
            }
            assert!(matches!(styled.digits, Some(None)));
        });
    });
}
