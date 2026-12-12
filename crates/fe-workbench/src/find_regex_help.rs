//! The find bar's regex help, while Regex is on: an Explain toggle in the
//! query field, after Regex, that shows a row listing the pattern's parts
//! in plain words ([`fe_vim::search::explain`]); the pattern's error, when
//! it has one, with where it is underlined, Explain on or off; and, with
//! the replace row shown, a preview of the current match's replacement and
//! capture groups, flagging references to groups the pattern lacks.
//!
//! The current match is the one Replace replaces ([`super::current_match`]):
//! the match the primary selection is, with vim on the one at the caret.
//! Its replacement is as `find.replace_next` would write it, Preserve Case
//! included.
//!
//! To a screen reader the explanation is a List of items named
//! "<source>: <sentence>", and the preview a Label named by its text. The
//! error is announced as the count's is ([`FindBar::label`]).
//!
//! The Search panel's regex mode could take the same rows: the model
//! ([`FindBar::regex_help`], [`FindBar::replace_preview`]) is apart from the
//! elements that draw it.

use std::{
    cell::RefCell,
    ops::Range,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

use fe_buffer::Version;
use fe_gpui::EditorView;
use fe_text::Text;
use fe_ui::{ActiveTheme as _, FamilySlot, FontFamilies, Icon, ToggleButton};
use fe_vim::search::{
    self, Deadline, FindQuery, Pattern,
    explain::{self, Part, Reference},
};
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EntityId, InteractiveElement as _,
    IntoElement, ParentElement as _, RenderOnce, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, Task, Window, div, px,
};
use kiln_l10n::{tr, verbatim};

use super::{CHEVRON_WIDTH, FindBar, as_replaced, current_range};
use crate::Pane;

/// The most rows of parts the explanation shows before it scrolls.
const MAX_ROWS: usize = 8;

/// The height of each row of parts: small code's line.
const ROW_HEIGHT: f32 = 18.;

/// How many characters of the pattern before an invalid pattern's error
/// show ([`lead_in`]).
const LEAD_IN: usize = 16;

/// How far each header's parts are indented under it.
const INDENT: f32 = 12.;

/// The most characters of a match, a replacement or a group the preview
/// shows before an ellipsis.
const MAX_SHOWN: usize = 60;

/// What the help row under the bar shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Help {
    /// Explain is on: the pattern's parts, then the rules the bar matches
    /// by.
    Parts {
        pattern: String,
        parts: Vec<Part>,
        rules: Vec<String>,
    },
    /// The pattern is invalid: its error, and where in it, if known.
    Error {
        pattern: String,
        message: String,
        span: Option<Range<usize>>,
    },
}

/// The current match's replacement, as the line under the replace row
/// shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Preview {
    /// "2024-12 → 12/2024", or while the match is looked up "Finding the
    /// match…".
    pub(crate) replaced: String,
    /// Each group, `$1 = "2024"`, or `$2 = (no match)`.
    pub(crate) groups: Vec<String>,
    /// Each reference to a group the pattern lacks: "$3: the pattern has
    /// no group 3".
    pub(crate) missing: Vec<String>,
    /// The match is being looked up: no replacement or groups show, only
    /// the line, so it keeps its place.
    pub(crate) pending: bool,
}

impl Preview {
    /// All of it, as a screen reader is told it.
    pub(crate) fn text(&self) -> String {
        let all = [&self.replaced]
            .into_iter()
            .chain(&self.groups)
            .chain(&self.missing);
        all.map(String::as_str).collect::<Vec<_>>().join("  ")
    }
}

/// The explanation for the query a frame draws, kept while the query is the
/// same.
type Explained = (String, Result<Vec<Part>, explain::Located>);

