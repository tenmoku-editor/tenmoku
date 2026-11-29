//! Repairing merman's SVG rewrites its CSS and the attributes it targets, and
//! leaves label text alone (review follow-up of T2182, F1).

use fe_gpui::{EditorPalette, EditorSettings, EditorTheme};
use fe_markdown_view::{MarkdownStyle, mermaid_svg};
use gpui::TestAppContext;
use kiln_ui::UiTheme;

/// Node labels that read like the three things `repair` puts right: a whole
/// negative stroke-width rule, a rule whose braces fall in two different
/// labels with a third label between them, and the viewport and grid line
/// strings. Each is short enough to be drawn on one line.
const LABELS: [&str; 6] = [
    "{stroke-width:-1}",
    "{stroke-width:-",
    "between",
    "shut}",
    "overflow:hidden",
    "currentColor",
];

/// A flowchart of [`LABELS`], one node each, in order.
fn flowchart() -> String {
    let node = |n: usize| char::from(b'A' + n as u8);
    let mut source = String::from("flowchart TD\n");
    for (n, label) in LABELS.iter().enumerate() {
        source.push_str(&format!("  {}[\"{label}\"]\n", node(n)));
        if n + 1 < LABELS.len() {
            source.push_str(&format!("  {} --> {}\n", node(n), node(n + 1)));
        }
    }
    source
}

fn style(cx: &mut TestAppContext) -> MarkdownStyle {
    cx.update(|cx| {
        let palette = EditorPalette::fastedit_dark();
        let editor = EditorTheme::from_palette(palette, &EditorSettings::default(), cx);
        MarkdownStyle::new(&editor, &UiTheme::default_dark())
    })
}

/// What each `<text>` element of `svg` draws, in order: one line of one label.
fn lines_drawn(svg: &str) -> Vec<String> {
    let mut lines = Vec::new();
    for after in svg.split("<text").skip(1) {
        let Some((_, drawn)) = after.split_once('>') else {
            continue;
        };
        if let Some((drawn, _)) = drawn.split_once('<') {
            lines.push(drawn.to_owned());
        }
    }
    lines
}

#[gpui::test]
fn a_label_that_reads_like_a_repaired_rule_is_drawn_as_written(cx: &mut TestAppContext) {
    let style = style(cx);
    let svg = mermaid_svg(&flowchart(), &style).expect("a flowchart draws");
    let drawn = lines_drawn(&svg);
    for label in LABELS {
        assert!(
            drawn.iter().any(|line| line == label),
            "the label {label:?} is drawn as written, among {drawn:?}"
        );
    }
}

#[gpui::test]
fn a_negative_stroke_width_rule_in_the_style_is_still_emptied(cx: &mut TestAppContext) {
    let style = style(cx);
    let deep = "mindmap\n  root((Editor))\n    Preview\n      Diagrams\n        Mermaid\n          Flowcharts\n";
    let svg = mermaid_svg(deep, &style).expect("a mind map draws");
    let (_, styled) = svg
        .split_once("<style>")
        .expect("the SVG has a style block");
    let (styled, _) = styled.split_once("</style>").expect("the style block ends");
    assert!(
        !styled.contains("{stroke-width:-"),
        "no rule asks for a negative stroke width, in:\n{styled}"
    );
    assert!(
        styled.contains("{}"),
        "a rule was emptied by the repair, in:\n{styled}"
    );
}
