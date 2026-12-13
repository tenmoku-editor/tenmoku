//! Diagram images are shared by every view that draws them: one view
//! changing or closing doesn't drop what another still shows, and the last
//! one to let go frees it.

mod support;

use std::{cell::Cell, path::Path, rc::Rc, sync::Arc};

use fe_markdown_view::{DiagramLoader, DiagramSource, MarkdownStyle, MarkdownView, held_diagrams};
use gpui::{
    AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, TestAppContext,
    VisualTestContext, Window, WindowHandle, div,
};
use support::{bounds, settle, style};

const FLOWCHART: &str = "```mermaid\nflowchart TD\n  A[Start] --> B[Done]\n```\n";
const OTHER: &str = "```mermaid\nflowchart TD\n  X[Left] --> Y[Right]\n```\n";

/// What a fence in `markdown` holds, which is what GPUI caches the diagram by.
fn body(markdown: &str) -> &str {
    markdown
        .strip_prefix("```mermaid\n")
        .and_then(|rest| rest.strip_suffix("```\n"))
        .expect("a mermaid fence")
}

/// A window whose root holds a view, which dropping it releases.
struct Host {
    view: Option<Entity<MarkdownView>>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().children(self.view.clone())
    }
}

/// A window showing `markdown`, drawn once: what loads is still loading.
fn show(
    cx: &mut TestAppContext,
    markdown: &str,
    style: MarkdownStyle,
) -> (WindowHandle<Host>, VisualTestContext) {
    let document = Arc::new(fe_markdown::parse(markdown));
    let window = cx.add_window(move |_, cx| Host {
        view: Some(cx.new(|cx| {
            MarkdownView::new(document, Path::new("/doc.md").to_owned(), None, style, cx)
        })),
    });
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.update(|window, cx| window.draw(cx).clear(cx));
    (window, visual)
}

fn view_of(window: &WindowHandle<Host>, cx: &mut VisualTestContext) -> Entity<MarkdownView> {
    window
        .read_with(cx, |host, _| host.view.clone())
        .unwrap()
        .expect("the view is held")
}

fn draw(cx: &mut VisualTestContext) {
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

/// Whether GPUI's cache has the diagram of the fence `code` in `style`,
/// loading or loaded.
fn cached(cx: &mut TestAppContext, code: &str, style: &MarkdownStyle) -> bool {
    let source = DiagramSource::new(code, style);
    cx.update(|cx| cx.has_asset::<DiagramLoader>(&source))
}

fn held(cx: &mut TestAppContext) -> usize {
    cx.update(|cx| held_diagrams(cx))
}

/// Two views wait on one diagram and one changes its document, or its
/// style, before it loads: the load's completion notifies the other, whose
/// next frame shows it.
fn changing_leaves_the_other_view_its_load(cx: &mut TestAppContext, restyle: bool) {
    {
        let dark = style(cx, true);
        let (a, mut va) = show(cx, FLOWCHART, dark.clone());
        let (b, mut vb) = show(cx, FLOWCHART, dark);
        assert_eq!(held(cx), 1, "one diagram, two holders");
        assert_eq!(bounds(&mut vb, "md-diagram-0".into()), None, "loading");

        let view_a = view_of(&a, &mut va);
        if restyle {
            let light = style(cx, false);
            view_a.update(&mut va, |view, cx| view.set_style(light, cx));
        } else {
            let other = Arc::new(fe_markdown::parse(OTHER));
            view_a.update(&mut va, |view, cx| view.set_document(other, cx));
        }
        draw(&mut va);
        assert_eq!(held(cx), 2, "the old diagram stays for the other view");

        // The load finishes and notifies B itself; B is drawn only after that,
        // as the harness would.
        let notified = Rc::new(Cell::new(0));
        let counted = notified.clone();
        let view_b = view_of(&b, &mut vb);
        let _watch =
            vb.update(|_, cx| cx.observe(&view_b, move |_, _| counted.set(counted.get() + 1)));
        vb.run_until_parked();
        assert!(
            notified.get() > 0,
            "restyle {restyle}: completion notifies B"
        );
        draw(&mut vb);
        assert!(
            bounds(&mut vb, "md-diagram-0".into()).is_some(),
            "restyle {restyle}: B shows its diagram"
        );
        settle(&mut va);
        assert!(bounds(&mut va, "md-diagram-0".into()).is_some());
    }
}

#[gpui::test]
fn a_view_replacing_its_document_leaves_the_other_waiting_view_its_load(cx: &mut TestAppContext) {
    changing_leaves_the_other_view_its_load(cx, false);
}

#[gpui::test]
fn a_view_changing_its_style_leaves_the_other_waiting_view_its_load(cx: &mut TestAppContext) {
    changing_leaves_the_other_view_its_load(cx, true);
}

/// Dropping a view releases its diagrams, while they load and once drawn,
/// and not one another view still draws.
#[gpui::test]
fn dropping_a_view_releases_its_diagrams(cx: &mut TestAppContext) {
    let dark = style(cx, true);
    for settled in [false, true] {
        let (a, mut va) = show(cx, FLOWCHART, dark.clone());
        let (b, mut vb) = show(cx, FLOWCHART, dark.clone());
        let (c, mut vc) = show(cx, OTHER, dark.clone());
        if settled {
            settle(&mut va);
            settle(&mut vb);
            settle(&mut vc);
        }
        assert_eq!(held(cx), 2);
        assert!(cached(cx, body(FLOWCHART), &dark) && cached(cx, body(OTHER), &dark));

        c.update(&mut vc, |host, _, cx| {
            host.view = None;
            cx.notify();
        })
        .unwrap();
        vc.run_until_parked();
        assert_eq!(held(cx), 1, "settled {settled}: the other diagram is freed");
        assert!(
            !cached(cx, body(OTHER), &dark),
            "settled {settled}: its image left the cache"
        );
        assert!(cached(cx, body(FLOWCHART), &dark));

        a.update(&mut va, |host, _, cx| {
            host.view = None;
            cx.notify();
        })
        .unwrap();
        va.run_until_parked();
        assert_eq!(held(cx), 1, "settled {settled}: B still holds it");
        assert!(
            cached(cx, body(FLOWCHART), &dark),
            "settled {settled}: B's image stays cached"
        );
        settle(&mut vb);
        if settled {
            assert!(
                bounds(&mut vb, "md-diagram-0".into()).is_some(),
                "B keeps painting"
            );
        }

        b.update(&mut vb, |host, _, cx| {
            host.view = None;
            cx.notify();
        })
        .unwrap();
        vb.run_until_parked();
        assert_eq!(held(cx), 0, "settled {settled}: the last release frees it");
        assert!(
            !cached(cx, body(FLOWCHART), &dark),
            "settled {settled}: the last image left the cache"
        );
    }
}
