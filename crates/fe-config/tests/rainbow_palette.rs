//! Every bundled theme colours the five rainbow variables
//! (`variable.rainbow.1` to `.5`): each its own colour, told apart from the
//! others and from the theme's keyword, string, type and function colours,
//! and readable on the editor and its cursor line, as the theme is and
//! under Increase Contrast. Contrast is WCAG 2's ([`contrast_ratio`]);
//! distance is OKLab's, on the hundred scale.
//!
//! Yohen and Hakuji draw the five as quieter tints (TEN-5): told apart from
//! each other by less, and held below the keyword's chroma instead of a
//! distance from the code around them, so keywords stand out.

use fe_config::{Color, EditorPalette, themes::bundled_themes};
use kiln_core::theme::{Contrast, ThemeData, contrast_ratio, over};

const RAINBOW: [&str; 5] = [
    "variable.rainbow.1",
    "variable.rainbow.2",
    "variable.rainbow.3",
    "variable.rainbow.4",
    "variable.rainbow.5",
];

/// The colours a variable's must not be mistaken for.
const OTHERS: [&str; 4] = ["keyword", "string", "type", "function"];

/// The least OKLab distance between two rainbow colours: well past a
/// just-noticeable difference (about 2), so they read as different
/// colours, not two shades of one.
const APART: f64 = 10.;

/// The least OKLab distance from a keyword, string, type or function
/// colour.
const APART_FROM_OTHERS: f64 = 6.;

/// The least OKLab distance between two of the quiet themes' tints: still
/// past a just-noticeable difference.
const QUIET_APART: f64 = 5.;

/// Whether `id` draws its rainbow as quiet tints, below its keyword's
/// chroma.
fn quiet(id: &str) -> bool {
    matches!(id, "yohen" | "hakuji")
}

/// The code contrast floor: WCAG AA's, and Yohen's own 6:1
/// (yohen_hakuji_contrast.rs).
fn floor(id: &str) -> f32 {
    match id {
        "yohen" => 6.,
        _ => 4.5,
    }
}

/// sRGB channels, linear, 0 to 1.
fn linear(color: Color) -> [f64; 3] {
    [color.r(), color.g(), color.b()].map(|c| {
        let c = f64::from(c) / 255.;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    })
}

/// OKLab L, a and b (Björn Ottosson's matrices).
fn oklab(color: Color) -> [f64; 3] {
    let [r, g, b] = linear(color);
    let l = 0.412_221_470_8 * r + 0.536_332_536_3 * g + 0.051_445_992_9 * b;
    let m = 0.211_903_498_2 * r + 0.680_699_545_1 * g + 0.107_396_956_6 * b;
    let s = 0.088_302_461_9 * r + 0.281_718_837_6 * g + 0.629_978_700_5 * b;
    let [l, m, s] = [l, m, s].map(f64::cbrt);
    [
        0.210_454_255_3 * l + 0.793_617_785_0 * m - 0.004_072_046_8 * s,
        1.977_998_495_1 * l - 2.428_592_205_0 * m + 0.450_593_709_9 * s,
        0.025_904_037_1 * l + 0.782_771_766_2 * m - 0.808_675_766_0 * s,
    ]
}

/// OKLCH chroma: the length of OKLab's a and b.
fn chroma(color: Color) -> f64 {
    let [_, a, b] = oklab(color);
    a.hypot(b)
}

/// OKLab ΔE, times 100.
fn delta_e(a: Color, b: Color) -> f64 {
    let (a, b) = (oklab(a), oklab(b));
    100. * (a.iter().zip(b))
        .map(|(x, y)| (x - y).powi(2))
        .sum::<f64>()
        .sqrt()
}

fn rainbow(id: &str, palette: &EditorPalette) -> [Color; 5] {
    RAINBOW.map(|name| {
        let color = (palette.syntax_color(name)).unwrap_or_else(|| panic!("{id}: no {name}"));
        assert_eq!(color.a(), 0xff, "{id}: {name} {color} is opaque");
        color
    })
}

#[test]
fn every_bundled_theme_sets_the_five() {
    assert_eq!(bundled_themes().len(), 14);
    for theme in bundled_themes() {
        let file = theme.file();
        let syntax = &file.extensions["syntax"];
        for name in RAINBOW {
            assert!(syntax.contains_key(name), "{}: {name}", theme.id);
        }
        let (palette, warnings) = EditorPalette::for_theme(&ThemeData::from_file(&file));
        assert_eq!(warnings, [] as [String; 0], "{}", theme.id);
        rainbow(theme.id, &palette);
    }
}

#[test]
fn the_five_are_told_apart_from_each_other_and_the_code_around_them() {
    for theme in bundled_themes() {
        let id = theme.id;
        let (palette, _) = EditorPalette::for_theme(&ThemeData::from_file(&theme.file()));
        let colors = rainbow(id, &palette);
        let least = if quiet(id) { QUIET_APART } else { APART };
        for (i, &a) in colors.iter().enumerate() {
            for (j, &b) in colors.iter().enumerate().skip(i + 1) {
                let apart = delta_e(a, b);
                assert!(
                    apart >= least,
                    "{id}: {} {a} and {} {b} are {apart:.1} apart",
                    RAINBOW[i],
                    RAINBOW[j]
                );
            }
            if quiet(id) {
                let keyword = (palette.syntax_color("keyword")).expect("keyword");
                assert!(
                    chroma(a) < chroma(keyword),
                    "{id}: {} {a} is as vivid as the keyword {keyword}: chroma {:.3} against {:.3}",
                    RAINBOW[i],
                    chroma(a),
                    chroma(keyword)
                );
                continue;
            }
            for other in OTHERS {
                let color =
                    (palette.syntax_color(other)).unwrap_or_else(|| panic!("{id}: {other}"));
                let apart = delta_e(a, color);
                assert!(
                    apart >= APART_FROM_OTHERS,
                    "{id}: {} {a} and {other} {color} are {apart:.1} apart",
                    RAINBOW[i]
                );
            }
        }
    }
}

#[test]
fn the_five_clear_the_contrast_floor_also_under_increase_contrast() {
    for theme in bundled_themes() {
        let id = theme.id;
        let data = ThemeData::from_file(&theme.file());
        let high = data.high_contrast();
        assert_eq!(high.contrast, Contrast::High);
        let (normal, _) = EditorPalette::for_theme(&data);
        let (raised, warnings) = EditorPalette::for_theme(&high);
        assert_eq!(warnings, [] as [String; 0], "{id}");
        for (mode, palette) in [("normal", &normal), ("increase contrast", &raised)] {
            let background = over(palette.editor.background, Color::rgb(0));
            let grounds = [
                ("editor", background),
                ("cursor line", over(palette.editor.active_line, background)),
            ];
            for (name, color) in RAINBOW.into_iter().zip(rainbow(id, palette)) {
                for (ground, under) in grounds {
                    let ratio = contrast_ratio(color, under);
                    assert!(
                        ratio >= floor(id),
                        "{id} ({mode}): {name} {color} on the {ground} is {ratio:.2}:1"
                    );
                }
            }
        }
    }
}
