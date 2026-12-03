//! The What's New tab's heading and notes follow the running version's
//! channel: a `-preview.N` build is labelled and shows notes up to itself.

use fe_workbench::whats_new_markdown as markdown;

fn notes(versions: &[&str]) -> Vec<(String, String)> {
    (versions.iter())
        .map(|version| {
            (
                (*version).to_owned(),
                format!("## New\n\n- Note {version}.\n"),
            )
        })
        .collect()
}

fn headings(markdown: &str) -> Vec<&str> {
    markdown
        .lines()
        .filter(|line| line.starts_with("# "))
        .collect()
}

#[test]
fn stable_heading_has_no_channel_label() {
    let text = markdown(&notes(&["0.2.3"]), "0.2.3");
    assert_eq!(headings(&text).len(), 1);
    assert!(!text.contains("preview"), "{text}");
    assert!(text.contains("0\\.2\\.3"), "{text}");
}

#[test]
fn preview_heading_is_labelled() {
    // No file for the running preview: the heading comes first, labelled.
    let text = markdown(&notes(&["0.2.3"]), "0.3.0-preview.2");
    let first = headings(&text)[0];
    assert!(
        first.contains("0\\.3\\.0\\-preview\\.2 \\(preview\\)"),
        "{first}"
    );
    assert!(text.contains("no release notes"), "{text}");
    assert!(!headings(&text)[1].contains("preview"), "{text}");
}

#[test]
fn preview_shows_notes_up_to_itself() {
    let text = markdown(
        &notes(&[
            "0.2.3",
            "0.3.0-preview.1",
            "0.3.0-preview.2",
            "0.3.0-preview.3",
        ]),
        "0.3.0-preview.2",
    );
    assert!(text.contains("Note 0.2.3."));
    assert!(text.contains("Note 0.3.0-preview.1."));
    assert!(text.contains("Note 0.3.0-preview.2."));
    assert!(!text.contains("preview.3."), "{text}");
    // The stable-to-be's file stands in when the preview has none.
    let text = markdown(&notes(&["0.2.3", "0.3.0"]), "0.3.0-preview.1");
    assert!(text.contains("Note 0.3.0."), "{text}");
    assert!(!text.contains("no release notes"), "{text}");
}

#[test]
fn a_stable_notes_file_above_the_running_preview_is_left_out() {
    let text = markdown(
        &notes(&["0.2.3", "0.3.0-preview.1", "0.4.0"]),
        "0.3.0-preview.1",
    );
    assert!(text.contains("Note 0.3.0-preview.1."));
    assert!(!text.contains("Note 0.4.0."), "{text}");
}
