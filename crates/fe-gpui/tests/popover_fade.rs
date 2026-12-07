//! Completion, hover and signature help fade in over `motion.fast` on
//! kiln-ui's tween (T2119 motion 3): laid out where they settle from the
//! first frame that draws them, only their opacity rising along ease-out
//! cubic. Refiltering the menu, moving its selection and signature help's
//! active parameter moving on don't fade them again; `escape`, typing past
//! the word and the caret leaving take them away on the next frame; keys
//! reach them mid-fade; with reduced motion they're opaque at once and ask
//! for no frame.

use std::{rc::Rc, time::Duration};

use fe_buffer::{Buffer, BufferId, Version};
use fe_config::settings::{CompletionSettings, CompletionWords};
use fe_editor::{
    EditorModel,
    completion::{CompletionItem, CompletionList, CompletionTrigger},
};
use fe_gpui::{
    CompletionFuture, CompletionProvider, EditorTheme, EditorView, HoverContent, HoverFuture,
    HoverProvider, ResolveFuture, init,
    signature_help::{
        Parameter, Signature, SignatureContext, SignatureHelp, SignatureHelpFuture,
        SignatureHelpProvider,
    },
};
use fe_test_support::draw;
use fe_ui::{MOTION_FAST, ease_out_cubic, set_motion};
use gpui::{Bounds, Entity, Focusable as _, Pixels, TestAppContext, VisualTestContext};

/// The caret after `al`, in a call's arguments' row above another.
const TEXT: &str = "fn main() {\n    let total = al;\n    add\n    rest\n}\n";

/// Offers `alpha` and `alter` over the two chars before the caret.
struct Completions;

impl CompletionProvider for Completions {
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
        let start = offset.saturating_sub(2);
        let items = ["alpha", "alter"]
            .into_iter()
            .map(|label| CompletionItem {
                label: label.into(),
                edit: (start..offset, label.into()),
                ..CompletionItem::default()
            })
            .collect();
        Box::pin(std::future::ready(Some(CompletionList {
            items,
            is_incomplete: false,
        })))
    }

    fn resolve(&self, item: CompletionItem) -> ResolveFuture {
        Box::pin(std::future::ready(item))
    }
}

/// Says the same of every word.
struct Hovers;

impl HoverProvider for Hovers {
    fn hover(&self, _: BufferId, _: Version, _: usize) -> HoverFuture {
        Box::pin(std::future::ready(Some(HoverContent {
            text: "The running total.".into(),
            range: None,
        })))
    }
}

/// `add(a: i32, b: i32)`, `(` asking and `,` asking again, its active
/// parameter the number of commas typed since the `(`.
struct Signatures;

impl SignatureHelpProvider for Signatures {
    fn triggers(&self, _: BufferId) -> Option<(Vec<char>, Vec<char>)> {
        Some((vec!['('], vec![',']))
    }

    fn signature_help(
        &self,
        _: BufferId,
        _: Version,
        _: usize,
        context: SignatureContext,
    ) -> SignatureHelpFuture {
        let active = match context.trigger {
            fe_gpui::signature_help::SignatureTrigger::Character(',') => 1,
            _ => context
                .active
                .and_then(|help| help.active_parameter)
                .unwrap_or(0),
        };
        let label = "add(a: i32, b: i32)";
        let range = |text: &str| {
            let start = label.find(text).unwrap();
            start..start + text.len()
        };
        Box::pin(std::future::ready(Some(SignatureHelp {
            signatures: vec![Signature {
                label: label.into(),
                documentation: Some("Adds them.".into()),
                parameters: vec![
                    Parameter {
                        range: range("a: i32"),
                        documentation: None,
                    },
                    Parameter {
                        range: range("b: i32"),
                        documentation: None,
                    },
                ],
                active_parameter: None,
            }],
            active_signature: 0,
            active_parameter: Some(active),
        })))
    }
}

/// An editor on [`TEXT`], the caret at the end of `caret_after`'s first
/// match, focused and drawn, with the three providers, words off, and
/// motion on.
fn editor<'a>(
    caret_after: &str,
    cx: &'a mut TestAppContext,
) -> (Entity<EditorView>, &'a mut VisualTestContext) {
    cx.update(|cx| {
        init(cx);
        set_motion(true, cx);
    });
    let caret = TEXT.find(caret_after).expect("in the text") + caret_after.len();
    let (view, cx) = cx.add_window_view(move |_, cx| {
        let mut model = EditorModel::new(Buffer::new(TEXT), None);
        model.set_cursor(caret);
        let mut view = EditorView::new(model, EditorTheme::default_dark(cx), cx);
        view.set_completion_provider(Some(Rc::new(Completions)));
        view.set_completion_settings(&CompletionSettings {
            words: CompletionWords::Off,
            ..CompletionSettings::default()
        });
        view.set_hover_provider(Some(Rc::new(Hovers)));
        view.set_signature_help_provider(Some(Rc::new(Signatures)));
        view
    });
    cx.update(|window, cx| {
        window.activate_window();
        window.focus(&view.focus_handle(cx), cx);
    });
    draw(cx);
    (view, cx)
}

