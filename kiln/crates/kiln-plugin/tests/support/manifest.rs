// SPDX-License-Identifier: Apache-2.0

//! Reading a `[contributes.plugin]` manifest out of a temporary directory, for
//! tests that exercise `PluginManifest::from_extension`.
//!
//! Each test file that uses it declares it with `#[path]`.
#![allow(dead_code)]

use std::{fs, path::Path};

use kiln_core::{ApiVersion, ExtensionApi, Manifest, load_manifest};
use kiln_plugin::manifest::{ExtensionOrigin, PluginManifest, PluginManifestError, plugin_kind};

pub(crate) fn api() -> ExtensionApi {
    ExtensionApi {
        app: "notes".into(),
        version: ApiVersion { major: 1, minor: 0 },
        reserved: vec![],
        kinds: vec![plugin_kind()],
        allowed_licenses: None,
        only_kinds: None,
    }
}

/// A directory of its own holding `acme.tool`'s `extension.toml` with `plugin`
/// as its contributions, and an `p.wasm`.
pub(crate) fn dir_with(name: &str, plugin: &str) -> Dir {
    let dir = Dir::new_named(name);
    let text = format!(
        "id = \"acme.tool\"\nname = \"Tool\"\nversion = \"1.0.0\"\nlicense = \"MIT\"\n\n\
         [engine]\nnotes = \"1.0\"\n\n{plugin}"
    );
    fs::write(dir.path().join("extension.toml"), text).unwrap();
    fs::write(dir.path().join("p.wasm"), b"\0asm").unwrap();
    dir
}

pub(crate) fn load(dir: &Path) -> Manifest {
    let (manifest, diagnostics) = load_manifest(dir, &api());
    manifest.unwrap_or_else(|| panic!("{diagnostics:?}"))
}

/// The plugin a `[contributes.plugin]` table with `capabilities` declares.
pub(crate) fn plugin_with_capabilities(
    name: &str,
    capabilities: &[&str],
) -> Result<PluginManifest, PluginManifestError> {
    let list = capabilities
        .iter()
        .map(|capability| format!("{capability:?}"))
        .collect::<Vec<_>>()
        .join(", ");
    let dir = dir_with(
        name,
        &format!("[contributes.plugin]\nwasm = \"p.wasm\"\ncapabilities = [{list}]\n"),
    );
    let manifest = load(dir.path());
    PluginManifest::from_extension(&manifest, ExtensionOrigin::User)
        .map(|plugin| plugin.expect("the entry contributes a plugin"))
}

pub(crate) struct Dir(std::path::PathBuf);

impl Dir {
    pub(crate) fn new_named(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "kiln-plugin-support-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::remove_dir_all(&path).ok();
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).ok();
    }
}
