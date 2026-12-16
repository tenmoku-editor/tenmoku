//! Credential prompts for fetch, pull and push (`git_remote`): what git or
//! ssh asks for that no credential helper or ssh-agent key answers, a
//! username, password or key passphrase, asked in a masked field over the
//! window the command started in.
//!
//! The app sets the helper git's prompts run, its own executable in its
//! `--askpass` mode, with [`set_git_askpass`]; without one (tests, headless)
//! [`askpass`] gives none and commands never prompt, failing as before.
//! fe-git's `askpass` module says how a prompt reaches the app, over a unix
//! socket of the command's own, and why there's a script between. Windows
//! isn't covered: fe-git ignores the askpass there.
//!
//! One prompt shows at a time, across windows: others wait their turn,
//! first asked first, each in its own window. Enter sends what was typed to
//! git; Escape, focus going elsewhere in the window, or another modal
//! cancels, and the command fails as it would have without a prompt. The
//! window going inactive (the user fetching a password from another app)
//! hides the prompt, and it shows again, as typed, when the window's
//! active again. A window closed meanwhile cancels its prompts, showing or
//! waiting. A prompt git or ssh no longer waits for (its helper stopped,
//! or the command ended) is dropped, or closes if it shows.
//!
//! A remote window's connect asks through the same prompt ([`Asker::Ssh`],
//! remote-development design § 2.5): titled with the host, ssh's text shown
//! verbatim, with buttons for the mouse. A passphrase or password has the
//! masked field, OK and Cancel. An unknown host has ssh's whole text,
//! selectable so the fingerprint can be compared, Connect (answering `yes`)
//! and Cancel; Enter alone accepts nothing. Tab moves among them. It stays
//! drawn while its window's inactive.
//!
//! What's typed is sent to git and dropped: it's never logged, shown, or
//! written anywhere.

use std::{
    cell::Cell,
    collections::VecDeque,
    ffi::OsString,
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::Duration,
};

use fe_buffer::Buffer;
use fe_editor::EditorModel;
use fe_git::{Askpass, AskpassRequest, askpass::Withdrawn};
use fe_gpui::{EditorSettings, EditorTheme, EditorView};
use futures::StreamExt as _;
use gpui::{
    AnyWindowHandle, App, AppContext as _, Context, DismissEvent, Entity, EventEmitter,
    FocusHandle, Focusable, FontWeight, Global, InteractiveElement as _, IntoElement, KeyDownEvent,
    Keystroke, Modifiers, MouseButton, ParentElement as _, Render, Styled as _, Subscription,
    WeakEntity, Window, WindowId, div, px,
};
use kiln_l10n::{text, tr, verbatim};
use kiln_shell::ModalId;

use crate::Workbench;

/// The modal layer's id for the prompt.
pub(crate) const GIT_ASKPASS: ModalId = ModalId("git_askpass");

/// The helper git's prompts run, and where each command's socket goes.
#[derive(Clone)]
struct Helper {
    command: Vec<OsString>,
    dir: PathBuf,
}

impl Global for Helper {}

/// Has fetches, pulls and pushes ask the user for credentials git can't
/// find, through `helper` (a program and its arguments, as fe-git's
/// `Askpass::new` takes it: the app's executable and `--askpass`), each
/// command's private directory made in `dir`.
pub fn set_git_askpass(cx: &mut App, helper: Vec<OsString>, dir: PathBuf) {
    cx.set_global(Helper {
        command: helper,
        dir,
    });
}

/// What the app's `--askpass` mode runs: `args` are the socket's path and
/// the prompt, after `--askpass`. Its exit code.
pub fn git_askpass_helper(args: impl IntoIterator<Item = OsString>) -> i32 {
    fe_git::askpass::helper_main(args)
}

/// How often a command waiting on an answer checks it still wants one.
const WITHDRAWN_CHECK: Duration = Duration::from_millis(100);

/// A prompt git's waiting on, and where its answer goes.
struct Asked {
    /// Which, of all asked, for its withdrawal to name.
    id: u64,
    request: AskpassRequest,
    reply: mpsc::Sender<Option<String>>,
}

/// What a command's askpass tells the main thread.
enum Event {
    Asked(Asked),
    /// The prompt asked as this no longer wants an answer.
    Withdrawn(u64),
}

/// Who a prompt is from, which decides how it reads.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Asker {
    /// A fetch, pull or push: git, or the ssh it runs.
    Git,
    /// A remote window's connect: ssh, `remote` naming the host.
    Ssh,
}

