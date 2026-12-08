//! Toasts: app-wide notifications, shown at the bottom right of a window,
//! above the status bar, that take focus only when asked to.
//!
//! [`show`] sends a [`Toast`] (info, warning or error, a message, an
//! optional detail and an optional action) from anywhere to the active
//! window, else the first: each [`Workbench`](crate::Workbench) keeps a
//! [`ToastLayer`] that draws them. At most [`MAX_SHOWN`] show, newest at
//! the bottom, and more wait their turn; one identical to a toast still
//! shown or waiting counts up (`×3`) instead. Info and warnings go after
//! [`LIFETIME`], errors stay until dismissed, and a toast's timer stops
//! while the pointer is over it. Each has a close button;
//! `toast.dismiss_all` ("Dismiss Notifications") dismisses every one.
//! Clicking an action runs its command where focus is, as the command
//! palette would, and dismisses the toast.
//!
//! A toast can instead ask a question: [`Choices`], a button per title and
//! a reply that gets the index clicked, or none if the toast goes any other
//! way (closed, dismissed, dropped from a full queue, or its window
//! closing). It stays until then, whatever its level, and never merges
//! with another.
//!
//! Showing, hovering, clicking or dismissing a toast leaves focus where it
//! is, and with it the editor's vim mode: a click on a toast's button
//! doesn't focus it, and the toast occludes what's under it, so a click on
//! it focuses nothing beneath.
//!
//! From the keyboard, `toast.focus` ("Toast: Focus") focuses the newest
//! toast's first button, in its key context `toast`: Tab and Shift-Tab
//! (`toast.next_button`, `toast.previous_button`) move between its buttons,
//! answers or action first and the close button last; Enter or Space
//! presses the focused one, and Escape (`toast.dismiss`) dismisses it,
//! answering a question with none. The focused button draws the focus
//! ring, and the toast's timer stops while it has focus. Once the toast
//! goes, focus goes back where it was before `toast.focus`.
//!
//! A toast that shows slides up [`SLIDE`] into its place and fades in over
//! `motion.base` (150 ms); one that goes, dismissed or expired, fades out
//! where it was over `motion.fast` (80 ms), out of the layout, so the
//! toasts left are in their places on the next frame. Both are kiln-ui's
//! tween, settled with Reduce Motion.
//!
//! The queue and its timers are [`ToastQueue`], which knows nothing of
//! GPUI: it's told the time.
//!
//! `toast.dismiss_all` and the focus commands are typed commands on the
//! workbench.

use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::Rc,
    time::{Duration, Instant, SystemTime},
};

use crate::workbench::git_commands::git_log::float_shadow;
use fe_command::{CommandId, Invocation, Source, Value};
use fe_ui::{ActiveTheme as _, Button, Icon, IconButton, MOTION_BASE, MOTION_FAST, Tween, radius};
use gpui::{
    AnyWindowHandle, App, Bounds, Context, Entity, FocusHandle, HoverListenerMode,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render, ScrollHandle,
    SharedString, Size, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    WeakEntity, WeakFocusHandle, Window, WindowId, div, point, prelude::FluentBuilder as _, px,
    svg,
};
use kiln_l10n::{Text, text, tr};

#[path = "notification_inbox.rs"]
pub(crate) mod notification_inbox;

use crate::workbench::notification_inbox_view::source_icon;
use notification_inbox::{
    Disposition, FOCUS_IDLE, NotificationId, NotificationInbox, NotificationSource, Resolution,
};

/// How many toasts show at once.
pub(crate) const MAX_SHOWN: usize = 3;

/// How many toasts wait for room, at most: past that, the oldest waiting
/// is dropped.
pub(crate) const MAX_WAITING: usize = 64;

/// How long info and warnings show, not counting time under the pointer.
pub(crate) const LIFETIME: Duration = Duration::from_secs(6);

/// A toast's width.
const WIDTH: f32 = 340.;

/// How far a toast sits from the editor area's edges.
const MARGIN: f32 = 12.;

/// How far below its place a toast that shows starts, at opacity 0.
const SLIDE: f32 = 8.;

/// How many actions a toast has room for: its action, or its choices.
pub(crate) const MAX_ACTIONS: usize = 2;

/// How bad it is: info and warnings go by themselves, errors stay.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Level {
    Info,
    Warning,
    Error,
    Success,
}

/// The question a toast asks: a button per title, and who to tell which
/// was chosen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Choices {
    titles: Vec<String>,
    reply: Rc<Reply>,
}

impl Choices {
    #[cfg(test)]
    pub(crate) fn titles(&self) -> &[String] {
        &self.titles
    }

    /// Answers `choice`, as clicking its button does.
    #[cfg(test)]
    pub(crate) fn choose(&self, choice: usize) {
        self.answer(Some(choice));
    }

    /// Answers `choice` (an index into the titles, or none), unless it was
    /// answered already.
    fn answer(&self, choice: Option<usize>) {
        self.reply.answer(choice);
    }

    /// The same buttons, answering no one: for a toast's look once it's
    /// gone, which mustn't keep the reply from its answer of none.
    fn inert(&self) -> Self {
        Self {
            titles: self.titles.clone(),
            reply: Rc::new(Reply(RefCell::new(None))),
        }
    }
}

/// A reply to a question, which is answered once: with the choice, or none
/// when the last handle to it is dropped unanswered.
struct Reply(RefCell<Option<Answer>>);

type Answer = Box<dyn FnOnce(Option<usize>)>;

impl Reply {
    fn answer(&self, choice: Option<usize>) {
        let reply = self.0.borrow_mut().take();
        if let Some(reply) = reply {
            reply(choice);
        }
    }
}

impl Drop for Reply {
    fn drop(&mut self) {
        self.answer(None);
    }
}

impl PartialEq for Reply {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

impl Eq for Reply {}

impl std::fmt::Debug for Reply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Reply")
    }
}

/// A notification to show: see [`show`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Toast {
    pub level: Level,
    pub message: String,
    /// A second, quieter line.
    pub detail: Option<String>,
    /// A button's label, and the command it runs.
    pub action: Option<(String, CommandId)>,
    /// A question, with a button per answer.
    pub choices: Option<Choices>,
    /// What the action's command is given, if anything.
    pub action_args: Option<Value>,
    /// Who raised it, for the notification inbox: the app's own if none.
    pub source: Option<NotificationSource>,
}

impl Toast {
    pub(crate) fn new(level: Level, message: impl Into<String>) -> Self {
        Self {
            level,
            message: message.into(),
            detail: None,
            action: None,
            choices: None,
            action_args: None,
            source: None,
        }
    }

    /// Says who raised it, as the inbox shows.
    pub(crate) fn source(mut self, source: NotificationSource) -> Self {
        self.source = Some(source);
        self
    }

    pub(crate) fn info(message: impl Into<String>) -> Self {
        Self::new(Level::Info, message)
    }

    pub(crate) fn warning(message: impl Into<String>) -> Self {
        Self::new(Level::Warning, message)
    }

    pub(crate) fn error(message: impl Into<String>) -> Self {
        Self::new(Level::Error, message)
    }

    #[cfg_attr(not(test), allow(dead_code, reason = "no caller yet"))]
    pub(crate) fn success(message: impl Into<String>) -> Self {
        Self::new(Level::Success, message)
    }

    /// How many buttons the toast shows: its action and a button per
    /// choice. A question alone (no action) with more choices than
    /// [`MAX_ACTIONS`] shows that many, the last of them its More button.
    pub(crate) fn action_count(&self) -> usize {
        let choices = self.choices.as_ref().map_or(0, |choices| {
            self.overflow_from()
                .map_or(choices.titles.len(), |_| MAX_ACTIONS)
        });
        usize::from(self.action.is_some()) + choices
    }

    /// The first choice that goes into the More menu, if some do: a
    /// question alone with more choices than there is room for.
    pub(crate) fn overflow_from(&self) -> Option<usize> {
        let choices = self.choices.as_ref()?;
        (self.action.is_none() && choices.titles.len() > MAX_ACTIONS).then_some(MAX_ACTIONS - 1)
    }

    pub(crate) fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub(crate) fn action(mut self, label: impl Into<String>, command: CommandId) -> Self {
        self.action = Some((label.into(), command));
        self
    }

    /// Gives the action's command `args`.
    pub(crate) fn action_args(mut self, args: Value) -> Self {
        self.action_args = Some(args);
        self
    }

    /// Asks a question: a button per title, in the place of the action's.
    /// `reply` gets the index of the one clicked, or none if the toast goes
    /// without one. The toast stays until then.
    pub(crate) fn choices(
        mut self,
        titles: Vec<String>,
        reply: impl FnOnce(Option<usize>) + 'static,
    ) -> Self {
        self.choices = Some(Choices {
            titles,
            reply: Rc::new(Reply(RefCell::new(Some(Box::new(reply))))),
        });
        self
    }
}

/// A toast in a queue, for as long as it's there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ToastId(u64);

impl ToastId {
    /// The first id [`ToastLayer::push`] gives a toast that didn't show, so
    /// has no place in the queue: held by Focus mode or sent to the inbox.
    /// They count down from here, the queue's up from 0.
    const UNQUEUED: u64 = u64::MAX;
}

/// When a shown toast goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Timer {
    /// Not by itself: an error.
    Stays,
    /// At this time.
    Runs(Instant),
    /// This long after the pointer leaves it.
    Paused(Duration),
}

