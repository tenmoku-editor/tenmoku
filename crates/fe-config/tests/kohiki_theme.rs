//! Kohiki, the warm-paper light theme beside Hakuji: bundled and found by
//! name, every key Hakuji sets set, and held to the floors that make it
//! softer than Hakuji's white without losing its contrast
//! (docs/specs/v7m4enec0j-kohiki-a-warm-paper-light-theme-f4efe6.md).
//! Contrast is WCAG 2's, from relative luminance; lightness is OKLab's and
//! CIE L*'s.

use std::{fs, path::Path};

use fe_config::{
    Color, EditorPalette, SettingsStore,
    theme::{EXTENSIONS, color_blind},
    themes::{self, DEFAULT_LIGHT},
};
use kiln_core::theme::{Appearance, ThemeData, ThemeFile};

/// The surfaces text sits on, as yohen_hakuji_contrast.rs has them.
const SURFACES: [&str; 8] = [
    "surface.chrome",
    "surface.panel",
    "editor.background",
    "editor.active_line",
    "state.hover",
    "state.selected_inactive",
    "state.selected",
    "surface.raised",
];

/// The three text steps.
const TEXT: [&str; 3] = ["text.primary", "text.muted", "text.faint"];

/// The pairs that must differ in lightness: added and removed, warning and
/// error, accent and agent.
const PAIRS: [(&str, &str); 3] = [
    ("status.success", "status.error"),
    ("status.warning", "status.error"),
    ("accent.base", "agent.base"),
];

struct Theme {
    data: ThemeData,
    palette: EditorPalette,
}

impl Theme {
    fn new(data: ThemeData) -> Theme {
        let (palette, warnings) = EditorPalette::for_theme(&data);
        assert_eq!(warnings, [] as [String; 0]);
        Theme { data, palette }
    }

    fn kohiki() -> Theme {
        Theme::new(ThemeData::from_file(
            &themes::find("kohiki").unwrap().file(),
        ))
    }

    /// Kohiki in colour-blind mode.
    fn swapped() -> Theme {
        let (data, warnings) = color_blind(&Theme::kohiki().data);
        assert_eq!(warnings, [] as [String; 0]);
        Theme::new(data)
    }

    /// The colour at `place`: a token, or `editor.<key>`.
    fn at(&self, place: &str) -> Color {
        match place.strip_prefix("editor.") {
            Some(key) => self.palette.editor.get(key),
            None => self.data.tokens.get(place).copied(),
        }
        .unwrap_or_else(|| panic!("no {place}"))
    }

