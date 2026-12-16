//! A one-row prompt for typed text, as a [`Picker`]: the query is the
//! answer, and the one row says what Enter does with it. What that is, is
//! the [`Answer`].

use gpui::{
    AnyElement, App, Context, FocusHandle, IntoElement as _, ParentElement as _, SharedString,
    Styled as _, Window, div,
};

use crate::picker::{Picker, PickerDelegate};

/// What a [`NamePrompt`] does with the text typed into it.
pub(crate) trait Answer: Sized + 'static {
    /// The row's id.
    fn id(&self) -> &'static str;

    /// The row's text for the query `typed`.
    fn label(&self, typed: &str) -> SharedString;

    /// Whether Enter takes `typed`. The row is drawn muted while it
    /// doesn't.
    fn accepts(&self, _typed: &str) -> bool {
        true
    }

    /// Takes `typed`, which it [accepts](Answer::accepts).
    fn confirm(
        &mut self,
        typed: &str,
        window: &mut Window,
        cx: &mut Context<Picker<NamePrompt<Self>>>,
    );

    fn dismissed(&mut self, _window: &mut Window, _cx: &mut App) {}

    fn status(&self) -> Option<SharedString> {
        None
    }

    /// Whether the row is as wide as the picker, its text cut short.
    fn fills_width(&self) -> bool {
        true
    }
}

pub(crate) struct NamePrompt<A> {
    pub(crate) answer: A,
    /// The query, as typed.
    typed: String,
    /// Focused again as it closes, if given.
    previous_focus: Option<FocusHandle>,
}

impl<A: Answer> NamePrompt<A> {
    pub(crate) fn asking(answer: A, previous_focus: Option<FocusHandle>) -> Self {
        Self {
            answer,
            typed: String::new(),
            previous_focus,
        }
    }

    /// Holds `text` as the query typed: for a caller that fills the input,
    /// as showing the picker takes the empty query.
    pub(crate) fn typed(&mut self, text: &str) {
        self.typed = text.to_owned();
    }

    fn restore_focus(&mut self, window: &mut Window, cx: &mut App) {
        if let Some(focus) = self.previous_focus.take() {
            window.focus(&focus, cx);
        }
    }
}

impl<A: Answer> PickerDelegate for NamePrompt<A> {
    fn update_matches(&mut self, query: String, cx: &mut Context<Picker<Self>>) {
        self.typed = query;
        cx.notify();
        let picker = cx.entity();
        // `Picker::matches_updated` borrows the picker, which is being
        // updated now.
        cx.defer(move |cx| picker.update(cx, |picker, cx| picker.matches_updated(true, cx)));
    }

    fn match_count(&self) -> usize {
        1
    }

    fn match_id(&self, _: usize) -> SharedString {
        self.answer.id().into()
    }

    fn render_match(&self, _: usize, _: bool, cx: &App) -> AnyElement {
        let mut row = div();
        if self.answer.fills_width() {
            row = row.truncate();
        }
        if !self.answer.accepts(&self.typed) {
            row = row.text_color(fe_ui::ui_theme(cx).muted_text);
        }
        row.child(self.answer.label(&self.typed)).into_any_element()
    }

    fn match_label(&self, _: usize, _: &App) -> SharedString {
        self.answer.label(&self.typed)
    }

    fn confirm(&mut self, _: usize, window: &mut Window, cx: &mut Context<Picker<Self>>) -> bool {
        if !self.answer.accepts(&self.typed) {
            return false;
        }
        self.restore_focus(window, cx);
        self.answer.confirm(&self.typed, window, cx);
        true
    }

    fn dismissed(&mut self, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        self.restore_focus(window, cx);
        self.answer.dismissed(window, cx);
    }

    fn status(&self) -> Option<SharedString> {
        self.answer.status()
    }

    fn rows_fill_width(&self) -> bool {
        self.answer.fills_width()
    }
}