/// The three popovers.
#[derive(Clone, Copy, Debug)]
enum Popover {
    Completion,
    Hover,
    SignatureHelp,
}

use Popover::*;

impl Popover {
    /// The caret it's opened at.
    fn caret_after(self) -> &'static str {
        match self {
            Completion => "= al",
            Hover => "tot",
            SignatureHelp => "add",
        }
    }

    /// Opens it, and draws: its first frame.
    fn open(self, cx: &mut VisualTestContext) {
        cx.simulate_keystrokes(match self {
            Completion => "ctrl-space",
            Hover => "cmd-k cmd-i",
            SignatureHelp => "(",
        });
        draw(cx);
    }

    /// Its bounds and opacity as the last frame drew it.
    fn drawn(
        self,
        view: &Entity<EditorView>,
        cx: &mut VisualTestContext,
    ) -> Option<(Bounds<Pixels>, f32)> {
        view.read_with(cx, |view, _| match self {
            Completion => view.completion_drawn(),
            Hover => view.hover_popover_drawn(),
            SignatureHelp => view.signature_help_drawn(),
        })
    }

    /// An editor with it open, on its first frame.
    fn opened(self, cx: &mut TestAppContext) -> (Entity<EditorView>, &mut VisualTestContext) {
        let (view, cx) = editor(self.caret_after(), cx);
        self.open(cx);
        (view, cx)
    }
}

/// Moves the clock on by `gap` and delivers the next frame: how many asked
/// for it.
fn frame(gap: Duration, cx: &mut VisualTestContext) -> usize {
    cx.executor().advance_clock(gap);
    let asked = cx.update(|window, cx| window.simulate_next_frame(cx));
    cx.run_until_parked();
    asked
}

/// Delivers frames until none is asked for.
fn settle(cx: &mut VisualTestContext) {
    for _ in 0..20 {
        if frame(MOTION_FAST, cx) == 0 {
            return;
        }
    }
    panic!("still asking for frames");
}

fn assert_near(actual: f32, expected: f32, what: &str) {
    assert!(
        (actual - expected).abs() < 1e-4,
        "{what}: opacity {actual}, expected {expected}"
    );
}

fn shown(popover: Popover, view: &Entity<EditorView>, cx: &mut VisualTestContext) -> bool {
    view.read_with(cx, |view, _| match popover {
        Completion => view.completion_shown(),
        Hover => view.popover_text().is_some(),
        SignatureHelp => view.signature_help_shown().is_some(),
    })
}

/// C1: each draws at its settled bounds on its first frame, at opacity 0,
/// then 40 ms on at ease-out cubic's half way, and at 80 ms opaque, asking
/// for no frame after.
#[gpui::test]
fn completion_fades_in_where_it_settles(cx: &mut TestAppContext) {
    fades_in_where_it_settles(Completion, cx);
}

#[gpui::test]
fn hover_fades_in_where_it_settles(cx: &mut TestAppContext) {
    fades_in_where_it_settles(Hover, cx);
}

#[gpui::test]
fn signature_help_fades_in_where_it_settles(cx: &mut TestAppContext) {
    fades_in_where_it_settles(SignatureHelp, cx);
}

fn fades_in_where_it_settles(popover: Popover, cx: &mut TestAppContext) {
    let (view, cx) = popover.opened(cx);
    let what = format!("{popover:?}");
    let (first, opacity) = popover.drawn(&view, cx).expect("drawn on its first frame");
    assert_near(opacity, 0., &what);
    let half = MOTION_FAST / 2;
    assert!(frame(half, cx) > 0, "{what}: the fade asks for frames");
    let (bounds, opacity) = popover.drawn(&view, cx).expect("drawn at 40 ms");
    assert_near(opacity, ease_out_cubic(0.5), &what);
    assert_eq!(bounds, first, "{what}: it doesn't move");
    assert!(
        frame(half, cx) > 0,
        "{what}: the fade asks for its last frame"
    );
    let (settled, opacity) = popover.drawn(&view, cx).expect("drawn at 80 ms");
    assert_eq!(opacity, 1., "{what}");
    assert_eq!(
        settled, first,
        "{what}: its first frame was where it settles"
    );
    assert_eq!(frame(half, cx), 0, "{what}: no frame once it's opaque");
    assert_eq!(popover.drawn(&view, cx).map(|(_, o)| o), Some(1.));
}

/// C2: refiltering the menu as the user types and moving its selection
/// don't fade it again.
#[gpui::test]
fn the_menu_updated_stays_opaque(cx: &mut TestAppContext) {
    let (view, cx) = Completion.opened(cx);
    settle(cx);
    let matches =
        |cx: &mut VisualTestContext| view.read_with(cx, |view, _| view.completion_matches().len());
    assert_eq!(matches(cx), 2);
    // The second `backspace` cuts the word back past where it was asked,
    // which asks again.
    for keys in ["t", "backspace", "backspace", "down"] {
        cx.simulate_keystrokes(keys);
        draw(cx);
        assert_eq!(
            Completion.drawn(&view, cx).map(|(_, o)| o),
            Some(1.),
            "after {keys}"
        );
        assert_eq!(frame(Duration::from_millis(10), cx), 0, "after {keys}");
    }
    assert_eq!(matches(cx), 2);
}

