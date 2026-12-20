//! Yohen and Hakuji draw rainbow variables as quieter tints and keywords
//! bold (TEN-5), so with `editor.rainbow_variables` on the keywords still
//! stand out. Other bundled themes keep their keywords regular.

use fe_config::{Color, EditorPalette, themes::find};
use kiln_core::theme::ThemeData;

fn palette(id: &str) -> EditorPalette {
    let theme = find(id).unwrap_or_else(|| panic!("no bundled theme {id}"));
    let (palette, warnings) = EditorPalette::for_theme(&ThemeData::from_file(&theme.file()));
    assert_eq!(warnings, [] as [String; 0], "{id}");
    palette
}

const KEYWORDS: [&str; 4] = [
    "keyword",
    "keyword.return",
    "keyword.function",
    "keyword.control",
];

#[test]
fn the_five_tints_are_pinned() {
    for (id, hexes) in [
        ("yohen", [0xe6a189, 0xc6b470, 0x8ac596, 0x6bc3d8, 0xe19dbc]),
        ("hakuji", [0x79371e, 0x5e4b00, 0x195c2e, 0x00596f, 0x743355]),
    ] {
        let palette = palette(id);
        for (n, rgb) in (1..).zip(hexes) {
            let name = format!("variable.rainbow.{n}");
            assert_eq!(
                palette.syntax_color(&name),
                Some(Color::rgb(rgb)),
                "{id}: {name}"
            );
        }
    }
}

#[test]
fn keywords_are_bold_in_yohen_and_hakuji_only() {
    for (id, bold) in [("yohen", true), ("hakuji", true), ("tenmoku-dark", false)] {
        let palette = palette(id);
        for capture in KEYWORDS {
            let style = palette.style_for(capture).unwrap_or_default();
            assert_eq!(style.bold, bold, "{id}: {capture} bold");
        }
    }
}
