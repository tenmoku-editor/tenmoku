//! A window's location keys what's kept for it by its text form, and names
//! the window: a remote one's keys hash its URI and its title is `app —
//! neon`; a local one's keys and title are as they were before there were
//! locations.

use std::path::Path;

use fe_buffer::BackupStore;
use fe_host::ProjectLocation;
use kiln::core::{
    layout::{LayoutStore, LocationKey, layout_key},
    trust::{Trust, TrustStore},
};

use crate::{title_bar, trust::location_key};

const APP: &str = "/home/me/src/app";
const NEON_APP: &str = "ssh://neon/home/me/src/app";
/// FNV-1a 64 of [`NEON_APP`]'s bytes.
const NEON_APP_KEY: &str = "40b89a39e2dcab5f";

fn neon_app() -> ProjectLocation {
    ProjectLocation::parse(NEON_APP).unwrap()
}

fn local_app() -> ProjectLocation {
    ProjectLocation::Local(APP.into())
}

#[test]
fn a_remote_windows_title_is_its_folder_and_host() {
    assert_eq!(title_bar::location_name(Some(&neon_app())), "app — neon");
    let other = ProjectLocation::parse("ssh://me@box:2222/srv/app").unwrap();
    assert_eq!(title_bar::location_name(Some(&other)), "app — me@box:2222");
}

#[test]
fn a_local_windows_title_is_unchanged() {
    assert_eq!(title_bar::location_name(Some(&local_app())), "app");
    assert_eq!(title_bar::name(Some(Path::new(APP))), "app");
    assert_eq!(title_bar::location_name(None), "Tenmoku");
    assert_eq!(title_bar::name(None), "Tenmoku");
}

#[test]
fn a_remote_locations_keys_hash_its_uri() {
    let key = location_key(&neon_app());
    assert_eq!(key, LocationKey::Remote(NEON_APP.into()));
    assert_eq!(key.digest(), NEON_APP_KEY);
    let layouts = LayoutStore::at("/state/layouts", &key);
    assert_eq!(
        layouts.file(),
        Path::new("/state/layouts").join(format!("{NEON_APP_KEY}.json"))
    );
    assert_eq!(BackupStore::key(&neon_app()), NEON_APP_KEY);
}

#[test]
fn a_local_locations_keys_are_its_paths() {
    let key = location_key(&local_app());
    assert_eq!(key, LocationKey::Local(APP.into()));
    assert_eq!(key.digest(), layout_key(Path::new(APP)));
    assert_eq!(BackupStore::key(&local_app()), layout_key(Path::new(APP)));
}

#[test]
fn a_remote_locations_trust_is_kept_under_its_uri() {
    let mut store = TrustStore::in_memory();
    store.decide_location(&location_key(&neon_app()), true);
    let uri = LocationKey::Remote(NEON_APP.into());
    assert_eq!(store.decided_location(&uri), Some(true));
    assert_eq!(store.decided(Path::new(NEON_APP)), None);
    assert_eq!(
        store.trust_of_location(&location_key(&local_app())),
        Trust::Undecided
    );
}
