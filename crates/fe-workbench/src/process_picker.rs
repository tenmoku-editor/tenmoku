//! The process picker (docs/decisions/r1b9dw3g0g-debugger.md, card D20):
//! the user's own processes, each with its name, id and command line, to
//! pick one by. An attach configuration with `pid = "pick"` (or
//! `launch.json`'s `${command:pickProcess}`) shows it as it starts.
//!
//! - **Whose.** The processes [`user_processes`] lists: those running as
//!   the user, as the user's debugger may attach to them, Tenmoku itself
//!   and kernel threads left out. On Linux they're read from `/proc`, a
//!   process the user owns being one whose `/proc/<pid>` they own; on other
//!   Unixes `ps -x` lists them. Elsewhere there are none.
//! - **Reading** happens off the main thread; the picker shows "Reading
//!   processes…" until the list comes, and why it couldn't if it couldn't.
//! - **Matching.** The query matches a row's name, by subsequence and
//!   highlighted, or else its id or command line.
//! - **Picking** hands the process id to the picker's `on_pick`; a dismissed
//!   picker calls its `on_dismiss`. Either way focus goes back where it was.

use std::{io, ops::Range};

use fe_ui::{HighlightedLabel, char_ranges};
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, IntoElement as _,
    ParentElement as _, SharedString, Styled as _, Window, div,
};
use kiln_l10n::{text, tr};
use kiln_shell::{ModalId, picker::joined_label};

use crate::{
    Workbench,
    picker::{Picker, PickerDelegate},
    toolbar_picker::subsequence,
};

/// The picker's name in the modal layer.
pub(crate) const PROCESS_PICKER: ModalId = ModalId("process");

/// One of the user's processes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Process {
    pub pid: u32,
    /// Its executable's name, as the system has it.
    pub name: String,
    /// Its command line, its arguments a space apart.
    pub command: String,
}

/// The processes running as the user, by name and then id, without this
/// one or kernel threads.
///
/// # Errors
///
/// When the system's list can't be read.
pub(crate) fn user_processes() -> io::Result<Vec<Process>> {
    let mut processes = system_processes()?;
    let own = std::process::id();
    processes.retain(|process| process.pid != own);
    processes.sort_by(|a, b| (a.name.as_str(), a.pid).cmp(&(b.name.as_str(), b.pid)));
    Ok(processes)
}

/// From `/proc`: each process whose directory the user owns, as they own
/// `/proc/self`.
#[cfg(target_os = "linux")]
fn system_processes() -> io::Result<Vec<Process>> {
    use std::{fs, os::unix::fs::MetadataExt as _, path::Path};

    let proc = Path::new(kiln_l10n::verbatim!("/proc"));
    let uid = fs::metadata(proc.join(kiln_l10n::verbatim!("self")))?.uid();
    let mut processes = Vec::new();
    for entry in fs::read_dir(proc)? {
        let Ok(entry) = entry else { continue };
        let Some(pid) = (entry.file_name().to_str()).and_then(|name| name.parse::<u32>().ok())
        else {
            continue;
        };
        // A process may end while it's read: it's left out.
        if entry.metadata().map(|meta| meta.uid()).ok() != Some(uid) {
            continue;
        }
        let dir = entry.path();
        let Ok(cmdline) = fs::read(dir.join(kiln_l10n::verbatim!("cmdline"))) else {
            continue;
        };
        // A kernel thread's, or a zombie's, is empty: nothing to attach to.
        let words: Vec<String> = (cmdline.split(|&byte| byte == 0))
            .filter(|word| !word.is_empty())
            .map(|word| String::from_utf8_lossy(word).into_owned())
            .collect();
        if words.is_empty() {
            continue;
        }
        let name = fs::read_to_string(dir.join(kiln_l10n::verbatim!("comm")))
            .map(|comm| comm.trim_end_matches('\n').to_owned())
            .unwrap_or_else(|_| base_name(&words[0]));
        processes.push(Process {
            pid,
            name,
            command: words.join(" "),
        });
    }
    Ok(processes)
}

/// From `ps -x`, which lists the user's processes, a terminal or not.
#[cfg(all(unix, not(target_os = "linux")))]
fn system_processes() -> io::Result<Vec<Process>> {
    let output = std::process::Command::new("ps")
        .args(["-x", "-o", "pid=", "-o", "command="])
        .output()?;
    if !output.status.success() {
        return Err(io::Error::other(
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        ));
    }
    let text = String::from_utf8_lossy(&output.stdout);
    Ok((text.lines())
        .filter_map(|line| {
            let (pid, command) = line.trim_start().split_once(char::is_whitespace)?;
            let command = command.trim();
            let first = command.split_whitespace().next()?;
            Some(Process {
                pid: pid.parse().ok()?,
                name: base_name(first),
                command: command.to_owned(),
            })
        })
        .collect())
}

