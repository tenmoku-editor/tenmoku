//! The scenes and their capture, with the Metal renderer: macOS only.

use std::{process::ExitCode, sync::Arc};

use fe_config::themes::{DEFAULT_DARK, DEFAULT_LIGHT};
use fe_gpui::{EditorPalette, EditorSettings, EditorTheme};
use fe_markdown_view::{MarkdownStyle, MarkdownView};
use gpui::{
    AppContext as _, Context, Entity, IntoElement, ParentElement as _, Pixels, Render, Size,
    Styled as _, VisualTestAppContext, Window, div, px, size,
};
use kiln_platform::screenshots::{Goldens, Result, RgbaImage, Settle, exit_code};
use kiln_ui::{Theme, ThemeData, UiTheme};

/// The window size of every scene, in logical pixels. The spec's 800×600
/// cuts the fixture off below the Rust fence, so the scenes are as tall as
/// it needs to show every construct.
const SCENE_SIZE: Size<Pixels> = size(px(800.), px(820.));
/// The Mermaid scenes': as tall as their fixture, the broken fence's note
/// and the paragraph under it included.
const MERMAID_SCENE_SIZE: Size<Pixels> = size(px(800.), px(960.));
/// The other diagram types': four columns, since nine diagrams one above
/// another are taller than a window can be.
const MERMAID_TYPES_SCENE_SIZE: Size<Pixels> = size(px(1440.), px(960.));
/// Where a fixture's next column starts.
const COLUMN_BREAK: &str = "<!-- column -->\n";

/// Pinned so goldens don't depend on which fonts are installed (TESTING.md):
/// the bundled code family, which [`main`] registers.
const FONT_FAMILY: &str = fe_fonts::CODE;

/// Every construct the preview draws, in one document.
const FIXTURE: &str = r#"# Markdown preview