/// A toast in a [`ToastQueue`]: shown or waiting.
#[derive(Clone, Debug)]
pub(crate) struct Entry {
    pub id: ToastId,
    pub toast: Toast,
    /// How many times it was shown: 1, or more for an identical toast
    /// shown again while this one was there.
    pub count: usize,
    timer: Timer,
    /// Whether the pointer is over it, which stops its timer as keyboard
    /// focus does ([`ToastQueue::set_held`]).
    under_pointer: bool,
}

impl Entry {
    /// A copy that draws as it does, its question answering no one.
    fn inert(&self) -> Self {
        let mut copy = self.clone();
        copy.toast.choices = self.toast.choices.as_ref().map(Choices::inert);
        copy
    }

    /// Whether it's paused under the pointer.
    #[cfg(test)]
    pub(crate) fn hovered(&self) -> bool {
        matches!(self.timer, Timer::Paused(_))
    }

    /// Its timer from `now`, or with its time in full while it's under the
    /// pointer.
    fn start(&mut self, now: Instant) {
        self.timer = match (self.toast.level, self.timer) {
            _ if self.toast.choices.is_some() => Timer::Stays,
            (Level::Error, _) => Timer::Stays,
            (_, Timer::Paused(_)) => Timer::Paused(LIFETIME),
            _ => Timer::Runs(now + LIFETIME),
        };
    }
}

/// What [`ToastQueue::push_merging`] did.
pub(crate) struct Pushed {
    pub id: ToastId,
    /// Whether the toast was counted into one already there.
    pub merged: bool,
    /// The waiting toast dropped to make room, if one was.
    pub evicted: Option<ToastId>,
}

impl Pushed {
    fn merged(id: ToastId) -> Self {
        Self {
            id,
            merged: true,
            evicted: None,
        }
    }
}

/// The toasts of a window, with no GPUI: those shown, oldest first, and
/// those waiting for room, each told the time when it matters.
#[derive(Debug, Default)]
pub(crate) struct ToastQueue {
    shown: Vec<Entry>,
    waiting: VecDeque<Entry>,
    next_id: u64,
    /// The toast with keyboard focus, whose timer stays stopped until it
    /// loses it, whatever the pointer does.
    held: Option<ToastId>,
}

impl ToastQueue {
    /// Shows `toast` at `now`, at the bottom, or has it wait if
    /// [`MAX_SHOWN`] show, dropping the oldest waiting if [`MAX_WAITING`]
    /// already do. One identical to a toast shown or waiting counts that one
    /// up instead, a shown one's timer starting again.
    #[cfg(test)]
    pub(crate) fn push(&mut self, toast: Toast, now: Instant) -> ToastId {
        self.push_merging(toast, now).id
    }

    /// [`push`](Self::push), also saying whether the toast was counted into
    /// one already there.
    pub(crate) fn push_merging(&mut self, toast: Toast, now: Instant) -> Pushed {
        let merges = toast.choices.is_none();
        if let Some(entry) = (self.shown.iter_mut()).find(|entry| merges && entry.toast == toast) {
            entry.count += 1;
            entry.start(now);
            return Pushed::merged(entry.id);
        }
        if let Some(entry) = (self.waiting.iter_mut()).find(|entry| merges && entry.toast == toast)
        {
            entry.count += 1;
            return Pushed::merged(entry.id);
        }
        let id = ToastId(self.next_id);
        self.next_id += 1;
        let entry = Entry {
            id,
            toast,
            count: 1,
            timer: Timer::Stays,
            under_pointer: false,
        };
        self.waiting.push_back(entry);
        let mut evicted = None;
        if self.waiting.len() > MAX_WAITING
            && let Some(dropped) = self.waiting.pop_front()
        {
            log::info!("too many notifications, dropped: {}", dropped.toast.message);
            evicted = Some(dropped.id);
        }
        self.fill(now);
        Pushed {
            id,
            merged: false,
            evicted,
        }
    }

    /// The toasts shown, oldest (top) first.
    pub(crate) fn shown(&self) -> &[Entry] {
        &self.shown
    }

    /// How many wait for room.
    #[cfg(test)]
    pub(crate) fn waiting(&self) -> usize {
        self.waiting.len()
    }

    /// Dismisses toast `id`, shown or waiting, the next waiting taking a
    /// shown one's place. False if it's not there.
    pub(crate) fn dismiss(&mut self, id: ToastId, now: Instant) -> bool {
        let before = self.shown.len() + self.waiting.len();
        self.shown.retain(|entry| entry.id != id);
        self.waiting.retain(|entry| entry.id != id);
        self.fill(now);
        self.shown.len() + self.waiting.len() != before
    }

    /// Toast `id`, shown or waiting.
    fn entry(&self, id: ToastId) -> Option<&Entry> {
        (self.shown.iter().chain(&self.waiting)).find(|entry| entry.id == id)
    }

    /// The toasts shown or waiting.
    fn ids(&self) -> Vec<ToastId> {
        (self.shown.iter().chain(&self.waiting))
            .map(|entry| entry.id)
            .collect()
    }

    /// Dismisses every toast, waiting ones too. False if there were none.
    pub(crate) fn dismiss_all(&mut self) -> bool {
        let any = !self.shown.is_empty() || !self.waiting.is_empty();
        self.shown.clear();
        self.waiting.clear();
        any
    }

    /// The pointer came onto (`true`) or left shown toast `id` at `now`:
    /// its timer stops, with the time it had left, or runs on unless the
    /// toast has keyboard focus.
    pub(crate) fn set_hovered(&mut self, id: ToastId, hovered: bool, now: Instant) {
        if let Some(entry) = self.shown.iter_mut().find(|entry| entry.id == id) {
            entry.under_pointer = hovered;
        }
        self.pause(id, now);
    }

    /// Holds shown toast `id`, which has keyboard focus, at `now`: its timer
    /// stops as it does under the pointer, until it's let go (`None`) and
    /// runs on unless the pointer is over it.
    pub(crate) fn set_held(&mut self, id: Option<ToastId>, now: Instant) {
        let old = std::mem::replace(&mut self.held, id);
        for id in old.into_iter().chain(id) {
            self.pause(id, now);
        }
    }

    /// Stops toast `id`'s timer, with the time it had left, while the
    /// pointer is over it or it has keyboard focus, else runs it on.
    fn pause(&mut self, id: ToastId, now: Instant) {
        let held = self.held == Some(id);
        let Some(entry) = self.shown.iter_mut().find(|entry| entry.id == id) else {
            return;
        };
        entry.timer = match (entry.timer, entry.under_pointer || held) {
            (Timer::Runs(until), true) => Timer::Paused(until.saturating_duration_since(now)),
            (Timer::Paused(left), false) => Timer::Runs(now + left),
            (timer, _) => timer,
        };
    }

    /// The newest toast shown: the bottom one.
    pub(crate) fn newest(&self) -> Option<&Entry> {
        self.shown.last()
    }

    /// Shown toast `id`.
    fn shown_entry(&self, id: ToastId) -> Option<&Entry> {
        self.shown.iter().find(|entry| entry.id == id)
    }

    /// Dismisses the toasts whose time is up at `now`, waiting ones taking
    /// their place. Whether any went.
    pub(crate) fn expire(&mut self, now: Instant) -> bool {
        let before = self.shown.len();
        self.shown
            .retain(|entry| !matches!(entry.timer, Timer::Runs(until) if until <= now));
        let expired = self.shown.len() != before;
        self.fill(now);
        expired
    }

    /// When the next toast's time is up, if one's is running.
    pub(crate) fn next_deadline(&self) -> Option<Instant> {
        (self.shown.iter())
            .filter_map(|entry| match entry.timer {
                Timer::Runs(until) => Some(until),
                Timer::Stays | Timer::Paused(_) => None,
            })
            .min()
    }

    /// Shows waiting toasts while there's room, their timers from `now`.
    fn fill(&mut self, now: Instant) {
        while self.shown.len() < MAX_SHOWN
            && let Some(mut entry) = self.waiting.pop_front()
        {
            entry.start(now);
            self.shown.push(entry);
        }
    }
}

/// Shows `toast` in the active window, else the first one open, from
/// anywhere. With no workbench window open, it's only logged.
pub(crate) fn show(cx: &mut App, toast: Toast) {
    let Some(layer) = layer_for(cx.active_window().map(|window| window.window_id()), cx) else {
        log::info!("no window to show a toast in: {}", toast.message);
        return;
    };
    layer.update(cx, |layer, cx| layer.push(toast, cx));
}

/// Shows that lane `lane`, `name`, is done with `files` files to review:
/// an agent's toast with a Review changes action, which runs
/// `agent.review_lane` for the lane, and Later.
pub(crate) fn show_lane_review(
    cx: &mut App,
    lane: fe_editor::lane::LaneId,
    name: &str,
    files: usize,
) {
    let message = tr!(
        "workbench-toast-lane-done",
        lane = lane.get(),
        name = name,
        files = files
    );
    let toast = Toast::info(message.to_string())
        .source(NotificationSource::Agent)
        .action(
            tr!("workbench-toast-review-changes").to_string(),
            CommandId::parse(crate::git_panel::REVIEW_LANE_COMMAND).expect("a valid command ID"),
        )
        .action_args(Value::from_iter([("lane", lane.get())]))
        .choices(vec![tr!("workbench-toast-later").to_string()], |_| {});
    show(cx, toast);
}

