//! Language servers' document colours, as VS Code's
//! `editor.colorDecorators` has them: asked for when a buffer opens on its
//! server and 500 ms after its last edit, and handed to each of its
//! editors as colour swatches ([`EditorView::set_color_swatches`]), a
//! square in the colour before each.
//!
//! An answer replaces a buffer's swatches only if it is for the buffer's
//! current version and is the latest asked; until one lands the old
//! swatches stay, following the edits. An empty answer, an error, or a
//! server without colours clears them; `editor.color_decorators` off
//! clears them and asks for nothing.
//!
//! A buffer's colours are merged across the servers it's on, in fe-lsp,
//! each owned by the server that found it (its presentations are asked of
//! that one). A server handed a notification
//! ([`fe_lsp::LspEvent::Notified`]), or whose poll comes due
//! ([`fe_lsp::LspManager::repoll_due`]), is asked again, the swatches
//! shown kept until the answer; an answer equal to the last changes
//! nothing.
//!
//! Without the lead's colours, Tenmoku finds its own ([`default_colors`]),
//! as `editor.default_color_decorators` says, with an add-on's colours
//! laid over them in `auto`; which an editor shows is
//! [`Workbench::show_color_swatches`]'s to say.

use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

use fe_buffer::{BufferId, Version};
use fe_config::settings::DefaultColorDecorators;
use fe_gpui::{ColorSwatch, EditorView};
use fe_lsp::{ColorInformation, IncarnationId, LspError, ServerId, SessionId};
use gpui::{Context, Entity, EntityId, Task};

use super::{InFlight, Reask};
use crate::Workbench;

#[path = "default_colors.rs"]
mod default_colors;

/// How long a buffer holds still before its colours are asked for again,
/// and how long a server that asks for a retry waits.
const REST: Duration = Duration::from_millis(500);

/// How many times a request is retried on the server's asking.
const RETRIES: u32 = 8;

/// A server the buffer is on, and the opening of the document it has.
type Served = (ServerId, SessionId, IncarnationId);

/// What a request answers.
type Answer = Result<Option<Vec<ColorInformation>>, LspError>;

struct Slot {
    /// The editors given the swatches.
    editors: HashMap<EntityId, Entity<EditorView>>,
    /// The servers the buffer is on while colours are wanted, each with
    /// the opening it had when colours were last asked for. A new opening
    /// of one (a restarted server, a document reopened), or a server left,
    /// retires the colours of the old; a server joining asks again.
    asked_of: Vec<Served>,
    /// The version last seen, to ask again when it changes.
    key: Option<Version>,
    /// The version of the latest request.
    asked: Option<Version>,
    /// The servers that answered that they don't provide colours.
    no_provider: HashSet<ServerId>,
    /// Each server's part of the answer, at `parts_at`: a server asked
    /// again replaces its part alone.
    parts: HashMap<ServerId, Vec<ColorInformation>>,
    parts_at: Option<Version>,
    /// The merged colours shown, at `parts_at`, when there are some.
    pub(super) answered: Option<Answered>,
    /// The wait, then the request.
    task: Option<Task<()>>,
    /// Whether `task` is still waiting or asking.
    in_flight: InFlight,
    /// The latest poll of each server the slot has seen.
    polled: HashMap<ServerId, Instant>,
}

/// The merged colours of an answer, at the version it was asked at.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Answered {
    pub(super) at: Version,
    /// Whether the buffer's lead found any of them.
    pub(super) lead: bool,
    /// The colours, in bytes of `at`, each with its owner.
    pub(super) colors: Vec<ColorInformation>,
}

impl Slot {
    /// Whether none of the servers the slot asks provides colours.
    fn without_provider(&self) -> bool {
        (self.asked_of.iter()).all(|(server, ..)| self.no_provider.contains(server))
    }

    /// The parts merged, one swatch to a range: where two servers' colours
    /// have the same range the earlier server's (the lead's first) wins.
    fn merged(&self) -> Vec<ColorInformation> {
        let mut kept: Vec<ColorInformation> = Vec::new();
        for (server, ..) in &self.asked_of {
            let Some(part) = self.parts.get(server) else {
                continue;
            };
            let taken: HashSet<_> = kept.iter().map(|info| info.range.clone()).collect();
            kept.extend(
                (part.iter())
                    .filter(|info| !taken.contains(&info.range))
                    .cloned(),
            );
        }
        kept.sort_by_key(|info| (info.range.start, info.range.end));
        kept
    }
}