/// What the preview's current match depends on: while they're the same,
/// so is the match, and drawing the preview again searches nothing. The
/// replacement isn't among them: a change to it, or to Preserve Case, is
/// expanded from the groups found.
#[derive(Clone, PartialEq, Eq)]
struct PreviewKey {
    editor: EntityId,
    version: Version,
    selection: Range<usize>,
    vim: bool,
    query: FindQuery,
    scope: Option<Vec<Range<usize>>>,
}

/// The current match as the preview shows it: its text, and its groups,
/// each named as a replacement names it, with its text or `None` if it took
/// no part.
struct Found {
    matched: String,
    groups: Vec<(String, Option<String>)>,
}

/// The lookup of the preview's current match, for one [`PreviewKey`].
enum Lookup {
    Running(Running),
    /// `None` with no current match, or the lookup cut short at
    /// [`search::time_limit`], as a Replace would be: it isn't tried again
    /// until the key changes.
    Landed(Option<Rc<Found>>),
}

impl Lookup {
    /// Whether the preview line shows.
    fn shows(&self) -> bool {
        match self {
            Lookup::Running(running) => running.held,
            Lookup::Landed(found) => found.is_some(),
        }
    }
}

/// A lookup in the background. Dropped, as when the key changes before it
/// lands, it stops at its next regex call and lands nothing.
struct Running {
    stop: Arc<AtomicBool>,
    task: Option<Task<()>>,
    /// The line showed before, for the same editor: it's held, pending,
    /// until this lands, so the bar doesn't lose it and get it back a frame
    /// later. What it showed isn't: it was another match's, or the same
    /// match's under another pattern.
    held: bool,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// The last lookup, shared with the task that lands it.
type Previewed = Rc<RefCell<Option<(PreviewKey, Lookup)>>>;

/// The help's state in the bar: whether Explain is on, kept as the options
/// are, the last pattern's explanation and the last preview's lookup.
#[derive(Default)]
pub(crate) struct RegexHelp {
    explain: bool,
    explained: RefCell<Option<Explained>>,
    previewed: Previewed,
    /// How many times the preview's match was looked up.
    #[cfg(test)]
    previews: std::cell::Cell<usize>,
}

impl FindBar {
    #[cfg(test)]
    pub(crate) fn explains(&self) -> bool {
        self.help.explain
    }

    /// How many times the preview's match has been looked up.
    #[cfg(test)]
    pub(crate) fn previews(&self) -> usize {
        self.help.previews.get()
    }

    /// Whether the preview's lookup is running.
    #[cfg(test)]
    pub(crate) fn looking_up(&self) -> bool {
        matches!(
            &*self.help.previewed.borrow(),
            Some((_, Lookup::Running(_)))
        )
    }

    /// Flips Explain. It's no find option: no match changes.
    pub(crate) fn toggle_explain(&mut self) {
        self.help.explain = !self.help.explain;
    }

    /// What the help row shows for `query`: with Regex on, the pattern's
    /// error, else with Explain on its parts; nothing otherwise.
    pub(crate) fn regex_help(&self, cx: &App) -> Option<Help> {
        let query = self.query(cx);
        if !query.regex || query.text.is_empty() {
            return None;
        }
        let explained = self.explained(&query.text);
        let pattern = query.text.clone();
        match (&self.pattern, explained) {
            (_, Err(located)) => Some(Help::Error {
                pattern,
                message: located.message,
                span: Some(located.span),
            }),
            // Past what `regex_syntax` checks: too large, say.
            (Some(Err(error)), Ok(_)) => Some(Help::Error {
                pattern,
                message: error.to_string(),
                span: None,
            }),
            (_, Ok(parts)) if self.help.explain => Some(Help::Parts {
                pattern,
                parts,
                rules: explain::rules(&query),
            }),
            _ => None,
        }
    }

    fn explained(&self, pattern: &str) -> Result<Vec<Part>, explain::Located> {
        let mut explained = self.help.explained.borrow_mut();
        match &*explained {
            Some((was, result)) if was == pattern => result.clone(),
            _ => {
                let result = explain::explain(pattern);
                *explained = Some((pattern.to_owned(), result.clone()));
                result
            }
        }
    }

