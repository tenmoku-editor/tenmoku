// SPDX-License-Identifier: Apache-2.0

//! What floats over content stands off it: the palette, a menu panel and a
//! prompt draw the overlay fill, `surface.raised`, with a `border.control`
//! edge and the float shadow, and a tooltip the fill and edge alone, in
//! the bundled dark and light themes and both at high contrast.

use gpui::{
    AnyView, BoxShadow, Context, IntoElement, ParentElement as _, PromptButton, PromptLevel,
    Render, TestAppContext, VisualTestContext, Window, div, point, px,
};

use super::{draw, take_floats};
use crate::{
    ActiveTheme as _, MenuEntry, MenuPanel, PaletteFrame, SHADOW_FLOAT, Theme, ThemeData, UiTheme,
    prompt_renderer, set_theme, tooltip_text,
};

/// A palette, a menu panel and a tooltip, side by side.
struct Overlays {
    tooltip: AnyView,
}

impl Render for Overlays {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let ui = UiTheme::default_dark();
        let entries = vec![MenuEntry::Item {
            title: "Copy".into(),
            shortcut: None,
        }];
        div()
            .child(PaletteFrame::new(&ui).name("Go to line"))
            .child(MenuPanel::new(entries, &ui))
            .child(self.tooltip.clone())
    }
}

/// The float shadow as the design gives it, from `SHADOW_FLOAT`: 0 12 32
/// in black at `alpha`.
fn float_shadow_at(alpha: f32) -> BoxShadow {
    BoxShadow {
        color: gpui::hsla(0., 0., 0., alpha),
        offset: point(px(0.), SHADOW_FLOAT.y),
        blur_radius: SHADOW_FLOAT.blur,
        spread_radius: px(0.),
        inset: false,
    }
}

/// The overlays with a prompt open over them, in a fresh window.
fn overlays(cx: &mut TestAppContext) -> &mut VisualTestContext {
    cx.update(|cx| cx.set_prompt_builder(prompt_renderer));
    let (_, cx) = cx.add_window_view(|window, cx| Overlays {
        tooltip: tooltip_text("Search")(window, cx),
    });
    let buttons = [PromptButton::ok("Trust"), PromptButton::cancel("Don't")];
    // The answer never comes: the window goes with the test.
    let _answer =
        cx.update(|window, cx| window.prompt(PromptLevel::Warning, "Trust?", None, &buttons, cx));
    draw(cx);
    cx
}

#[gpui::test]
fn overlays_draw_the_raised_surface_with_a_control_edge_and_the_float_shadow(
    cx: &mut TestAppContext,
) {
    let cx = overlays(cx);
    let themes = [
        ("Kiln Dark", ThemeData::dark().clone(), SHADOW_FLOAT.strong),
        ("Kiln Light", ThemeData::light().clone(), SHADOW_FLOAT.weak),
        (
            "Kiln Dark, high contrast",
            ThemeData::dark().high_contrast(),
            SHADOW_FLOAT.strong,
        ),
        (
            "Kiln Light, high contrast",
            ThemeData::light().high_contrast(),
            SHADOW_FLOAT.weak,
        ),
    ];
    for (theme, data, alpha) in themes {
        cx.update(|_, cx| set_theme(cx, Theme::new(data)));
        take_floats();
        cx.update(|window, _| window.refresh());
        draw(cx);
        let floats = take_floats();
        let colors = cx.update(|_, cx| cx.theme().colors);
        for (who, shadows) in [
            ("palette-frame", vec![float_shadow_at(alpha)]),
            ("menu-panel", vec![float_shadow_at(alpha)]),
            ("prompt", vec![float_shadow_at(alpha)]),
            ("tooltip", vec![]),
        ] {
            let drawn = floats.iter().rev().find(|(name, ..)| *name == who);
            let look = drawn.map(|(_, fill, edge, shadows)| (*fill, *edge, shadows.clone()));
            assert_eq!(
                look,
                Some((colors.surface.raised, colors.border.control, shadows)),
                "assertion: in {theme}, {who} is drawn on surface.raised with a border.control \
                 edge and {}",
                match who {
                    "tooltip" => "no shadow",
                    _ => "the float shadow",
                },
            );
        }
    }
}