impl Slot {
    fn new() -> Self {
        Self {
            editors: HashMap::new(),
            asked_of: Vec::new(),
            key: None,
            asked: None,
            no_provider: HashSet::new(),
            parts: HashMap::new(),
            parts_at: None,
            answered: None,
            task: None,
            in_flight: InFlight::default(),
            polled: HashMap::new(),
        }
    }
}

/// Every open buffer's colours.
#[derive(Default)]
pub(super) struct Colors {
    slots: HashMap<BufferId, Slot>,
    /// The colours Tenmoku finds itself.
    defaults: default_colors::Defaults,
}

impl Workbench {
    /// Brings each buffer's swatches up to date with its text and server:
    /// run by [`Self::sync_lsp`] after each draw.
    pub(super) fn sync_colors(&mut self, cx: &mut Context<Self>) {
        // With `always`, as if the server had no colours.
        let on = self.lsp.color_decorators_on.get()
            && self.lsp.colors.defaults.mode != DefaultColorDecorators::Always;
        let mut wanted: HashMap<BufferId, (Version, Vec<Entity<EditorView>>)> = HashMap::new();
        // Only what a pane shows is asked about, and polled.
        let shown: Vec<_> = (self.panes(cx).iter())
            .filter_map(|pane| pane.read(cx).active_editor().cloned())
            .collect();
        for editor in shown {
            let model = editor.read(cx).model();
            let (buffer, version) = (model.buffer().id(), model.snapshot().version());
            (wanted.entry(buffer))
                .or_insert_with(|| (version, Vec::new()))
                .1
                .push(editor);
        }
        let gone: Vec<BufferId> = (self.lsp.colors.slots.keys())
            .filter(|buffer| !wanted.contains_key(buffer))
            .copied()
            .collect();
        for buffer in gone {
            self.drop_colors(buffer, cx);
        }
        // The editors whose swatches may change.
        let mut changed = Vec::new();
        for (buffer, (version, editors)) in wanted {
            let served = (self.lsp.manager.as_ref())
                .filter(|_| on)
                .map(|manager| super::lock(manager))
                .filter(|manager| manager.is_served(buffer))
                .map(|manager| manager.served_identities(buffer));
            let Some(served) = served else {
                self.drop_colors(buffer, cx);
                continue;
            };
            // Nothing is asked of a document no server has been told of;
            // the next draw looks again once it activates.
            if served.is_empty() {
                continue;
            }
            let slot = (self.lsp.colors.slots)
                .entry(buffer)
                .or_insert_with(Slot::new);
            if slot.asked_of != served {
                // A server's colours leave with it, or with its opening; a
                // server joining only asks again.
                let moved = slot.asked_of.iter().any(|was| !served.contains(was));
                slot.polled
                    .retain(|was, _| served.iter().any(|(server, ..)| server == was));
                slot.asked_of = served;
                slot.key = None;
                slot.no_provider.clear();
                if moved {
                    slot.asked = None;
                    slot.task = None;
                    slot.parts.clear();
                    slot.parts_at = None;
                    slot.answered = None;
                    changed.extend(slot.editors.values().cloned());
                }
            }
            // Editors closed are forgotten; new ones get the swatches the
            // others have.
            slot.editors
                .retain(|id, _| editors.iter().any(|editor| editor.entity_id() == *id));
            for editor in editors {
                if let std::collections::hash_map::Entry::Vacant(entry) =
                    slot.editors.entry(editor.entity_id())
                {
                    entry.insert(editor.clone());
                    changed.push(editor);
                }
            }
            if slot.without_provider() || slot.key == Some(version) {
                continue;
            }
            // The first ask goes at once; later ones wait for the text to
            // hold still.
            let first = slot.key.is_none();
            slot.key = Some(version);
            let delay = if first { Duration::ZERO } else { REST };
            let servers = slot.asked_of.iter().map(|(server, ..)| *server).collect();
            self.ask_colors_in(buffer, delay, 0, servers, cx);
        }
        for editor in changed {
            self.show_color_swatches(&editor, cx);
        }
        self.sync_default_colors(cx);
    }

    /// The buffers whose colours are asked of `server`.
    fn color_slots_of(&self, server: ServerId) -> Vec<BufferId> {
        (self.lsp.colors.slots.iter())
            .filter(|(_, slot)| slot.asked_of.iter().any(|(of, ..)| *of == server))
            .map(|(buffer, _)| *buffer)
            .collect()
    }

    /// Asks the colours of every buffer on `server` again, keeping those
    /// shown, for `why` (see [`Reask`]).
    pub(super) fn reask_colors_of(&mut self, server: ServerId, why: Reask, cx: &mut Context<Self>) {
        for buffer in self.color_slots_of(server) {
            self.reask_colors(buffer, server, why, cx);
        }
    }

