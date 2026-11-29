//! A binding from a layer a host set per owner, as the Keyboard Shortcuts
//! editor sources it: `ShortcutSource::Plugin`, whatever the layer's place
//! in the stack, with the app's and the user's unchanged (T2107).

use std::path::Path;

use fe_keymap::{
    CommandInfo, Keymap, KeymapLayer, ShortcutBinding, ShortcutIssue, ShortcutRow, ShortcutSource,
    ShortcutsModel,
};
use kiln_core::Os;

/// The app's own keys.
const OWN: &str = r#"
[[bindings]]
keys = "ctrl-k s"
context = "editor"
command = "workspace.save"
"#;

/// What the plugin asked for, as `host_keys::layer` builds it: a layer
/// whose path is `KeymapLayer::host_path`.
const PLUGIN: &str = r#"
[[bindings]]
keys = "f9"
command = "acme.tool.tidy"

[[bindings]]
keys = "ctrl-k s"
context = "editor"
command = "acme.tool.save"
"#;

const USER: &str = r#"
[[bindings]]
keys = "ctrl-w"
command = "workspace.close"
"#;

fn layer(path: &Path, source: &str) -> KeymapLayer {
    let (layer, diagnostics) = KeymapLayer::parse_for(path, source, None, Os::Linux);
    assert_eq!(diagnostics, [], "{}", path.display());
    layer.unwrap()
}

fn commands() -> Vec<CommandInfo> {
    ["workspace.save", "workspace.close", "acme.tool.tidy"]
        .into_iter()
        .map(|id| CommandInfo {
            id: id.to_owned(),
            title: id.to_owned(),
            context: None,
        })
        .collect()
}

/// The app's layer, the plugin's, then the user's, as the store stacks
/// them: a host's layers go in with the defaults, under the user's file.
fn layers(user: &str) -> Vec<KeymapLayer> {
    vec![
        layer(Path::new("defaults.toml"), OWN),
        layer(&KeymapLayer::host_path("acme.tool"), PLUGIN),
        layer(Path::new("keymap.toml"), user),
    ]
}

fn row<'a>(rows: &'a [ShortcutRow], id: &str) -> &'a ShortcutRow {
    (rows.iter().find(|row| row.command == id)).unwrap_or_else(|| panic!("no row for {id}"))
}

fn only<'a>(rows: &'a [ShortcutRow], id: &str) -> &'a ShortcutBinding {
    let row = row(rows, id);
    assert_eq!(row.bindings.len(), 1, "{id} has {:?}", row.bindings);
    &row.bindings[0]
}

#[test]
fn a_plugin_layers_binding_is_sourced_to_its_plugin() {
    let layers = layers(USER);
    let model = ShortcutsModel::from_layers(&layers, &commands(), Os::Linux);
    let rows = model.rows();
    // The plugin's own command, and its binding for keys the app also
    // binds: both are the plugin's, though the second is in the same layer
    // as a binding that is not.
    assert_eq!(only(rows, "acme.tool.tidy").source, ShortcutSource::Plugin);
    assert_eq!(only(rows, "acme.tool.save").source, ShortcutSource::Plugin);
    // The layer between the app's and the user's changes neither of them.
    assert_eq!(only(rows, "workspace.save").source, ShortcutSource::Default);
    assert_eq!(only(rows, "workspace.close").source, ShortcutSource::User);

    // `ShortcutsModel::new`, which the editor builds from the live keymap,
    // sources them the same way.
    let keymap = Keymap::from_layers(&layers);
    let model = ShortcutsModel::new(&keymap, &commands(), Os::Linux);
    let rows = model.rows();
    assert_eq!(only(rows, "acme.tool.tidy").source, ShortcutSource::Plugin);
    assert_eq!(only(rows, "workspace.save").source, ShortcutSource::Default);
    assert_eq!(only(rows, "workspace.close").source, ShortcutSource::User);
}

#[test]
fn a_plugin_source_is_searched_for_by_name() {
    let model = ShortcutsModel::from_layers(&layers(USER), &commands(), Os::Linux);
    let found = |query: &str| -> Vec<String> {
        (model.search(query, false).iter())
            .map(|row| row.command.clone())
            .collect()
    };
    assert_eq!(
        found("@source:plugin"),
        ["acme.tool.save", "acme.tool.tidy"]
    );
    assert_eq!(found("@source:default"), ["workspace.save"]);
    assert_eq!(found("@source:user"), ["workspace.close"]);
    // Case, and with words beside it.
    assert_eq!(found("@source:Plugin tidy"), ["acme.tool.tidy"]);
}

#[test]
fn an_unbind_in_the_users_file_hides_a_plugins_binding_and_keeps_its_source() {
    let user = r#"
[[bindings]]
keys = "f9"
command = ""
"#;
    let model = ShortcutsModel::from_layers(&layers(user), &commands(), Os::Linux);
    let tidy = only(model.rows(), "acme.tool.tidy");
    // Still listed, so the user can see what they unbound, still the
    // plugin's, and marked as never running.
    assert_eq!(tidy.source, ShortcutSource::Plugin);
    assert_eq!(tidy.issues, [ShortcutIssue::Hidden { by: None }]);
}