/// The layer of window `active` if it has one, else the first one open.
fn layer_for(active: Option<WindowId>, cx: &mut App) -> Option<Entity<ToastLayer>> {
    if !cx.has_global::<Layers>() {
        return None;
    }
    let open: Vec<WindowId> = (cx.windows().iter())
        .map(|window| window.window_id())
        .collect();
    let layers = &mut cx.global_mut::<Layers>().0;
    // A layer can outlive its window for a moment as it closes.
    layers.retain(|(window, layer)| open.contains(window) && layer.upgrade().is_some());
    let live = |(_, layer): &(WindowId, WeakEntity<ToastLayer>)| layer.upgrade();
    (layers.iter())
        .find(|(window, _)| Some(*window) == active)
        .and_then(live)
        .or_else(|| layers.iter().find_map(live))
}

/// Each window's layer, oldest window first.
#[derive(Default)]
struct Layers(Vec<(WindowId, WeakEntity<ToastLayer>)>);

impl gpui::Global for Layers {}

/// A window's toasts, drawn as a column the workbench places at the
/// bottom right, with the timer that dismisses them.
pub(crate) struct ToastLayer {
    queue: ToastQueue,
    /// Every toast pushed, kept after it goes.
    inbox: NotificationInbox,
    /// `workbench.notifications`: which toasts show.
    level: fe_config::NotificationLevel,
    /// Focus mode: non-urgent toasts wait in `held` until the user has been
    /// idle for [`FOCUS_IDLE`]. Not persisted.
    focus: bool,
    /// When a key or the mouse last had input in the window.
    last_input: Instant,
    /// Toasts Focus mode holds, oldest first, by their notification.
    held: Vec<(NotificationId, Toast)>,
    /// The ids [`ToastLayer::push`] gave toasts that didn't show, by their
    /// notifications, so a dismiss of one reaches it; for as long as the
    /// notification is open.
    unqueued: Vec<(ToastId, Handle)>,
    /// The questions of notifications that never had a toast, which the
    /// inbox answers; dropped unanswered once their notification is gone.
    kept_choices: Vec<(NotificationId, Choices)>,
    next_unqueued: u64,
    /// Wakes the layer when the next toast's time is up.
    timer: Option<Task<()>>,
    /// The column's scroll, when the toasts are taller than the window.
    scroll: ScrollHandle,
    /// The room the editor area leaves a toast (its size less both
    /// margins), as [`Placed`] read it this frame; none with no area.
    room: Rc<Cell<Option<Size<Pixels>>>>,
    /// With no area, the height the viewport leaves the column between its
    /// bottom offset and the top margin, as [`Placed`] read it this frame.
    fallback_height: Rc<Cell<Option<Pixels>>>,
    /// The toast given keyboard focus, from `toast.focus` until it goes or
    /// focus is given back: focus may leave it meanwhile, for a picker
    /// opened from it, say, and come back to the same button.
    focused: Option<Focused>,
    /// The focused toast's card, in key context `toast`, which holds its
    /// buttons.
    card: FocusHandle,
    /// The focused toast's buttons' focus, in its tab order: as many as
    /// the most buttons a focused toast has had.
    buttons: Vec<FocusHandle>,
    /// The toast whose More menu is open.
    more: Option<ToastId>,
    /// Where focus was before the last `toast.focus`, kept once its toast
    /// has gone: a picker opened from the toast may give focus back to the
    /// toast's button after that, when it's no longer drawn, and then focus
    /// goes here.
    fallback: Option<WeakFocusHandle>,
    window: AnyWindowHandle,
    /// The toasts shown when a screen reader was last told, each with its
    /// count then: one not among them is new, or shown again.
    announced: Vec<(ToastId, usize)>,
    /// The toasts shown that the last frame drew, in order, as they looked
    /// ([`Entry::inert`], with their More menus open or not), each with its
    /// opacity: one gone since fades out from there.
    drawn: Vec<Drawn>,
    /// The toasts shown on their way into place, since they first drew.
    arriving: Vec<(ToastId, Tween)>,
    /// The toasts gone that are still fading out.
    leaving: Vec<Leaving>,
    /// The layer's frame, which the toasts fading out are placed in.
    frame: ScrollHandle,
    /// How far the frame reaches below the newest toast's place, as the
    /// last frame drew it: [`SLIDE`] while a toast arrives, so the
    /// column's clip doesn't cut it, else none. [`Placed`] puts the frame
    /// that much lower.
    overhang: Rc<Cell<Pixels>>,
    /// What the last frame drew, for tests: each toast's message and
    /// opacity, those shown top to bottom, then those fading out.
    looks: Vec<(String, f32)>,
    _focus_in: Subscription,
    _focus_out: Subscription,
    _focus_lost: Subscription,
}

/// What the id of a toast that didn't show stands for: its notification
/// until Focus mode shows it, then the queue's toast, which the inbox may
/// have let go of by then.
#[derive(Clone, Copy)]
enum Handle {
    Notification(NotificationId),
    Queued(ToastId),
}

/// A toast gone from the queue, fading out as and where the last frame
/// drew it, clipped as the column clipped it then. The bounds are that
/// frame's, as is `anchor`, the layer's frame's right edge and the newest
/// toast's place's bottom, which the layer is placed by.
/// A toast shown as the last frame drew it.
struct Drawn {
    entry: Entry,
    /// Whether its More menu was open.
    more_open: bool,
    opacity: f32,
}

struct Leaving {
    entry: Entry,
    /// Whether its More menu was open as it went, which it stays as it
    /// fades, whatever menu opens after.
    more_open: bool,
    tween: Tween,
    /// The column's bounds, its scroll's clip.
    clip: Bounds<Pixels>,
    /// The card, scrolled and on its way in as it was.
    card: Bounds<Pixels>,
    anchor: gpui::Point<Pixels>,
}

/// The toast with keyboard focus, and where focus was before.
struct Focused {
    id: ToastId,
    restore: Option<WeakFocusHandle>,
}

/// A toast's button, in its tab order: its answers or its action, then
/// its close button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ToastButton {
    Choice(usize),
    /// The More button, when choices overflow.
    More,
    /// A choice in the open More menu: its index among the choices.
    Overflow(usize),
    Action,
    Close,
}

impl Entry {
    /// Its buttons, in tab order; `more_open` for its More menu showing.
    pub(crate) fn buttons(&self, more_open: bool) -> Vec<ToastButton> {
        let answers = self.toast.choices.as_ref().map_or(0, |c| c.titles.len());
        let from = self.toast.overflow_from();
        let shown = from.unwrap_or(answers);
        let menu = match (from, more_open) {
            (Some(from), true) => from..answers,
            _ => 0..0,
        };
        (0..shown)
            .map(ToastButton::Choice)
            .chain(from.map(|_| ToastButton::More))
            .chain(menu.map(ToastButton::Overflow))
            .chain(self.toast.action.is_some().then_some(ToastButton::Action))
            .chain([ToastButton::Close])
            .collect()
    }
}

