// SPDX-License-Identifier: Apache-2.0

//! A picker delegate's own hooks: a key context beside `picker` that its
//! keymap rows reach, a command it handles (or lets propagate), and a
//! preview of the selected row under the list.

use std::{cell::RefCell, path::Path, rc::Rc};

use gpui::{
    AnyElement, App, AppContext as _, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    Render, SharedString, Styled as _, TestAppContext, VisualTestContext, Window, div,
};
use kiln_core::{Keymap, KeymapLayer};
use kiln_platform::{commands::RunCommand, keys};
use kiln_shell::{Picker, PickerDelegate};
use kiln_ui::UiTheme;

const KEYS: &str = r#"
[[bindings]]
keys = "enter"
command = "picker.confirm"
context = "picker"

[[bindings]]
keys = "shift-enter"
command = "demo.alt"
context = "picker && demo"
"#;

const WORDS: [&str; 3] = ["apple", "banana", "cherry"];

/// What a delegate saw.
#[derive(Default)]
struct Seen {
    commands: Vec<String>,
    picked: Vec<&'static str>,
    /// What reached the picker's parent.
    parent: Vec<String>,
}

struct Words {
    matches: Vec<&'static str>,
    demo: bool,
    handles: bool,
    preview: bool,
    removes_first: bool,
    seen: Rc<RefCell<Seen>>,
}

impl PickerDelegate for Words {
    fn update_matches(&mut self, query: String, cx: &mut Context<Picker<Self>>) {
        self.matches = WORDS.into_iter().filter(|w| w.contains(&query)).collect();
        cx.notify();
        let picker = cx.entity();
        cx.defer(move |cx| picker.update(cx, |picker, cx| picker.matches_updated(true, cx)));
    }

    fn match_count(&self) -> usize {
        self.matches.len()
    }

    fn match_id(&self, ix: usize) -> SharedString {
        self.matches[ix].into()
    }

    fn render_match(&self, ix: usize, _: bool, _: &App) -> AnyElement {
        div().child(self.matches[ix]).into_any_element()
    }

    fn match_label(&self, ix: usize, _: &App) -> SharedString {
        self.matches[ix].into()
    }

    fn confirm(&mut self, ix: usize, _: &mut Window, _: &mut Context<Picker<Self>>) -> bool {
        self.seen.borrow_mut().picked.push(self.matches[ix]);
        true
    }

    fn dismissed(&mut self, _: &mut Window, _: &mut Context<Picker<Self>>) {}

    fn key_context(&self) -> Option<&'static str> {
        self.demo.then_some("demo")
    }

    fn run_command(
        &mut self,
        run: &RunCommand,
        selected: Option<SharedString>,
        _: &mut Window,
        cx: &mut Context<Picker<Self>>,
    ) -> bool {
        self.seen.borrow_mut().commands.push(run.0.command.to_string());
        if self.handles && self.removes_first {
            // Removes the first row, keeping the selection on its row.
            self.matches.remove(0);
            Picker::defer_matches_updated_then(cx, false, move |picker, cx| {
                if let Some(id) = &selected {
                    picker.select_id(id, cx);
                }
            });
        }
        self.handles
    }

    fn render_preview(&self, ix: usize, _: &App) -> Option<AnyElement> {
        let word = self.matches[ix];
        self.preview.then(|| {
            div()
                .debug_selector(move || format!("preview:{word}"))
                .child(format!("about {word}"))
                .into_any_element()
        })
    }
}

/// The picker's parent: sees the commands the picker lets through.
struct Host {
    picker: gpui::Entity<Picker<Words>>,
    seen: Rc<RefCell<Seen>>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        div()
            .size_full()
            .on_action(cx.listener(|host, run: &RunCommand, _, _| {
                host.seen.borrow_mut().parent.push(run.0.command.to_string());
            }))
            .child(self.picker.clone())
    }
}

fn open(
    cx: &mut TestAppContext,
    demo: bool,
    handles: bool,
    preview: bool,
) -> (gpui::Entity<Picker<Words>>, Rc<RefCell<Seen>>, &mut VisualTestContext) {
    cx.update(|cx| {
        kiln_shell::register(cx);
        let (layer, diagnostics) = KeymapLayer::parse(Path::new("keymap.toml"), KEYS, None);
        assert_eq!(diagnostics, []);
        keys::init(cx, Keymap::from_layers([layer.unwrap()]));
    });
    let seen = Rc::new(RefCell::new(Seen::default()));
    let (host, cx) = cx.add_window_view(|_, cx| {
        let words = Words {
            matches: Vec::new(),
            demo,
            handles,
            preview,
            removes_first: false,
            seen: seen.clone(),
        };
        let picker = cx.new(|cx| {
            Picker::new(words, kiln_l10n::Text::verbatim("Find"), UiTheme::default_dark(), cx)
        });
        Host { picker, seen: seen.clone() }
    });
    let picker = host.read_with(cx, |host, _| host.picker.clone());
    cx.update(|window, cx| picker.update(cx, |picker, cx| picker.show(window, cx)));
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    (picker, seen, cx)
}