#[cfg(not(unix))]
fn system_processes() -> io::Result<Vec<Process>> {
    Ok(Vec::new())
}

/// The last part of the path `word`.
#[cfg(unix)]
fn base_name(word: &str) -> String {
    word.rsplit('/').next().unwrap_or(word).to_owned()
}

/// A row of the picker. Only a process is picked.
enum Row {
    Process {
        process: Process,
        /// Its id as the row shows it.
        pid: String,
    },
    /// There's nothing to pick, or the list couldn't be read: always
    /// shown, whatever the query.
    Empty(String),
}

impl Row {
    /// The byte ranges of the name that `query`, in lowercase chars,
    /// matches: `None` if the row doesn't match.
    fn matched(&self, query: &[char]) -> Option<Vec<Range<usize>>> {
        match self {
            Self::Process { process, pid } => match subsequence(query, &process.name) {
                Some(indices) => Some(char_ranges(&process.name, &indices)),
                None => (subsequence(query, pid))
                    .or_else(|| subsequence(query, &process.command))
                    .map(|_| Vec::new()),
            },
            Self::Empty(_) => Some(Vec::new()),
        }
    }
}

/// What picking does: given the process id.
type OnPick = Box<dyn FnOnce(u32, &mut Window, &mut App)>;
/// What dismissing does.
type OnDismiss = Box<dyn FnOnce(&mut Window, &mut App)>;

/// The picker over the user's processes.
pub(crate) struct ProcessPicker {
    previous_focus: Option<FocusHandle>,
    rows: Vec<Row>,
    matches: Vec<(usize, Vec<Range<usize>>)>,
    query: String,
    loaded: bool,
    on_pick: Option<OnPick>,
    on_dismiss: Option<OnDismiss>,
    _reading: Option<gpui::Task<()>>,
}

impl ProcessPicker {
    fn set_processes(
        &mut self,
        processes: io::Result<Vec<Process>>,
        cx: &mut Context<Picker<Self>>,
    ) {
        self.rows = match processes {
            Ok(processes) if processes.is_empty() => {
                vec![Row::Empty(
                    tr!("workbench-debug-process-picker-none").into(),
                )]
            }
            Ok(processes) => (processes.into_iter())
                .map(|process| Row::Process {
                    pid: process.pid.to_string(),
                    process,
                })
                .collect(),
            Err(error) => vec![Row::Empty(
                tr!(
                    "workbench-debug-process-picker-failed",
                    error = error.to_string()
                )
                .into(),
            )],
        };
        self.loaded = true;
        self.refilter(cx);
    }

    fn refilter(&mut self, cx: &mut Context<Picker<Self>>) {
        let query: Vec<char> = self.query.chars().flat_map(char::to_lowercase).collect();
        self.matches = (self.rows.iter().enumerate())
            .filter_map(|(ix, row)| Some((ix, row.matched(&query)?)))
            .collect();
        cx.notify();
        let picker = cx.entity();
        // `Picker::matches_updated` borrows the picker, which is being
        // updated now.
        cx.defer(move |cx| picker.update(cx, |picker, cx| picker.matches_updated(true, cx)));
    }

    fn restore_focus(&mut self, window: &mut Window, cx: &mut App) {
        if let Some(focus) = self.previous_focus.take() {
            window.focus(&focus, cx);
        }
    }
}

/// A row as the tests read it: a process's id, name and command line, or
/// the text of a row with none.
#[cfg(all(test, unix))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ShownProcess {
    Process(Process),
    Empty(String),
}

#[cfg(all(test, unix))]
impl ProcessPicker {
    /// The rows matching the query.
    pub(crate) fn shown(&self) -> Vec<ShownProcess> {
        (self.matches.iter())
            .map(|(row, _)| match &self.rows[*row] {
                Row::Process { process, .. } => ShownProcess::Process(process.clone()),
                Row::Empty(text) => ShownProcess::Empty(text.clone()),
            })
            .collect()
    }

    pub(crate) fn loaded(&self) -> bool {
        self.loaded
    }

    /// The match index of process `pid`, if it's shown.
    pub(crate) fn index_of(&self, pid: u32) -> Option<usize> {
        (self.matches.iter()).position(|(row, _)| {
            matches!(&self.rows[*row], Row::Process { process, .. } if process.pid == pid)
        })
    }
}

impl PickerDelegate for ProcessPicker {
    fn update_matches(&mut self, query: String, cx: &mut Context<Picker<Self>>) {
        self.query = query;
        self.refilter(cx);
    }