impl ToastLayer {
    /// The layer for `window`, which [`show`] sends its toasts to while it's
    /// the active window, or the first one open.
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let handle = window.window_handle();
        let layer = cx.weak_entity();
        cx.default_global::<Layers>()
            .0
            .push((handle.window_id(), layer));
        let card = cx.focus_handle();
        let focus_in = cx.on_focus_in(&card, window, |layer, _, cx| {
            if let Some(id) = layer.focused.as_ref().map(|focused| focused.id) {
                layer
                    .queue
                    .set_held(Some(id), cx.background_executor().now());
                layer.changed(cx);
            }
        });
        let focus_out = cx.on_focus_out(&card, window, |layer, _, window, cx| {
            layer.focus_left(window, cx);
        });
        let focus_lost = cx.on_focus_lost(window, |layer, window, cx| {
            layer.focus_lost(window, cx);
        });
        Self {
            queue: ToastQueue::default(),
            inbox: NotificationInbox::default(),
            level: cx
                .try_global::<kiln::GlobalSettings<fe_config::Settings>>()
                .map_or_else(Default::default, |global| {
                    global.settings().workbench.notifications
                }),
            focus: false,
            last_input: cx.background_executor().now(),
            held: Vec::new(),
            unqueued: Vec::new(),
            kept_choices: Vec::new(),
            next_unqueued: ToastId::UNQUEUED,
            timer: None,
            scroll: ScrollHandle::new(),
            room: Rc::default(),
            fallback_height: Rc::default(),
            focused: None,
            card,
            buttons: Vec::new(),
            more: None,
            fallback: None,
            window: handle,
            announced: Vec::new(),
            drawn: Vec::new(),
            arriving: Vec::new(),
            leaving: Vec::new(),
            frame: ScrollHandle::new(),
            overhang: Rc::default(),
            looks: Vec::new(),
            _focus_in: focus_in,
            _focus_out: focus_out,
            _focus_lost: focus_lost,
        }
    }

    /// Gives keyboard focus to the newest toast's first button, keeping
    /// where focus was to give it back once the toast goes. False, doing
    /// nothing, with no toast shown.
    pub(crate) fn focus_newest(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(newest) = self.queue.newest() else {
            return false;
        };
        let (id, count) = (
            newest.id,
            newest.buttons(self.more == Some(newest.id)).len(),
        );
        let restore = match self.focused.take() {
            // Focus is in a toast already: where it was before that.
            Some(focused) if self.holds_focus(window, cx) => focused.restore,
            _ => window.focused(cx).map(|focus| focus.downgrade()),
        };
        self.fallback = restore.clone();
        self.focused = Some(Focused { id, restore });
        while self.buttons.len() < count {
            self.buttons.push(cx.focus_handle().tab_stop(true));
        }
        self.queue
            .set_held(Some(id), cx.background_executor().now());
        // The newest, at the bottom, in view.
        self.scroll.scroll_to_bottom();
        window.focus(&self.buttons[0], cx);
        self.changed(cx);
        true
    }

    /// The focused toast and its button with focus: which, and its place
    /// in the toast's tab order.
    fn focused_button(&self, window: &Window) -> Option<(ToastId, usize, Vec<ToastButton>)> {
        let id = self.focused.as_ref()?.id;
        let buttons = self.queue.shown_entry(id)?.buttons(self.more == Some(id));
        let at =
            (self.buttons.iter().take(buttons.len())).position(|focus| focus.is_focused(window))?;
        Some((id, at, buttons))
    }

    /// Moves focus to the focused toast's next button, or with `back` its
    /// previous one, wrapping at the ends.
    pub(crate) fn move_focus(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, at, buttons)) = self.focused_button(window) else {
            // On the card itself: its first button, or its last going back.
            if self.holds_focus(window, cx)
                && let Some(entry) =
                    (self.focused.as_ref()).and_then(|f| self.queue.shown_entry(f.id))
            {
                let to = if back {
                    entry.buttons(self.more == Some(entry.id)).len() - 1
                } else {
                    0
                };
                window.focus(&self.buttons[to], cx);
                cx.notify();
            }
            return;
        };
        let count = buttons.len();
        let to = if back {
            (at + count - 1) % count
        } else {
            (at + 1) % count
        };
        window.focus(&self.buttons[to], cx);
        cx.notify();
    }

    /// Dismisses the focused toast, answering a question with none, and
    /// gives focus back where it was.
    pub(crate) fn dismiss_focused(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.focused.as_ref().map(|focused| focused.id) else {
            return;
        };
        self.give_back_focus(window, cx);
        self.dismiss(id, cx);
    }

    /// Lets go of the focused toast and puts focus back where it was
    /// before `toast.focus`, if that's still there.
    fn give_back_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(focused) = self.focused.take() else {
            return;
        };
        self.queue.set_held(None, cx.background_executor().now());
        if let Some(restore) = focused.restore.and_then(|restore| restore.upgrade()) {
            window.focus(&restore, cx);
        }
        self.changed(cx);
    }

    /// Focus landed on nothing drawn: if on the toast's card or one of its
    /// buttons, as a picker opened from a toast that has since gone gives
    /// it back to them, it goes where it was before `toast.focus`. Focus
    /// lost elsewhere is someone else's.
    fn focus_lost(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ours = window
            .focused(cx)
            .is_some_and(|focus| focus == self.card || self.buttons.contains(&focus));
        if !ours {
            return;
        }
        let shown = (self.focused.as_ref()).is_some_and(|f| self.queue.shown_entry(f.id).is_some());
        if shown {
            return;
        }
        self.focused = None;
        if let Some(restore) = self.fallback.as_ref().and_then(WeakFocusHandle::upgrade) {
            window.focus(&restore, cx);
        }
    }

    /// Ends the focus session for a press on the toast's action: focus
    /// goes back where it was before `toast.focus` only if it's still in
    /// the toast, as when the press is from the keyboard. Focus that has
    /// moved on, as before a click, stays, for the action to run there.
    fn end_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.holds_focus(window, cx) {
            self.give_back_focus(window, cx);
        } else if self.focused.take().is_some() {
            self.queue.set_held(None, cx.background_executor().now());
            self.changed(cx);
        }
    }

    /// Whether focus is on the focused toast's card or one of its buttons:
    /// also when the toast has just gone and they're no longer drawn.
    fn holds_focus(&self, window: &Window, cx: &App) -> bool {
        window
            .focused(cx)
            .is_some_and(|focus| focus == self.card || self.buttons.contains(&focus))
    }

    /// Focus left the focused toast: moved elsewhere, a picker say, which
    /// keeps the toast's session for focus to come back to, its timer
    /// running meanwhile; or lost as the toast went.
    fn focus_left(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(focused) = &self.focused else {
            return;
        };
        if self.queue.shown_entry(focused.id).is_none() {
            self.toast_gone(window, cx);
        } else {
            self.queue.set_held(None, cx.background_executor().now());
            self.changed(cx);
        }
    }

    /// The focused toast went: its session ends, and focus, if it was left
    /// on the toast, goes back where it was before `toast.focus`. Focus
    /// that has moved on stays where it is.
    fn toast_gone(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.focused.is_none() {
            return;
        }
        let stranded = window.focused(cx).is_none() || self.holds_focus(window, cx);
        if stranded {
            self.give_back_focus(window, cx);
        } else {
            self.focused = None;
            self.queue.set_held(None, cx.background_executor().now());
            self.changed(cx);
        }
    }

    /// The command palette's and the menu bar's actions, pressed in a
    /// focused toast: the shell beside the toasts handles them, out of the
    /// toast's reach, so focus goes back where it was first, and they run
    /// from there.
    fn forward_to_shell(
        &mut self,
        action: &dyn gpui::Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.give_back_focus(window, cx);
        window.dispatch_action(action.boxed_clone(), cx);
    }

    #[cfg(test)]
    pub(crate) fn queue(&self) -> &ToastQueue {
        &self.queue
    }

    /// Every toast pushed to this window, split into what needs the user
    /// and what's earlier.
    pub(crate) fn inbox(&self) -> &NotificationInbox {
        &self.inbox
    }

    /// Resolves notification `id` from the inbox, as `how` says it was
    /// dealt with there: its toast goes too, if it's still shown or
    /// waiting, a question it asks answered with none.
    pub(crate) fn resolve_notification(
        &mut self,
        id: NotificationId,
        how: Resolution,
        cx: &mut Context<Self>,
    ) {
        let toast = self.inbox.toast_of(id);
        if self.inbox.resolve(id, how)
            && let Some(toast) = toast
        {
            self.dismiss_toast(toast, cx);
        }
        cx.notify();
    }

    /// Removes notification `id` from the inbox, as its dismiss does to an
    /// Earlier one: its toast goes too, if it's still shown or waiting (an
    /// error without an action stays until dismissed).
    pub(crate) fn remove_notification(&mut self, id: NotificationId, cx: &mut Context<Self>) {
        let toast = self.inbox.toast_of(id);
        if self.inbox.remove(id) {
            if let Some(toast) = toast {
                self.dismiss_toast(toast, cx);
            }
            cx.notify();
        }
    }

    /// Removes the inbox's Earlier notifications, and the toasts of theirs
    /// still shown or waiting.
    pub(crate) fn clear_earlier(&mut self, cx: &mut Context<Self>) {
        for toast in self.inbox.clear_earlier() {
            self.dismiss_toast(toast, cx);
        }
        cx.notify();
    }

    /// Answers notification `id`'s question with its choice `choice`, as
    /// the choice's button on its toast would: the reply gets it, the toast
    /// goes, and the notification moves to Earlier. False, doing nothing, if
    /// its toast is no longer there to answer.
    pub(crate) fn answer_notification(
        &mut self,
        id: NotificationId,
        choice: usize,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(toast) = self.inbox.toast_of(id) else {
            // Never shown as a toast: the layer kept its question.
            let Some(at) = self.kept_choices.iter().position(|(kept, _)| *kept == id) else {
                return false;
            };
            let (_, choices) = self.kept_choices.remove(at);
            choices.answer(Some(choice));
            self.inbox.resolve(id, Resolution::Answered);
            cx.notify();
            return true;
        };
        let Some(choices) = (self.queue.entry(toast)).and_then(|entry| entry.toast.choices.clone())
        else {
            return false;
        };
        choices.answer(Some(choice));
        self.resolve(toast, Resolution::Answered, cx);
        true
    }

    /// Shows `toast` in this layer's window, whichever is active: for
    /// [`ToastLayer::dismiss`] once it's out of date.
    pub(crate) fn push(&mut self, toast: Toast, cx: &mut Context<Self>) -> ToastId {
        match notification_inbox::disposition(self.level, self.focus, &toast) {
            Disposition::Show => self.show_now(toast, cx),
            disposition => {
                let notification = self.inbox.record_unqueued(&toast, SystemTime::now());
                if let Some(choices) = toast.choices.clone() {
                    self.kept_choices.push((notification, choices));
                }
                if disposition == Disposition::Hold {
                    self.held.push((notification, toast));
                }
                let id = ToastId(self.next_unqueued);
                self.next_unqueued -= 1;
                self.unqueued.push((id, Handle::Notification(notification)));
                self.changed(cx);
                id
            }
        }
    }

    fn show_now(&mut self, toast: Toast, cx: &mut Context<Self>) -> ToastId {
        let now = cx.background_executor().now();
        let Pushed {
            id,
            merged,
            evicted,
        } = self.queue.push_merging(toast.clone(), now);
        self.inbox.record(&toast, id, merged, SystemTime::now());
        if let Some(evicted) = evicted {
            // Gone unseen, its question answered with none.
            self.inbox.resolve_toast(evicted, Resolution::Dismissed);
        }
        // The newest, at the bottom, shows even when they don't all fit.
        self.scroll.scroll_to_bottom();
        self.changed(cx);
        id
    }

    /// Sets `workbench.notifications`.
    pub(crate) fn set_level(
        &mut self,
        level: fe_config::NotificationLevel,
        cx: &mut Context<Self>,
    ) {
        if self.level != level {
            self.level = level;
            cx.notify();
        }
    }

    /// Whether Focus mode is on.
    pub(crate) fn focus_mode(&self) -> bool {
        self.focus
    }

    /// Turns Focus mode on or off; off shows what it held at once.
    pub(crate) fn toggle_focus_mode(&mut self, cx: &mut Context<Self>) {
        self.focus = !self.focus;
        self.last_input = cx.background_executor().now();
        self.changed(cx);
    }

    /// Notes key or mouse input in the window, which holds Focus mode's
    /// toasts back for [`FOCUS_IDLE`] more. The timer re-checks as it fires.
    pub(crate) fn note_input(&mut self, cx: &mut Context<Self>) {
        self.last_input = cx.background_executor().now();
    }

    /// When Focus mode next lets what it holds show: none while nothing is
    /// held.
    fn held_deadline(&self) -> Option<Instant> {
        (!self.held.is_empty()).then(|| self.last_input + FOCUS_IDLE)
    }

    /// Shows what Focus mode held, if it's off or the user is idle now.
    fn release_held(&mut self, now: Instant) {
        // What the inbox lost, or `workbench.notifications` now keeps out
        // of toasts, isn't shown; what's left is bounded by the inbox's.
        let inbox = &self.inbox;
        let queue = &self.queue;
        self.unqueued.retain(|(_, handle)| match handle {
            Handle::Notification(id) => inbox.is_open(*id),
            Handle::Queued(toast) => queue.entry(*toast).is_some(),
        });
        self.kept_choices.retain(|(id, _)| inbox.is_open(*id));
        let (level, inbox) = (self.level, &self.inbox);
        self.held.retain(|(id, toast)| {
            inbox.is_open(*id)
                && notification_inbox::disposition(level, false, toast) != Disposition::Inbox
        });
        if self.held.is_empty() || (self.focus && now < self.last_input + FOCUS_IDLE) {
            return;
        }
        for (id, toast) in std::mem::take(&mut self.held) {
            let Pushed {
                id: queued,
                merged,
                evicted,
            } = self.queue.push_merging(toast, now);
            match merged {
                true => {
                    self.inbox.merge_held(id, queued, SystemTime::now());
                }
                false => self.inbox.attach(id, queued),
            }
            // Its handles stand for the queue's toast now.
            for (_, handle) in &mut self.unqueued {
                if matches!(handle, Handle::Notification(n) if *n == id) {
                    *handle = Handle::Queued(queued);
                }
            }
            if let Some(evicted) = evicted {
                self.inbox.resolve_toast(evicted, Resolution::Dismissed);
            }
            self.scroll.scroll_to_bottom();
        }
    }

    /// Opens or closes `id`'s More menu, its choices past the buttons
    /// shown, which join the toast's tab order after the More button. The
    /// focused toast's focus stays on the same button, or goes to More when
    /// its button went with the menu: the focus handles are by position.
    fn toggle_more(&mut self, id: ToastId, window: &mut Window, cx: &mut Context<Self>) {
        let before = self
            .focused_button(window)
            .map(|(fid, at, buttons)| (fid, buttons[at]));
        let open = self.more != Some(id);
        self.more = open.then_some(id);
        let most = [Some(id), before.map(|(fid, _)| fid)]
            .into_iter()
            .flatten()
            .filter_map(|id| self.queue.shown_entry(id))
            .map(|entry| entry.buttons(true).len())
            .max()
            .unwrap_or(0);
        while self.buttons.len() < most {
            self.buttons.push(cx.focus_handle().tab_stop(true));
        }
        if let Some((fid, button)) = before
            && let Some(entry) = self.queue.shown_entry(fid)
        {
            let now = entry.buttons(self.more == Some(fid));
            let to = (now.iter().position(|b| *b == button))
                .or_else(|| now.iter().position(|b| *b == ToastButton::More));
            if let Some(to) = to {
                window.focus(&self.buttons[to], cx);
            }
        }
        cx.notify();
    }

    /// Dismisses toast `id` for having been dealt with as `how`: its action
    /// taken or a choice answered, which moves its notification to Earlier.
    fn resolve(&mut self, id: ToastId, how: Resolution, cx: &mut Context<Self>) {
        self.inbox.resolve_toast(id, how);
        self.dismiss_toast(id, cx);
    }

    pub(crate) fn dismiss(&mut self, id: ToastId, cx: &mut Context<Self>) {
        // A toast that didn't show: its notification, or the toast Focus
        // mode showed for it since.
        if let Some(at) = self
            .unqueued
            .iter()
            .position(|(unqueued, _)| *unqueued == id)
        {
            match self.unqueued.remove(at).1 {
                Handle::Notification(notification) => {
                    self.inbox.resolve(notification, Resolution::Dismissed);
                    self.changed(cx);
                }
                Handle::Queued(toast) => self.resolve(toast, Resolution::Dismissed, cx),
            }
            return;
        }
        self.resolve(id, Resolution::Dismissed, cx);
    }

    fn dismiss_toast(&mut self, id: ToastId, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        if self.queue.dismiss(id, now) {
            self.changed(cx);
        }
    }

    pub(crate) fn dismiss_all(&mut self, cx: &mut Context<Self>) {
        for id in self.queue.ids() {
            self.inbox.resolve_toast(id, Resolution::Dismissed);
        }
        if self.queue.dismiss_all() {
            self.changed(cx);
        }
    }

    fn set_hovered(&mut self, id: ToastId, hovered: bool, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        self.queue.set_hovered(id, hovered, now);
        self.changed(cx);
    }

    /// Dismisses what's due, sets the timer for what's next, and redraws.
    /// If the focused toast went, focus goes back where it was.
    fn changed(&mut self, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        self.release_held(now);
        self.queue.expire(now);
        self.announce_shown(cx);
        if let Some(focused) = &self.focused
            && self.queue.shown_entry(focused.id).is_none()
        {
            // Not from inside a window update: once this one's over.
            let (window, layer) = (self.window, cx.weak_entity());
            cx.defer(move |cx| {
                window
                    .update(cx, |_, window, cx| {
                        layer.update(cx, |layer, cx| layer.toast_gone(window, cx))
                    })
                    .ok();
            });
        }
        let due = [self.queue.next_deadline(), self.held_deadline()]
            .into_iter()
            .flatten()
            .min();
        self.timer = due.map(|due| {
            let wait = due.saturating_duration_since(now);
            cx.spawn(async move |layer, cx| {
                cx.background_executor().timer(wait).await;
                layer.update(cx, |layer, cx| layer.changed(cx)).ok();
            })
        });
        cx.notify();
    }

    /// Tells a screen reader each toast newly shown, or shown again as an
    /// identical one counts it up: its message, then its detail, at once
    /// for an error and after what it's saying otherwise. A waiting toast
    /// is told once it shows, if its window is the active one then.
    fn announce_shown(&mut self, cx: &mut App) {
        let shown = self.queue.shown();
        let mut said = Vec::new();
        let mut error = false;
        for entry in shown {
            if self.announced.contains(&(entry.id, entry.count)) {
                continue;
            }
            said.push(entry.toast.message.clone());
            said.extend(entry.toast.detail.clone());
            error |= entry.toast.level == Level::Error;
        }
        self.announced = (shown.iter())
            .map(|entry| (entry.id, entry.count))
            .collect();
        // Only the active window's toasts are said: the announcer speaks in
        // the active window, and one shown elsewhere isn't where the user
        // is.
        if said.is_empty() || cx.active_window() != Some(self.window) {
            return;
        }
        let politeness = match error {
            true => fe_ui::Politeness::Assertive,
            false => fe_ui::Politeness::Polite,
        };
        fe_ui::announce(cx, said.join("\n"), politeness);
    }

    /// The widest a card may be: the editor area's width less both
    /// margins as [`Placed`] last measured it, else the window's.
    fn max_width(&self, window: &Window) -> Pixels {
        match self.room.get() {
            Some(room) => room.width,
            None => window.viewport_size().width - px(MARGIN * 2.),
        }
        .max(px(0.))
    }

    /// The card for `entry`, its More menu open or not: an `Alert` named by
    /// its message, its detail the description, holding its buttons. One no
    /// longer `live`, fading out, is only a picture of itself: no node,
    /// focus or hover, and its buttons inert.
    fn render_toast(
        &self,
        entry: &Entry,
        live: bool,
        more_open: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let colors = cx.theme().colors;
        let look = card_look(&colors);
        let (icon, level) = match entry.toast.source {
            Some(source) => source_icon(source, entry.toast.level, &colors),
            None => level_icon(entry.toast.level, &colors),
        };
        let action_tint = action_tint(entry.toast.source, &colors);
        let action_args = entry.toast.action_args.clone();
        debug_assert!(
            entry.toast.action_count() <= MAX_ACTIONS,
            "a toast has room for {MAX_ACTIONS} actions: {:?}",
            entry.toast.message,
        );
        let id = entry.id;
        let ix = id.0;
        let layer = cx.weak_entity();
        // The focused toast's buttons take the layer's focus handles, in
        // its tab order.
        let focused = live
            && self
                .focused
                .as_ref()
                .is_some_and(|focused| focused.id == id);
        let order = entry.buttons(more_open);
        let focus_of = |button: ToastButton| {
            let at = order.iter().position(|b| *b == button)?;
            focused.then(|| self.buttons.get(at).cloned()).flatten()
        };
        let close = IconButton::new(
            SharedString::from(format!("toast-close-{ix}")),
            Icon::X,
            tr!("workbench-toast-dismiss"),
            &fe_ui::ui_theme(cx),
        )
        .when_some(focus_of(ToastButton::Close), |close, focus| {
            close.focus_handle(&focus)
        })
        .when(!live, IconButton::inert)
        .on_click({
            let layer = layer.clone();
            move |_, _, cx| {
                layer.update(cx, |layer, cx| layer.dismiss(id, cx)).ok();
            }
        });
        let count = (entry.count > 1).then(|| {
            div()
                .flex_none()
                .text_color(colors.text.muted)
                .child(tr!("workbench-toast-count", count = entry.count))
        });
        let detail = entry.toast.detail.clone().map(|detail| {
            (div().text_xs().line_clamp(1))
                .text_color(colors.text.muted)
                .child(detail)
        });
        let choices = entry.toast.choices.clone().map(|choices| {
            let from = entry.toast.overflow_from();
            let button = |i: usize, kind: &'static str, focus: Option<FocusHandle>| {
                let (layer, choices) = (layer.clone(), choices.clone());
                let title = choices.titles[i].clone();
                div()
                    .debug_selector(move || format!("toast-{kind}-{ix}-{i}"))
                    .child(
                        Button::new(
                            SharedString::from(format!("toast-{kind}-{ix}-{i}")),
                            Text::verbatim(title),
                        )
                        .small()
                        .when_some(focus, |button, focus| button.focus_handle(&focus))
                        .when(!live, Button::inert)
                        .on_click(move |_, _, cx| {
                            choices.answer(Some(i));
                            layer
                                .update(cx, |layer, cx| layer.resolve(id, Resolution::Answered, cx))
                                .ok();
                        }),
                    )
            };
            let shown = from.unwrap_or(choices.titles.len());
            let mut buttons: Vec<_> = (0..shown)
                .map(|i| button(i, "choice", focus_of(ToastButton::Choice(i))))
                .collect();
            let mut menu = None;
            if let Some(from) = from {
                let focus = focus_of(ToastButton::More);
                let layer = layer.clone();
                buttons.push(
                    div()
                        .debug_selector(move || format!("toast-more-{ix}"))
                        .child(
                            Button::new(
                                SharedString::from(format!("toast-more-{ix}")),
                                text!("workbench-toast-more"),
                            )
                            .small()
                            .when_some(focus, |button, focus| button.focus_handle(&focus))
                            .when(!live, Button::inert)
                            .on_click(move |_, window, cx| {
                                layer
                                    .update(cx, |layer, cx| layer.toggle_more(id, window, cx))
                                    .ok();
                            }),
                        ),
                );
                if more_open {
                    let items = (from..choices.titles.len())
                        .map(|i| button(i, "more-item", focus_of(ToastButton::Overflow(i))));
                    menu = Some(
                        div()
                            .debug_selector(move || format!("toast-more-menu-{ix}"))
                            .self_end()
                            .flex()
                            .flex_col()
                            .items_end()
                            .gap_1()
                            .children(items),
                    );
                }
            }
            div()
                .self_end()
                .flex()
                .flex_col()
                .items_end()
                .gap_1()
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .justify_end()
                        .gap_1()
                        .children(buttons),
                )
                .children(menu)
        });
        let action = entry.toast.action.clone().map(|(label, command)| {
            let layer = layer.clone();
            let focus = focus_of(ToastButton::Action);
            div()
                .debug_selector(move || format!("toast-action-{ix}"))
                .self_end()
                .flex()
                .child(
                    Button::new(("toast-action", ix), Text::verbatim(label))
                        .small()
                        .when_some(action_tint, |button, tint| {
                            button.text_color(tint).border_color(tint)
                        })
                        .when_some(focus, |button, focus| button.focus_handle(&focus))
                        .when(!live, Button::inert)
                        .on_click(move |event, window, cx| {
                            // Pressed from the keyboard, the command runs
                            // where focus was before the toast had it;
                            // clicked, where focus is.
                            layer
                                .update(cx, |layer, cx| layer.end_session(window, cx))
                                .ok();
                            let source = match event.is_keyboard() {
                                true => Source::Keyboard,
                                false => Source::Mouse,
                            };
                            run_action(command.clone(), action_args.clone(), source, window, cx);
                            layer
                                .update(cx, |layer, cx| layer.resolve(id, Resolution::Acted, cx))
                                .ok();
                        }),
                )
        });
        let hovered = live.then(|| {
            cx.listener(move |layer, hovered: &bool, _, cx| layer.set_hovered(id, *hovered, cx))
        });
        let states = fe_ui::States {
            description: entry.toast.detail.clone().map(SharedString::from),
            ..fe_ui::States::default()
        };
        let card = div().id(("toast", ix));
        let message = entry.toast.message.clone();
        let card = match live {
            true => fe_ui::node_with(card, window, cx, fe_ui::Role::Alert, message, states),
            false => card,
        };
        card.debug_selector(move || format!("toast-{ix}"))
            .when(focused, |card| {
                card.key_context("toast")
                    .track_focus(&self.card)
                    // A click doesn't focus the card, as one on its
                    // buttons doesn't focus them.
                    .on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
                        window.prevent_default()
                    })
                    .on_action(cx.listener(
                        |layer, action: &kiln_shell::command_palette::Toggle, window, cx| {
                            layer.forward_to_shell(action, window, cx)
                        },
                    ))
                    .on_action(cx.listener(
                        |layer, action: &kiln_shell::menu_bar::Open, window, cx| {
                            layer.forward_to_shell(action, window, cx)
                        },
                    ))
            })
            .when_some(hovered, |card, hovered| card.on_hover(hovered))
            .hover_listener_mode(HoverListenerMode::InputModalityIndependent)
            .w(px(WIDTH))
            .max_w(self.max_width(window))
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .pl_3()
            .rounded(look.radius)
            .border_1()
            .border_color(colors.border.default)
            .bg(look.fill)
            .shadow(vec![look.shadow])
            .text_sm()
            .text_color(colors.text.primary)
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap_2()
                    .child(
                        div()
                            .debug_selector(move || format!("toast-icon-{ix}"))
                            .mt(px(1.))
                            .flex_none()
                            .child(
                                svg()
                                    .path(icon.path())
                                    .size(px(16.))
                                    .flex_none()
                                    .text_color(level),
                            ),
                    )
                    .child(
                        (div().flex_1().min_w_0().line_clamp(8)).child(entry.toast.message.clone()),
                    )
                    .children(count)
                    .child(close),
            )
            .children(detail)
            .children(action)
            .children(choices)
    }
}

