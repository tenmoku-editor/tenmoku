// SPDX-License-Identifier: Apache-2.0

use gpui::{
    AnyView, App, AppContext as _, Context, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, Window, div, prelude::FluentBuilder as _, px,
};

use kiln_l10n::tr;

use crate::{ActiveTheme as _, UiTheme};

/// A small label shown on hover, and a muted shortcut after it if there is
/// one, such as `Search ⇧⌘F`. Built by GPUI's `.tooltip(…)`, which shows it
/// after its default 500 ms delay.
pub struct Tooltip {
    label: SharedString,
    shortcut: Option<SharedString>,
}

impl Tooltip {
    /// Its colours come from `cx.theme()` as it renders. `_theme` is
    /// ignored: deprecated, kept so callers that pass a [`UiTheme`] build.
    pub fn new(
        label: impl Into<SharedString>,
        shortcut: Option<impl Into<SharedString>>,
        _theme: &UiTheme,
    ) -> Self {
        Self {
            label: label.into(),
            shortcut: shortcut.map(Into::into),
        }
    }

    /// The label, then the shortcut after a space if there is one.
    pub fn text(&self) -> String {
        match &self.shortcut {
            Some(shortcut) => tr!(
                "kiln-ui-tooltip-with-shortcut",
                label = &self.label,
                shortcut = shortcut
            )
            .to_string(),
            None => self.label.to_string(),
        }
    }
}

/// Builds a [`Tooltip`] showing `text`, for GPUI's `.tooltip(…)` or a
/// kiln-ui button's: `.tooltip(tooltip_text(text))`.
pub fn tooltip_text(
    text: impl Into<SharedString>,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    tooltip_with_shortcut(text, None::<SharedString>)
}

/// Builds a [`Tooltip`] showing `text`, then `shortcut` muted after it if
/// there is one, for GPUI's `.tooltip(…)` or a kiln-ui button's.
pub fn tooltip_with_shortcut(
    text: impl Into<SharedString>,
    shortcut: Option<impl Into<SharedString>>,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let label = text.into();
    let shortcut: Option<SharedString> = shortcut.map(Into::into);
    move |_, cx| {
        let tooltip = Tooltip {
            label: label.clone(),
            shortcut: shortcut.clone(),
        };
        cx.new(|_| tooltip).into()
    }
}

/// Like [`tooltip_with_shortcut`], but looks the shortcut up each time the
/// tooltip shows, so a rebound key shows at once, and hands the shown text
/// (`Search ⇧⌘F`) to `shown`. Pass `|_| {}` to record nothing.
pub fn tooltip_with_live_shortcut<S: Into<SharedString>>(
    text: impl Into<SharedString>,
    shortcut: impl Fn(&App) -> Option<S> + 'static,
    shown: impl Fn(String) + 'static,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let label = text.into();
    move |_, cx| {
        let tooltip = Tooltip {
            label: label.clone(),
            shortcut: shortcut(cx).map(Into::into),
        };
        shown(tooltip.text());
        cx.new(|_| tooltip).into()
    }
}

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = &cx.theme().colors;
        let muted = colors.text.muted;
        div()
            .flex()
            .gap_2()
            .px_2()
            .py_1()
            .rounded_sm()
            .bg(colors.surface.panel)
            .border_1()
            .border_color(colors.border.default)
            .text_size(px(12.))
            .text_color(colors.tab.active_text)
            .child(self.label.clone())
            .when_some(self.shortcut.clone(), |tooltip, shortcut| {
                tooltip.child(div().text_color(muted).child(shortcut))
            })
    }
}
