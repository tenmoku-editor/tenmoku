//! The Problems detail pane links a diagnostic's code only to a web page
//! (T2246): a language server's `codeDescription.href` with any other
//! scheme (`file:`, `javascript:`, `vscode:` and the rest) would open a
//! local app or another registered handler.

use std::fs;

use fe_command::{ContextFrame, ContextStack, Invocation};
use fe_editor::diagnostics::{Diagnostic, Severity};
use fe_gpui::commands::RunCommand;
use gpui::{Entity, Focusable as _, Modifiers, TestAppContext, VisualTestContext, point, px};

use super::open_root;
use crate::dock::problems_panel::{DETAIL_SELECTOR, ProblemsPanel};

/// Each row's `code_href`, and whether the pane links its code.
const HREFS: [(&str, bool); 9] = [
    ("file:///System/Applications/Calculator.app", false),
    ("https://doc.rust-lang.org/error_codes/E0308.html", true),
    ("javascript:alert(1)", false),
    ("vscode://x", false),
    ("x-man-page://ls", false),
    ("mailto:someone@example.com", false),
    ("http://example.com/E0308", true),
    // Not a URL.
    ("E0308.html", false),
    (" FILE:///etc/hosts", false),
];

fn draw(cx: &mut VisualTestContext) {
    for _ in 0..2 {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
    }
    cx.run_until_parked();
}

fn panel_of(
    workbench: &Entity<crate::Workbench>,
    cx: &mut VisualTestContext,
) -> Entity<ProblemsPanel> {
    workbench.read_with(cx, |workbench, cx| {
        workbench.dock().read(cx).problems().clone()
    })
}

#[gpui::test]
fn a_code_link_with_a_non_web_scheme_is_not_a_link(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_owned();
    let text = "let beta = 1;\n".repeat(HREFS.len());
    fs::write(root.join("a.rs"), &text).unwrap();
    let (workbench, cx) = open_root(cx, &root);
    cx.update(|window, _| window.activate_window());
    let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
    let a = root.join("a.rs");
    cx.update(|window, cx| pane.update(cx, |pane, cx| pane.open(a.clone(), window, cx)));
    draw(cx);
    // One diagnostic a row, in `HREFS`' order.
    let row = text.len() / HREFS.len();
    let diagnostics = HREFS
        .iter()
        .enumerate()
        .map(|(ix, (href, _))| {
            let diagnostic = Diagnostic {
                source: Some("rustc".into()),
                code: Some("E0308".into()),
                code_href: Some((*href).into()),
                ..Diagnostic::new(Severity::Error, "mismatched types")
            };
            let beta = ix * row + 4;
            (beta..beta + 4, diagnostic)
        })
        .collect();
    workbench.update(cx, |workbench, cx| {
        workbench.set_diagnostics_for_audit(&a, diagnostics, cx)
    });
    let panel = panel_of(&workbench, cx);
    workbench.update(cx, |workbench, cx| workbench.sync_problems(cx));
    cx.update(|window, cx| window.focus(&workbench.focus_handle(cx), cx));
    let run = RunCommand(
        Invocation::of("problems.show")
            .unwrap()
            .context(ContextStack::new().with(ContextFrame::new("workbench"))),
    );
    cx.update(|window, cx| window.dispatch_action(Box::new(run), cx));
    draw(cx);

    let mut opened = None;
    for (href, web) in HREFS {
        cx.simulate_keystrokes("down");
        draw(cx);
        let shown = panel
            .read_with(cx, |panel, _| panel.drawn_detail())
            .expect("the pane shows");
        assert_eq!(shown.code.as_deref(), Some("E0308"));
        assert_eq!(shown.linked, web, "{href}");
        // A click on the code, the pane's first text, past its padding.
        let bounds = cx.debug_bounds(DETAIL_SELECTOR).expect("the pane is drawn");
        cx.simulate_click(
            bounds.origin + point(px(20.), px(14.)),
            Modifiers::default(),
        );
        draw(cx);
        // The last URL opened stays: a plain code's click leaves it.
        if web {
            opened = Some(href.to_owned());
        }
        assert_eq!(cx.opened_url(), opened, "{href}");
    }
}
