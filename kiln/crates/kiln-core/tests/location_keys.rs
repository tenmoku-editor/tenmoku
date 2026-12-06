// SPDX-License-Identifier: Apache-2.0

//! What's kept per project is keyed by its location's text form
//! ([`LocationKey`]): a local root's key is the bytes it was before there
//! were locations, so the layout and trust files written then load as they
//! did, and a remote root's is its URI.

use std::path::{Path, PathBuf};

use kiln_core::{
    layout::{LayoutStore, LocationKey, layout_key},
    trust::{Trust, TrustStore},
};

const APP: &str = "/home/me/src/app";
/// FNV-1a 64 of [`APP`]'s bytes, as the key was before locations.
const APP_KEY: &str = "5d9c272582871c99";
const NEON_APP: &str = "ssh://neon/home/me/src/app";
/// FNV-1a 64 of [`NEON_APP`]'s bytes.
const NEON_APP_KEY: &str = "40b89a39e2dcab5f";

fn local(path: &str) -> LocationKey {
    LocationKey::Local(PathBuf::from(path))
}

fn neon(path: &str) -> LocationKey {
    LocationKey::Remote(format!("ssh://neon{path}"))
}

#[test]
fn a_local_root_keeps_the_key_bytes_it_had() {
    assert_eq!(local(APP).as_bytes(), APP.as_bytes());
    assert_eq!(local(APP).digest(), APP_KEY);
    assert_eq!(layout_key(Path::new(APP)), APP_KEY);
    assert_eq!(
        LayoutStore::at("/state/layouts", &local(APP)),
        LayoutStore::new("/state/layouts", Path::new(APP))
    );
}

#[test]
fn a_remote_root_is_keyed_by_the_hash_of_its_uri() {
    let key = neon("/home/me/src/app");
    assert_eq!(key.as_bytes(), NEON_APP.as_bytes());
    assert_eq!(key.digest(), NEON_APP_KEY);
    let store = LayoutStore::at("/state/layouts", &key);
    assert_eq!(
        store.file(),
        Path::new("/state/layouts").join(format!("{NEON_APP_KEY}.json"))
    );
    assert_eq!(store.root(), Path::new(NEON_APP));
}

#[test]
fn a_layout_file_written_before_locations_loads_for_its_local_root() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(format!("{APP_KEY}.json"));
    let text =
        format!(r#"{{"version": 1, "root": "{APP}", "windows": [{{"id": 7, "saved": 1}}]}}"#);
    std::fs::write(&file, text).unwrap();
    let store = LayoutStore::at(dir.path(), &local(APP));
    assert_eq!(store.file(), file);
    let ids: Vec<_> = (store.entries().iter())
        .filter_map(kiln_core::layout::entry_id)
        .collect();
    assert_eq!(ids, [7]);
}

#[test]
fn a_remote_layout_file_records_its_uri_as_its_root() {
    let dir = tempfile::tempdir().unwrap();
    let store = LayoutStore::at(dir.path(), &neon("/home/me/src/app"));
    let claim = store.claim_new().unwrap();
    store.write(&claim, serde_json::json!({})).unwrap();
    let text: serde_json::Value =
        serde_json::from_slice(&std::fs::read(store.file()).unwrap()).unwrap();
    assert_eq!(text["root"], NEON_APP);
}

#[test]
fn a_trust_file_written_before_locations_loads_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("trust.toml");
    std::fs::write(&file, format!("[folders]\n\"{APP}\" = true\n")).unwrap();
    let store = TrustStore::load(&file);
    assert_eq!(store.trust_of_location(&local(APP)), Trust::Trusted);
    assert_eq!(
        store.trust_of_location(&local("/home/me/src/app/sub")),
        Trust::Trusted
    );
    assert_eq!(store.decided_location(&local(APP)), Some(true));
    assert_eq!(
        store.trust_of_location(&local("/home/me")),
        Trust::Undecided
    );
}

#[test]
fn a_local_decision_is_written_as_its_path() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("trust.toml");
    let mut store = TrustStore::load(&file);
    store.set_location(&local(APP), false).unwrap();
    let mut by_path = TrustStore::in_memory();
    by_path.decide(Path::new(APP), false);
    assert_eq!(TrustStore::load(&file).decided(Path::new(APP)), Some(false));
    assert_eq!(by_path.decided_location(&local(APP)), Some(false));
}

#[test]
fn a_remote_decision_is_kept_under_its_uri() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("trust.toml");
    let mut store = TrustStore::load(&file);
    store.set_location(&neon("/home/me/src/app"), true).unwrap();
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains(&format!("\"{NEON_APP}\" = true")), "{text}");
    let loaded = TrustStore::load(&file);
    assert_eq!(
        loaded.trust_of_location(&neon("/home/me/src/app")),
        Trust::Trusted
    );
    assert_eq!(loaded.trust_of_location(&local(APP)), Trust::Undecided);
}

#[test]
fn a_remote_folder_never_inherits_a_local_decision() {
    let mut store = TrustStore::in_memory();
    store.decide_location(&local("/"), true);
    store.decide_location(&local(APP), true);
    assert_eq!(
        store.trust_of_location(&neon("/home/me/src/app")),
        Trust::Undecided
    );
}

#[test]
fn a_remote_folder_inherits_only_from_its_own_host() {
    let mut store = TrustStore::in_memory();
    store.decide_location(
        &LocationKey::Remote("ssh://box/home/me/src/app".into()),
        true,
    );
    assert_eq!(
        store.trust_of_location(&neon("/home/me/src/app")),
        Trust::Undecided
    );
    store.decide_location(&neon("/home/me/src"), true);
    assert_eq!(
        store.trust_of_location(&neon("/home/me/src/app")),
        Trust::Trusted
    );
    assert_eq!(store.decided_location(&neon("/home/me/src/app")), None);
}

#[test]
fn remote_uris_that_differ_only_as_paths_are_two_folders() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("trust.toml");
    let neon = LocationKey::Remote(NEON_APP.into());
    let dotted = LocationKey::Remote("ssh://./neon/home/me/src/app".into());
    let slashed = LocationKey::Remote("ssh://neon/home/me/src/app/".into());
    let mut store = TrustStore::load(&file);
    store.set_location(&dotted, true).unwrap();
    store.set_location(&slashed, false).unwrap();
    for store in [store, TrustStore::load(&file)] {
        assert_eq!(store.decided_location(&neon), None);
        assert_eq!(store.trust_of_location(&neon), Trust::Undecided);
        assert_eq!(store.decided_location(&dotted), Some(true));
        assert_eq!(store.decided_location(&slashed), Some(false));
    }
}

#[test]
fn a_remote_key_that_isnt_a_uri_is_never_written() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("trust.toml");
    let mut store = TrustStore::load(&file);
    let error = (store.set_location(&LocationKey::Remote("neon/app".into()), true)).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    assert!(!file.exists());
}