    /// Asks `server`'s colours of `buffer` again for `why`, if it has
    /// asked before: a poll only while no request of its own is in flight.
    /// Only that server is asked, unless the slot's parts aren't current,
    /// when an ask of all of them is on its way or is sent.
    fn reask_colors(
        &mut self,
        buffer: BufferId,
        server: ServerId,
        why: Reask,
        cx: &mut Context<Self>,
    ) {
        let Some(slot) = self.lsp.colors.slots.get(&buffer) else {
            return;
        };
        if slot.key.is_none() || slot.without_provider() || slot.no_provider.contains(&server) {
            return;
        }
        let servers = if slot.parts_at.is_some() && slot.parts_at == slot.key {
            vec![server]
        } else {
            slot.asked_of.iter().map(|(server, ..)| *server).collect()
        };
        match why {
            Reask::Notified(rest) => self.ask_colors_in(buffer, rest, 0, servers, cx),
            Reask::Poll if !slot.in_flight.busy() => {
                self.ask_colors_in(buffer, Duration::ZERO, 0, servers, cx)
            }
            Reask::Poll => {}
        }
    }

    /// Asks again each buffer's colours of a server whose poll in `dues`
    /// came since the buffer last saw one.
    pub(super) fn repoll_colors(
        &mut self,
        dues: &HashMap<ServerId, Instant>,
        cx: &mut Context<Self>,
    ) {
        let mut due = Vec::new();
        for (buffer, slot) in &mut self.lsp.colors.slots {
            let servers: Vec<ServerId> = slot.asked_of.iter().map(|(server, ..)| *server).collect();
            for server in servers {
                if super::poll_came(&mut slot.polled, server, dues) {
                    due.push((*buffer, server));
                }
            }
        }
        for (buffer, server) in due {
            self.reask_colors(buffer, server, Reask::Poll, cx);
        }
    }

    /// Forgets `buffer`'s colours and takes the server's swatches from its
    /// editors.
    fn drop_colors(&mut self, buffer: BufferId, cx: &mut Context<Self>) {
        let Some(slot) = self.lsp.colors.slots.remove(&buffer) else {
            return;
        };
        for editor in slot.editors.values() {
            self.show_color_swatches(editor, cx);
        }
    }

    /// Has `buffer` ask `servers` for their colours after `delay`, in
    /// place of any request waiting or in flight; the `attempt`th retry,
    /// from 0.
    fn ask_colors_in(
        &mut self,
        buffer: BufferId,
        delay: Duration,
        attempt: u32,
        servers: Vec<ServerId>,
        cx: &mut Context<Self>,
    ) {
        let Some(asking) = (self.lsp.colors.slots.get(&buffer)).map(|slot| slot.in_flight.asking())
        else {
            return;
        };
        let task = cx.spawn(async move |workbench, cx| {
            let _asking = asking;
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let Ok(Some((version, asked_of, replies))) = workbench.update(cx, |workbench, cx| {
                workbench.send_colors(buffer, &servers, cx)
            }) else {
                return;
            };
            let answers = futures::future::join_all(
                (replies.into_iter()).map(|(server, reply)| async move { (server, reply.await) }),
            )
            .await;
            workbench
                .update(cx, |workbench, cx| {
                    workbench.colors_landed(buffer, version, &asked_of, attempt, answers, cx)
                })
                .ok();
        });
        if let Some(slot) = self.lsp.colors.slots.get_mut(&buffer) {
            slot.task = Some(task);
        }
    }

    /// The requests for `servers`' colours of `buffer` at its version now,
    /// sent.
    #[allow(clippy::type_complexity)]
    fn send_colors(
        &mut self,
        buffer: BufferId,
        servers: &[ServerId],
        cx: &mut Context<Self>,
    ) -> Option<(
        Version,
        Vec<Served>,
        Vec<(
            ServerId,
            std::pin::Pin<Box<dyn std::future::Future<Output = Answer> + Send>>,
        )>,
    )> {
        let manager = self.lsp.manager.clone()?;
        let slot = self.lsp.colors.slots.get_mut(&buffer)?;
        let editor = slot.editors.values().next()?;
        let version = editor.read(cx).model().snapshot().version();
        slot.asked = Some(version);
        let manager = super::lock(&manager);
        let replies = (servers.iter())
            .map(|&server| {
                let reply: std::pin::Pin<Box<dyn std::future::Future<Output = Answer> + Send>> =
                    Box::pin(manager.document_colors_of(buffer, version, server));
                (server, reply)
            })
            .collect();
        Some((version, slot.asked_of.clone(), replies))
    }