/// The colour of an action's button edge and label: the agent's for an
/// agent's toast, since silver-blue is only ever an agent signal; none for
/// the rest, which keep the plain button.
pub(crate) fn action_tint(
    source: Option<NotificationSource>,
    colors: &fe_ui::Tokens<gpui::Hsla>,
) -> Option<gpui::Hsla> {
    (source == Some(NotificationSource::Agent)).then_some(colors.agent.base)
}

/// A level's icon and its colour: shinsha for an error, kiseto for a
/// warning, ruri for info, celadon for success.
pub(crate) fn level_icon(level: Level, colors: &fe_ui::Tokens<gpui::Hsla>) -> (Icon, gpui::Hsla) {
    match level {
        Level::Info => (Icon::CircleDot, colors.status.info),
        Level::Warning => (Icon::TriangleAlert, colors.status.warning),
        Level::Error => (Icon::CircleX, colors.status.error),
        Level::Success => (Icon::CircleCheck, colors.status.success),
    }
}

/// A card's look: the raised surface, the float shadow under it, the
/// float radius; its edge is the one hairline all round, no coloured side.
pub(crate) struct CardLook {
    pub fill: gpui::Hsla,
    pub radius: gpui::Pixels,
    pub shadow: gpui::BoxShadow,
}

pub(crate) fn card_look(colors: &fe_ui::Tokens<gpui::Hsla>) -> CardLook {
    CardLook {
        fill: colors.surface.raised,
        radius: radius::FLOAT,
        shadow: float_shadow(colors.surface.raised),
    }
}

