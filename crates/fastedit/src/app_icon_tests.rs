use std::path::{Path, PathBuf};

use crate::app_icon::should_set_icon;

// Move to New Window's destination test (T1930 F4) rides this base-declared
// module, so a test-only overlay at base discovers and compiles it.
#[path = "move_to_window_tests.rs"]
mod move_to_window_tests;

/// A scratch `<root>/<app>/Contents/{MacOS,Resources}` tree; returns the exe path.
fn layout(name: &str, app: &str, plist: Option<&str>, icns: bool) -> PathBuf {
    let root = std::env::temp_dir().join(format!("tenmoku-app-icon-{name}-{}", std::process::id()));
    let contents = root.join(app).join("Contents");
    std::fs::create_dir_all(contents.join("MacOS")).unwrap();
    std::fs::create_dir_all(contents.join("Resources")).unwrap();
    if let Some(plist) = plist {
        std::fs::write(contents.join("Info.plist"), plist).unwrap();
    }
    if icns {
        std::fs::write(contents.join("Resources/Tenmoku.icns"), b"icns").unwrap();
    }
    contents.join("MacOS/tenmoku")
}

const PLIST: &str =
    "<plist><dict><key>CFBundleIconFile</key><string>Tenmoku</string></dict></plist>";

#[test]
fn a_complete_bundle_keeps_its_icns() {
    let exe = layout("full", "Tenmoku.app", Some(PLIST), true);
    assert!(!should_set_icon(&exe));
}

#[test]
fn a_bundle_without_an_icon_resource_gets_the_icon() {
    let no_icns = layout("noicns", "Tenmoku.app", Some(PLIST), false);
    assert!(should_set_icon(&no_icns));
    let no_key = layout("nokey", "Tenmoku.app", Some("<plist/>"), true);
    assert!(should_set_icon(&no_key));
    let no_plist = layout("noplist", "Tenmoku.app", None, true);
    assert!(should_set_icon(&no_plist));
}

#[test]
fn the_configured_icon_must_exist() {
    let commented =
        "<plist><dict><!-- <key>CFBundleIconFile</key><string>Tenmoku</string> --></dict></plist>";
    let exe = layout("commented", "Tenmoku.app", Some(commented), true);
    assert!(should_set_icon(&exe));
    let missing =
        "<plist><dict><key>CFBundleIconFile</key><string>MissingIcon</string></dict></plist>";
    let exe = layout("missing", "Tenmoku.app", Some(missing), true);
    assert!(should_set_icon(&exe));
    let with_ext =
        "<plist><dict><key>CFBundleIconFile</key>\n<string>Tenmoku.icns</string></dict></plist>";
    let exe = layout("ext", "Tenmoku.app", Some(with_ext), true);
    assert!(!should_set_icon(&exe));
}

#[test]
fn an_unrelated_app_directory_gets_the_icon() {
    assert!(should_set_icon(Path::new(
        "/code/project.app/target/debug/tenmoku"
    )));
    let not_app = layout("notapp", "Tenmoku", Some(PLIST), true);
    assert!(should_set_icon(&not_app));
    assert!(should_set_icon(Path::new("/usr/local/bin/tenmoku")));
}

#[test]
fn a_nested_icon_key_is_not_the_bundle_icon() {
    let nested = "<plist><dict>\
        <key>Metadata</key>\
        <dict><key>CFBundleIconFile</key><string>Tenmoku</string></dict>\
        <key>CFBundleIconFile</key><string>MissingIcon</string>\
        </dict></plist>";
    let exe = layout("nested", "Tenmoku.app", Some(nested), true);
    assert!(should_set_icon(&exe));
}

#[test]
fn whitespace_in_the_icon_name_is_part_of_it() {
    let spaced =
        "<plist><dict><key>CFBundleIconFile</key><string> Tenmoku </string></dict></plist>";
    let exe = layout("spaced", "Tenmoku.app", Some(spaced), true);
    assert!(should_set_icon(&exe));
    let icns = exe.parent().unwrap().join("../Resources/ Tenmoku .icns");
    std::fs::write(icns, b"icns").unwrap();
    assert!(!should_set_icon(&exe));
}

#[test]
fn xml_entities_in_the_icon_name_are_decoded() {
    // With the header a real bundle's plist has.
    let escaped = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
        <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
        \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
        <plist version=\"1.0\"><dict>\
        <key>CFBundleIconFile</key><string>Ten&amp;moku</string></dict></plist>";
    let exe = layout("entity", "Tenmoku.app", Some(escaped), false);
    let icns = exe.parent().unwrap().join("../Resources/Ten&moku.icns");
    std::fs::write(icns, b"icns").unwrap();
    assert!(!should_set_icon(&exe));
}