/// Where a command's prompts show: its window and its workbench.
#[derive(Clone)]
struct Origin {
    window: AnyWindowHandle,
    workbench: WeakEntity<Workbench>,
    asker: Asker,
}

/// The prompt showing, or hidden while its window's inactive, and those
/// waiting for it to go, first asked first.
#[derive(Default)]
struct Prompts {
    current: Option<Entity<CredentialPrompt>>,
    waiting: VecDeque<(Origin, Asked)>,
}

impl Global for Prompts {}

/// An askpass for a remote command started in `workbench`'s `window`, its
/// prompts shown there; none without [`set_git_askpass`]. It asks from the
/// command's thread, which waits for the answer.
pub(crate) fn askpass(
    workbench: WeakEntity<Workbench>,
    window: AnyWindowHandle,
    cx: &mut App,
) -> Option<Askpass> {
    let Prompter {
        helper,
        dir,
        answer,
    } = prompter(Asker::Git, workbench, window, cx)?;
    Some(Askpass::new(helper, dir, move |request, withdrawn| {
        answer(request, withdrawn)
    }))
}

/// What [`askpass`] is made of: the helper, where its folders go, and the
/// answer, which asks in the window. For a caller that makes its own
/// askpass around the answer, as a remote connect does to report that
/// it's waiting for a sign-in.
pub(crate) struct Prompter {
    pub(crate) helper: Vec<OsString>,
    pub(crate) dir: PathBuf,
    pub(crate) answer: Answer,
}

/// An askpass's answer, as fe-git's `Askpass::new` takes it.
pub(crate) type Answer = Arc<dyn Fn(&AskpassRequest, &Withdrawn) -> Option<String> + Send + Sync>;

/// [`askpass`]'s parts, for `workbench`'s `window`; none without
/// [`set_git_askpass`], its prompts read as `asker`'s.
pub(crate) fn prompter(
    asker: Asker,
    workbench: WeakEntity<Workbench>,
    window: AnyWindowHandle,
    cx: &mut App,
) -> Option<Prompter> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let helper = cx.try_global::<Helper>()?.clone();
    let origin = Origin {
        window,
        workbench,
        asker,
    };
    let (send, mut events) = futures::channel::mpsc::unbounded::<Event>();
    // Its prompts, waiting or showing, go with its window, and any asked
    // after it's gone are cancelled as they come.
    let gone = Rc::new(Cell::new(false));
    let closed = cx.on_window_closed({
        let gone = gone.clone();
        move |cx, closed| {
            if closed == window.window_id() {
                gone.set(true);
                cancel_in(closed, cx);
            }
        }
    });
    // Ends once the command's done with the askpass.
    cx.spawn(async move |cx| {
        let _closed = closed;
        while let Some(event) = events.next().await {
            let origin = origin.clone();
            cx.update(|cx| match event {
                // Dropping it cancels.
                Event::Asked(_) if gone.get() => {}
                Event::Asked(asked) => {
                    (cx.default_global::<Prompts>().waiting).push_back((origin, asked));
                    show_next(cx);
                }
                Event::Withdrawn(id) => withdraw(id, cx),
            });
        }
    })
    .detach();
    Some(Prompter {
        helper: helper.command,
        dir: helper.dir,
        answer: Arc::new(move |request: &AskpassRequest, withdrawn: &Withdrawn| {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let (reply, answer) = mpsc::channel();
            let request = request.clone();
            let asked = Asked { id, request, reply };
            send.unbounded_send(Event::Asked(asked)).ok()?;
            // After it's asked, so the main thread hears it first.
            let events = send.clone();
            withdrawn.on_withdrawn(move || {
                events.unbounded_send(Event::Withdrawn(id)).ok();
            });
            // The reply dropped unanswered (the window or the app gone) is
            // a cancel.
            loop {
                match answer.recv_timeout(WITHDRAWN_CHECK) {
                    Ok(answer) => return answer,
                    Err(mpsc::RecvTimeoutError::Timeout) if !withdrawn.is_withdrawn() => {}
                    Err(_) => return None,
                }
            }
        }),
    })
}

