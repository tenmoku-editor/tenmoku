//! The application icon. Run unbundled (`cargo run`, an installed binary),
//! macOS shows the launching terminal's icon in the Dock and Cmd-Tab; setting
//! it at startup replaces that. Source: `assets/icon/fastedit.svg`.

use kiln_l10n::verbatim;

/// The 1024px render of `assets/icon/fastedit.svg`.
#[cfg(target_os = "macos")]
const ICON_PNG: &[u8] = include_bytes!("../assets/icon/fastedit-1024.png");

/// Whether the Dock icon needs setting for the executable at `exe`. Inside a
/// real `.app` bundle (`X.app/Contents/MacOS/exe`, an `Info.plist` naming
/// `CFBundleIconFile` whose named `.icns` exists in `Resources`) the Dock already shows
/// the bundle's icon, and `setApplicationIconImage` there only makes AppKit
/// render a 32 MB CG Image bitmap (T1907). Anything else, an unrelated `.app`
/// ancestor included, gets the icon set.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn should_set_icon(exe: &std::path::Path) -> bool {
    let contents = exe
        .parent()
        .filter(|macos| macos.file_name().is_some_and(|n| n == "MacOS"))
        .and_then(|macos| macos.parent())
        .filter(|c| c.file_name().is_some_and(|n| n == "Contents"));
    let Some(contents) = contents else {
        return true;
    };
    let is_app = contents
        .parent()
        .and_then(|app| app.extension())
        .is_some_and(|ext| ext == "app");
    let resources = contents.join(verbatim!("Resources"));
    let bundle_icon = std::fs::read_to_string(contents.join(verbatim!("Info.plist")))
        .ok()
        .and_then(|plist| icon_file_name(&plist))
        .is_some_and(|name| icon_resource_exists(&resources, &name));
    !(is_app && bundle_icon)
}

/// The root dictionary's `CFBundleIconFile` string in an XML `Info.plist`,
/// decoded and otherwise as written.
fn icon_file_name(plist: &str) -> Option<String> {
    let options = roxmltree::ParsingOptions {
        // Every plist macOS writes has a DOCTYPE.
        allow_dtd: true,
        ..Default::default()
    };
    let document = roxmltree::Document::parse_with_options(plist, options).ok()?;
    let dict = document
        .root_element()
        .first_element_child()
        .filter(|node| node.has_tag_name("dict"))?;
    // A dictionary is its keys and values in turn.
    let mut entries = dict.children().filter(|node| node.is_element());
    while let (Some(key), Some(value)) = (entries.next(), entries.next()) {
        if key.has_tag_name("key") && key.text() == Some(verbatim!("CFBundleIconFile")) {
            if !value.has_tag_name("string") {
                return None;
            }
            // A comment splits the text into several nodes.
            let name: String = value
                .children()
                .filter(|node| node.is_text())
                .filter_map(|node| node.text())
                .collect();
            return (!name.is_empty()).then_some(name);
        }
    }
    None
}

/// Whether the icon `name` (with or without `.icns`) is a file in `resources`.
fn icon_resource_exists(resources: &std::path::Path, name: &str) -> bool {
    if name.contains(['/', '\\']) || name == ".." {
        return false;
    }
    let file = if name.ends_with(".icns") {
        name.to_owned()
    } else {
        format!("{name}{}", verbatim!(".icns"))
    };
    resources.join(file).is_file()
}

/// Sets the Dock icon of an unbundled run. Call on the main thread once the
/// app is running.
#[cfg(target_os = "macos")]
pub(crate) fn set() {
    if std::env::current_exe().is_ok_and(|exe| !should_set_icon(&exe)) {
        return;
    }
    use objc2::{ClassType, rc::Retained};
    use objc2_app_kit::{NSApplication, NSImage};
    use objc2_foundation::{MainThreadMarker, NSData};

    let Some(mtm) = MainThreadMarker::new() else {
        log::warn!("app icon: not on the main thread");
        return;
    };
    let data = NSData::with_bytes(ICON_PNG);
    let image: Option<Retained<NSImage>> = NSImage::initWithData(NSImage::alloc(), &data);
    let Some(image) = image else {
        log::warn!("app icon: the PNG did not decode");
        return;
    };
    // SAFETY: on the main thread, with a valid image.
    unsafe { NSApplication::sharedApplication(mtm).setApplicationIconImage(Some(&image)) };
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn set() {}
