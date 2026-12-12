//! The Mermaid diagram types drawn besides flowcharts and sequence diagrams:
//! one small sample of each.

use std::{path::Path, sync::Arc};

use fe_gpui::{EditorPalette, EditorSettings, EditorTheme};
use fe_markdown_view::{MarkdownStyle, MarkdownView, mermaid_svg};
use gpui::{TestAppContext, px};
use kiln_ui::UiTheme;

/// Each type's name, for failures, and a sample of it.
const SAMPLES: [(&str, &str); 9] = [
    (
        "class",
        "classDiagram\n  class Animal {\n    +String name\n    +speak() void\n  }\n  Animal <|-- Dog\n",
    ),
    (
        "state",
        "stateDiagram-v2\n  [*] --> Idle\n  Idle --> Busy: start\n  Busy --> [*]\n",
    ),
    (
        "ER",
        "erDiagram\n  CUSTOMER ||--o{ ORDER : places\n  ORDER {\n    int id\n    string note\n  }\n",
    ),
    ("pie", "pie title Time\n  \"Parse\" : 30\n  \"Draw\" : 70\n"),
    (
        "gantt",
        "gantt\n  dateFormat YYYY-MM-DD\n  section Build\n    Parse : done, parse, 2026-01-05, 3d\n    Draw : active, after parse, 4d\n",
    ),
    (
        "mindmap",
        "mindmap\n  root((Editor))\n    Preview\n      Diagrams\n    Syntax\n",
    ),
    (
        "gitGraph",
        "gitGraph\n  commit\n  branch feature\n  commit\n  checkout main\n  merge feature tag: \"v1\"\n",
    ),
    (
        "journey",
        "journey\n  title Day\n  section Work\n    Write: 5: Me\n    Review: 3: Me, Lead\n",
    ),
    (
        "timeline",
        "timeline\n  title Releases\n  2025 : Preview\n  2026 : Stable : Plugins\n",
    ),
];

#[gpui::test]
fn each_enabled_type_draws_a_diagram(cx: &mut TestAppContext) {
    let style = cx.update(|cx| {
        let palette = EditorPalette::fastedit_dark();
        let editor = EditorTheme::from_palette(palette, &EditorSettings::default(), cx);
        MarkdownStyle::new(&editor, &UiTheme::default_dark())
    });
    for (kind, sample) in SAMPLES {
        let svg = mermaid_svg(sample, &style).unwrap_or_else(|err| panic!("{kind}: {err:?}"));
        assert!(!svg.contains("<foreignObject"), "{kind}: plain text only");
        // What merman writes that GPUI's renderer would draw wrongly: labels
        // cut off by their viewports, and branches with no line.
        assert!(
            !svg.contains(r#"preserveAspectRatio="none" style="overflow:hidden"#),
            "{kind}: no label is clipped"
        );
        assert!(!svg.contains("stroke-width:-"), "{kind}: every line shows");
    }

    let markdown: String = SAMPLES
        .iter()
        .map(|(_, sample)| format!("```mermaid\n{sample}```\n\n"))
        .collect();
    let document = Arc::new(fe_markdown::parse(&markdown));
    let doc = Path::new("/doc.md").to_owned();
    let (_view, cx) =
        cx.add_window_view(move |_, cx| MarkdownView::new(document, doc, None, style, cx));
    // Drawn once every diagram has landed.
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
    }
    for (n, (kind, _)) in SAMPLES.iter().enumerate() {
        let mut bounds = |selector: String| cx.debug_bounds(selector.leak());
        assert_eq!(bounds(format!("md-diagram-{n}-error")), None, "{kind}");
        assert_eq!(bounds(format!("md-code-{n}-text")), None, "{kind}");
        let diagram = bounds(format!("md-diagram-{n}"))
            .unwrap_or_else(|| panic!("{kind} is drawn as a diagram"));
        assert!(
            diagram.size.width > px(0.) && diagram.size.height > px(0.),
            "{kind} has a size: {diagram:?}"
        );
    }
}

/// Of a rule that asks for a negative stroke width, only that declaration is
/// dropped (review of T2182, F1): the rest of the rule stays.
#[gpui::test]
fn a_negative_stroke_width_leaves_its_rules_other_declarations(cx: &mut TestAppContext) {
    let style = cx.update(|cx| {
        let palette = EditorPalette::fastedit_dark();
        let editor = EditorTheme::from_palette(palette, &EditorSettings::default(), cx);
        MarkdownStyle::new(&editor, &UiTheme::default_dark())
    });
    let source = "flowchart TD\n  A --> B\n  classDef first stroke-width:-1,fill:#123456\n  \
                  classDef last fill:#654321,stroke-width:-2\n  class A first\n  class B last\n";
    let svg = mermaid_svg(source, &style).expect("a flowchart draws");
    let (_, styled) = svg.split_once("<style>").expect("a style block");
    let (styled, _) = styled.split_once("</style>").expect("it ends");
    assert!(!styled.contains("stroke-width:-"), "in:\n{styled}");
    // #123456 and #654321, as merman writes them.
    for fill in ["rgb(18, 52, 86)", "rgb(101, 67, 33)"] {
        assert!(styled.contains(fill), "{fill} is kept, in:\n{styled}");
    }
}