/// The prompt asked as `id` no longer wants an answer: it's dropped if it
/// waits, and closes if it shows.
fn withdraw(id: u64, cx: &mut App) {
    let prompts = cx.default_global::<Prompts>();
    prompts.waiting.retain(|(_, asked)| asked.id != id);
    let current = (prompts.current.clone()).filter(|prompt| prompt.read(cx).id == id);
    if let Some(prompt) = current {
        prompt.update(cx, |prompt, cx| prompt.answer(None, cx));
    }
}

/// Window `closed` is gone: its prompts are cancelled, waiting or showing.
fn cancel_in(closed: WindowId, cx: &mut App) {
    let prompts = cx.default_global::<Prompts>();
    // Dropping the reply cancels.
    (prompts.waiting).retain(|(origin, _)| origin.window.window_id() != closed);
    let current = (prompts.current.clone()).filter(|prompt| prompt.read(cx).window == closed);
    if let Some(prompt) = current {
        prompt.update(cx, |prompt, cx| prompt.answer(None, cx));
    }
}

/// Shows the first prompt waiting, unless one's showing: in its window, or,
/// that window gone, it's cancelled and the next is tried.
fn show_next(cx: &mut App) {
    loop {
        let prompts = cx.default_global::<Prompts>();
        if prompts.current.is_some() {
            return;
        }
        let Some((origin, asked)) = prompts.waiting.pop_front() else {
            return;
        };
        let window = origin.window;
        // Dropping the reply, if the window's gone, cancels.
        let shown = cx.update_window(window, |_, window, cx| {
            let workbench = origin.workbench.upgrade()?;
            let asker = origin.asker;
            let prompt = cx.new(|cx| CredentialPrompt::new(asker, asked, &workbench, window, cx));
            cx.default_global::<Prompts>().current = Some(prompt.clone());
            show(&prompt, window, cx);
            Some(())
        });
        if let Ok(Some(())) = shown {
            return;
        }
    }
}

/// The current prompt is done with: the next waiting shows, once the
/// update that answered it is over.
fn finished(prompt: &Entity<CredentialPrompt>, cx: &mut App) {
    let prompts = cx.default_global::<Prompts>();
    if prompts.current.as_ref() == Some(prompt) {
        prompts.current = None;
    }
    cx.defer(show_next);
}

/// Shows `prompt` in its workbench's modal layer, unless it's showing or
/// answered.
fn show(prompt: &Entity<CredentialPrompt>, window: &mut Window, cx: &mut App) {
    let (pending, workbench) = prompt.read_with(cx, |prompt, _| {
        (prompt.reply.is_some(), prompt.workbench.upgrade())
    });
    let Some(workbench) = workbench.filter(|_| pending) else {
        return;
    };
    let layer = workbench.read(cx).shell().read(cx).modals().clone();
    let shown = layer.read(cx).modal_view().map(|view| view.entity_id());
    if shown != Some(prompt.entity_id()) {
        let prompt = prompt.clone();
        layer.update(cx, |layer, cx| {
            layer.show_modal(GIT_ASKPASS, prompt.clone(), window, cx)
        });
        // Off `within`, which the layer focused, before it's drawn.
        let first = prompt.read(cx).stops(cx).into_iter().next();
        if let Some(first) = first {
            window.focus(&first, cx);
        }
    }
}

/// What ssh asks of a host it doesn't know ends with this.
const UNKNOWN_HOST: &str = verbatim!("Are you sure you want to continue connecting");

/// ssh's text is in small code, in a box as tall as its rows, up to
/// [`MESSAGE_ROWS`], past which it scrolls.
const MESSAGE_SIZE: f32 = 12.;
const MESSAGE_ROWS: usize = 12;
/// About as many characters of it as the frame fits across.
const MESSAGE_COLUMNS: usize = 72;

/// How a prompt reads and is answered.
enum Kind {
    /// Git's: the masked field, what was asked as its placeholder.
    Git,
    /// ssh's passphrase, password or code: what it asked over the masked
    /// field.
    Secret { buttons: [FocusHandle; 2] },
    /// ssh's question about a host it doesn't know: its text in a
    /// read-only editor, so it can be selected.
    UnknownHost {
        text: Entity<EditorView>,
        /// The frame's own focus, having no field to take it.
        focus: FocusHandle,
        buttons: [FocusHandle; 2],
    },
}