Text with *emphasis*, **strong**, ~~struck~~, `inline code` and [a link](https://example.com).

## Lists

- A bullet
  - Nested under it
1. First
2. Second
- [x] A done task
- [ ] An open task

### Tables and code

| Left | Centre | Right |
|:-----|:------:|------:|
| a | b | 1 |
| longer cell | c | 22 |

```rust
pub fn double(x: u32) -> u32 { x * 2 } // twice
```

```py3
def greet(name): return f"hello, {name}"
```

> A quote, with a bar beside it.

---

![a local picture](picture.svg) ![a remote picture](https://example.com/picture.png)
"#;

/// Mermaid fences: a flowchart and a sequence diagram drawn as diagrams,
/// and a broken one shown as code with its note.
const MERMAID_FIXTURE: &str = r#"# Diagrams

```mermaid
flowchart LR
    Edit[Edit the source] --> Parse{Parses?}
    Parse -->|yes| Draw[Draw the diagram]
    Parse -->|no| Code[Show the code]
    Draw --> Done((Done))
```

```mermaid
sequenceDiagram
    participant Editor
    participant Preview
    participant Merman
    Editor->>Preview: Document changed
    Preview->>Merman: Render the fence
    Merman-->>Preview: SVG
    Note over Preview: Drawn in the theme
```

```mermaid
flowchart TD
    A --> (((
```

After the diagrams.
"#;

/// A Mermaid fence of each type drawn besides flowcharts and sequence
/// diagrams.
const MERMAID_TYPES_FIXTURE: &str = r#"```mermaid
journey
    title A change
    section Write
      Edit: 5: Me, Agent
    section Ship
      Review: 2: Lead
      Release: 4: Me, Lead
```

```mermaid
gantt
    title Release plan
    dateFormat YYYY-MM-DD
    axisFormat %d
    section Build
    Parser       :done, parser, 2026-01-05, 4d
    Preview      :active, preview, after parser, 5d
    section Ship
    Review       :crit, review, after preview, 3d
    Release      :release, after review, 2d
```

<!-- column -->
```mermaid
timeline
    title Releases
    2025 : Agents : Plugins
    2026 : Preview : Diagrams
```

```mermaid
stateDiagram-v2
    direction LR
    [*] --> Loading
    Loading --> Drawn: parsed
    Loading --> Code: failed
    Drawn --> [*]
```

<!-- column -->
```mermaid
pie showData title Where the time goes
    "Parse" : 15
    "Layout" : 40
    "Draw" : 25
    "Highlight" : 12
    "Idle" : 8
```

```mermaid
gitGraph
    commit
    branch preview
    commit
    commit type: HIGHLIGHT
    checkout main
    commit
    merge preview tag: "v0.4"
```

<!-- column -->
```mermaid
mindmap
    root((Tenmoku))
        Editor
            Vim keys
            Folding
        Preview
            Diagrams
        Agents
```

```mermaid
classDiagram
    direction LR
    class Document {
        +String path
        +parse() Blocks
    }
    Document <|-- Readme
```

```mermaid
erDiagram
    direction LR
    PROJECT ||--o{ FILE : contains
    FILE {
        string path
        int size
    }
```
"#;

/// A small picture for the fixture's local image.
const PICTURE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="40" viewBox="0 0 64 40"><rect width="64" height="40" rx="6" fill="#4f7cc8"/><circle cx="20" cy="20" r="10" fill="#f0c674"/></svg>"##;

struct Scene {
    name: &'static str,
    fixture: &'static str,
    size: Size<Pixels>,
    palette: &'static EditorPalette,
    ui: UiTheme,
}

/// The UI colours of the bundled theme `id`: the scenes use Tenmoku's
/// defaults, Yohen and Hakuji, as the editor palettes do.
fn ui_of(id: &str) -> UiTheme {
    let theme = fe_config::themes::find(id).expect("a bundled theme");
    Theme::new(ThemeData::from_file(&theme.file())).ui_theme()
}

fn scenes() -> Vec<Scene> {
    vec![
        Scene {
            name: "markdown_preview_dark",
            fixture: FIXTURE,
            size: SCENE_SIZE,
            palette: EditorPalette::fastedit_dark(),
            ui: ui_of(DEFAULT_DARK),
        },
        Scene {
            name: "markdown_preview_light",
            fixture: FIXTURE,
            size: SCENE_SIZE,
            palette: EditorPalette::fastedit_light(),
            ui: ui_of(DEFAULT_LIGHT),
        },
        Scene {
            name: "markdown_mermaid_dark",
            fixture: MERMAID_FIXTURE,
            size: MERMAID_SCENE_SIZE,
            palette: EditorPalette::fastedit_dark(),
            ui: ui_of(DEFAULT_DARK),
        },
        Scene {
            name: "markdown_mermaid_light",
            fixture: MERMAID_FIXTURE,
            size: MERMAID_SCENE_SIZE,
            palette: EditorPalette::fastedit_light(),
            ui: ui_of(DEFAULT_LIGHT),
        },
        Scene {
            name: "markdown_mermaid_types_dark",
            fixture: MERMAID_TYPES_FIXTURE,
            size: MERMAID_TYPES_SCENE_SIZE,
            palette: EditorPalette::fastedit_dark(),
            ui: ui_of(DEFAULT_DARK),
        },
        Scene {
            name: "markdown_mermaid_types_light",
            fixture: MERMAID_TYPES_FIXTURE,
            size: MERMAID_TYPES_SCENE_SIZE,
            palette: EditorPalette::fastedit_light(),
            ui: ui_of(DEFAULT_LIGHT),
        },
    ]
}

/// A preview of each of a fixture's columns, side by side.
struct Columns(Vec<Entity<MarkdownView>>);

impl Render for Columns {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().flex().children(
            self.0
                .iter()
                .map(|view| div().flex_1().min_w_0().h_full().child(view.clone())),
        )
    }
}

/// Renders `scene`'s fixture in its colours, off screen, once its images,
/// diagrams and highlights have landed.
fn capture(cx: &mut VisualTestAppContext, scene: &Scene) -> Result<RgbaImage> {
    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join("picture.svg"), PICTURE)?;
    let doc_path = dir.path().join("README.md");
    let window = cx.open_offscreen_window(scene.size, |_, cx| {
        let editor = EditorTheme {
            font_family: FONT_FAMILY.into(),
            ..EditorTheme::from_palette(scene.palette, &EditorSettings::default(), cx)
        };
        let style = MarkdownStyle::new(&editor, &scene.ui);
        let root = Some(dir.path().to_owned());
        let columns = (scene.fixture.split(COLUMN_BREAK))
            .map(|markdown| {
                let document = Arc::new(fe_markdown::parse(markdown));
                let (doc_path, root, style) = (doc_path.clone(), root.clone(), style.clone());
                cx.new(|cx| MarkdownView::new(document, doc_path, root, style, cx))
            })
            .collect();
        cx.new(|_| Columns(columns))
    })?;
    let views = cx.update_window(window.into(), |view, _, cx| {
        let columns = view.downcast::<Columns>().expect("the columns");
        columns.read(cx).0.clone()
    })?;
    let mut settle = Settle::new();
    for view in &views {
        settle.observe(view, cx);
    }
    Ok(settle.capture(cx, window.into())?.0)
}

/// Renders every scene and compares it with its golden, or rewrites the
/// goldens. Returns whether all scenes matched.
fn check_scenes(cx: &mut VisualTestAppContext) -> Result<bool> {
    let goldens = Goldens::new(env!("CARGO_MANIFEST_DIR"), "examples/screenshots/golden");
    let mut passed = true;
    for scene in scenes() {
        let image = capture(cx, &scene)?;
        passed &= goldens.check(scene.name, &image)?;
    }
    Ok(passed)
}

pub(crate) fn main() -> ExitCode {
    let mut cx = VisualTestAppContext::new(gpui_platform::current_platform(false));
    if let Err(error) = cx.update(|cx| cx.text_system().add_fonts(fe_fonts::all())) {
        eprintln!("the bundled fonts weren't registered: {error:#}");
        return ExitCode::FAILURE;
    }
    exit_code(check_scenes(&mut cx))
}
