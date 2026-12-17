//! Popups stand off the editor (T2547): in every bundled theme, as it is
//! and at high contrast, the overlay fill (`surface.raised`) differs from
//! the editor's in a dark theme, and in a light one either does or has a
//! `border.control` edge that shows against both.

use fe_config::{EditorPalette, themes::bundled_themes};
use kiln_core::theme::{Appearance, Color, ThemeData, contrast_ratio, over};

/// The least contrast between the raised fill and the editor's background.
const FILL: f32 = 1.06;

/// The least contrast a light theme's edge has against the raised fill and
/// the editor's background, where the fill alone doesn't stand off.
const EDGE: f32 = 1.2;

/// Kiln's two bases, then every theme Tenmoku bundles, each over the base
/// for its appearance, as Tenmoku loads them.
fn themes() -> Vec<ThemeData> {
    let mut themes = vec![ThemeData::dark().clone(), ThemeData::light().clone()];
    themes.extend((bundled_themes().iter()).map(|theme| ThemeData::from_file(&theme.file())));
    themes
}

#[test]
fn every_bundled_theme_sets_its_popups_apart_from_the_editor() {
    let mut failures = Vec::new();
    for plain in themes() {
        for theme in [plain.clone(), plain.high_contrast()] {
            let name = format!("{} ({:?})", theme.name, theme.contrast);
            let tokens = &theme.tokens;
            let bg = tokens.surface.background;
            let raised = over(tokens.surface.raised, bg);
            let fill = contrast_ratio(raised, bg);
            if fill >= FILL {
                continue;
            }
            let edge = over(tokens.border.control, raised);
            let edges = (contrast_ratio(edge, raised), contrast_ratio(edge, bg));
            match theme.appearance {
                Appearance::Light if edges.0 >= EDGE && edges.1 >= EDGE => {}
                _ => failures.push(format!(
                    "{name}: raised {fill:.3}:1 on the editor, its edge {:.3}:1 and {:.3}:1",
                    edges.0, edges.1
                )),
            }
        }
    }
    assert!(
        failures.is_empty(),
        "assertion: popups stand off the editor\n{}",
        failures.join("\n")
    );

    // VS Code Dark Modern lifts upstream's #202020, for the chrome's
    // popups and the editor's.
    let modern = (bundled_themes().iter())
        .find(|theme| theme.id == "vscode-dark-modern")
        .expect("Dark Modern is bundled");
    let theme = ThemeData::from_file(&modern.file());
    let lifted = Color::rgb(0x262626);
    assert_eq!(
        theme.tokens.surface.raised, lifted,
        "assertion: Dark Modern's surface.raised"
    );
    let (palette, _) = EditorPalette::for_theme(&theme);
    assert_eq!(
        palette.editor.popover_background, lifted,
        "assertion: Dark Modern's popover_background"
    );
}