/// The prompt over the window, naming the remote or the host and saying
/// what git or ssh asked: answered in a masked field, or, for an unknown
/// host, by its buttons.
pub(crate) struct CredentialPrompt {
    id: u64,
    /// The window it shows in.
    window: WindowId,
    request: AskpassRequest,
    /// Taken once it's answered or cancelled.
    reply: Option<mpsc::Sender<Option<String>>>,
    field: Entity<fe_ui::TextField>,
    kind: Kind,
    /// Around all of an ssh prompt, and its modal's focus: focus leaving
    /// it cancels. Never focused itself: the layer hides a modal whose own
    /// handle loses focus, even to one inside it.
    within: FocusHandle,
    workbench: WeakEntity<Workbench>,
    _subscriptions: [Subscription; 5],
}

impl EventEmitter<DismissEvent> for CredentialPrompt {}

impl Focusable for CredentialPrompt {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.kind {
            Kind::Git => self.field.focus_handle(cx),
            Kind::Secret { .. } | Kind::UnknownHost { .. } => self.within.clone(),
        }
    }
}

impl kiln_shell::ModalView for CredentialPrompt {
    /// The layer dismisses it as the window goes inactive, focus staying
    /// in the field, and as another modal replaces it, which the field's
    /// blur cancels: nothing's answered here, and it stays to show again.
    fn dismiss(&mut self, _: &mut Window, _: &mut Context<Self>) {}
}