    /// What the preview's current match in `editor` depends on, with the
    /// replace row shown, Regex on and a valid pattern; else `None`, and no
    /// preview shows.
    fn preview_key(&self, editor: Option<&Entity<EditorView>>, cx: &App) -> Option<PreviewKey> {
        if !self.open || !self.replacing || !self.regex {
            return None;
        }
        self.pattern.as_ref()?.as_ref().ok()?;
        let entity = editor?;
        let editor = entity.read(cx);
        Some(PreviewKey {
            editor: entity.entity_id(),
            version: editor.model().snapshot().version(),
            selection: editor.model().primary_selection().range,
            vim: editor.vim_mode().is_some(),
            query: self.query(cx),
            scope: self.scope_in(editor),
        })
    }

    /// Starts looking up the preview's current match in `editor` in the
    /// background, unless the lookup for it as it is now has landed or is
    /// running. A lookup for an older key stops. When it lands the pane
    /// draws again. Drawing searches nothing: a long row can take a search
    /// up to [`search::time_limit`].
    pub(super) fn look_up_preview(
        &self,
        editor: Option<&Entity<EditorView>>,
        cx: &mut Context<Pane>,
    ) {
        let Some(key) = self.preview_key(editor, cx) else {
            return;
        };
        let (Some(editor), Some(Ok(pattern))) = (editor, &self.pattern) else {
            return;
        };
        let mut previewed = self.help.previewed.borrow_mut();
        if previewed.as_ref().is_some_and(|(was, _)| *was == key) {
            return;
        }
        #[cfg(test)]
        self.help.previews.set(self.help.previews.get() + 1);
        // Dropping the last lookup stops it if it's running.
        let held = (previewed.take())
            .is_some_and(|(was, lookup)| was.editor == key.editor && lookup.shows());
        let stop = Arc::new(AtomicBool::new(false));
        let text = editor.read(cx).model().text().clone();
        let pattern = pattern.clone();
        let (selection, vim, scope) = (key.selection.clone(), key.vim, key.scope.clone());
        let slot = self.help.previewed.clone();
        let landing = key.clone();
        let stopped = stop.clone();
        let finding = cx.background_spawn(async move {
            // It isn't part of the search that found the match, so it
            // spends nothing of a search's counted budget.
            search::uncounted(|| {
                look_up(&text, selection, vim, &pattern, scope.as_deref(), stopped)
            })
        });
        let task = cx.spawn(async move |pane, cx| {
            let found = finding.await;
            if let Some((key, lookup)) = &mut *slot.borrow_mut()
                && *key == landing
                && let Lookup::Running(running) = lookup
            {
                // This task: dropping it here would cancel it mid-update.
                if let Some(task) = running.task.take() {
                    task.detach();
                }
                *lookup = Lookup::Landed(found.map(Rc::new));
            }
            pane.update(cx, |_, cx| cx.notify()).ok();
        });
        *previewed = Some((
            key,
            Lookup::Running(Running {
                stop,
                task: Some(task),
                held,
            }),
        ));
    }