    fn match_count(&self) -> usize {
        self.matches.len()
    }

    fn match_id(&self, ix: usize) -> SharedString {
        format!("process-row-{}", self.matches[ix].0).into()
    }

    fn render_match(&self, ix: usize, _: bool, cx: &App) -> AnyElement {
        let ui = fe_ui::ui_theme(cx);
        let (row, highlights) = &self.matches[ix];
        let line = div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap_2()
            .overflow_hidden()
            .whitespace_nowrap();
        match &self.rows[*row] {
            Row::Process { process, pid } => {
                let label = HighlightedLabel::new(process.name.clone(), highlights.clone(), &ui);
                line.child(div().flex_none().child(label))
                    .child(
                        div()
                            .flex_none()
                            .text_color(ui.muted_text)
                            .child(pid.clone()),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(ui.muted_text)
                            .child(process.command.clone()),
                    )
            }
            Row::Empty(text) => line.text_color(ui.muted_text).child(text.clone()),
        }
        .into_any_element()
    }

    fn match_label(&self, ix: usize, _: &App) -> SharedString {
        match &self.rows[self.matches[ix].0] {
            Row::Process { process, pid } => joined_label([
                process.name.as_str(),
                tr!("workbench-debug-process-picker-pid", pid = pid.as_str()).as_ref(),
                process.command.as_str(),
            ]),
            Row::Empty(text) => text.clone().into(),
        }
    }

    fn title(&self, _: &App) -> Option<SharedString> {
        Some(tr!("workbench-debug-process-picker-title"))
    }

    /// Picks a process, focus going back where it was first. A row with
    /// none leaves the picker open.
    fn confirm(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Picker<Self>>) -> bool {
        let pid = match &self.rows[self.matches[ix].0] {
            Row::Process { process, .. } => process.pid,
            Row::Empty(_) => return false,
        };
        self.restore_focus(window, cx);
        self.on_dismiss = None;
        if let Some(on_pick) = self.on_pick.take() {
            on_pick(pid, window, cx);
        }
        true
    }

    fn dismissed(&mut self, window: &mut Window, cx: &mut Context<Picker<Self>>) {
        self.restore_focus(window, cx);
        self.on_pick = None;
        if let Some(on_dismiss) = self.on_dismiss.take() {
            on_dismiss(window, cx);
        }
    }

    fn rows_fill_width(&self) -> bool {
        true
    }

    fn status(&self) -> Option<SharedString> {
        (!self.loaded).then(|| tr!("workbench-debug-process-picker-reading"))
    }
}

impl Workbench {
    /// Shows the process picker, focused, in place of any other modal: its
    /// list follows once it's read. Picking a process calls `on_pick` with
    /// its id; dismissing the picker calls `on_dismiss`.
    pub(crate) fn show_process_picker(
        &mut self,
        on_pick: impl FnOnce(u32, &mut Window, &mut App) + 'static,
        on_dismiss: impl FnOnce(&mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<Picker<ProcessPicker>> {
        let modals = self.shell().read(cx).modals().clone();
        modals.update(cx, |layer, cx| layer.dismiss_modal(window, cx));
        let delegate = ProcessPicker {
            previous_focus: window.focused(cx),
            rows: Vec::new(),
            matches: Vec::new(),
            query: String::new(),
            loaded: false,
            on_pick: Some(Box::new(on_pick)),
            on_dismiss: Some(Box::new(on_dismiss)),
            _reading: None,
        };
        let placeholder = text!("workbench-debug-process-picker-placeholder");
        let picker = cx.new(|cx| Picker::new(delegate, placeholder, fe_ui::ui_theme(cx), cx));
        picker.update(cx, |picker, cx| {
            picker.show(window, cx);
            let reading = cx.background_spawn(async { user_processes() });
            picker.delegate._reading = Some(cx.spawn(async move |picker, cx| {
                let processes = reading.await;
                let shown = picker.update(cx, |picker, cx| {
                    picker.delegate.set_processes(processes, cx);
                });
                shown.ok();
            }));
        });
        (self.shell().clone()).update(cx, |shell, cx| {
            shell.show_modal(PROCESS_PICKER, picker.clone(), window, cx);
        });
        picker
    }
}

#[cfg(all(test, unix))]
impl Workbench {
    /// The process picker in the modal layer, if it's the modal showing.
    pub(crate) fn process_picker(&self, cx: &App) -> Option<Entity<Picker<ProcessPicker>>> {
        let layer = self.shell().read(cx).modals().read(cx);
        layer.modal().filter(|id| *id == PROCESS_PICKER)?;
        layer.modal_view()?.clone().downcast().ok()
    }
}