impl CredentialPrompt {
    fn new(
        asker: Asker,
        asked: Asked,
        workbench: &Entity<Workbench>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let prompt = asked.request.prompt.trim().to_owned();
        let field = cx.new(|cx| {
            let field = fe_ui::TextField::new(window, cx)
                .name(prompt.clone())
                .masked(true);
            // ssh's own text is over the field instead.
            match asker {
                Asker::Git => field.placeholder(kiln_l10n::Text::verbatim(prompt.clone())),
                Asker::Ssh => field,
            }
        });
        let within = cx.focus_handle();
        let kind = match asker {
            Asker::Git => Kind::Git,
            Asker::Ssh if prompt.contains(UNKNOWN_HOST) => Kind::UnknownHost {
                text: message(&prompt, cx),
                focus: cx.focus_handle(),
                buttons: [cx.focus_handle(), cx.focus_handle()],
            },
            Asker::Ssh => Kind::Secret {
                buttons: [cx.focus_handle(), cx.focus_handle()],
            },
        };
        let events = cx.subscribe_in(&field, window, |this, field, event, window, cx| {
            match event {
                fe_ui::TextFieldEvent::Submitted => {
                    let answer = field.read(cx).value().to_owned();
                    this.answer(Some(answer), cx);
                }
                // Focus gone elsewhere in the window. Still in the field,
                // the window went inactive, and the prompt stays. ssh's
                // has buttons to go to: `left` watches the whole of it.
                fe_ui::TextFieldEvent::Blurred
                    if matches!(this.kind, Kind::Git)
                        && !field.focus_handle(cx).is_focused(window)
                        && this.reply.is_some() =>
                {
                    this.answer(None, cx);
                }
                _ => {}
            }
        });
        let left = cx.on_focus_out(&within, window, |this, _, window, cx| {
            // Still within it, the window went inactive.
            if !this.within.contains_focused(window, cx) {
                this.answer(None, cx);
            }
        });
        // Before any binding: the read-only editor binds Escape and Tab.
        let keys = {
            let this = cx.weak_entity();
            let shown_in = window.window_handle().window_id();
            cx.intercept_keystrokes(move |event, window, cx| {
                if window.window_handle().window_id() == shown_in {
                    this.update(cx, |this, cx| this.on_ssh_key(&event.keystroke, window, cx))
                        .ok();
                }
            })
        };
        let activation = cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() && this.reply.is_some() {
                // The layer reads it as it shows it.
                let prompt = cx.entity();
                window.defer(cx, move |window, cx| show(&prompt, window, cx));
            }
        });
        let closed = cx.observe_release(workbench, |this, _, cx| this.answer(None, cx));
        Self {
            id: asked.id,
            window: window.window_handle().window_id(),
            request: asked.request,
            reply: Some(asked.reply),
            field,
            kind,
            within,
            workbench: workbench.downgrade(),
            _subscriptions: [events, left, keys, activation, closed],
        }
    }

    /// Sends `answer`, or with `None` cancels, and goes.
    fn answer(&mut self, answer: Option<String>, cx: &mut Context<Self>) {
        let Some(reply) = self.reply.take() else {
            return;
        };
        reply.send(answer).ok();
        // Nothing typed is kept.
        self.field.update(cx, |field, cx| field.set_value("", cx));
        cx.emit(DismissEvent);
        finished(&cx.entity(), cx);
    }

    /// What an ssh prompt's focus goes among, where it starts first; none
    /// for git's, whose field the layer focuses.
    fn stops(&self, cx: &App) -> Vec<FocusHandle> {
        let (first, buttons) = match &self.kind {
            Kind::Git => return Vec::new(),
            Kind::Secret { buttons } => (self.field.focus_handle(cx), buttons),
            Kind::UnknownHost { focus, buttons, .. } => (focus.clone(), buttons),
        };
        [first].into_iter().chain(buttons.iter().cloned()).collect()
    }

    /// An ssh prompt: its `title` as a heading, which the frame's name
    /// doesn't draw, then `body` and `footer`, within its focus.
    fn around(
        &self,
        title: String,
        body: impl IntoElement,
        footer: impl IntoElement,
        window: &mut Window,
        cx: &mut App,
    ) -> gpui::Div {
        let heading = div()
            .id("ssh-sign-in-title")
            .debug_selector(|| "ssh-sign-in-title".into());
        let heading = fe_ui::node(heading, window, cx, fe_ui::Role::Heading, title.clone());
        div()
            .track_focus(&self.within)
            // A press on nothing in it doesn't focus `within`.
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .child(
                heading
                    .px_3()
                    .pt_2()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .child(body)
            .child(footer)
    }

    /// Escape cancels git's prompt.
    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        if keystroke.key == "escape" && !keystroke.modifiers.modified() {
            self.answer(None, cx);
            cx.stop_propagation();
        }
    }

    /// Escape cancels an ssh prompt; Tab moves among its stops.
    fn on_ssh_key(&mut self, keystroke: &Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        if self.reply.is_none() || !self.within.contains_focused(window, cx) {
            return;
        }
        let modified = keystroke.modifiers.modified();
        let shift_alone = keystroke.modifiers == Modifiers::shift();
        if keystroke.key == "escape" && !modified {
            self.answer(None, cx);
        } else if keystroke.key == "tab" && (!modified || shift_alone) {
            self.tab(shift_alone, window, cx);
        } else {
            return;
        }
        cx.stop_propagation();
    }

    /// Focuses the next of an ssh prompt's stops, or with `back` the one
    /// before: the window's own tab order would leave the prompt.
    fn tab(&self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        let stops = self.stops(cx);
        let len = stops.len();
        let next = match stops.iter().position(|stop| stop.is_focused(window)) {
            Some(at) if back => (at + len - 1) % len,
            Some(at) => (at + 1) % len,
            None if back => len - 1,
            None => 0,
        };
        window.focus(&stops[next], cx);
    }

    /// The row under an ssh prompt: `status`, then Cancel and the button
    /// that answers, `confirm`.
    fn footer(
        &self,
        status: Option<String>,
        [cancel, accept]: &[FocusHandle; 2],
        confirm: fe_ui::Button,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let muted = fe_ui::ui_theme(cx).muted_text;
        let cancel = fe_ui::Button::new(
            verbatim!("ssh-sign-in-cancel"),
            text!("workbench-git-cancel"),
        )
        .small()
        .focus_handle(cancel)
        .on_click(cx.listener(|this, _, _, cx| this.answer(None, cx)));
        div()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .py_1()
            .child(div().flex_1().min_w_0().text_color(muted).children(status))
            .child(
                div()
                    .debug_selector(|| "ssh-sign-in-cancel".into())
                    .child(cancel),
            )
            .child(
                div()
                    .debug_selector(|| "ssh-sign-in-confirm".into())
                    .child(confirm.small().focus_handle(accept)),
            )
    }
}

/// ssh's `text` in a read-only editor, to be read and selected.
fn message(text: &str, cx: &mut Context<CredentialPrompt>) -> Entity<EditorView> {
    let palette = fe_gpui::editor_palette(cx);
    let mut theme = EditorTheme::from_palette(&palette, &EditorSettings::default(), cx);
    theme.font_size = px(MESSAGE_SIZE);
    cx.new(|cx| {
        let mut model = EditorModel::new(Buffer::new(text), None);
        model.set_soft_wrap(true);
        model.set_cursor_line(false);
        let mut view = EditorView::new(model, theme, cx);
        view.set_read_only(true, cx);
        view.set_gutter(false, cx);
        view.set_vim_off(true, cx);
        view
    })
}

