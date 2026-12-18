// SPDX-License-Identifier: Apache-2.0

//! The `viewers` and `clipboard` capabilities (V1): a plugin that claims file
//! types may not have `net`, and adding either capability is an escalation.

use kiln_command::{Capability, Grants};
use kiln_plugin::{
    grants::{Decision, GrantRecord, evaluate},
    manifest::PluginManifestError,
    warnings::describe,
};

#[path = "support/manifest.rs"]
mod manifest_support;

fn grants(capabilities: &[&str]) -> Grants {
    capabilities
        .iter()
        .map(|text| Capability::parse(text).unwrap())
        .collect()
}

#[test]
fn viewers_with_net_is_refused_at_manifest_load() {
    for net in ["net:fonts.example.com", "net:*"] {
        let error =
            manifest_support::plugin_with_capabilities("net", &["viewers", net]).expect_err(net);
        assert!(
            matches!(error, PluginManifestError::ViewersWithNet { .. }),
            "{net}: {error:?}"
        );
        let text = error.to_string();
        assert!(text.contains("acme.tool"), "{text}");
        assert!(text.contains(net), "{text}");
    }
    for (name, capabilities) in [
        ("viewers", &["viewers"][..]),
        ("both", &["viewers", "clipboard"][..]),
        ("net-only", &["net:*"][..]),
    ] {
        manifest_support::plugin_with_capabilities(name, capabilities).expect(name);
    }
}

#[test]
fn adding_viewers_or_clipboard_is_an_escalation() {
    let record = GrantRecord {
        version: Some((1, 0, 0)),
        granted: grants(&["commands"]),
        ..GrantRecord::default()
    };
    for added in ["viewers", "clipboard"] {
        assert_eq!(
            evaluate(Some(&record), &grants(&["commands", added])),
            Decision::Escalation {
                added: grants(&[added]),
                keep_running: Some((1, 0, 0)),
            },
            "{added}"
        );
    }
}

#[test]
fn the_prompt_says_what_they_grant() {
    assert_eq!(
        describe(&Capability::Viewers),
        "show views of the file types it claims"
    );
    assert_eq!(
        describe(&Capability::Clipboard),
        "copy text you select in its views"
    );
}