    /// Takes `answers`, the replies of some servers to the request for
    /// `buffer`'s colours at `version`, made on the openings `asked_of`,
    /// as their parts of its colours, if it is still the latest, the
    /// servers still have those openings, and the text hasn't moved on;
    /// the others' parts stay. A server's asking for a retry is asked
    /// again alone, as the `attempt`th retry, after [`REST`], up to
    /// [`RETRIES`] times; past those, its part clears as for any other
    /// error. Answers for fewer servers than the slot asks, at a version
    /// the other parts aren't at, are dropped: an ask of every server is
    /// on its way.
    fn colors_landed(
        &mut self,
        buffer: BufferId,
        version: Version,
        asked_of: &[Served],
        attempt: u32,
        answers: Vec<(ServerId, Answer)>,
        cx: &mut Context<Self>,
    ) {
        if !self.lsp.color_decorators_on.get() {
            return;
        }
        let (current, lead) = (self.lsp.manager.as_ref())
            .map(|manager| {
                let manager = super::lock(manager);
                (manager.served_identities(buffer), manager.lead_of(buffer))
            })
            .unwrap_or_default();
        let Some(slot) = self.lsp.colors.slots.get_mut(&buffer) else {
            return;
        };
        if slot.asked != Some(version) || asked_of.is_empty() || asked_of != current {
            return;
        }
        let current = (slot.editors.values().next())
            .is_some_and(|editor| editor.read(cx).model().snapshot().version() == version);
        if !current {
            return;
        }
        let all = (asked_of.iter()).all(|(server, ..)| answers.iter().any(|(of, _)| of == server));
        if all {
            // A part asked again stays until its answer; one that's to be
            // retried stays after it, with what is shown.
            slot.parts_at = Some(version);
        } else if slot.parts_at != Some(version) {
            return;
        }
        let mut retry = Vec::new();
        for (server, answer) in answers {
            match answer {
                Ok(Some(colors)) => {
                    slot.no_provider.remove(&server);
                    slot.parts.insert(server, colors);
                }
                Ok(None) => {
                    slot.no_provider.insert(server);
                    slot.parts.remove(&server);
                }
                // Retried while it may, then given up on as any error is.
                Err(LspError::Retry) if attempt < RETRIES => retry.push(server),
                Err(error) => {
                    log::debug!("no document colours: {error}");
                    slot.parts.insert(server, Vec::new());
                }
            }
        }
        // What is shown is kept until the retries answer.
        if !retry.is_empty() {
            self.ask_colors_in(buffer, REST, attempt + 1, retry, cx);
            return;
        }
        let colors = slot.merged();
        let answered = (!colors.is_empty()).then(|| Answered {
            at: version,
            lead: colors
                .iter()
                .any(|info| info.owner().is_some_and(|owner| Some(owner.server) == lead)),
            colors,
        });
        // Asked again with nothing changed (a poll, say): nothing to give
        // the editors anew.
        let changed = slot.answered != answered;
        slot.answered = answered;
        let editors: Vec<_> = slot.editors.values().cloned().collect();
        if changed {
            for editor in editors {
                self.show_color_swatches(&editor, cx);
            }
        }
    }

    /// The ways the server that found the colour at `offset` of `buffer`
    /// (as of the answer shown) can write it, asked of that server alone,
    /// while it has the document open as it had it. `None` if no colour
    /// shown is there.
    #[allow(dead_code)] // For the colour picker, which asks for them.
    pub(crate) fn color_presentations_at(
        &self,
        buffer: BufferId,
        offset: usize,
    ) -> Option<
        impl std::future::Future<Output = Result<Vec<fe_lsp::ColorPresentation>, LspError>> + use<>,
    > {
        let manager = self.lsp.manager.as_ref()?;
        let answered = self.lsp.colors.slots.get(&buffer)?.answered.as_ref()?;
        let info = (answered.colors.iter())
            .find(|info| info.range.contains(&offset))?
            .clone();
        Some(super::lock(manager).color_presentations(buffer, answered.at, info))
    }
}

/// Sets `editor`'s colour swatches and redraws it.
fn give_swatches(
    editor: &Entity<EditorView>,
    swatches: Vec<ColorSwatch>,
    cx: &mut Context<Workbench>,
) {
    editor.update(cx, |view, cx| {
        view.set_color_swatches(swatches);
        cx.notify();
    });
}

#[cfg(test)]
#[path = "lsp_colors_tests.rs"]
mod tests;