    /// The preview of the current match's replacement in `editor`, with the
    /// replace row shown, Regex on and a valid pattern, from the last lookup
    /// ([`FindBar::look_up_preview`]) for the editor as it is now: `None`
    /// with no current match. While that lookup runs it's pending, if the
    /// line showed before, else `None`: never an earlier lookup's groups.
    pub(crate) fn replace_preview(
        &self,
        editor: Option<&Entity<EditorView>>,
        cx: &App,
    ) -> Option<Preview> {
        let key = self.preview_key(editor, cx)?;
        let pattern = self.pattern.as_ref()?.as_ref().ok()?;
        let found = match &*self.help.previewed.borrow() {
            Some((was, Lookup::Landed(found))) if *was == key => found.clone()?,
            Some((was, Lookup::Running(running))) if *was == key && running.held => {
                return Some(Preview {
                    replaced: tr!("workbench-find-preview-pending").into(),
                    groups: Vec::new(),
                    missing: self.missing(pattern, cx),
                    pending: true,
                });
            }
            _ => return None,
        };
        // The replacement, expanded from the groups found: typing it
        // searches nothing.
        let replaced = self
            .replacement(cx)
            .expand_groups(pattern, |number| match number {
                0 => Some(&found.matched),
                number => found.groups.get(number - 1)?.1.as_deref(),
            });
        let replaced = as_replaced(&found.matched, replaced, self.preserve_case);
        let groups = (found.groups.iter())
            .map(|(group, at)| match at {
                Some(at) => tr!(
                    "workbench-find-preview-group",
                    group = group.clone(),
                    text = truncated(at, MAX_SHOWN)
                ),
                None => tr!("workbench-find-preview-no-match", group = group.clone()),
            })
            .map(String::from)
            .collect();
        Some(Preview {
            replaced: tr!(
                "workbench-find-preview",
                matched = truncated(&found.matched, MAX_SHOWN),
                replaced = truncated(&replaced, MAX_SHOWN)
            )
            .into(),
            groups,
            missing: self.missing(pattern, cx),
            pending: false,
        })
    }

    /// Each reference in the replacement to a group `pattern` lacks, as the
    /// preview flags it.
    fn missing(&self, pattern: &Pattern, cx: &App) -> Vec<String> {
        let template = self.replace_input.read(cx).text();
        (explain::missing_groups(pattern, template).into_iter())
            .map(|reference| match reference {
                Reference::Number(number) => tr!(
                    "workbench-find-preview-missing",
                    group = format!("${number}"),
                    number = number
                ),
                Reference::Name(name) => tr!(
                    "workbench-find-preview-missing-named",
                    group = format!("${{{name}}}"),
                    name = name
                ),
            })
            .map(String::from)
            .collect()
    }

    /// The Explain toggle, for the query field after the options, while
    /// Regex is on.
    pub(super) fn explain_toggle(&self, cx: &mut Context<Pane>) -> Option<AnyElement> {
        let toggle = ToggleButton::icon_only(
            "find-explain",
            Icon::ListTree,
            tr!("workbench-find-explain"),
        )
        .on(self.help.explain)
        .on_click(cx.listener(|pane, _, _, cx| {
            pane.update_find(|bar, _, _| bar.toggle_explain(), cx);
            cx.notify();
        }));
        self.regex.then(|| {
            div()
                .debug_selector(|| "find-explain".into())
                .child(toggle)
                .into_any_element()
        })
    }

