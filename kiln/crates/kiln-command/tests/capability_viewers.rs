// SPDX-License-Identifier: Apache-2.0

use kiln_command::{Capability, Grants};

fn cap(capability: &str) -> Capability {
    capability.parse().unwrap()
}

fn grants(capabilities: &[&str]) -> Grants {
    capabilities.iter().map(|text| cap(text)).collect()
}

#[test]
fn viewers_and_clipboard_parse_print_and_serialize() {
    for (text, expected) in [
        ("viewers", Capability::Viewers),
        ("clipboard", Capability::Clipboard),
    ] {
        let capability = cap(text);
        assert_eq!(capability, expected);
        assert_eq!(capability.to_string(), text);
        let json = serde_json::to_string(&capability).unwrap();
        assert_eq!(json, format!("\"{text}\""));
        assert_eq!(
            serde_json::from_str::<Capability>(&json).unwrap(),
            capability
        );
    }
    for text in ["viewers:pdf", "clipboard:x"] {
        let error = text.parse::<Capability>().unwrap_err();
        assert!(
            error.to_string().contains("takes no argument"),
            "{text}: {error}"
        );
    }
}

#[test]
fn neither_is_implied_by_another_grant() {
    let others = grants(&["net:*", "fs.read:workspace", "panels"]);
    assert!(!others.allows(&Capability::Viewers));
    assert!(!others.allows(&Capability::Clipboard));
    let viewers = grants(&["viewers"]);
    assert!(viewers.allows(&Capability::Viewers));
    assert!(!viewers.allows(&Capability::Clipboard));
    let clipboard = grants(&["clipboard"]);
    assert!(clipboard.allows(&Capability::Clipboard));
    assert!(!clipboard.allows(&Capability::Viewers));
}
