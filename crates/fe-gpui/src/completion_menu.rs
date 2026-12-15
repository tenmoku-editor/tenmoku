//! The completion menu (docs/decisions/lsp-client.md §7, "Completion"):
//! what the view's [`CompletionProvider`] (a language server, say) offers
//! at the caret, below the word being typed, filtered by it through
//! fe-editor's [`CompletionSession`].
//!
//! - **Opening.** `editor.trigger_completion` (`ctrl-space`) asks at the
//!   caret, and so does typing one of the provider's trigger characters,
//!   and typing a word, once a short delay passes ([`auto`], quick
//!   suggestions). The menu shows once an answer with items lands; an
//!   answer with none (a timeout, say) closes it. Asking again replaces the
//!   request.
//! - **Words.** The words of the buffer and of the other open buffers in
//!   its language follow the provider's items, those it didn't offer, or
//!   stand alone without a provider ([`words`]), as
//!   `editor.completion.words` says.
//! - **Typing** word characters narrows it. Cutting the word back past
//!   where it was asked, or typing more into an incomplete list, asks
//!   again, the menu staying as it was until the answer.
//! - **Keys**, in the `completion` key context while it shows:
//!   `completion.select_prev` and `select_next`, `completion.accept` and
//!   `completion.dismiss`. `escape`, or the caret leaving the word, closes
//!   it without editing. `enter` on a menu that opened by itself, its
//!   selection not moved, types its new line instead and closes it, as
//!   `editor.completion.accept_on_enter` says.
//! - **Vim's keyword completion** (`<C-n>`, `<C-p>`) shows its candidates in
//!   the same rows, label only, the current one selected, at the typed
//!   text's start. It asks the provider nothing, closes a language
//!   server's menu, and sets no key context: its keys stay vim's.
//! - **Rows.** Each shows the item's label and label detail, its detail and
//!   its kind. It goes below the word, or above it where there's more room,
//!   and only the rows that fit there are built, [`MAX_ROWS`] at most,
//!   scrolled to keep the selection in view. The selected item is resolved, and its
//!   documentation shows beside the rows once it arrives.

use std::{collections::HashSet, future::Future, pin::Pin, rc::Rc};

use fe_buffer::{BufferId, Version};
use fe_command::ContextStack;
use fe_editor::completion::{CompletionItem, CompletionList, CompletionSession, CompletionTrigger};
use fe_vim::KeywordCompletion;
use gpui::{
    AnyElement, AvailableSpace, Context, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Point, SharedString, StatefulInteractiveElement as _, Styled as _,
    Task, Window, anchored, canvas, deferred, div, px,
};

use crate::{
    EditorView,
    hover::{Block, Fade, faded, markdown_blocks},
};

mod auto;
mod words;

pub(crate) use auto::Auto;
pub(crate) use words::register as register_words;

/// `ctrl-space`: asks for completions at the caret.
pub const TRIGGER: &str = "editor.trigger_completion";
pub const SELECT_PREV: &str = "completion.select_prev";
pub const SELECT_NEXT: &str = "completion.select_next";
pub const ACCEPT: &str = "completion.accept";
pub const DISMISS: &str = "completion.dismiss";

/// The key context the menu's keys are bound in while it shows.
pub const KEY_CONTEXT: &str = "completion";

/// The most rows the menu shows, and builds, at once.
pub(crate) const MAX_ROWS: usize = 12;

/// A [`CompletionProvider`]'s answer to come: `None` for nothing to offer,
/// whatever the reason. Dropping it should cancel the work.
pub type CompletionFuture = Pin<Box<dyn Future<Output = Option<CompletionList>>>>;

/// An item, resolved, or as it was if it can't be.
pub type ResolveFuture = Pin<Box<dyn Future<Output = CompletionItem>>>;

/// Where a view's completions come from, set by its host
/// ([`EditorView::set_completion_provider`]): fe-gpui knows nothing of
/// language servers.
pub trait CompletionProvider {
    /// The characters that ask for completions when typed in `buffer`.
    fn trigger_characters(&self, buffer: BufferId) -> Vec<String>;

    /// What to offer at byte `offset` of `buffer`, at its `version`, with
    /// edits in that version.
    fn completions(
        &self,
        buffer: BufferId,
        version: Version,
        offset: usize,
        trigger: CompletionTrigger,
    ) -> CompletionFuture;

    /// Whether `text`, about to be typed with the menu open on `items`,
    /// asks again should it end the menu's session, as a char of no word
    /// does: for an item made from more than the word, such as an
    /// abbreviation with operators in it.
    fn asks_again(&self, items: &[CompletionItem], text: &str) -> bool {
        let _ = (items, text);
        false
    }

    /// `item` with its documentation and detail filled in.
    fn resolve(&self, item: CompletionItem) -> ResolveFuture;

    /// Runs `item`'s command, which isn't one of the editor's, after its
    /// edit is applied.
    fn run_command(&self, item: CompletionItem) {
        let _ = item;
    }
}

/// The client command that asks for completions again.
const TRIGGER_SUGGEST: &str = "editor.action.triggerSuggest";
/// The client command that asks for signature help.
const TRIGGER_PARAMETER_HINTS: &str = "editor.action.triggerParameterHints";