/// C2: signature help's active parameter moving on doesn't fade it again.
#[gpui::test]
fn signature_help_on_the_next_parameter_stays_opaque(cx: &mut TestAppContext) {
    let (view, cx) = SignatureHelp.opened(cx);
    settle(cx);
    let active = |cx: &mut VisualTestContext| {
        view.read_with(cx, |view, _| {
            view.signature_help_shown()
                .and_then(|help| help.active_parameter)
        })
    };
    assert_eq!(active(cx), Some(0));
    cx.simulate_keystrokes("1 ,");
    draw(cx);
    assert_eq!(active(cx), Some(1), "the next parameter");
    assert_eq!(SignatureHelp.drawn(&view, cx).map(|(_, o)| o), Some(1.));
    assert_eq!(frame(Duration::from_millis(10), cx), 0);
}

/// C3: mid-fade, `keys` take `popover` away on the next frame.
fn dismissed_by(popover: Popover, keys: &str, cx: &mut TestAppContext) {
    let (view, cx) = popover.opened(cx);
    frame(MOTION_FAST / 2, cx);
    let what = format!("{popover:?}, {keys}");
    assert!(popover.drawn(&view, cx).is_some(), "{what}: drawn mid-fade");
    cx.simulate_keystrokes(keys);
    draw(cx);
    assert_eq!(
        popover.drawn(&view, cx),
        None,
        "{what}: gone on the next frame"
    );
    assert!(!shown(popover, &view, cx), "{what}");
}

#[gpui::test]
fn escape_dismisses_the_menu(cx: &mut TestAppContext) {
    dismissed_by(Completion, "escape", cx);
}

#[gpui::test]
fn typing_past_the_word_dismisses_the_menu(cx: &mut TestAppContext) {
    dismissed_by(Completion, "space", cx);
}

#[gpui::test]
fn the_caret_leaving_dismisses_the_menu(cx: &mut TestAppContext) {
    // `down` is the menu's: it moves the selection.
    dismissed_by(Completion, "home", cx);
}

#[gpui::test]
fn escape_dismisses_the_hover(cx: &mut TestAppContext) {
    dismissed_by(Hover, "escape", cx);
}

#[gpui::test]
fn typing_dismisses_the_hover(cx: &mut TestAppContext) {
    dismissed_by(Hover, "x", cx);
}

#[gpui::test]
fn the_caret_leaving_dismisses_the_hover(cx: &mut TestAppContext) {
    dismissed_by(Hover, "down", cx);
}

#[gpui::test]
fn escape_dismisses_signature_help(cx: &mut TestAppContext) {
    dismissed_by(SignatureHelp, "escape", cx);
}

#[gpui::test]
fn the_caret_leaving_dismisses_signature_help(cx: &mut TestAppContext) {
    dismissed_by(SignatureHelp, "down", cx);
}

/// C4: keys reach the menu mid-fade: `enter` 20 ms after it opens accepts
/// its first item.
#[gpui::test]
fn enter_mid_fade_accepts_the_first_item(cx: &mut TestAppContext) {
    let (view, cx) = Completion.opened(cx);
    let first = view.read_with(cx, |view, _| view.completion_matches()[0].label.clone());
    frame(Duration::from_millis(20), cx);
    let (_, opacity) = Completion.drawn(&view, cx).expect("drawn");
    assert!(opacity > 0. && opacity < 1., "mid-fade: {opacity}");
    cx.simulate_keystrokes("enter");
    draw(cx);
    let text = view.read_with(cx, |view, _| view.model().text().to_string());
    assert_eq!(
        text,
        TEXT.replacen("= al;", &format!("= {first};"), 1),
        "accepted"
    );
    assert!(!shown(Completion, &view, cx));
}

/// C5: with reduced motion each is opaque on its first frame and asks for
/// no frame.
fn shown_at_once_with_reduced_motion(popover: Popover, cx: &mut TestAppContext) {
    cx.update(|cx| cx.set_reduce_motion(true));
    let (view, cx) = popover.opened(cx);
    let (_, opacity) = (popover.drawn(&view, cx)).unwrap_or_else(|| panic!("{popover:?}"));
    assert_eq!(opacity, 1., "{popover:?}");
    assert_eq!(frame(Duration::from_millis(10), cx), 0, "{popover:?}");
}

#[gpui::test]
fn the_menu_with_reduced_motion(cx: &mut TestAppContext) {
    shown_at_once_with_reduced_motion(Completion, cx);
}

#[gpui::test]
fn the_hover_with_reduced_motion(cx: &mut TestAppContext) {
    shown_at_once_with_reduced_motion(Hover, cx);
}

#[gpui::test]
fn signature_help_with_reduced_motion(cx: &mut TestAppContext) {
    shown_at_once_with_reduced_motion(SignatureHelp, cx);
}
