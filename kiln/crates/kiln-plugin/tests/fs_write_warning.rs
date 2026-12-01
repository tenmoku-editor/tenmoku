// SPDX-License-Identifier: Apache-2.0

//! A plugin that can write files can change what the editor runs, and its
//! grant prompt says so (security review F2).

use kiln_command::capability::{Capability, Grants};
use kiln_plugin::warnings::combination_warnings;

#[test]
fn fs_write_alone_warns_it_reaches_what_the_editor_runs() {
    let grants: Grants = ["fs.write:workspace"]
        .iter()
        .map(|capability| Capability::parse(capability).unwrap())
        .collect();
    let warnings = combination_warnings(&grants);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(
        warnings[0].to_string().contains("project settings"),
        "{}",
        warnings[0]
    );
    assert!(!warnings[0].is_extreme());
}