/// The menu: its session, or one with no items while the first answer is
/// awaited.
pub(crate) struct Menu {
    session: CompletionSession,
    /// The version and caret last asked at.
    asked: (Version, usize),
    /// The first row shown: an index into the session's matches.
    top: usize,
    /// The items resolved so far, and the one resolving.
    resolved: HashSet<usize>,
    resolving: Option<(usize, Task<()>)>,
    /// The request in flight, if any: dropping it cancels it.
    request: Option<Task<()>>,
    /// Where it goes, as the frame being drawn lays its word out.
    place: Option<Place>,
    /// Its bounds, as the frame being drawn has laid it out.
    laid_out: Option<gpui::Bounds<Pixels>>,
    /// Its fade in, from the first frame that draws it: refiltering,
    /// moving the selection and a new answer keep it.
    fade: Fade,
    /// The opacity the frame being drawn draws it at.
    opacity: f32,
    /// Vim's keyword completion this shows in place of an answer, if it
    /// does: its candidates are the rows, and the menu takes no keys.
    keyword: Option<KeywordCompletion>,
    /// Counts the lists it has shown: each answer, and each refilter as the
    /// text changes, makes a new one, for a screen reader to be told the
    /// selection after ([`crate::view::a11y_announce`]).
    list: u64,
    /// The text's version and the caret it last filtered for: moving the
    /// caret back within what was typed since the request refilters too.
    filtered: Option<(Version, usize)>,
    /// It opened by itself, as a word was typed ([`auto`]), not by
    /// `ctrl-space` or a trigger character.
    auto: bool,
    /// Its selection has been moved, by `completion.select_prev` or
    /// `select_next`.
    moved: bool,
    /// `completion.accept` ran where `enter` mustn't accept, and the
    /// keystroke that ran it is yet to say whether it was `enter`
    /// ([`EditorView::settle_held_accept`]).
    held: bool,
    /// The items of the menu this one asks again for
    /// ([`CompletionProvider::asks_again`]), while its answer is awaited:
    /// what the next char is judged by meanwhile.
    again: Vec<CompletionItem>,
}

/// What [`EditorView::ask_completion_again`] takes from the menu before the
/// text that ends it is typed.
pub(crate) struct AskAgain {
    items: Vec<CompletionItem>,
    auto: bool,
    fade: Fade,
}

/// What a screen reader is told of the menu: see
/// [`EditorView::completion_spoken`].
pub(crate) struct CompletionSpoken<'a> {
    /// Which list, as [`Menu::list`] counts them.
    pub(crate) list: u64,
    /// How many items match the word.
    pub(crate) count: usize,
    pub(crate) selected: Option<usize>,
    /// The selected item's label, or the first match's with none selected.
    pub(crate) label: &'a str,
}

/// Where the menu goes: by its word's start, below it or, with more room
/// there, above it, with as many rows as fit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Place {
    /// The corner by the word, in window coordinates: the menu's top-left,
    /// or its bottom-left `above` the word.
    pub(crate) at: Point<Pixels>,
    pub(crate) above: bool,
    pub(crate) rows: usize,
    pub(crate) row_height: Pixels,
}

/// What the last frame's menu showed.
#[cfg(test)]
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Painted {
    /// Each row's label (with its label detail), detail and kind.
    pub(crate) rows: Vec<(String, String, String)>,
    /// The selected row, among those.
    pub(crate) selected: Option<usize>,
    pub(crate) documentation: Option<String>,
    pub(crate) place: Place,
    /// Its bounds as laid out, in window coordinates.
    pub(crate) bounds: Option<gpui::Bounds<Pixels>>,
}

impl Menu {
    fn new(
        session: CompletionSession,
        asked: (Version, usize),
        keyword: Option<KeywordCompletion>,
    ) -> Self {
        Menu {
            session,
            asked,
            top: 0,
            resolved: HashSet::new(),
            resolving: None,
            request: None,
            place: None,
            laid_out: None,
            fade: Fade::default(),
            opacity: 1.,
            keyword,
            list: 0,
            filtered: None,
            auto: false,
            moved: false,
            held: false,
            again: Vec::new(),
        }
    }
}

impl EditorView {
    /// Sets where completions come from, or none. A menu open on the last
    /// one's answer goes.
    pub fn set_completion_provider(&mut self, provider: Option<Rc<dyn CompletionProvider>>) {
        self.completion_provider = provider;
        self.completion = None;
    }

    pub fn completion_provider(&self) -> Option<&Rc<dyn CompletionProvider>> {
        self.completion_provider.as_ref()
    }

    /// The items matching the word while the menu shows, best first, as
    /// its rows list them.
    pub fn completion_matches(&self) -> Vec<CompletionItem> {
        match &self.completion {
            Some(menu) if self.completion_shown() => (menu.session.matches().iter())
                .map(|&ix| menu.session.items()[ix].clone())
                .collect(),
            _ => Vec::new(),
        }
    }

    /// Whether the menu shows having opened by itself as a word was typed
    /// ([`auto`]), not by `ctrl-space` or a trigger character.
    pub fn completion_opened_itself(&self) -> bool {
        self.completion_shown() && self.completion.as_ref().is_some_and(|menu| menu.auto)
    }

    /// Whether the menu shows: there's an answer with items matching the
    /// word.
    pub fn completion_shown(&self) -> bool {
        (self.completion.as_ref())
            .is_some_and(|menu| menu.keyword.is_none() && !menu.session.matches().is_empty())
    }

