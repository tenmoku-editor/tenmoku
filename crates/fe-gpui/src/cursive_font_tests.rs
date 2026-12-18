//! The cursive font: `editor.cursive_font_family` and
//! `editor.cursive_font_features` in the editor's theme.
//!
//! On macOS the families are CoreText's, with the bundled ones registered,
//! so a family is installed only if it's really there. Elsewhere GPUI's
//! `NoopTextSystem` can't tell, and only what doesn't depend on it is
//! checked.

use fe_buffer::Buffer;
use fe_editor::EditorModel;
use gpui::TestAppContext;

use crate::core_text::with_app;
use crate::*;

/// A family that's always installed: the bundled title serif.
const INSTALLED: &str = fe_fonts::TITLE;

fn settings(family: Option<&str>, features: &[&str], ligatures: bool) -> EditorSettings {
    EditorSettings {
        cursive_font_family: family.map(str::to_owned),
        cursive_font_features: features.iter().map(|tag| (*tag).to_owned()).collect(),
        font_ligatures: ligatures,
        ..EditorSettings::default()
    }
}

fn cursive_font(settings: &EditorSettings, cx: &mut TestAppContext) -> Option<gpui::Font> {
    cx.update(|cx| EditorTheme::from_settings(settings, cx).cursive_font)
}

#[test]
fn an_uninstalled_family_has_no_cursive_font() {
    with_app("an_uninstalled_family", |cx| {
        assert_eq!(cursive_font(&EditorSettings::default(), cx), None);
        #[cfg(target_os = "macos")]
        {
            let missing = settings(Some("No Such Family T2571"), &[], false);
            assert_eq!(cursive_font(&missing, cx), None);
            let installed = cursive_font(&settings(Some(INSTALLED), &[], false), cx);
            let installed = installed.expect("the bundled family is installed");
            assert_eq!(installed.family, INSTALLED);
            // Its italic, where script families keep their cursive glyphs.
            assert_eq!(installed.style, gpui::FontStyle::Italic);
        }
    });
}

#[test]
fn cursive_features_reach_the_font() {
    with_app("cursive_features_reach_the_font", |cx| {
        #[cfg(target_os = "macos")]
        {
            let features = |ligatures: bool, cx: &mut TestAppContext| {
                let settings = settings(Some(INSTALLED), &["ss01"], ligatures);
                let font = cursive_font(&settings, cx).expect("installed");
                font.features
            };
            let off = features(false, cx);
            assert!(off.tag_value_list().contains(&("ss01".into(), 1)));
            // `calt` follows `font_ligatures`, as the editor font's does.
            assert_eq!(off.is_calt_enabled(), Some(false));
            let on = features(true, cx);
            assert!(on.tag_value_list().contains(&("ss01".into(), 1)));
            assert_ne!(on.is_calt_enabled(), Some(false));
            // The features are the cursive font's alone.
            let theme = cx.update(|cx| {
                EditorTheme::from_settings(&settings(Some(INSTALLED), &["ss01"], true), cx)
            });
            assert!(
                !theme
                    .font()
                    .features
                    .tag_value_list()
                    .iter()
                    .any(|(tag, _)| tag == "ss01")
            );
        }
        // Unset, there's no font to take them.
        let unset = settings(None, &["ss01"], false);
        assert_eq!(cursive_font(&unset, cx), None);
    });
}

#[test]
fn changing_the_setting_changes_an_open_editor() {
    with_app("changing_the_cursive_setting", |cx| {
        cx.update(init);
        let theme = cx.update(|cx| EditorTheme::default_dark(cx));
        let (view, cx) = cx.add_window_view(|_, cx| {
            let model = EditorModel::new(Buffer::new("let x = 1;"), Some("main.rs".into()));
            EditorView::new(model, theme, cx)
        });
        cx.run_until_parked();
        let cursive = |cx: &mut gpui::VisualTestContext| {
            view.read_with(cx, |view, _| view.theme().cursive_font.clone())
        };
        assert_eq!(cursive(cx), None);
        let set = settings(Some(INSTALLED), &["ss02"], false);
        view.update(cx, |view, cx| view.apply_settings(&set, cx));
        #[cfg(target_os = "macos")]
        {
            let font = cursive(cx).expect("set");
            assert_eq!(font.family, INSTALLED);
            assert!(font.features.tag_value_list().contains(&("ss02".into(), 1)));
            // A recolour keeps it.
            view.update(cx, |view, cx| {
                view.set_colors(EditorPalette::fastedit_light(), cx)
            });
            assert_eq!(cursive(cx), Some(font));
        }
        view.update(cx, |view, cx| {
            view.apply_settings(&EditorSettings::default(), cx)
        });
        assert_eq!(cursive(cx), None);
    });
}
