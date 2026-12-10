// SPDX-License-Identifier: Apache-2.0

use gpui::{
    AnyElement, App, FocusHandle, InteractiveElement as _, IntoElement, ParentElement as _,
    RenderOnce, SharedString, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};

use crate::{ActiveTheme as _, ROW_HEIGHT, Role, UiTheme, node};

/// The palette's width, or the window's less a margin if that's narrower.
pub const PALETTE_WIDTH: gpui::Pixels = px(600.);

/// A palette over the window: a box centred near the top with an input, a
/// status line and a list. It fills its positioned parent, catching mouse
/// events only on the box.
///
/// To a screen reader the box is a `Dialog` and the list a `ListBox`, both
/// named by [`PaletteFrame::name`]; the list's rows are its options
/// ([`crate::RowState::option`]). A palette without a query, such as a
/// tab switcher, puts focus on the box itself
/// ([`PaletteFrame::track_focus`]), so its selected row can be the active
/// descendant.
#[derive(IntoElement)]
pub struct PaletteFrame {
    name: SharedString,
    focus: Option<FocusHandle>,
    input: Option<AnyElement>,
    status: Option<SharedString>,
    list: Option<AnyElement>,
    preview: Option<AnyElement>,
}

impl PaletteFrame {
    /// The most rows of the list's height a preview takes.
    pub const PREVIEW_ROWS: usize = 12;

    /// Its colours come from `cx.theme()` as it renders. `_theme` is
    /// ignored: deprecated, kept so callers that pass a [`UiTheme`] build.
    pub fn new(_theme: &UiTheme) -> Self {
        Self {
            name: SharedString::default(),
            focus: None,
            input: None,
            status: None,
            list: None,
            preview: None,
        }
    }

    /// Its name to a screen reader: the palette's title, or its query's
    /// placeholder ("Go to file…").
    pub fn name(mut self, name: impl Into<SharedString>) -> Self {
        self.name = name.into();
        self
    }

    /// Makes the box the element that tracks `focus`, for a palette whose
    /// keys go to the box rather than to an input in it.
    pub fn track_focus(mut self, focus: &FocusHandle) -> Self {
        self.focus = Some(focus.clone());
        self
    }

    pub fn input(mut self, input: impl IntoElement) -> Self {
        self.input = Some(input.into_any_element());
        self
    }

    pub fn status(mut self, status: impl Into<SharedString>) -> Self {
        self.status = Some(status.into());
        self
    }

    pub fn list(mut self, list: impl IntoElement) -> Self {
        self.list = Some(list.into_any_element());
        self
    }

    /// A region under the list, set off by the palette's divider: a
    /// preview of the selected row. Its height is capped at
    /// [`PaletteFrame::PREVIEW_ROWS`] rows of the list; what doesn't fit is
    /// clipped, not scrolled. Drawn only when set.
    pub fn preview(mut self, preview: impl IntoElement) -> Self {
        self.preview = Some(preview.into_any_element());
        self
    }
}

impl RenderOnce for PaletteFrame {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = cx.theme().colors;
        let (border, muted) = (colors.border.default, colors.text.muted);
        let name = self.name.clone();
        let dialog = node(div().id("kiln-palette"), window, cx, Role::Dialog, name);
        let list = self.list.map(|list| {
            let id = div().id("kiln-palette-list");
            node(id, window, cx, Role::ListBox, self.name).child(list)
        });
        let palette = dialog
            .when_some(self.focus, |palette, focus| palette.track_focus(&focus))
            .occlude()
            .w(PALETTE_WIDTH)
            .max_w_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(colors.surface.panel)
            .border_1()
            .border_color(border)
            .rounded_md()
            .shadow_lg()
            .text_color(colors.text.primary)
            .text_size(px(12.))
            .when_some(self.input, |palette, input| {
                palette.child(div().border_b_1().border_color(border).child(input))
            })
            .when_some(self.status, |palette, status| {
                palette.child(div().px_3().py_1().text_color(muted).child(status))
            })
            .when_some(list, |palette, list| palette.child(list))
            .when_some(self.preview, |palette, preview| {
                palette.child(
                    div()
                        .border_t_1()
                        .border_color(border)
                        .px_3()
                        .py_1()
                        .max_h(ROW_HEIGHT * Self::PREVIEW_ROWS as f32)
                        .overflow_hidden()
                        .child(preview),
                )
            });
        div()
            .absolute()
            .inset_0()
            .flex()
            .justify_center()
            .items_start()
            .px_4()
            .pt(px(48.))
            .child(palette)
    }
}
