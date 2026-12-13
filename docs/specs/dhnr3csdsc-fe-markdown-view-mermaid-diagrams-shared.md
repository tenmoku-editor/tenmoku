---
task_uid: "01m9m98f7rhphcm6dhnr3csdsc"
task: "T532"
rev: 1
type: "chore"
complexity: "s"
criteria:
  - id: "C1"
    text: "fe-markdown-view test mermaid_release: two views wait on the same diagram; one replaces its document (and, in a second case, its style) before the load completes; the other view still shows the rendered diagram once it completes, with no unrelated redraw (F1)"
    required: true
    manual: false
  - id: "C2"
    text: "The same test file: dropping a view releases its diagram assets, both while loading and after completion, and a diagram another live view still uses is kept and keeps painting (F2)"
    required: true
    manual: false
  - id: "C3"
    text: "tests/mermaid.rs and tests/render.rs use one set of open/settle/bounds helpers from tests/support/mod.rs, parameterised by document path and style; no copies remain (F3)"
    required: true
    manual: false
  - id: "C4"
    text: "Existing fe-markdown-view tests pass (cargo nextest run -p fe-markdown-view)"
    required: true
    manual: false
---

# fe-markdown-view mermaid diagrams: shared assets evicted only by their last view, released when a view is dropped, and one shared test helper set (T2181 F1-F3) (Mac T2486)

Findings of the review of T2181 that don't block the merge (below merge.block_severity):

- F1 medium crates/fe-markdown-view/src/view.rs:283: Eviction uses one view's sources to remove an application-wide asset. If two previews await the same diagram and one changes document or style, remove_asset cancels the shared load and discards its completion subscribers. The other preview can remain showing code indefinitely until an unrelated redraw; this is more than the brief reload described in the implementation notes.
  fix: Track ownership across views and evict only when the last consumer releases the source, or isolate cache entries per view. Add a test covering two waiting views where one replaces its document before completion.
  instances: crates/fe-markdown-view/src/view.rs:283, crates/fe-markdown-view/src/mermaid.rs:389

- F2 medium crates/fe-markdown-view/src/view.rs:625: Diagram cleanup runs only during another render. Releasing a MarkdownView drops its source set without removing its assets, while GPUI retains completed assets until explicit removal. Opening and closing previews with distinct diagrams therefore accumulates raster images for the application's lifetime.
  fix: Register a view-release callback that releases every tracked diagram, respecting shared ownership. Test release both during loading and after completion, alongside document and style replacement.
  instances: crates/fe-markdown-view/src/view.rs:625

- F3 low crates/fe-markdown-view/tests/mermaid.rs:36: The new open, settle and bounds helpers duplicate tests/render.rs:36, :51 and :58. The implementation notes correctly record these copies and explain that their shared home is outside this task's scope, so the lead can schedule consolidation.
  fix: Extract shared test support and reuse it from both integration-test files when that scope is available; retain parameters for document paths and styles.
  instances: crates/fe-markdown-view/tests/mermaid.rs:36, crates/fe-markdown-view/tests/mermaid.rs:49, crates/fe-markdown-view/tests/mermaid.rs:56

## Implementation notes

- mermaid.rs keeps an app-global holder count per `DiagramSource` (`hold`/`release`); the asset leaves GPUI's cache only when the last holder releases. `MarkdownView::new` registers `on_release` to release the view's set. `held_diagrams` (doc-hidden, public) lets the integration tests observe the count.
- Reused/extended: `forget_diagrams` in view.rs (now hold/release), the existing `open`/`settle`/`bounds` test helpers, moved into tests/support/mod.rs with `style` and a `style` parameter; render.rs and mermaid.rs keep thin wrappers that fix the dark style and document path.