    /// The opaque colour at `place`.
    fn color(&self, place: &str) -> Color {
        let color = self.at(place);
        assert_eq!(color.a(), 0xff, "{place} {color} is opaque");
        color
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

/// WCAG 2 relative luminance.
fn luminance(color: Color) -> f64 {
    let [r, g, b] = linear(color);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// WCAG 2 contrast ratio of `a` against `b`.
fn contrast(a: Color, b: Color) -> f64 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// CIE L*, from the relative luminance (D65 white).
fn cie_l(color: Color) -> f64 {
    let y = luminance(color);
    if y > 216. / 24389. {
        116. * y.cbrt() - 16.
    } else {
        y * 24389. / 27.
    }
}

/// OKLab L (Björn Ottosson's matrices).
fn oklab_l(color: Color) -> f64 {
    let [r, g, b] = linear(color);
    let l = 0.412_221_470_8 * r + 0.536_332_536_3 * g + 0.051_445_992_9 * b;
    let m = 0.211_903_498_2 * r + 0.680_699_545_1 * g + 0.107_396_956_6 * b;
    let s = 0.088_302_461_9 * r + 0.281_718_837_6 * g + 0.629_978_700_5 * b;
    let [l, m, s] = [l, m, s].map(f64::cbrt);
    0.210_454_255_3 * l + 0.793_617_785_0 * m - 0.004_072_046_8 * s
}

/// `over` laid on the opaque `under`, as the painter blends a fill.
fn over(under: Color, over: Color) -> Color {
    let alpha = f64::from(over.a()) / 255.;
    let mix = |u: u8, o: u8| (f64::from(o) * alpha + f64::from(u) * (1. - alpha)).round() as u32;
    let [r, g, b] = [
        mix(under.r(), over.r()),
        mix(under.g(), over.g()),
        mix(under.b(), over.b()),
    ];
    Color::rgb(r << 16 | g << 8 | b)
}

/// The oracle's own numbers.
#[test]
fn the_measures_match_known_values() {
    let (white, black) = (Color::rgb(0xffffff), Color::rgb(0x000000));
    assert!((contrast(white, black) - 21.).abs() < 1e-9);
    assert!((cie_l(white) - 100.).abs() < 1e-6 && cie_l(black).abs() < 1e-9);
    assert!((oklab_l(white) - 1.).abs() < 1e-4);
    let grey = Color::rgb(0x777777);
    assert!((cie_l(grey) - 50.03).abs() < 0.01, "{}", cie_l(grey));
}

#[test]
fn bundled_beside_hakuji_and_found_by_name() {
    for name in ["Kohiki", "kohiki", " KOHIKI "] {
        let theme = themes::find(name).unwrap_or_else(|| panic!("{name:?}"));
        assert_eq!((theme.title, theme.id), ("Kohiki", "kohiki"));
        assert_eq!(theme.appearance, Appearance::Light);
        let (file, diagnostics) =
            ThemeFile::parse(Path::new("kohiki.toml"), theme.source, EXTENSIONS);
        assert_eq!(diagnostics, []);
        assert_eq!(file.unwrap().name.as_deref(), Some("Kohiki"));
    }
    let ids: Vec<_> = themes::bundled_themes().iter().map(|t| t.id).collect();
    let at = ids.iter().position(|id| *id == "hakuji").unwrap();
    assert_eq!(ids[at + 1], "kohiki", "right after Hakuji: {ids:?}");
    // Not the default: Hakuji still is.
    assert_eq!(DEFAULT_LIGHT, "hakuji");
    assert_eq!(themes::find("light").unwrap().id, "hakuji");
    let (_, warnings) = EditorPalette::for_theme(&Theme::kohiki().data);
    assert_eq!(warnings, [] as [String; 0]);
}

#[test]
fn a_user_file_selects_it_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    let user = dir.path().join("settings.toml");
    fs::write(&user, "[theme]\nmode = \"light\"\nname = \"Kohiki\"\n").unwrap();
    let store = SettingsStore::load(Some(user.clone()), None);
    assert_eq!(store.diagnostics(), []);
    let name = store.settings().theme.name.clone().unwrap();
    assert_eq!(themes::find(&name).unwrap().id, "kohiki");

    fs::write(
        &user,
        "[theme]\nmode = \"light\"\nlight = \"builtin/kohiki\"\n",
    )
    .unwrap();
    let store = SettingsStore::load(Some(user), None);
    assert_eq!(store.diagnostics(), []);
    assert_eq!(
        store.settings().theme.light.as_deref(),
        Some("builtin/kohiki")
    );
}

/// Every `[editor]` and `[syntax]` key Hakuji sets, Kohiki sets, so none
/// falls back to Hakuji's white-tuned colour.
#[test]
fn sets_every_key_hakuji_sets() {
    let tables = |id: &str| {
        let theme = themes::find(id).unwrap();
        let (file, diagnostics) = ThemeFile::parse(Path::new("t.toml"), theme.source, EXTENSIONS);
        assert_eq!(diagnostics, [], "{id}");
        file.unwrap().extensions
    };
    let (hakuji, kohiki) = (tables("hakuji"), tables("kohiki"));
    for table in ["editor", "syntax", "terminal"] {
        let keys = |tables: &std::collections::BTreeMap<_, _>| {
            let table: &toml::Table = &tables[table];
            table.keys().cloned().collect::<Vec<_>>()
        };
        let (want, have) = (keys(&hakuji), keys(&kohiki));
        assert!(want.len() > 15, "[{table}] has {} keys", want.len());
        for key in &want {
            assert!(have.contains(key), "Kohiki sets [{table}] {key}");
        }
    }
}

/// Floor 1: a paper ground, neither white nor dim, with the panel and
/// chrome no lighter than it.
#[test]
fn the_ground_is_paper() {
    let theme = Theme::kohiki();
    let ground = theme.color("editor.background");
    assert_ne!(ground, Color::rgb(0xffffff));
    let l = cie_l(ground);
    assert!((92. ..=96.).contains(&l), "the ground is L* {l:.1}");
    for surface in ["surface.panel", "surface.chrome"] {
        let surface = theme.color(surface);
        assert!(luminance(surface) <= luminance(ground), "{surface}");
    }
}

/// Floors 2 and 3: a soft ink, and every text step readable on every
/// surface.
#[test]
fn text_is_soft_and_clears_4_5_on_every_surface() {
    let theme = Theme::kohiki();
    let ink = theme.color("text.primary");
    let on_editor = contrast(ink, theme.color("editor.background"));
    assert!(
        (10. ..=15.).contains(&on_editor),
        "ink on the editor is {on_editor:.2}:1"
    );
    assert_eq!(theme.color("editor.foreground"), ink);
    for text in TEXT {
        for surface in SURFACES {
            let ratio = contrast(theme.color(text), theme.color(surface));
            assert!(ratio >= 4.5, "{text} on {surface} is {ratio:.2}:1");
        }
    }
}

/// Floor 4: every code colour on the editor and the cursor line.
#[test]
fn code_clears_4_5_on_editor_and_cursor_line() {
    let theme = Theme::kohiki();
    let mut code = theme.palette.syntax.clone();
    code.push(("variable".to_owned(), theme.palette.editor.foreground));
    assert!(code.len() > 20, "every capture is checked: {}", code.len());
    for surface in ["editor.background", "editor.active_line"] {
        let ground = theme.color(surface);
        for (capture, color) in &code {
            assert_eq!(color.a(), 0xff, "{capture} {color} is opaque");
            let ratio = contrast(*color, ground);
            assert!(
                ratio >= 4.5,
                "{capture} {color} on {surface} is {ratio:.2}:1"
            );
        }
    }
}

/// Floor 5: the paired signals differ in lightness.
#[test]
fn paired_signals_differ_in_lightness() {
    let theme = Theme::kohiki();
    for (a, b) in PAIRS {
        let apart = (oklab_l(theme.color(a)) - oklab_l(theme.color(b))).abs();
        assert!(apart >= 0.05, "{a} and {b} differ by {apart:.3} in OKLab L");
    }
}

/// Floor 6: a vim jump's labels, as jump_label_contrast.rs holds them.
#[test]
fn jump_labels_readable() {
    let theme = Theme::kohiki();
    let live = theme.color("editor.jump_label");
    let preview = theme.color("editor.jump_label_preview");
    let glyph = theme.color("editor.jump_label_foreground");
    let ground = theme.color("editor.background");
    let on_live = contrast(glyph, live);
    assert!(on_live >= 7., "glyph on live label {on_live:.2}");
    let on_preview = contrast(glyph, preview);
    assert!(on_preview >= 4.5, "glyph on preview {on_preview:.2}");
    for (key, color) in [("jump_label", live), ("jump_label_preview", preview)] {
        let ratio = contrast(color, ground);
        assert!(ratio >= 3., "{key} on the editor {ratio:.2}");
    }
}

/// Floor 7: colour-blind mode's blue and orange on every surface and their
/// own soft grounds, apart in lightness.
#[test]
fn colour_blind_blue_and_orange_read_everywhere() {
    let (plain, theme) = (Theme::kohiki(), Theme::swapped());
    let (blue, orange) = (theme.color("status.success"), theme.color("status.error"));
    assert_ne!(blue, plain.color("status.success"), "the table applies");
    assert_ne!(orange, plain.color("status.error"), "the table applies");
    let apart = (oklab_l(blue) - oklab_l(orange)).abs();
    assert!(apart >= 0.05, "blue and orange {apart:.3} apart in OKLab L");
    for (name, color, soft) in [
        ("blue", blue, "status.success_soft"),
        ("orange", orange, "status.error_soft"),
    ] {
        for surface in SURFACES.into_iter().chain([soft]) {
            let ratio = contrast(color, theme.color(surface));
            assert!(ratio >= 4.5, "{name} on {surface} is {ratio:.2}:1");
        }
    }
}

/// Floor 8: the terminal's colours, its own and not Hakuji's.
#[test]
fn terminal_ansi_clears_4_5_on_the_editor() {
    let theme = Theme::kohiki();
    let hakuji = EditorPalette::fastedit_light();
    assert_ne!(theme.palette.terminal.ansi, hakuji.terminal.ansi);
    let ground = theme.color("editor.background");
    for index in (1..=6).chain(9..=14) {
        let color = theme.palette.terminal.ansi[index];
        let ratio = contrast(color, ground);
        assert!(ratio >= 4.5, "ansi_{index} {color} is {ratio:.2}:1");
    }
}

/// A diff's changed words keep the rule of
/// docs/decisions/0xqbkrz0yh-default-themes.md: at most a fifth, a comment
/// keeps 65% of its contrast on the bare editor, and the ink stays readable,
/// with colour-blind mode on and off.
#[test]
fn changed_words_keep_a_comment_readable() {
    for theme in [Theme::kohiki(), Theme::swapped()] {
        let ground = theme.color("editor.background");
        let comment = theme.palette.syntax_color("comment").unwrap();
        let ink = theme.color("editor.foreground");
        for (row, word) in [
            ("editor.diff_added_row", "editor.diff_added_word"),
            ("editor.diff_removed_row", "editor.diff_removed_word"),
        ] {
            let (row, word) = (theme.color(row), theme.at(word));
            assert!(word.a() > 0 && word.a() <= 0x33, "{word}");
            let worded = over(row, word);
            let (plain, tinted) = (contrast(comment, ground), contrast(comment, worded));
            assert!(tinted >= 0.65 * plain, "comment on {word}: {tinted:.2}");
            assert!(contrast(ink, worded) >= 4.5, "ink on {word}");
        }
    }
}
