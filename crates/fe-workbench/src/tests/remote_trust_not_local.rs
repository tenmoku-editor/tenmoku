//! A remote window takes nothing from this machine's trust file (T2302,
//! security review 2 R1): its path text names a folder on the host, not
//! one here, so a local decision about the same text or an ancestor of it
//! must not trust it. Only a decision on its host does (T2073).

use fe_config::recent::ProjectLocation;
use fe_gpui::{EditorSettings, EditorTheme};
use gpui::{Entity, TestAppContext};

use super::draw;
use crate::{Launch, Workbench};

/// A window on a temporary folder whose local trust is decided as trusted,
/// opened as an ssh location if `remote`, else a local one.
fn opened(cx: &mut TestAppContext, remote: bool) -> (Entity<Workbench>, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    let location = match remote {
        true => ProjectLocation::parse(&format!("ssh://neon{}", root.display())).unwrap(),
        false => ProjectLocation::Local(root.clone()),
    };
    cx.update(|cx| {
        fe_gpui::init(cx);
        crate::init(cx);
        crate::trust::decide(&root, true, cx);
    });
    // A folder launch with no file, so a trusted window starts no server.
    let launch = Launch {
        root: Some(root),
        file: None,
    };
    let (workbench, cx) = cx.add_window_view(move |window, cx| {
        let theme = EditorTheme::default_dark(cx);
        let settings = EditorSettings::default();
        let hosts = crate::local_hosts();
        Workbench::with_location(launch, Some(location), hosts, theme, settings, window, cx)
    });
    cx.run_until_parked();
    draw(cx);
    (workbench, dir)
}

#[gpui::test]
fn a_remote_window_is_not_trusted_by_a_local_folders_decision(cx: &mut TestAppContext) {
    let (workbench, _dir) = opened(cx, true);
    assert!(!workbench.read_with(cx, |w, _| w.root_trusted()));
}

#[gpui::test]
fn trust_this_folder_in_a_remote_window_decides_on_its_host(cx: &mut TestAppContext) {
    let (workbench, _dir) = opened(cx, true);
    let root = workbench.read_with(cx, |w, _| w.root().unwrap().to_owned());
    workbench.update(cx, |w, cx| w.set_root_trust(true, cx));
    cx.run_until_parked();
    assert!(workbench.read_with(cx, |w, _| w.root_trusted()));
    let uri = kiln::core::layout::LocationKey::Remote(format!("ssh://neon{}", root.display()));
    cx.update(|cx| {
        assert_eq!(
            kiln_shell::trust::decided_location_itself(&uri, cx),
            Some(true)
        );
    });
}

#[gpui::test]
fn a_local_window_on_the_same_folder_is_trusted(cx: &mut TestAppContext) {
    let (workbench, _dir) = opened(cx, false);
    assert!(workbench.read_with(cx, |w, _| w.root_trusted()));
}
