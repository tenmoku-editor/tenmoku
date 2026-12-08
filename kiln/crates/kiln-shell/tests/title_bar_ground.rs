// SPDX-License-Identifier: Apache-2.0

//! The unified title bar's ground: a host's fill for the bar and a 1 px
//! edge inside it along its bottom, read each time the bar renders so a
//! theme change recolours it; with none, the bar is on `surface.chrome` as
//! it always was, with no edge.

use std::rc::Rc;

use gpui::{Bounds, Hsla, Pixels, TestAppContext, VisualTestContext, px};
use kiln_platform::window_options::TITLE_BAR_HEIGHT;
use kiln_shell::{Shell, TitleBarGround, TitleBarGroundFn};
use kiln_ui::{ActiveTheme as _, Theme, set_theme};

/// Each quad the last frame painted, by its bounds in window pixels, with
/// the solid colour it's filled with.
fn painted(cx: &mut VisualTestContext) -> Vec<(Bounds<Pixels>, Hsla)> {
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.update(|window, _| {
        let scale = window.scale_factor();
        let px_of = |scaled: gpui::ScaledPixels| px(scaled.0 / scale);
        window
            .painted_quads()
            .into_iter()
            .filter_map(|quad| {
                let fill = quad.background.as_solid()?;
                let bounds = Bounds::new(
                    gpui::point(px_of(quad.bounds.origin.x), px_of(quad.bounds.origin.y)),
                    gpui::size(
                        px_of(quad.bounds.size.width),
                        px_of(quad.bounds.size.height),
                    ),
                );
                Some((bounds, fill))
            })
            .collect()
    })
}

fn near(a: Pixels, b: Pixels) -> bool {
    (a - b).abs() <= px(0.5)
}

/// A shell showing the unified title bar.
fn shell(cx: &mut TestAppContext) -> (gpui::Entity<Shell>, &mut VisualTestContext) {
    let (shell, cx) = cx.add_window_view(|window, cx| {
        let mut shell = Shell::new("app", window, cx);
        shell.set_title_bar(true, cx);
        shell.set_title("Notes", cx);
        shell
    });
    cx.run_until_parked();
    (shell, cx)
}

const EDGE: Hsla = Hsla {
    h: 0.08,
    s: 0.9,
    l: 0.45,
    a: 1.,
};

#[gpui::test]
fn a_ground_paints_fill_and_edge_inside_the_bar(cx: &mut TestAppContext) {
    let (shell, cx) = shell(cx);
    // The fill is the theme's, read as the bar renders.
    let ground: TitleBarGroundFn = Rc::new(|cx| {
        Some(TitleBarGround {
            fill: cx.theme().colors.accent.base,
            edge: EDGE,
        })
    });
    shell.update(cx, |shell, cx| shell.set_title_bar_ground(Some(ground), cx));
    cx.run_until_parked();

    let bar = cx.debug_bounds("title-bar").expect("the bar");
    assert_eq!(bar.size.height, TITLE_BAR_HEIGHT);
    let edge = cx.debug_bounds("title-bar-edge").expect("the edge");
    assert_eq!(edge.size.height, px(1.));
    assert_eq!(edge.size.width, bar.size.width);
    assert_eq!(edge.left(), bar.left());
    // Inside the bar, along its bottom.
    assert_eq!(edge.bottom(), bar.bottom());
    assert!(edge.top() >= bar.top());
    // The content below starts where the bar ends, as without a ground.
    assert_eq!(bar.bottom(), TITLE_BAR_HEIGHT);

    for theme in [Theme::dark(), Theme::light()] {
        let fill = theme.colors.accent.base;
        let chrome = theme.colors.surface.chrome;
        cx.update(|_, cx| set_theme(cx, theme));
        let quads = painted(cx);
        let filled = quads.iter().any(|(bounds, color)| {
            *color == fill
                && near(bounds.top(), bar.top())
                && near(bounds.size.height, bar.size.height)
                && near(bounds.size.width, bar.size.width)
        });
        assert!(filled, "the bar is on the ground's fill: {quads:?}");
        let edged = quads.iter().any(|(bounds, color)| {
            *color == EDGE
                && near(bounds.size.height, px(1.))
                && near(bounds.bottom(), bar.bottom())
                && near(bounds.size.width, bar.size.width)
        });
        assert!(edged, "the edge is drawn along the bar's bottom: {quads:?}");
        let on_chrome = quads.iter().any(|(bounds, color)| {
            *color == chrome && near(bounds.top(), bar.top()) && near(bounds.size.height, bar.size.height)
        });
        assert!(!on_chrome, "not on surface.chrome under a ground");
    }

    // A ground that gives none draws the bar as before.
    let none: TitleBarGroundFn = Rc::new(|_| None);
    shell.update(cx, |shell, cx| shell.set_title_bar_ground(Some(none), cx));
    cx.run_until_parked();
    assert_eq!(cx.debug_bounds("title-bar-edge"), None);
}

#[gpui::test]
fn no_ground_paints_the_chrome_as_before(cx: &mut TestAppContext) {
    let (_, cx) = shell(cx);
    let bar = cx.debug_bounds("title-bar").expect("the bar");
    assert_eq!(bar.size.height, TITLE_BAR_HEIGHT);
    assert_eq!(cx.debug_bounds("title-bar-edge"), None);
    let chrome = cx.update(|_, cx| cx.theme().colors.surface.chrome);
    let quads = painted(cx);
    let on_chrome = quads.iter().any(|(bounds, color)| {
        *color == chrome
            && near(bounds.top(), bar.top())
            && near(bounds.size.height, bar.size.height)
            && near(bounds.size.width, bar.size.width)
    });
    assert!(on_chrome, "the bar is on surface.chrome: {quads:?}");
    // Nothing a pixel tall along its bottom.
    let edged = quads.iter().any(|(bounds, _)| {
        near(bounds.size.height, px(1.)) && near(bounds.bottom(), bar.bottom())
    });
    assert!(!edged, "no edge: {quads:?}");
}