    /// The preview line, under the replace row, and the help row under
    /// that, as they show.
    pub(super) fn render_regex_help(
        &self,
        editor: Option<&Entity<EditorView>>,
        cx: &mut Context<Pane>,
    ) -> [Option<AnyElement>; 2] {
        self.look_up_preview(editor, cx);
        let preview = (self.replace_preview(editor, cx))
            .map(|preview| PreviewLine(preview).into_any_element());
        let help = match self.regex_help(cx) {
            Some(Help::Parts {
                pattern,
                parts,
                rules,
            }) => Some(
                Explanation {
                    pattern,
                    parts,
                    rules,
                }
                .into_any_element(),
            ),
            Some(Help::Error {
                pattern,
                message,
                span,
            }) => Some(
                ErrorLine {
                    pattern,
                    message,
                    span,
                }
                .into_any_element(),
            ),
            None => None,
        };
        [preview, help]
    }
}

/// The first `most` characters of `text`, then `…` if there were more.
/// The current match in `text`, as Replace finds it ([`current_range`]),
/// and its groups, off the main thread. `None` with none, or once `stop` is
/// set or [`search::time_limit`] has passed.
fn look_up(
    text: &Text,
    selection: Range<usize>,
    vim: bool,
    pattern: &Pattern,
    scope: Option<&[Range<usize>]>,
    stop: Arc<AtomicBool>,
) -> Option<Found> {
    let end = Instant::now().checked_add(search::time_limit());
    let mut deadline = Deadline::cancelled_by(move || {
        stop.load(Ordering::Relaxed) || end.is_some_and(|end| Instant::now() >= end)
    });
    let range = current_range(text, selection, vim, pattern, scope, &mut deadline).ok()??;
    let groups = pattern.groups_at(text, range.clone(), &deadline)?;
    Some(Found {
        matched: text.slice_to_string(range),
        groups: (groups.into_iter())
            .map(|(group, at)| (group, at.map(|at| text.slice_to_string(at))))
            .collect(),
    })
}

fn truncated(text: &str, most: usize) -> String {
    match text.char_indices().nth(most) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

/// A row under the bar's rows, lined up with the fields.
fn help_row() -> gpui::Div {
    div().pl(px(CHEVRON_WIDTH)).pb_1().min_w_0()
}

fn code_family(cx: &App) -> SharedString {
    (cx.try_global::<FontFamilies>().cloned().unwrap_or_default()).family(FamilySlot::Code, cx)
}

/// The parts, a row each, indented by depth: the source in small code,
/// then its sentence, muted; at most [`MAX_ROWS`] before it scrolls, and the
/// bar's rules after.
#[derive(IntoElement)]
struct Explanation {
    pattern: String,
    parts: Vec<Part>,
    rules: Vec<String>,
}

impl RenderOnce for Explanation {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = cx.theme().colors;
        let family = code_family(cx);
        let count = self.parts.len();
        let rows: Vec<_> = (self.parts.iter().enumerate())
            .map(|(ix, part)| {
                let source = self.pattern[part.span.clone()].to_owned();
                let name = tr!(
                    "workbench-find-explain-part",
                    source = source.clone(),
                    sentence = part.text.clone()
                );
                let states = fe_ui::States {
                    position_in_set: Some(ix + 1),
                    size_of_set: Some(count),
                    level: Some(part.depth as usize + 1),
                    ..Default::default()
                };
                let row = div().id(("find-explain-part", ix));
                fe_ui::node_with(row, window, cx, Role::ListItem, name, states)
                    .debug_selector(move || format!("{}{ix}", verbatim!("find-explain-part:")))
                    .flex()
                    .items_center()
                    .gap_2()
                    .h(px(ROW_HEIGHT))
                    .pl(px(INDENT * part.depth as f32))
                    .whitespace_nowrap()
                    .child(
                        div()
                            .flex_none()
                            .font_family(family.clone())
                            .text_size(fe_ui::CODE_SMALL.size)
                            .line_height(fe_ui::CODE_SMALL.line_height)
                            .text_color(colors.text.primary)
                            .child(source),
                    )
                    .child(
                        div()
                            .debug_selector(move || {
                                format!("{}{ix}", verbatim!("find-explain-sentence:"))
                            })
                            .flex_none()
                            .text_color(colors.text.muted)
                            .child(part.text.clone()),
                    )
            })
            .collect();
        let list = div().id("find-explain-list");
        let list = fe_ui::node(list, window, cx, Role::List, tr!("workbench-find-explain"))
            .debug_selector(|| "find-explain-list".into())
            .max_h(px(ROW_HEIGHT * MAX_ROWS as f32))
            // Each row as wide as its source and sentence, not the list, so
            // the list measures a wider one and it scrolls into view: a long
            // source never squeezes its sentence out.
            .flex()
            .flex_col()
            .items_start()
            .overflow_scroll()
            .children(rows);
        let rules = self.rules.join(" ");
        help_row()
            .debug_selector(|| "find-explain-row".into())
            .child(list)
            .child(
                div()
                    .debug_selector(|| "find-explain-rules".into())
                    .text_color(colors.text.faint)
                    .child(rules),
            )
    }
}

/// The pattern's error, then the pattern in the code font with where the
/// error is underlined in the error colour.
#[derive(IntoElement)]
struct ErrorLine {
    pattern: String,
    message: String,
    span: Option<Range<usize>>,
}

impl RenderOnce for ErrorLine {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = cx.theme().colors;
        let error = colors.status.error;
        let code = div()
            .id("find-regex-error-code")
            .debug_selector(|| "find-regex-error-code".into())
            .flex()
            .overflow_x_scroll()
            .whitespace_nowrap()
            .font_family(code_family(cx))
            .text_size(fe_ui::CODE_SMALL.size)
            .line_height(fe_ui::CODE_SMALL.line_height);
        let code = match self.span {
            Some(span) => {
                let (before, at, after) = (
                    lead_in(&self.pattern[..span.start]),
                    &self.pattern[span.clone()],
                    &self.pattern[span.end..],
                );
                // An error at the end has a space to underline.
                let at = if at.is_empty() { " " } else { at };
                code.child(div().flex_none().child(before))
                    .child(
                        div()
                            .debug_selector(|| "find-regex-error-span".into())
                            .flex_none()
                            .text_color(error)
                            .text_decoration_1()
                            .text_decoration_wavy()
                            .text_decoration_color(error)
                            .child(at.to_owned()),
                    )
                    .child(div().flex_none().child(after.to_owned()))
            }
            None => code.child(self.pattern),
        };
        help_row()
            .debug_selector(|| "find-regex-error".into())
            .flex()
            .flex_col()
            .child(div().text_color(error).child(self.message))
            .child(code)
    }
}