    /// What a screen reader is told of the menu while it shows
    /// ([`crate::view::a11y_announce`]). `None` while it doesn't show, and
    /// for vim's keyword completion, whose candidates are typed into the
    /// text.
    pub(crate) fn completion_spoken(&self) -> Option<CompletionSpoken<'_>> {
        let menu = self
            .completion
            .as_ref()
            .filter(|_| self.completion_shown())?;
        let matches = menu.session.matches();
        let selected = menu.session.selected();
        let label = &menu.session.items()[selected.or(matches.first().copied())?].label;
        Some(CompletionSpoken {
            list: menu.list,
            count: matches.len(),
            selected,
            label,
        })
    }

    /// Before `text` is typed: what to ask again with after it, if a menu
    /// shows, or awaits its answer to asking again, and the provider says so
    /// ([`CompletionProvider::asks_again`]).
    pub(crate) fn completion_to_ask_again(&self, text: &str) -> Option<AskAgain> {
        let menu = (self.completion.as_ref()).filter(|menu| menu.keyword.is_none())?;
        let items = match menu.session.items() {
            [] => &menu.again,
            items => items,
        };
        let asks = !items.is_empty()
            && (self.completion_provider.as_ref())
                .is_some_and(|provider| provider.asks_again(items, text));
        asks.then(|| AskAgain {
            items: items.to_vec(),
            auto: menu.auto,
            fade: menu.fade,
        })
    }

    /// The text of [`Self::completion_to_ask_again`] typed: a session it
    /// didn't end goes on, and otherwise the same menu is asked again, as
    /// the user asks.
    pub(crate) fn ask_completion_again(&mut self, again: AskAgain, cx: &mut Context<Self>) {
        self.close_completion(cx);
        self.ask_completion(CompletionTrigger::Invoked, again.auto, cx);
        if let Some(menu) = &mut self.completion {
            menu.fade = again.fade;
            menu.again = again.items;
        }
    }

    /// Asks the provider for completions at the caret, outside vim's
    /// modes that take no text, as the user does.
    pub(crate) fn trigger_completion(
        &mut self,
        trigger: CompletionTrigger,
        cx: &mut Context<Self>,
    ) {
        self.ask_completion(trigger, false, cx);
    }

    /// Asks the provider, and for the words ([`words`]), for completions
    /// at the caret, outside vim's modes that take no text: by itself
    /// ([`auto`]) if `auto`, which a menu open already keeps only if it
    /// opened so too.
    pub(crate) fn ask_completion(
        &mut self,
        trigger: CompletionTrigger,
        auto: bool,
        cx: &mut Context<Self>,
    ) {
        self.sync_vim(cx);
        self.drop_pending_completion();
        if !self.accepts_text() {
            return;
        }
        let provider = self.completion_provider.clone();
        let words = self.ask_words(&trigger, cx);
        if provider.is_none() && words.is_none() {
            return;
        }
        let snapshot = self.model.snapshot().clone();
        let offset = self.model.primary_selection().head();
        let version = snapshot.version();
        let reply = (provider.as_ref())
            .map(|provider| provider.completions(snapshot.id(), version, offset, trigger));
        let base = snapshot.clone();
        let request = cx.spawn(async move |view, cx| {
            let list = match reply {
                Some(reply) => reply.await,
                None => None,
            };
            let words = match words {
                Some(words) => words.await,
                None => Vec::new(),
            };
            let list = fe_editor::word_completion::merge_words(list, words);
            view.update(cx, |view, cx| {
                view.completions_landed(base, offset, list, cx)
            })
            .ok();
        });
        if (self.completion.as_ref()).is_some_and(|menu| menu.keyword.is_some()) {
            self.completion = None;
        }
        let fresh = self.completion.is_none();
        let menu = self.completion.get_or_insert_with(|| {
            Menu::new(
                CompletionSession::new(snapshot, offset, CompletionList::default()),
                (version, offset),
                None,
            )
        });
        menu.auto = auto && (fresh || menu.auto);
        menu.asked = (version, offset);
        menu.request = Some(request);
    }

    /// Typing `text` asks for completions if it ends with a trigger
    /// character, and otherwise for a quick suggestion once the delay
    /// passes ([`auto`]). Anything typed drops the one waiting.
    pub(crate) fn completion_typed(&mut self, text: &str, cx: &mut Context<Self>) {
        self.drop_pending_completion();
        let buffer = self.model.buffer().id();
        let trigger = (self.completion_provider.as_ref()).and_then(|provider| {
            (provider.trigger_characters(buffer).into_iter())
                .find(|trigger| !trigger.is_empty() && text.ends_with(trigger.as_str()))
        });
        match trigger {
            Some(trigger) => self.trigger_completion(CompletionTrigger::Character(trigger), cx),
            None => self.schedule_quick_suggestion(text, cx),
        }
    }

    fn completions_landed(
        &mut self,
        base: fe_buffer::BufferSnapshot,
        offset: usize,
        list: Option<CompletionList>,
        cx: &mut Context<Self>,
    ) {
        self.sync_vim(cx);
        let accepts_text = self.accepts_text();
        let composing = self.composition().is_some();
        let Some(menu) = &mut self.completion else {
            return;
        };
        if menu.keyword.is_some() {
            return;
        }
        menu.request = None;
        // Asked for by itself, it doesn't open over a composition.
        if composing && menu.auto {
            self.close_completion(cx);
            return;
        }
        // Nothing, a timeout among others, closes it, even over items an
        // earlier answer gave.
        let Some(list) = list.filter(|list| accepts_text && !list.items.is_empty()) else {
            self.close_completion(cx);
            return;
        };
        let mut session = CompletionSession::new(base, offset, list);
        if !session.update(&self.model) {
            self.close_completion(cx);
            return;
        }
        // The selected item stays selected if it's offered again.
        let selected = (menu.session.selected()).map(|ix| menu.session.items()[ix].label.clone());
        let again = (session.matches().iter())
            .find(|&&ix| Some(&session.items()[ix].label) == selected.as_ref())
            .copied();
        if let Some(ix) = again {
            session.select(ix);
        }
        menu.session = session;
        menu.again.clear();
        menu.top = 0;
        menu.resolved.clear();
        menu.resolving = None;
        menu.list += 1;
        menu.filtered = Some((
            self.model.snapshot().version(),
            self.model.primary_selection().head(),
        ));
        // Typed into while it was awaited: an incomplete list asks again.
        self.sync_completion(cx);
    }

    /// After anything that may have moved the caret or changed the text:
    /// narrows the menu to the word typed, closes it once the session is
    /// over ([`CompletionSession::update`]) or vim has left insert mode,
    /// and asks again for more as an incomplete list is typed into.
    pub(crate) fn sync_completion(&mut self, cx: &mut Context<Self>) {
        self.sync_vim(cx);
        self.drop_moved_pending_completion();
        let accepts_text = self.accepts_text();
        let Some(menu) = &mut self.completion else {
            return;
        };
        if menu.keyword.is_some() {
            cx.notify();
            return;
        }
        if !accepts_text || !menu.session.update(&self.model) {
            // Cut back, or moved within the word: ask again there, as it
            // was asked.
            let again = accepts_text && menu.session.may_ask_again(&self.model);
            let (auto, fade) = (menu.auto, menu.fade);
            self.close_completion(cx);
            if again {
                self.ask_completion(CompletionTrigger::Invoked, auto, cx);
                // The same menu, asked again as it's typed: it doesn't
                // fade in again.
                if let Some(menu) = &mut self.completion {
                    menu.fade = fade;
                }
            }
            return;
        }
        let now = (
            self.model.snapshot().version(),
            self.model.primary_selection().head(),
        );
        // Typed into, or the caret moved within the word, it has
        // refiltered.
        if menu.filtered != Some(now) {
            menu.filtered = Some(now);
            menu.list += 1;
        }
        if menu.asked != now && menu.session.is_incomplete() {
            let auto = menu.auto;
            self.ask_completion(CompletionTrigger::Incomplete, auto, cx);
        }
        self.scroll_to_selected();
        self.resolve_selected(cx);
        cx.notify();
    }

    /// Drops a menu whose session is over, for a frame about to set the
    /// key context: whatever moved the caret (a jump, a vim command, a
    /// drag) may not have synced it.
    pub(crate) fn drop_stale_completion(&mut self) {
        // Vim's keyword completion under way shows its candidates, over a
        // language server's menu, which it closes.
        if let Some(keyword) = self.keyword_completion() {
            let (top, place, fade) = match &self.completion {
                Some(menu) if menu.keyword.is_some() => (menu.top, menu.place, menu.fade),
                _ => (0, None, Fade::default()),
            };
            let snapshot = self.model.snapshot().clone();
            let at = self.model.primary_selection().head();
            let mut menu = Menu::new(
                CompletionSession::new(snapshot.clone(), at, CompletionList::default()),
                (snapshot.version(), at),
                Some(keyword),
            );
            (menu.top, menu.place, menu.fade) = (top, place, fade);
            self.completion = Some(menu);
            self.scroll_to_selected();
            return;
        }
        let accepts_text = self.accepts_text();
        // An input method composing has `enter` and `tab` to itself: a menu
        // that opened by itself, or awaits its answer to, goes, and so does
        // a quick suggestion waiting out its delay.
        let composing = self.composition().is_some();
        if composing {
            self.drop_pending_completion();
        }
        if (self.completion.as_ref()).is_some_and(|menu| {
            menu.keyword.is_some()
                || !accepts_text
                || composing && menu.auto
                || !menu.session.is_live(&self.model)
        }) {
            self.completion = None;
        }
    }

    /// Has `escape` close the menu, or drop the request a menu waits on,
    /// and a quick suggestion waiting out its delay, wherever it's pressed,
    /// and losing focus close it too. Each keystroke in the focused editor
    /// also drops a quick suggestion typed before the caret or text moved
    /// on, and settles an accept it held ([`Self::settle_held_accept`]): the keymap, matching first,
    /// has run `completion.accept` by then.
    pub(crate) fn close_completion_on_escape_and_blur(
        view: &mut EditorView,
        window: &mut gpui::Window,
        cx: &mut Context<EditorView>,
    ) {
        let this = cx.weak_entity();
        let escape = cx.intercept_keystrokes(move |event, window, cx| {
            let keystroke = &event.keystroke;
            if keystroke.key == "escape" {
                this.update(cx, |view, cx| {
                    view.drop_pending_completion();
                    view.close_completion(cx)
                })
                .ok();
                return;
            }
            let enter = keystroke.key == "enter" && keystroke.modifiers.number_of_modifiers() == 0;
            let retype = this
                .update(cx, |view, cx| {
                    if !view.focus.is_focused(window) {
                        return false;
                    }
                    // A key that moved the caret, or changed the text,
                    // drops a quick suggestion typed before it.
                    view.drop_moved_pending_completion();
                    view.settle_held_accept(enter, cx)
                })
                .unwrap_or(false);
            if retype {
                // The menu closed, `enter` is the editor's: a new line.
                window.dispatch_keystroke(keystroke.clone(), cx);
                cx.stop_propagation();
            }
        });
        let blur = cx.on_blur(&view.focus, window, |view, _, cx| {
            view.drop_pending_completion();
            view.close_completion(cx)
        });
        view.completion_subscriptions = vec![escape, blur];
    }

    pub(crate) fn close_completion(&mut self, cx: &mut Context<Self>) {
        if self.completion.take().is_some() {
            cx.notify();
        }
    }

    /// Runs one of the menu's commands, which the registry has dispatched.
    /// `true` if `command` is one.
    pub(crate) fn run_completion_command(&mut self, command: &str, cx: &mut Context<Self>) -> bool {
        match command {
            TRIGGER => self.trigger_completion(CompletionTrigger::Invoked, cx),
            SELECT_PREV | SELECT_NEXT => {
                self.drop_stale_completion();
                if let Some(menu) = &mut self.completion
                    && menu.keyword.is_none()
                {
                    menu.moved = true;
                    menu.session.select_next(command == SELECT_PREV);
                    self.scroll_to_selected();
                    self.resolve_selected(cx);
                    cx.notify();
                }
            }
            ACCEPT => {
                self.drop_stale_completion();
                if self.completion_shown() && !self.enter_accepts_completion() {
                    // Held for the keystroke that ran it, if one did, to
                    // say whether it was `enter`; else accepted once this
                    // dispatch is over.
                    if let Some(menu) = &mut self.completion {
                        menu.held = true;
                    }
                    let this = cx.weak_entity();
                    cx.defer(move |cx| {
                        this.update(cx, |view, cx| view.settle_held_accept(false, cx))
                            .ok();
                    });
                } else {
                    self.accept_completion(cx);
                }
            }
            DISMISS => self.close_completion(cx),
            _ => return false,
        }
        true
    }

    /// Settles a `completion.accept` held on a menu `enter` mustn't accept
    /// ([`Self::enter_accepts_completion`]), if there is one: for `enter`,
    /// closes the menu and returns `true`, for the keystroke to be typed
    /// again as the editor's; for anything else (`tab`, or no keystroke)
    /// accepts.
    fn settle_held_accept(&mut self, enter: bool, cx: &mut Context<Self>) -> bool {
        let Some(menu) = self.completion.as_mut().filter(|menu| menu.held) else {
            return false;
        };
        menu.held = false;
        if enter {
            self.close_completion(cx);
            return true;
        }
        self.accept_completion(cx);
        false
    }

    /// Closes the menu, applying its selected item, then runs the item's
    /// command.
    fn accept_completion(&mut self, cx: &mut Context<Self>) {
        let command = self.accept_selected(cx);
        self.run_accepted_command(command, cx);
    }

    /// Closes the menu, applying its selected item. The item, if it applied
    /// and has a command to run: see [`Self::run_accepted_command`].
    fn accept_selected(&mut self, cx: &mut Context<Self>) -> Option<CompletionItem> {
        let mut command = None;
        if let Some(menu) = self.completion.take()
            && menu.keyword.is_none()
        {
            // An edit inside an outer transaction (vim's insert session)
            // closes none, so what applied is read off the version.
            let before = self.model.snapshot().version();
            match menu.session.accept(&mut self.model) {
                Ok(_) if self.model.snapshot().version() != before => {
                    command = (menu.session.selected())
                        .and_then(|ix| menu.session.items().get(ix))
                        .filter(|item| item.command.is_some())
                        .cloned();
                }
                Ok(_) => {}
                Err(error) => log::debug!("completion not applied: {error}"),
            }
        }
        self.changed(cx);
        command
    }

    /// Runs the command of an accepted item.
    pub(crate) fn run_accepted_command(
        &mut self,
        item: Option<CompletionItem>,
        cx: &mut Context<Self>,
    ) {
        let Some(item) = item else {
            return;
        };
        match item.command.as_deref() {
            Some(TRIGGER_SUGGEST) => self.trigger_completion(CompletionTrigger::Invoked, cx),
            Some(TRIGGER_PARAMETER_HINTS) => {
                self.ask_signature_help(crate::signature_help::SignatureTrigger::Invoked, cx)
            }
            _ => {
                if let Some(provider) = self.completion_provider.clone() {
                    provider.run_command(item);
                }
            }
        }
    }

    /// Typing `text` while the menu shows: accepts the selected item, as
    /// `completion.accept` does, if `text` is one of its commit
    /// characters. The item's command, if it did and it has one, is left
    /// for [`Self::run_accepted_command`] once `text` is typed.
    pub(crate) fn commit_completion(
        &mut self,
        text: &str,
        cx: &mut Context<Self>,
    ) -> Option<CompletionItem> {
        self.drop_stale_completion();
        if !self.completion_shown() {
            return None;
        }
        let commits = (self.completion.as_ref()).is_some_and(|menu| {
            (menu.session.selected()).is_some_and(|ix| {
                menu.session.items()[ix]
                    .commit_characters
                    .iter()
                    .any(|c| c == text)
            })
        });
        if commits {
            return self.accept_selected(cx);
        }
        None
    }

    /// Scrolls the rows so the selected one shows.
    fn scroll_to_selected(&mut self) {
        let Some(menu) = &mut self.completion else {
            return;
        };
        let rows = menu.place.map_or(MAX_ROWS, |place| place.rows);
        let (count, selected) = match &menu.keyword {
            Some(keyword) => (keyword.candidates.len(), keyword.selected.unwrap_or(0)),
            None => (
                menu.session.matches().len(),
                menu.session.selected_match().unwrap_or(0),
            ),
        };
        menu.top = (menu.top.min(selected))
            .max((selected + 1).saturating_sub(rows))
            .min(count.saturating_sub(rows));
    }

    /// Asks the provider to resolve the selected item, once.
    fn resolve_selected(&mut self, cx: &mut Context<Self>) {
        let (Some(provider), Some(menu)) = (self.completion_provider.clone(), &mut self.completion)
        else {
            return;
        };
        let Some(ix) = menu.session.selected() else {
            return;
        };
        if menu.resolved.contains(&ix) || menu.resolving.as_ref().is_some_and(|(at, _)| *at == ix) {
            return;
        }
        let reply = provider.resolve(menu.session.items()[ix].clone());
        // Replaces the last one's, which dropping cancels.
        let task = cx.spawn(async move |view, cx| {
            let item = reply.await;
            view.update(cx, |view, cx| {
                let Some(menu) = &mut view.completion else {
                    return;
                };
                menu.resolving = None;
                menu.resolved.insert(ix);
                menu.session.set_item(ix, item);
                cx.notify();
            })
            .ok();
        });
        menu.resolving = Some((ix, task));
    }

    /// Where the word starts, for the frame being laid out to place the
    /// menu below, if it shows.
    pub(crate) fn completion_word_start(&self) -> Option<usize> {
        let menu = self.completion.as_ref()?;
        if let Some(keyword) = &menu.keyword {
            return (!keyword.candidates.is_empty()).then_some(keyword.typed.start);
        }
        (!menu.session.matches().is_empty()).then(|| menu.session.word_start_in(&self.model))
    }

    /// Places the menu by `word`, the bounds of its word's start in the
    /// frame being drawn, in a window of `viewport`, rows `row_height`
    /// apart: below the word, or above it with more room there, with as
    /// many rows as fit, up to [`MAX_ROWS`]. Closes it if the frame shows
    /// no word (scrolled out, or folded away), or no row fits: a menu not
    /// drawn mustn't take keys.
    pub(crate) fn place_completion(
        &mut self,
        word: Option<gpui::Bounds<Pixels>>,
        viewport: gpui::Size<Pixels>,
        row_height: Pixels,
        cx: &mut Context<Self>,
    ) {
        let Some(word) = word else {
            if self.completion_shown() {
                self.close_completion(cx);
            }
            return;
        };
        // The list's border, above and below.
        let border = px(2.);
        let (below, above) = (
            viewport.height - word.bottom() - border,
            word.top() - border,
        );
        let fit = |space: Pixels| (space / row_height).floor().max(0.) as usize;
        let place_above = fit(below) < MAX_ROWS && fit(above) > fit(below);
        let rows = fit(if place_above { above } else { below }).min(MAX_ROWS);
        // Not one row fits by the word: it can't show, nor take keys.
        if rows == 0 {
            self.close_completion(cx);
            return;
        }
        let Some(menu) = &mut self.completion else {
            return;
        };
        let at = match place_above {
            true => gpui::point(word.left(), word.top()),
            false => gpui::point(word.left(), word.bottom()),
        };
        menu.place = Some(Place {
            at,
            above: place_above,
            rows,
            row_height,
        });
        self.scroll_to_selected();
    }

    /// The bounds the frame being drawn has laid the menu out at, its
    /// documentation's included, in window coordinates, once its layer has
    /// laid it out ([`menu_layer`]).
    pub(crate) fn completion_bounds(&self) -> Option<gpui::Bounds<Pixels>> {
        self.completion.as_ref()?.laid_out
    }

    /// The menu as the last frame drew it, if it did: its bounds, its
    /// documentation's included, in window coordinates, and its opacity as
    /// it fades in.
    pub fn completion_drawn(&self) -> Option<(gpui::Bounds<Pixels>, f32)> {
        let menu = self.completion.as_ref()?;
        Some((menu.laid_out?, menu.opacity))
    }

    /// The menu, below the start of the word, if it shows and the frame
    /// being drawn has placed it.
    pub(crate) fn render_completion(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        #[cfg(test)]
        {
            self.painted_completion = None;
        }
        let menu = self.completion.as_mut()?;
        menu.laid_out = None;
        let menu = &*menu;
        let session = &menu.session;
        let place = menu.place?;
        let theme = &self.theme;
        let (rows, selected_row, documentation): (Vec<(String, String, String)>, _, _) =
            if let Some(keyword) = &menu.keyword {
                let end = (menu.top + place.rows).min(keyword.candidates.len());
                let shown = keyword.candidates.get(menu.top..end)?;
                let rows = (shown.iter())
                    .map(|label| (label.clone(), String::new(), String::new()))
                    .collect();
                let selected = keyword.selected.and_then(|ix| ix.checked_sub(menu.top));
                (rows, selected.filter(|&row| row < shown.len()), None)
            } else {
                if session.matches().is_empty() {
                    return None;
                }
                let selected = session.selected();
                let shown = &session.matches()
                    [menu.top..(menu.top + place.rows).min(session.matches().len())];
                let rows = (shown.iter())
                    .map(|&ix| {
                        let item = &session.items()[ix];
                        let label = item.label.clone() + item.label_detail.as_deref().unwrap_or("");
                        let detail = item.detail.clone().unwrap_or_default();
                        (label, detail, item.kind.clone().unwrap_or_default())
                    })
                    .collect();
                let selected_row = shown.iter().position(|&ix| Some(ix) == selected);
                let documentation = selected
                    .and_then(|ix| session.items()[ix].documentation.clone())
                    .filter(|text| !text.trim().is_empty());
                (rows, selected_row, documentation)
            };
        #[cfg(test)]
        {
            self.painted_completion = Some(Painted {
                rows: rows.clone(),
                selected: selected_row,
                documentation: documentation.clone(),
                place,
                bounds: None,
            });
        }
        let dim = theme.gutter_foreground;
        let ui_font = crate::ui_font_family(cx);
        let list = div()
            .flex()
            .flex_col()
            .min_w(px(240.))
            .max_w(px(480.))
            .children(
                rows.into_iter()
                    .enumerate()
                    .map(|(row, (label, detail, kind))| {
                        let mut row_div = div()
                            .h(place.row_height)
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_2()
                            .overflow_hidden()
                            .whitespace_nowrap();
                        if Some(row) == selected_row {
                            row_div = row_div.bg(theme.selection);
                        }
                        row_div
                            .child(div().font_weight(FontWeight::MEDIUM).child(label))
                            .child(
                                div()
                                    .flex_1()
                                    .overflow_hidden()
                                    .text_color(dim)
                                    .child(detail),
                            )
                            .child(
                                div()
                                    .text_color(dim)
                                    .font_family(ui_font.clone())
                                    .child(kind),
                            )
                    }),
            );
        let renderer = self.markdown_renderer.clone();
        let docs = documentation.map(|text| {
            let blocks: Vec<AnyElement> = match &renderer {
                // Its padding, left and right.
                Some(renderer) => {
                    let max_width = px(420.) - window.rem_size() * 0.5 * 2. - px(1.);
                    vec![renderer.render(&text, theme, max_width, window, cx)]
                }
                None => markdown_blocks(&text)
                    .into_iter()
                    .map(|block| {
                        let font: SharedString = match &block {
                            Block::Text(_) => ui_font.clone(),
                            Block::Code(_) => theme.font_family.clone(),
                        };
                        div()
                            .font_family(font)
                            .child(SharedString::from(block.text().to_owned()))
                            .into_any_element()
                    })
                    .collect(),
            };
            // The prose in the UI family, a renderer's too, inheriting it;
            // code sets its own.
            div()
                .id("completion-documentation")
                .font_family(ui_font.clone())
                .max_w(px(420.))
                .max_h(place.row_height * place.rows as f32)
                .overflow_y_scroll()
                .px_2()
                .flex()
                .flex_col()
                .gap_1()
                .border_l_1()
                .border_color(theme.popover_border)
                .children(blocks)
        });
        // It draws: its fade starts with this frame, if it hasn't.
        let opacity = (self.completion.as_mut()).map_or(1., |menu| {
            menu.opacity = menu.fade.opacity(window, cx);
            menu.opacity
        });
        let theme = &self.theme;
        let menu = faded(div(), opacity)
            .flex()
            .items_start()
            .bg(theme.popover_background)
            .border_1()
            .border_color(theme.popover_border)
            .rounded_sm()
            .text_color(theme.foreground)
            .text_size(theme.font_size)
            .font_family(theme.font_family.clone())
            .child(list)
            .children(docs);
        let menu = {
            // Records the bounds it's laid out at, for signature help to
            // keep clear of.
            let view = cx.weak_entity();
            menu.child(
                canvas(
                    move |bounds, _, cx| {
                        view.update(cx, |view, _| {
                            if let Some(menu) = &mut view.completion {
                                menu.laid_out = Some(bounds);
                            }
                            #[cfg(test)]
                            if let Some(painted) = &mut view.painted_completion {
                                painted.bounds = Some(bounds);
                            }
                        })
                        .ok();
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
        };
        let corner = match place.above {
            true => gpui::Anchor::BottomLeft,
            false => gpui::Anchor::TopLeft,
        };
        Some(
            anchored()
                .anchor(corner)
                .position(place.at)
                .snap_to_window()
                .child(menu)
                .into_any_element(),
        )
    }
}

/// Where the view's menu is drawn: over everything else in the window,
/// built once the frame's layout has settled, as the hover popover is
/// ([`crate::hover::popover_layer`]).
pub(crate) fn menu_layer(cx: &mut Context<EditorView>) -> impl IntoElement {
    let view = cx.entity().downgrade();
    let layer = canvas(
        move |_, window, cx| {
            let mut menu = view
                .update(cx, |view, cx| view.render_completion(window, cx))
                .ok()??;
            menu.prepaint_as_root(
                Point::default(),
                window.viewport_size().map(AvailableSpace::Definite),
                window,
                cx,
            );
            Some(menu)
        },
        |_, menu, window, cx| {
            if let Some(mut menu) = menu {
                menu.paint(window, cx);
            }
        },
    );
    deferred(layer.absolute())
}

/// `stack` with its innermost editor frame's [`KEY_CONTEXT`] flag set as
/// `shown` says: keys are matched against the menu as it is when they
/// come, as vim's are ([`crate::vim::live_stack`]).
pub(crate) fn stamp(stack: ContextStack, shown: bool) -> ContextStack {
    let frames = stack.frames();
    let editor = (frames.iter()).rposition(|frame| frame.name == fe_editor::commands::CONTEXT);
    (frames.iter().enumerate())
        .map(|(ix, frame)| {
            let mut frame = frame.clone();
            if Some(ix) == editor {
                frame.flags.remove(KEY_CONTEXT);
                if shown {
                    frame.flags.insert(KEY_CONTEXT.to_owned());
                }
            }
            frame
        })
        .collect()
}

/// The documentation a host's [`MarkdownRenderer`] draws, in the
/// completion menu and the hover popover, inherits the host's UI family
/// ([`crate::ui_font_family`]), not the menu's code font (T1515).
#[cfg(test)]
mod ui_family_tests {
    use std::{cell::RefCell, rc::Rc};

    use fe_buffer::{Buffer, BufferId, ResolvedSelection, Version};
    use fe_editor::{
        EditorModel,
        completion::{CompletionItem, CompletionList, CompletionTrigger},
    };
    use gpui::{
        AnyElement, App, Focusable as _, IntoElement, RenderOnce, SharedString, TestAppContext,
        Window, div,
    };

    use crate::*;

    const TEXT: &str = "fn main() {\n    let total = al;\n}\n";

    /// Draws an element that records the family it's drawn in when it's
    /// drawn, which is when fe-markdown-view's compact element reads its
    /// prose font (`window.text_style()`).
    #[derive(Default)]
    struct Probe {
        families: Rc<RefCell<Vec<SharedString>>>,
    }

    #[derive(IntoElement)]
    struct Probed(Rc<RefCell<Vec<SharedString>>>);

    impl RenderOnce for Probed {
        fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
            self.0.borrow_mut().push(window.text_style().font_family);
            div()
        }
    }

    impl MarkdownRenderer for Probe {
        fn render(
            &self,
            _: &str,
            _: &EditorTheme,
            _: gpui::Pixels,
            _: &mut Window,
            _: &mut App,
        ) -> AnyElement {
            Probed(self.families.clone()).into_any_element()
        }
    }

    struct Documented;

    impl CompletionProvider for Documented {
        fn trigger_characters(&self, _: BufferId) -> Vec<String> {
            Vec::new()
        }

        fn completions(
            &self,
            _: BufferId,
            _: Version,
            offset: usize,
            _: CompletionTrigger,
        ) -> CompletionFuture {
            let item = CompletionItem {
                label: "alpha".into(),
                documentation: Some("The *al*.".into()),
                edit: (offset - 2..offset, "alpha".into()),
                ..CompletionItem::default()
            };
            Box::pin(async move {
                Some(CompletionList {
                    items: vec![item],
                    is_incomplete: false,
                })
            })
        }

        fn resolve(&self, item: CompletionItem) -> ResolveFuture {
            Box::pin(async move { item })
        }
    }

    struct Hovered;

    impl HoverProvider for Hovered {
        fn hover(&self, _: BufferId, _: Version, _: usize) -> HoverFuture {
            Box::pin(async move {
                Some(HoverContent {
                    text: "The *total*.".into(),
                    range: None,
                })
            })
        }
    }

    #[gpui::test]
    fn rendered_docs_inherit_the_ui_family(cx: &mut TestAppContext) {
        cx.update(|cx| {
            init(cx);
            cx.set_global(fe_ui::FontFamilies {
                ui: "Instrument Sans".into(),
                code: Some("Spline Sans Mono".into()),
                title: "Instrument Serif".into(),
            });
        });
        let probe = Rc::new(Probe::default());
        let families = probe.families.clone();
        let (view, cx) = cx.add_window_view(move |_, cx| {
            let mut model = EditorModel::new(Buffer::new(TEXT), None);
            let at = TEXT.find("al;").unwrap() + 2;
            model.set_selections(vec![ResolvedSelection {
                range: at..at,
                reversed: false,
            }]);
            let mut theme = EditorTheme::default_dark(cx);
            theme.font_family = "Spline Sans Mono".into();
            let mut view = EditorView::new(model, theme, cx);
            view.set_markdown_renderer(Some(probe));
            view.set_completion_provider(Some(Rc::new(Documented)));
            view.set_hover_provider(Some(Rc::new(Hovered)));
            view
        });
        cx.update(|window, cx| {
            window.activate_window();
            window.focus(&view.focus_handle(cx), cx);
        });
        cx.run_until_parked();

        // The completion menu's documentation, beside rows in the code font.
        cx.simulate_keystrokes("ctrl-space");
        cx.run_until_parked();
        let docs = view.read_with(cx, |view, _| view.painted_completion.clone());
        assert_eq!(docs.unwrap().documentation.as_deref(), Some("The *al*."));
        let drawn = std::mem::take(&mut *families.borrow_mut());
        assert!(!drawn.is_empty(), "the renderer drew the docs");
        assert!(
            drawn.iter().all(|family| family == "Instrument Sans"),
            "{drawn:?}"
        );

        // The hover popover's.
        cx.simulate_keystrokes("escape");
        view.update(cx, |view, cx| view.show_hover(cx));
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let drawn = std::mem::take(&mut *families.borrow_mut());
        assert!(!drawn.is_empty(), "the renderer drew the hover");
        assert!(
            drawn.iter().all(|family| family == "Instrument Sans"),
            "{drawn:?}"
        );
    }
}