/// Reads the editor area as this frame laid it out.
type AreaFn = Box<dyn Fn(&App) -> Option<Bounds<Pixels>>>;

/// Draws its child at the lower right of the editor area, 12 px in: the
/// area read as this frame's layout has it, in prepaint, after the panes
/// recorded theirs, and the child laid out there then, within the area's
/// size less both margins (the layer reads it as [`ToastLayer::room`] as it
/// renders), so a dock opening, resizing or the bottom panel toggling moves
/// and sizes the toasts in the same frame.
pub(crate) struct Placed {
    child: gpui::AnyElement,
    area: AreaFn,
    room: Rc<Cell<Option<Size<Pixels>>>>,
    /// Where the child goes with no area: 12 px from the window's right
    /// and this far from its bottom.
    fallback_bottom: Pixels,
    /// Where it leaves the height the fallback has room for.
    fallback_height: Rc<Cell<Option<Pixels>>>,
    /// How far the child reaches below where it goes, which is put that
    /// much lower ([`ToastLayer::overhang`]).
    overhang: Rc<Cell<Pixels>>,
}

impl Placed {
    pub(crate) fn new(
        layer: &Entity<ToastLayer>,
        area: impl Fn(&App) -> Option<Bounds<Pixels>> + 'static,
        child: impl IntoElement,
        fallback_bottom: Pixels,
        cx: &App,
    ) -> Self {
        Self {
            fallback_bottom,
            child: child.into_any_element(),
            area: Box::new(area),
            room: layer.read(cx).room.clone(),
            fallback_height: layer.read(cx).fallback_height.clone(),
            overhang: layer.read(cx).overhang.clone(),
        }
    }
}