fn press(cx: &mut VisualTestContext, keys: &str) {
    cx.simulate_keystrokes(keys);
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

#[gpui::test]
fn a_key_context_reaches_its_row_and_enter_still_confirms(cx: &mut TestAppContext) {
    let (_, seen, cx) = open(cx, true, true, false);
    press(cx, "shift-enter");
    assert_eq!(seen.borrow().commands, ["demo.alt"]);
    assert!(seen.borrow().parent.is_empty(), "handled, so not propagated");
    assert!(seen.borrow().picked.is_empty());
    press(cx, "enter");
    assert_eq!(seen.borrow().picked, ["apple"]);
    assert_eq!(seen.borrow().commands, ["demo.alt"]);
}

#[gpui::test]
fn without_the_context_the_command_never_reaches_the_delegate(cx: &mut TestAppContext) {
    let (_, seen, cx) = open(cx, false, true, false);
    press(cx, "shift-enter");
    assert!(seen.borrow().commands.is_empty());
    assert!(seen.borrow().parent.is_empty(), "no binding matched");
}

#[gpui::test]
fn a_command_the_delegate_declines_propagates(cx: &mut TestAppContext) {
    let (_, seen, cx) = open(cx, true, false, false);
    press(cx, "shift-enter");
    assert_eq!(seen.borrow().commands, ["demo.alt"]);
    assert_eq!(seen.borrow().parent, ["demo.alt"]);
}

#[gpui::test]
fn a_handled_command_does_not_propagate(cx: &mut TestAppContext) {
    let (_, seen, cx) = open(cx, true, true, false);
    press(cx, "shift-enter");
    assert!(seen.borrow().parent.is_empty());
}

#[gpui::test]
fn the_preview_is_drawn_under_the_list_for_the_selected_row(cx: &mut TestAppContext) {
    let (picker, _, cx) = open(cx, false, false, true);
    let bounds = |cx: &mut VisualTestContext, word: &str| cx.debug_bounds(Box::leak(format!("preview:{word}").into_boxed_str()));
    let first = bounds(cx, "apple").expect("previews the selected row");
    assert!(bounds(cx, "banana").is_none());
    let list = picker.read_with(cx, |picker, _| picker.list_bounds());
    assert!(first.top() >= list.bottom(), "under the list");
    assert!(cx.debug_bounds("picker-preview").is_some());

    picker.update(cx, |picker, cx| picker.select(1, cx));
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(bounds(cx, "apple").is_none());
    let second = bounds(cx, "banana").expect("follows the selection");
    assert!(second.top() >= list.bottom());
    assert_eq!(picker.read_with(cx, |p, _| p.selected_id()), Some("banana".into()));
}

#[gpui::test]
fn nothing_is_drawn_with_no_matches_or_the_default_delegate(cx: &mut TestAppContext) {
    let (picker, _, cx) = open(cx, false, false, true);
    cx.simulate_input("zzz");
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert_eq!(picker.read_with(cx, |p, _| p.selected_id()), None);
    assert!(cx.debug_bounds("picker-preview").is_none());
    assert!(cx.debug_bounds("preview:apple").is_none());
}

/// A delegate that overrides no hook.
struct Plain;

impl PickerDelegate for Plain {
    fn update_matches(&mut self, _: String, cx: &mut Context<Picker<Self>>) {
        cx.notify();
        let picker = cx.entity();
        cx.defer(move |cx| picker.update(cx, |picker, cx| picker.matches_updated(true, cx)));
    }

    fn match_count(&self) -> usize {
        WORDS.len()
    }

    fn match_id(&self, ix: usize) -> SharedString {
        WORDS[ix].into()
    }

    fn render_match(&self, ix: usize, _: bool, _: &App) -> AnyElement {
        div().child(WORDS[ix]).into_any_element()
    }

    fn match_label(&self, ix: usize, _: &App) -> SharedString {
        WORDS[ix].into()
    }

    fn confirm(&mut self, _: usize, _: &mut Window, _: &mut Context<Picker<Self>>) -> bool {
        true
    }

    fn dismissed(&mut self, _: &mut Window, _: &mut Context<Picker<Self>>) {}
}

#[gpui::test]
fn a_delegate_without_the_hooks_draws_no_preview_region(cx: &mut TestAppContext) {
    cx.update(kiln_shell::register);
    let (picker, cx) = cx.add_window_view(|_, cx| {
        Picker::new(Plain, kiln_l10n::Text::verbatim("Find"), UiTheme::default_dark(), cx)
    });
    cx.update(|window, cx| picker.update(cx, |picker, cx| picker.show(window, cx)));
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(picker.read_with(cx, |picker, _| picker.list_bounds().size.height > gpui::px(0.)));
    assert!(cx.debug_bounds("picker-preview").is_none());
}

#[gpui::test]
fn removing_a_row_before_the_selection_keeps_the_selected_id(cx: &mut TestAppContext) {
    let (picker, seen, cx) = open(cx, true, true, false);
    picker.update(cx, |picker, cx| {
        picker.delegate.removes_first = true;
        picker.select(1, cx);
    });
    assert_eq!(picker.read_with(cx, |p, _| p.selected_id()), Some("banana".into()));
    press(cx, "shift-enter");
    assert_eq!(seen.borrow().commands, ["demo.alt"]);
    picker.read_with(cx, |picker, _| {
        assert_eq!(picker.delegate.matches, ["banana", "cherry"]);
        assert_eq!(picker.selected(), 0);
        assert_eq!(picker.selected_id(), Some("banana".into()));
    });
}
