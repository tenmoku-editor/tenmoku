//! `[emmet]`: on, Tab and completions on, in the markup and stylesheet
//! languages by default; `languages` overrides the list; an unknown key is
//! warned of.

use fe_config::{
    Settings, SettingsStore, USER_SETTINGS_TEMPLATE,
    settings::{EMMET_DEFAULT_LANGUAGES, EmmetSettings},
    settings_schema,
};

fn load(contents: &str) -> SettingsStore {
    let dir = tempfile::tempdir().unwrap();
    let user = dir.path().join("settings.toml");
    std::fs::write(&user, contents).unwrap();
    SettingsStore::load(Some(user), None)
}

#[test]
fn defaults() {
    let defaults = Settings::default().emmet;
    assert_eq!(
        defaults,
        EmmetSettings {
            enabled: true,
            tab: true,
            completions: true,
            languages: [
                "html",
                "javascript",
                "tsx",
                "vue",
                "svelte",
                "astro",
                "erb",
                "ejs",
                "blade",
                "php",
                "twig",
                "handlebars",
                "css",
                "scss",
                "less",
            ]
            .map(str::to_owned)
            .to_vec(),
        }
    );
    assert_eq!(defaults.languages, EMMET_DEFAULT_LANGUAGES);

    // The template's commented values are the defaults.
    let store = load(USER_SETTINGS_TEMPLATE);
    assert_eq!(store.diagnostics(), []);
    assert_eq!(store.settings().emmet, defaults);
    for line in [
        "[emmet]\n",
        "# enabled = true\n",
        "# tab = true\n",
        "# completions = true\n",
    ] {
        assert!(USER_SETTINGS_TEMPLATE.contains(line), "{line:?}");
    }
    let (_, emmet_table) = USER_SETTINGS_TEMPLATE.split_once("[emmet]\n").unwrap();
    let uncommented: String = emmet_table
        .lines()
        .find_map(|line| line.strip_prefix("# languages = "))
        .map(|value| format!("[emmet]\nlanguages = {value}\n"))
        .expect("the template lists emmet.languages");
    assert_eq!(load(&uncommented).settings().emmet, defaults);

    let schema = settings_schema();
    let emmet = &schema["$defs"]["EmmetSettings"]["properties"];
    for key in ["enabled", "tab", "completions"] {
        assert_eq!(emmet[key]["type"], "boolean", "{key}");
        assert_eq!(emmet[key]["default"], true, "{key}");
    }
    assert_eq!(emmet["languages"]["type"], "array");
    assert!(schema["properties"]["emmet"].is_object());
}

#[test]
fn a_user_file_sets_each_key() {
    let store = load(
        "[emmet]\nenabled = false\ntab = false\ncompletions = false\n\
         languages = [\"html\", \"liquid\"]\n",
    );
    assert_eq!(store.diagnostics(), []);
    assert_eq!(
        store.settings().emmet,
        EmmetSettings {
            enabled: false,
            tab: false,
            completions: false,
            languages: vec!["html".to_owned(), "liquid".to_owned()],
        }
    );
}

#[test]
fn languages_overrides_the_list() {
    // The list replaces the default, not adds to it.
    let store = load("[emmet]\nlanguages = [\"css\"]\n");
    assert_eq!(store.diagnostics(), []);
    let emmet = &store.settings().emmet;
    assert_eq!(emmet.languages, ["css"]);
    assert!(emmet.enabled && emmet.tab && emmet.completions);
}

#[test]
fn an_unknown_key_is_warned_of() {
    let store = load("[emmet]\nenabeld = false\n");
    let diagnostics = store.diagnostics();
    assert_eq!(diagnostics.len(), 1, "{diagnostics:#?}");
    assert!(!diagnostics[0].is_error(), "{:?}", diagnostics[0]);
    assert_eq!(
        diagnostics[0].key.as_deref(),
        Some("emmet.enabeld"),
        "{diagnostics:#?}"
    );
    assert!(store.settings().emmet.enabled);
}