/// The last [`LEAD_IN`] characters of the pattern before an error, after
/// `…` if there were more, so the error's span shows however long the
/// pattern; what's after it scrolls into view.
fn lead_in(before: &str) -> String {
    let count = before.chars().count();
    match count.checked_sub(LEAD_IN) {
        Some(skip) if skip > 0 => {
            let (start, _) = before.char_indices().nth(skip).expect("counted");
            format!("…{}", &before[start..])
        }
        _ => before.to_owned(),
    }
}

/// The current match's replacement and its groups, one line, under the
/// replace row; references to groups the pattern lacks in the warning
/// colour.
#[derive(IntoElement)]
struct PreviewLine(Preview);

impl RenderOnce for PreviewLine {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = cx.theme().colors;
        let family = code_family(cx);
        let name = self.0.text();
        let line = div().id("find-replace-preview");
        let line = fe_ui::node(line, window, cx, Role::Label, name);
        let Preview {
            replaced,
            groups,
            missing,
            pending,
        } = self.0;
        let groups = groups
            .into_iter()
            .map(|group| div().flex_none().text_color(colors.text.muted).child(group));
        let missing = missing.into_iter().enumerate().map(|(ix, missing)| {
            div()
                .debug_selector(move || {
                    format!("{}{ix}", verbatim!("find-replace-preview-missing:"))
                })
                .flex_none()
                .text_color(colors.status.warning)
                .child(missing)
        });
        // The pieces wrap onto more lines rather than hide one another, so
        // missing groups' warnings always show; a piece wider than the row
        // scrolls.
        help_row().child(
            line.debug_selector(|| "find-replace-preview".into())
                .flex()
                .flex_wrap()
                .items_center()
                .gap_x_3()
                .overflow_x_scroll()
                .whitespace_nowrap()
                .font_family(family)
                .text_size(fe_ui::CODE_SMALL.size)
                .line_height(fe_ui::CODE_SMALL.line_height)
                .child(
                    div()
                        .flex_none()
                        .text_color(match pending {
                            true => colors.text.muted,
                            false => colors.text.primary,
                        })
                        .child(replaced),
                )
                .children(groups)
                .children(missing),
        )
    }
}