impl gpui::Element for Placed {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        // Nothing of its own: the child is laid out in prepaint, where the
        // area is known.
        let style = gpui::Style {
            position: gpui::Position::Absolute,
            ..gpui::Style::default()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let margin = px(MARGIN);
        let area = (self.area)(cx);
        let room = area.map(|area| Size {
            width: (area.size.width - margin * 2.).max(px(0.)),
            height: (area.size.height - margin * 2.).max(px(0.)),
        });
        self.room.set(room);
        let viewport = window.viewport_size();
        self.fallback_height.set(match room {
            Some(_) => None,
            None => Some((viewport.height - self.fallback_bottom - margin).max(px(0.))),
        });
        let available = match room {
            Some(room) => room,
            None => Size {
                width: (viewport.width - margin * 2.).max(px(0.)),
                height: viewport.height,
            },
        };
        let size = self.child.layout_as_root(
            gpui::size(
                gpui::AvailableSpace::Definite(available.width),
                gpui::AvailableSpace::MinContent,
            ),
            window,
            cx,
        );
        // The layer drew as it laid out: what reaches below goes below.
        let overhang = self.overhang.get();
        let origin = match area {
            Some(area) => point(
                area.right() - margin - size.width,
                area.bottom() - margin - size.height + overhang,
            ),
            None => point(
                viewport.width - margin - size.width,
                viewport.height - self.fallback_bottom - size.height + overhang,
            ),
        };
        self.child.prepaint_at(origin, window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

impl IntoElement for Placed {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

/// Its child laid out where its layout has it, drawn `by` from there: a
/// toast on its way into place. Moved after layout, it leaves the column's
/// layout, and so its scroll's extent, as they are.
struct Shifted {
    child: gpui::AnyElement,
    by: gpui::Point<Pixels>,
}

impl gpui::Element for Shifted {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_element_offset(self.by, |window| self.child.prepaint(window, cx));
    }

    fn paint(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

impl IntoElement for Shifted {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

/// Runs `command` from where `window`'s focus is, in its context, as the
/// command palette does once it's given focus back.
pub(crate) fn run_action(
    command: CommandId,
    args: Option<Value>,
    source: Source,
    window: &mut Window,
    cx: &mut App,
) {
    let stack = kiln_platform::keys::context_stack(&window.context_stack(), cx);
    let mut invocation = Invocation::new(command).source(source).context(stack);
    if let Some(args) = args {
        invocation = invocation.args(args);
    }
    window.defer(cx, move |window, cx| {
        if let Err(error) =
            kiln_platform::command_actions::dispatch_invocation(invocation, window, cx)
        {
            log::warn!("{error}");
        }
    });
}

impl ToastLayer {
    /// Starts the motion of the toasts shown or gone since the last frame:
    /// one new to it slides and fades in; one it drew that's gone fades
    /// out where it was.
    fn follow_shown(&mut self, cx: &App) {
        let shown: Vec<ToastId> = self.queue.shown.iter().map(|entry| entry.id).collect();
        let frame = self.frame.bounds();
        // The newest toast's place's bottom, where it was.
        let anchor = point(frame.right(), frame.bottom() - self.overhang.get());
        let scrolled = self.scroll.offset();
        for (ix, drawn) in self.drawn.iter().enumerate() {
            let (entry, opacity) = (&drawn.entry, &drawn.opacity);
            if shown.contains(&entry.id) {
                continue;
            }
            // Laid out there, drawn scrolled, and lower while arriving.
            let Some(laid_out) = self.scroll.bounds_for_item(ix) else {
                continue;
            };
            let arriving = point(px(0.), px(SLIDE) * (1. - opacity));
            self.leaving.push(Leaving {
                entry: entry.clone(),
                more_open: drawn.more_open,
                tween: Tween::new(*opacity, 0., MOTION_FAST, cx),
                clip: self.scroll.bounds(),
                card: Bounds {
                    origin: laid_out.origin + scrolled + arriving,
                    size: laid_out.size,
                },
                anchor,
            });
        }
        for &id in &shown {
            if !self.drawn.iter().any(|drawn| drawn.entry.id == id) {
                self.arriving
                    .push((id, Tween::new(0., 1., MOTION_BASE, cx)));
            }
        }
        self.arriving.retain(|(id, _)| shown.contains(id));
    }
}

impl crate::Workbench {
    /// What the window's toasts drew last frame: each one's message and
    /// opacity, those shown top to bottom, then those fading out. For tests
    /// outside the crate.
    #[doc(hidden)]
    pub fn drawn_toasts(&self, cx: &App) -> Vec<(String, f32)> {
        self.toasts.read(cx).looks.clone()
    }

    /// Shows a toast asking `message` with a button per title, whose answer
    /// goes nowhere: past two titles, a More menu holds the rest. For tests
    /// outside the crate.
    #[doc(hidden)]
    pub fn ask_in_toast(cx: &mut App, message: String, titles: Vec<String>) {
        show(cx, Toast::info(message).choices(titles, |_| {}));
    }
}

impl Render for ToastLayer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.follow_shown(cx);
        let mut looks = Vec::new();
        let mut drawn = Vec::new();
        // Shown: in their places, those arriving offset and faded.
        let mut toasts = Vec::new();
        for entry in &self.queue.shown {
            let tween = self.arriving.iter().find(|(id, _)| *id == entry.id);
            let shown = tween.map_or(1., |(_, tween)| tween.sample(window, cx).value);
            looks.push((entry.toast.message.clone(), shown));
            let more_open = self.more == Some(entry.id);
            drawn.push(Drawn {
                entry: entry.inert(),
                more_open,
                opacity: shown,
            });
            let card = self.render_toast(entry, true, more_open, window, cx);
            toasts.push(match shown < 1. {
                true => Shifted {
                    child: card.opacity(shown).into_any_element(),
                    by: point(px(0.), px(SLIDE) * (1. - shown)),
                }
                .into_any_element(),
                false => card.into_any_element(),
            });
        }
        let arriving = drawn.iter().any(|drawn| drawn.opacity < 1.);
        self.drawn = drawn;
        let slide = px(if arriving { SLIDE } else { 0. });
        self.overhang.set(slide);
        self.arriving
            .retain(|(_, tween)| !tween.sample(window, cx).done);
        // Gone: where they were, out of the layout, fading.
        let mut leaving = Vec::new();
        for gone in &self.leaving {
            let sample = gone.tween.sample(window, cx);
            if sample.done {
                continue;
            }
            looks.push((gone.entry.toast.message.clone(), sample.value));
            // In the clip the column had, at the size it was drawn.
            let (clip, at) = (gone.clip, gone.card);
            let card = self
                .render_toast(&gone.entry, false, gone.more_open, window, cx)
                .absolute()
                .left(at.left() - clip.left())
                .top(at.top() - clip.top())
                .w(at.size.width)
                .max_w(at.size.width)
                .h(at.size.height)
                .opacity(sample.value);
            let ix = gone.entry.id.0;
            leaving.push(
                div()
                    .debug_selector(move || format!("toast-clip-{ix}"))
                    .absolute()
                    .right(gone.anchor.x - clip.right())
                    .bottom(gone.anchor.y - clip.bottom() + slide)
                    .w(clip.size.width)
                    .h(clip.size.height)
                    .overflow_hidden()
                    .child(card),
            );
        }
        self.leaving
            .retain(|gone| !gone.tween.sample(window, cx).done);
        self.looks = looks;
        let column = div()
            .id("toasts")
            .debug_selector(|| "toasts".into())
            // So a click on it reaches nothing under it, which could take
            // focus: not hitboxes beneath, nor window-wide listeners such
            // as the menu bar's, which closes on any press.
            .occlude()
            .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
            // No taller than the room the editor area gives it, scrolling
            // past that, so each toast's buttons can be reached.
            .when_some(self.room.get(), |layer, room| {
                layer.max_h(room.height + slide)
            })
            // With none, the viewport less the bottom offset and top margin:
            // a percentage has no definite parent to resolve against.
            .when(self.room.get().is_none(), |layer| {
                match self.fallback_height.get() {
                    Some(height) => layer.max_h(height + slide),
                    None => layer.max_h_full(),
                }
            })
            // While one arrives, room for its offset below the newest,
            // which `Placed` puts below its place.
            .pb(slide)
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .flex()
            .flex_col()
            .items_end()
            .gap_2()
            .children(toasts);
        div()
            .id("toast-frame")
            .relative()
            .flex()
            .flex_col()
            .track_scroll(&self.frame)
            .child(column)
            .children(leaving)
    }
}

#[cfg(test)]
mod tests {
    #[path = "../tests/notification_inbox.rs"]
    mod notification_inbox;
    #[path = "../tests/notification_policy.rs"]
    mod notification_policy;
}

#[cfg(test)]
#[path = "toast_tests.rs"]
mod toast_tests;

#[cfg(test)]
#[path = "toast_agent_tests.rs"]
mod toast_agent_tests;

#[cfg(test)]
#[path = "toast_routing_tests.rs"]
mod toast_routing_tests;

/// A toast from the keyboard, beyond what `tests/a11y_reach_chrome.rs`
/// reaches through the crate's API: an action toast's buttons, and the
/// timer held by keyboard focus and by the pointer apart.
#[cfg(test)]
mod keyboard_tests {
    use std::time::{Duration, Instant};

    use fe_buffer::Buffer;
    use fe_command::{CommandId, ContextFrame, ContextStack, Invocation};
    use fe_gpui::{EditorSettings, EditorTheme, commands::RunCommand};
    use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext};

    use super::{LIFETIME, Toast, ToastQueue, show};
    use crate::{Launch, Workbench};

    mod timer {
        use super::*;

        const SECOND: Duration = Duration::from_secs(1);

        /// Shown toast at `t0`, its id, and whether it's gone at `at`.
        fn shown_at(queue: &mut ToastQueue, at: Instant) -> bool {
            queue.expire(at);
            !queue.shown().is_empty()
        }

        #[test]
        fn focus_let_go_under_the_pointer_keeps_it() {
            let (mut queue, t0) = (ToastQueue::default(), Instant::now());
            let id = queue.push(Toast::info("saved"), t0);
            queue.set_held(Some(id), t0 + SECOND);
            queue.set_hovered(id, true, t0 + 2 * SECOND);
            // Focus goes; the pointer is still over it.
            queue.set_held(None, t0 + 3 * SECOND);
            assert!(
                shown_at(&mut queue, t0 + LIFETIME * 10),
                "stays under the pointer"
            );
            // The pointer leaves: the time it had left runs.
            let left = t0 + LIFETIME * 10;
            queue.set_hovered(id, false, left);
            assert!(shown_at(&mut queue, left + LIFETIME - 2 * SECOND));
            assert!(!shown_at(&mut queue, left + LIFETIME));
        }

        #[test]
        fn the_pointer_leaving_a_focused_toast_keeps_it() {
            let (mut queue, t0) = (ToastQueue::default(), Instant::now());
            let id = queue.push(Toast::info("saved"), t0);
            queue.set_hovered(id, true, t0 + SECOND);
            queue.set_held(Some(id), t0 + 2 * SECOND);
            // The pointer goes; focus is still in it.
            queue.set_hovered(id, false, t0 + 3 * SECOND);
            assert!(shown_at(&mut queue, t0 + LIFETIME * 10), "stays with focus");
            let left = t0 + LIFETIME * 10;
            queue.set_held(None, left);
            assert!(shown_at(&mut queue, left + LIFETIME - 2 * SECOND));
            assert!(!shown_at(&mut queue, left + LIFETIME));
        }
    }

    /// A workbench showing `one\ntwo\n` in an editor that has focus, in an
    /// active window, with an action toast whose action is Select All.
    fn opened(
        cx: &mut TestAppContext,
    ) -> (tempfile::TempDir, Entity<Workbench>, &mut VisualTestContext) {
        cx.update(|cx| {
            fe_gpui::init(cx);
            crate::init(cx);
        });
        let dir = tempfile::tempdir().unwrap();
        let launch = Launch {
            root: Some(dir.path().to_owned()),
            file: Some((
                dir.path().join("a.txt"),
                Some(Buffer::new("one\ntwo\n").into()),
            )),
        };
        let (workbench, cx) = cx.add_window_view(move |window, cx| {
            let theme = EditorTheme::default_dark(cx);
            Workbench::new(launch, theme, EditorSettings::default(), window, cx)
        });
        cx.update(|window, cx| {
            window.activate_window();
            window.focus(&workbench.focus_handle(cx), cx);
        });
        draw(cx);
        let select_all = CommandId::parse("editor.select_all").unwrap();
        cx.update(|_, cx| show(cx, Toast::info("Copied").action("Select All", select_all)));
        draw(cx);
        assert!(editor_focused(&workbench, cx));
        (dir, workbench, cx)
    }

    fn draw(cx: &mut VisualTestContext) {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        cx.run_until_parked();
    }

    fn run(command: &str, cx: &mut VisualTestContext) {
        let stack = ContextStack::new().with(ContextFrame::new("workbench"));
        let invocation = Invocation::of(command).unwrap().context(stack);
        cx.update(|window, cx| window.dispatch_action(Box::new(RunCommand(invocation)), cx));
        draw(cx);
    }

    /// Presses and releases `keys`, a key at a time.
    fn press(keys: &str, cx: &mut VisualTestContext) {
        for key in keys.split_whitespace() {
            cx.simulate_keystrokes(key);
            cx.simulate_event(gpui::KeyUpEvent {
                keystroke: gpui::Keystroke::parse(key).unwrap(),
            });
            draw(cx);
        }
    }

    fn editor_focused(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> bool {
        let editor = workbench.read_with(cx, |workbench, cx| workbench.active_editor(cx).cloned());
        let editor = editor.expect("an editor");
        cx.update(|window, cx| editor.focus_handle(cx).contains_focused(window, cx))
    }

    fn selection(
        workbench: &Entity<Workbench>,
        cx: &mut VisualTestContext,
    ) -> std::ops::Range<usize> {
        let editor = workbench.read_with(cx, |workbench, cx| workbench.active_editor(cx).cloned());
        editor
            .unwrap()
            .read_with(cx, |editor, _| editor.model().primary_selection().range)
    }

    const ACTION: &str = "toast-action-0";
    const CLOSE: &str = "icon-button:toast-close-0";

    /// The button holding the focus ring.
    fn ringed(cx: &mut VisualTestContext) -> Option<&'static str> {
        let ring = cx.debug_bounds("focus-ring")?;
        [ACTION, CLOSE].into_iter().find(|button| {
            cx.debug_bounds(button)
                .is_some_and(|bounds| ring.contains(&bounds.center()))
        })
    }

    #[gpui::test]
    fn its_action_and_close_buttons_are_in_its_tab_order(cx: &mut TestAppContext) {
        let (_dir, _workbench, cx) = opened(cx);
        run("toast.focus", cx);
        let mut seen = Vec::new();
        for key in ["tab", "tab", "shift-tab", "shift-tab"] {
            press(key, cx);
            seen.push(ringed(cx));
        }
        assert_eq!(seen, [Some(CLOSE), Some(ACTION), Some(CLOSE), Some(ACTION)]);
        // Both are labelled buttons to a screen reader.
        let nodes = cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            fe_ui::nodes(window, cx)
        });
        let labels: Vec<String> = (nodes.iter())
            .filter(|node| node.role == fe_ui::Role::Button)
            .filter(|node| node.id.to_string().contains("toast"))
            .map(|node| node.label.to_string())
            .collect();
        assert_eq!(labels.len(), 2, "{labels:?}");
        assert!(labels.contains(&"Select All".to_owned()), "{labels:?}");
        assert!(labels.contains(&"Dismiss".to_owned()), "{labels:?}");
    }

    /// Enter on the action runs its command where focus was before the
    /// toast had it, the editor, which selects all, and dismisses the
    /// toast.
    #[gpui::test]
    fn enter_on_the_action_runs_it_in_the_editor(cx: &mut TestAppContext) {
        let (_dir, workbench, cx) = opened(cx);
        assert_eq!(selection(&workbench, cx), 0..0);
        run("toast.focus", cx);
        press("enter", cx);
        assert_eq!(selection(&workbench, cx), 0.."one\ntwo\n".len());
        assert!(editor_focused(&workbench, cx));
        let layer = workbench.read_with(cx, |workbench, _| workbench.toasts.clone());
        assert!(layer.read_with(cx, |layer, _| layer.queue().shown().is_empty()));
    }

    /// Focus moved on from a focused toast, to the project panel, stays
    /// where it went when the toast's action is clicked: the action runs
    /// there, not in the editor focus was in before `toast.focus`.
    #[gpui::test]
    fn a_click_on_the_action_after_focus_moved_on_runs_it_there(cx: &mut TestAppContext) {
        let (_dir, workbench, cx) = opened(cx);
        run("toast.focus", cx);
        assert!(!editor_focused(&workbench, cx));
        let panel = workbench.read_with(cx, |workbench, _| workbench.panel().clone());
        cx.update(|window, cx| window.focus(&panel.focus_handle(cx), cx));
        draw(cx);
        let action = cx.debug_bounds(ACTION).expect("the action shows");
        cx.simulate_click(action.center(), gpui::Modifiers::none());
        draw(cx);
        let panel_focused =
            cx.update(|window, cx| panel.focus_handle(cx).contains_focused(window, cx));
        assert!(panel_focused, "focus stays in the panel");
        assert!(!editor_focused(&workbench, cx));
        assert_eq!(
            selection(&workbench, cx),
            0..0,
            "the editor selected nothing"
        );
        let layer = workbench.read_with(cx, |workbench, _| workbench.toasts.clone());
        assert!(layer.read_with(cx, |layer, _| layer.queue().shown().is_empty()));
    }

    #[gpui::test]
    fn space_on_the_close_button_runs_nothing(cx: &mut TestAppContext) {
        let (_dir, workbench, cx) = opened(cx);
        run("toast.focus", cx);
        press("tab space", cx);
        assert_eq!(selection(&workbench, cx), 0..0);
        assert!(editor_focused(&workbench, cx));
        let layer = workbench.read_with(cx, |workbench, _| workbench.toasts.clone());
        assert!(layer.read_with(cx, |layer, _| layer.queue().shown().is_empty()));
    }
}
