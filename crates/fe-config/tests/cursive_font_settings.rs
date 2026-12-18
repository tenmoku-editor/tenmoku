//! The `editor.cursive_font_family` and `editor.cursive_font_features`
//! settings.

use fe_config::{EditorSettings, Settings, USER_SETTINGS_TEMPLATE};

#[test]
fn cursive_font_is_unset_by_default() {
    let editor = EditorSettings::default();
    assert_eq!(editor.cursive_font_family, None);
    assert!(editor.cursive_font_features.is_empty());
}

#[test]
fn cursive_font_settings_parse() {
    let settings: Settings = toml::from_str(
        "[editor]\ncursive_font_family = \"Victor Mono\"\ncursive_font_features = [\"ss01\"]\n",
    )
    .unwrap();
    assert_eq!(
        settings.editor.cursive_font_family.as_deref(),
        Some("Victor Mono")
    );
    assert_eq!(settings.editor.cursive_font_features, ["ss01"]);
}

#[test]
fn the_template_documents_them() {
    assert!(USER_SETTINGS_TEMPLATE.contains("# cursive_font_family = \"Victor Mono\""));
    assert!(USER_SETTINGS_TEMPLATE.contains("# cursive_font_features = []"));
}
