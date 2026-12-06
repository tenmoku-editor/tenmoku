// SPDX-License-Identifier: Apache-2.0

//! A remote folder's trust is per folder per host: a decision for an
//! `ssh://` folder covers its subfolders on that host only, never the same
//! path on another host or on this machine, and a remote folder never
//! inherits from a local one.

use std::path::PathBuf;

use kiln_core::{
    layout::LocationKey,
    trust::{Trust, TrustStore},
};

fn local(path: &str) -> LocationKey {
    LocationKey::Local(PathBuf::from(path))
}

fn remote(uri: &str) -> LocationKey {
    LocationKey::Remote(uri.into())
}

/// A store with `ssh://neon/home/me/src` trusted.
fn neon_src_trusted() -> TrustStore {
    let mut store = TrustStore::in_memory();
    store.decide_location(&remote("ssh://neon/home/me/src"), true);
    store
}

#[test]
fn a_trusted_remote_folder_covers_its_subfolders_on_its_host() {
    let store = neon_src_trusted();
    for uri in [
        "ssh://neon/home/me/src",
        "ssh://neon/home/me/src/app",
        "ssh://neon/home/me/src/app/crates/core",
    ] {
        assert_eq!(
            store.trust_of_location(&remote(uri)),
            Trust::Trusted,
            "{uri}"
        );
    }
    // Inherited, not decided for itself.
    assert_eq!(
        store.decided_location(&remote("ssh://neon/home/me/src/app")),
        None
    );
}

#[test]
fn a_trusted_remote_folder_never_covers_its_parent_or_a_sibling() {
    let store = neon_src_trusted();
    for uri in [
        "ssh://neon/home/me",
        "ssh://neon/",
        // By components: `srcs` isn't under `src`.
        "ssh://neon/home/me/srcs/app",
        "ssh://neon/home/you/src",
    ] {
        assert_eq!(
            store.trust_of_location(&remote(uri)),
            Trust::Undecided,
            "{uri}"
        );
    }
}

#[test]
fn a_trusted_remote_folder_never_covers_the_same_path_on_another_host() {
    let store = neon_src_trusted();
    for uri in [
        "ssh://box/home/me/src/app",
        "ssh://me@neon/home/me/src/app",
        "ssh://neon:2222/home/me/src/app",
        "ssh://neon.local/home/me/src/app",
    ] {
        assert_eq!(
            store.trust_of_location(&remote(uri)),
            Trust::Undecided,
            "{uri}"
        );
    }
}

#[test]
fn a_trusted_remote_folder_never_covers_the_same_path_locally() {
    let store = neon_src_trusted();
    for path in ["/home/me/src", "/home/me/src/app"] {
        assert_eq!(
            store.trust_of_location(&local(path)),
            Trust::Undecided,
            "{path}"
        );
        assert_eq!(
            store.trust_of(std::path::Path::new(path)),
            Trust::Undecided,
            "{path}"
        );
    }
}

#[test]
fn a_remote_folder_never_inherits_from_a_local_one() {
    let mut store = TrustStore::in_memory();
    store.decide_location(&local("/"), true);
    store.decide_location(&local("/home/me/src"), true);
    for uri in ["ssh://neon/home/me/src", "ssh://neon/home/me/src/app"] {
        assert_eq!(
            store.trust_of_location(&remote(uri)),
            Trust::Undecided,
            "{uri}"
        );
    }
}

#[test]
fn the_nearest_decided_remote_ancestor_wins() {
    let mut store = neon_src_trusted();
    store.decide_location(&remote("ssh://neon/home/me/src/vendor"), false);
    assert_eq!(
        store.trust_of_location(&remote("ssh://neon/home/me/src/vendor/lib")),
        Trust::Untrusted
    );
    assert_eq!(
        store.trust_of_location(&remote("ssh://neon/home/me/src/app")),
        Trust::Trusted
    );
}

#[test]
fn a_hosts_root_covers_every_folder_on_it() {
    let mut store = TrustStore::in_memory();
    store.decide_location(&remote("ssh://neon/"), true);
    assert_eq!(
        store.trust_of_location(&remote("ssh://neon/srv/app")),
        Trust::Trusted
    );
    assert_eq!(
        store.trust_of_location(&remote("ssh://box/srv/app")),
        Trust::Undecided
    );
}

#[test]
fn a_remote_folders_ancestors_load_from_the_trust_file() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("trust.toml");
    TrustStore::load(&file)
        .set_location(&remote("ssh://neon/home/me/src"), true)
        .unwrap();
    let loaded = TrustStore::load(&file);
    assert_eq!(
        loaded.trust_of_location(&remote("ssh://neon/home/me/src/app")),
        Trust::Trusted
    );
    assert_eq!(
        loaded.trust_of_location(&remote("ssh://box/home/me/src/app")),
        Trust::Undecided
    );
    assert_eq!(
        loaded.trust_of_location(&local("/home/me/src/app")),
        Trust::Undecided
    );
}
