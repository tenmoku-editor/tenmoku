//! The `cursive` font style word in a theme's `[syntax_style]`.

use std::path::Path;

use fe_config::{EditorPalette, FontStyle, theme::EXTENSIONS};
use kiln_core::theme::{ThemeData, ThemeFile};

fn palette(source: &str) -> (EditorPalette, Vec<String>) {
    let (file, diagnostics) = ThemeFile::parse(Path::new("theme.toml"), source, EXTENSIONS);
    assert_eq!(diagnostics, []);
    let theme = ThemeData::from_file(&file.unwrap_or_default());
    EditorPalette::for_theme(&theme)
}

const BOLD_CURSIVE: FontStyle = FontStyle {
    italic: false,
    cursive: true,
    bold: true,
    strikethrough: false,
};

#[test]
fn cursive_parses_and_combines() {
    assert_eq!("cursive".parse::<FontStyle>(), Ok(FontStyle::CURSIVE));
    assert_eq!("bold cursive".parse::<FontStyle>(), Ok(BOLD_CURSIVE));
}

#[test]
fn union_keeps_cursive() {
    assert_eq!(FontStyle::CURSIVE.union(FontStyle::BOLD), BOLD_CURSIVE);
    assert_eq!(FontStyle::BOLD.union(FontStyle::CURSIVE), BOLD_CURSIVE);
}

#[test]
fn a_theme_styles_a_capture_cursive() {
    let (palette, warnings) = palette("[syntax_style]\nkeyword = \"cursive\"\n");
    assert_eq!(warnings, [] as [String; 0]);
    assert!(
        palette
            .styles
            .contains(&("keyword".into(), FontStyle::CURSIVE))
    );
    assert_eq!(palette.style_for("keyword"), Some(FontStyle::CURSIVE));
}

#[test]
fn an_unknown_word_names_cursive() {
    let error = "squiggly".parse::<FontStyle>().unwrap_err();
    assert!(error.contains("cursive"), "{error}");
}