impl Render for CredentialPrompt {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = fe_ui::ui_theme(cx);
        let remote = self.request.remote.clone();
        let remote = remote.as_str();
        let prompt = self.request.prompt.trim().to_owned();
        let frame = fe_ui::PaletteFrame::new(&ui);
        let field = || div().px_3().py_2().child(self.field.clone());
        let frame = match &self.kind {
            Kind::Git => frame
                .name(tr!("workbench-git-askpass-title", remote = remote))
                .input(field())
                .status(tr!("workbench-git-askpass-status", remote = remote)),
            Kind::Secret { buttons } => {
                let status = tr!("workbench-git-askpass-ssh-status", remote = remote);
                let ok = fe_ui::Button::new(
                    verbatim!("ssh-sign-in-ok"),
                    text!("workbench-git-askpass-ok"),
                )
                .primary()
                .on_click(cx.listener(|this, _, _, cx| {
                    let answer = this.field.read(cx).value().to_owned();
                    this.answer(Some(answer), cx);
                }));
                let label = div().id("ssh-sign-in-prompt");
                let label = fe_ui::node(label, window, cx, fe_ui::Role::Label, prompt.clone());
                let title = tr!("workbench-git-askpass-title", remote = remote).to_string();
                let body = div()
                    .child(label.px_3().pt_2().child(prompt))
                    .child(field());
                let footer = self.footer(Some(status.to_string()), buttons, ok, cx);
                frame
                    .name(title.clone())
                    .input(self.around(title, body, footer, window, cx))
            }
            Kind::UnknownHost {
                text,
                focus,
                buttons,
            } => {
                let connect = fe_ui::Button::new(
                    verbatim!("ssh-sign-in-connect"),
                    text!("workbench-git-askpass-connect"),
                )
                .on_click(cx.listener(|this, _, _, cx| this.answer(Some("yes".into()), cx)));
                let rows: usize = (prompt.lines())
                    .map(|line| line.chars().count().div_ceil(MESSAGE_COLUMNS).max(1))
                    .sum();
                let row = text.read(cx).theme().line_height * MESSAGE_SIZE;
                let height = px(row * (rows.min(MESSAGE_ROWS) + 1) as f32);
                let name = tr!("workbench-git-askpass-ssh-message");
                let boxed = div()
                    .id("ssh-sign-in-message")
                    .debug_selector(|| "ssh-sign-in-message".into());
                let boxed = fe_ui::node(boxed, window, cx, fe_ui::Role::Label, name);
                let title =
                    tr!("workbench-git-askpass-unknown-host-title", remote = remote).to_string();
                let body = div()
                    .track_focus(focus)
                    .child(boxed.px_1().py_1().h(height).child(text.clone()));
                let footer = self.footer(None, buttons, connect, cx);
                frame
                    .name(title.clone())
                    .input(self.around(title, body, footer, window, cx))
            }
        };
        div()
            .on_key_down(cx.listener(Self::on_key_down))
            .absolute()
            .inset_0()
            .child(frame)
    }
}

#[cfg(all(test, unix))]
impl CredentialPrompt {
    /// What it says: its name, its status, and the field's placeholder.
    pub(crate) fn shown_text(&self, cx: &App) -> [String; 3] {
        let remote = self.request.remote.as_str();
        [
            tr!("workbench-git-askpass-title", remote = remote).to_string(),
            tr!("workbench-git-askpass-status", remote = remote).to_string(),
            self.field.read(cx).placeholder_text().to_string(),
        ]
    }

    pub(crate) fn is_masked(&self, cx: &App) -> bool {
        self.field.read(cx).is_masked()
    }

    /// The text of an unknown host's message, as its editor has it.
    pub(crate) fn host_text(&self, cx: &App) -> Option<String> {
        match &self.kind {
            Kind::UnknownHost { text, .. } => {
                Some(text.read(cx).model().buffer().text().to_string())
            }
            Kind::Git | Kind::Secret { .. } => None,
        }
    }

    /// What's typed in it.
    pub(crate) fn typed(&self, cx: &App) -> String {
        self.field.read(cx).value().to_owned()
    }
}

/// The prompt showing or hidden, if any, and how many wait behind it.
#[cfg(all(test, unix))]
pub(crate) fn prompts(cx: &mut App) -> (Option<Entity<CredentialPrompt>>, usize) {
    let prompts = cx.default_global::<Prompts>();
    (prompts.current.clone(), prompts.waiting.len())
}
