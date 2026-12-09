//! The faint ground behind embedded code (T476): every bundled theme sets
//! `editor.embedded_background` to its foreground, at about 5% on a light
//! ground and 10% on a dark one, so a Markdown fence's code or a template's
//! islands stand out from the text around them while the text on them reads at AA, and leaves room for 7:1 text at the
//! system's Increase Contrast, as the caret's line does.

use std::path::Path;

use fe_config::{EditorColors, EditorPalette, theme::EXTENSIONS};
use kiln_core::theme::{
    Appearance, Color, Contrast, HIGH_CONTRAST_TEXT, ThemeData, ThemeFile, contrast_ratio,
    least_contrast, over,
};

const KEY: &str = "embedded_background";

/// WCAG's AA for text.
const TEXT: f32 = 4.5;

/// A light theme's alphas, very faint: 4% to 6% of 255.
const FAINT: std::ops::RangeInclusive<u8> = 0x0a..=0x10;

/// A dark theme's, where a light veil reads weaker: 9% to 13% of 255.
const DARK: std::ops::RangeInclusive<u8> = 0x18..=0x20;

fn bundled() -> Vec<(String, String)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("themes");
    let mut themes: Vec<_> = (std::fs::read_dir(&dir).unwrap())
        .map(|entry| entry.unwrap().path())
        .map(|path| {
            let id = path.file_stem().unwrap().to_string_lossy().into_owned();
            (id, std::fs::read_to_string(&path).unwrap())
        })
        .collect();
    themes.sort();
    themes
}

#[test]
fn every_bundled_theme_sets_a_faint_embedded_background() {
    let at = |key: &str| EditorColors::KEYS.iter().position(|k| *k == key);
    // Before the minimap's, which come last.
    assert!(at(KEY).unwrap() < at("minimap_background").unwrap());
    let themes = bundled();
    assert_eq!(themes.len(), 14);
    let mut darks = 0;
    for (id, source) in themes {
        let (file, diagnostics) = ThemeFile::parse(Path::new("t.toml"), &source, EXTENSIONS);
        assert_eq!(diagnostics, [], "{id}");
        let file = file.unwrap();
        assert!(
            file.extensions["editor"].contains_key(KEY),
            "{id} sets {KEY}"
        );
        let theme = ThemeData::from_file(&file);
        let dark = theme.appearance == Appearance::Dark;
        darks += usize::from(dark);
        let band = if dark { DARK } else { FAINT };
        let high = theme.high_contrast();
        assert_eq!(high.contrast, Contrast::High);
        let mut normal = Color::rgb(0);
        for (contrast, theme) in [("normal", theme), ("high", high)] {
            let (palette, warnings) = EditorPalette::for_theme(&theme);
            assert_eq!(warnings, [] as [String; 0], "{id}");
            let editor = &palette.editor;
            let shade = editor.embedded_background;
            // The foreground, faint.
            assert_eq!(
                shade.with_alpha(0xff),
                editor.foreground.with_alpha(0xff),
                "{id}"
            );
            // The theme's own strength; Increase Contrast may only lower it.
            if contrast == "normal" {
                assert!(band.contains(&shade.a()), "{id}: alpha {:#x}", shade.a());
            }
            // Fainter than a selection, so an island never looks selected.
            if dark {
                let selected = editor.selection.a();
                assert!(
                    shade.a() < selected,
                    "{id} {contrast}: alpha {:#x}, selection {selected:#x}",
                    shade.a()
                );
            }
            let background = over(editor.background, Color::rgb(0));
            let ground = over(shade, background);
            assert_ne!(ground, background, "{id}: it shows");
            // The text on it reads at WCAG's AA, as on the background.
            let on = |ground: Color| contrast_ratio(over(editor.foreground, ground), ground);
            assert!(on(background) >= TEXT, "{id}");
            assert!(on(ground) >= TEXT, "{id} {contrast}: {:.2}", on(ground));
            // At Increase Contrast it leaves room for 7:1 text, as the
            // caret's line does, at no more alpha than it had.
            if contrast == "high" {
                let room = |color| least_contrast(color, &[ground]);
                let best = room(Color::rgb(0xffffff)).max(room(Color::rgb(0)));
                assert!(best >= HIGH_CONTRAST_TEXT, "{id}: {best:.2}");
                assert!(shade.a() <= normal.a(), "{id}");
            }
            normal = shade;
        }
    }
    assert_eq!(darks, 9);
}
