//! Ask the Codebase's index: one [`CodeIndex`] of the workbench's root,
//! through [`LiveIndex`] as navigation's symbol index is. Nothing is built
//! until something calls [`CodeSearch::start`]; from then on the project
//! panel's watcher batches keep it current.
//!
//! [`CodeSearch::search`] ranks the index's chunks for a question on the
//! background executor and copies the hits out, and
//! [`CodeSearch::preview`] reads the first lines of the hits asked for from
//! disk, decoded as the editor loads them.

#![cfg_attr(
    not(test),
    allow(dead_code, reason = "Ask's picker and chat tool call it")
)]

use std::{
    collections::HashMap,
    fmt,
    io::{self, Read as _},
    ops::Range,
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool},
};

use async_channel::Receiver;
use fe_buffer::Buffer;
use fe_nav::{ChunkKind, CodeIndex, SearchOptions};
use fe_project::FsChange;
use gpui::{App, AppContext as _, Context, Task};

use crate::{
    Workbench,
    live_index::{self, LiveIndex},
};

/// The largest file [`CodeSearch::preview`] reads.
const MAX_PREVIEW_FILE: u64 = 32 << 20;

/// Keeps the files, by their path relative to the root, it passes.
pub(crate) type PathFilter = Arc<dyn Fn(&Path) -> bool + Send + Sync>;

/// Which chunks [`CodeSearch::search`] keeps: [`SearchOptions`], owned so
/// it can go to the background executor.
#[derive(Clone)]
pub(crate) struct CodeSearchOptions {
    /// The most hits. 0 gives none.
    pub(crate) limit: usize,
    /// The most hits from one file. 0 gives none.
    pub(crate) per_file: usize,
    /// Keeps only the chunks of the paths, relative to the root, it passes.
    pub(crate) filter: Option<PathFilter>,
}

impl Default for CodeSearchOptions {
    fn default() -> Self {
        let options = SearchOptions::default();
        Self {
            limit: options.limit,
            per_file: options.per_file,
            filter: None,
        }
    }
}

impl fmt::Debug for CodeSearchOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CodeSearchOptions")
            .field("limit", &self.limit)
            .field("per_file", &self.per_file)
            .field("filter", &self.filter.is_some())
            .finish()
    }
}

/// A chunk [`CodeSearch::search`] found: [`fe_nav::CodeHit`], owned.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CodeSearchHit {
    /// The file, relative to the root.
    pub(crate) rel: PathBuf,
    /// The chunk's rows, 0-based, end exclusive.
    pub(crate) rows: Range<u32>,
    /// The chunk's bytes.
    pub(crate) range: Range<usize>,
    pub(crate) name: Option<String>,
    pub(crate) container: Option<String>,
    pub(crate) kind: ChunkKind,
    /// The question's words it matched, in the question's order.
    pub(crate) matched: Vec<String>,
    /// Higher is better.
    pub(crate) score: f32,
}

/// What [`CodeSearch::search`] found, and how much of the project it
/// searched.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct CodeAnswer {
    /// Best first.
    pub(crate) hits: Vec<CodeSearchHit>,
    /// The files indexed when it searched.
    pub(crate) indexed: usize,
    /// Whether the build had finished, so every file was searched.
    pub(crate) complete: bool,
    /// Whether files were left out because the index reached its limit.
    pub(crate) capped: bool,
}

/// The workbench's code index, for one root.
pub(crate) struct CodeSearch {
    pub(crate) live: LiveIndex<CodeIndex>,
}

impl CodeSearch {
    /// A code index of `root`, built on the first [`CodeSearch::start`].
    pub(crate) fn new(root: Option<PathBuf>) -> Self {
        Self {
            live: LiveIndex::new(root, |workbench| &mut workbench.code_search.live),
        }
    }

    /// Starts building the index the first time, and gives what closes once
    /// it exists; `None` without a root.
    pub(crate) fn start(&mut self, cx: &mut Context<Workbench>) -> Option<Receiver<()>> {
        self.live.start(cx)
    }

    /// Indexes `root` from now on, or nothing; see [`LiveIndex::set_root`].
    pub(crate) fn set_root(&mut self, root: Option<PathBuf>) {
        self.live.set_root(root);
    }

    /// A watcher batch, as the project panel got it, for the index.
    pub(crate) fn fs_changed(&mut self, changes: &[FsChange], cx: &mut Context<Workbench>) {
        self.live.fs_changed(changes, cx);
    }

    /// The best chunks for `question`, ranked on the background executor
    /// under the index's read lock. Nothing before the index exists, or
    /// once `cancel` is set.
    pub(crate) fn search(
        &self,
        question: String,
        options: CodeSearchOptions,
        cancel: Arc<AtomicBool>,
        cx: &App,
    ) -> Task<CodeAnswer> {
        let Some(index) = self.live.index().cloned() else {
            return Task::ready(CodeAnswer::default());
        };
        cx.background_spawn(async move {
            let index = live_index::read(&index);
            let filter = options.filter.as_deref().map(|filter| filter as _);
            let search = SearchOptions {
                limit: options.limit,
                per_file: options.per_file,
                filter,
                cancel: Some(&cancel),
            };
            let hits = (index.search(&question, &search).into_iter())
                .map(|hit| CodeSearchHit {
                    rel: hit.rel.to_owned(),
                    rows: hit.rows,
                    range: hit.range,
                    name: hit.name.map(str::to_owned),
                    container: hit.container.map(str::to_owned),
                    kind: hit.kind,
                    matched: hit.matched,
                    score: hit.score,
                })
                .collect();
            let (indexed, complete) = index.progress();
            CodeAnswer {
                hits,
                indexed,
                complete,
                capped: index.stats().capped,
            }
        })
    }

    /// Each of `hits`' first `rows` non-blank lines within its chunk, read
    /// from `root` with [`fe_project::open_file_under`] and decoded as the
    /// editor loads the file, on the background executor. Only these hits'
    /// files are read, each once. A file that can't be read gives no lines.
    pub(crate) fn preview(
        root: &Path,
        hits: &[CodeSearchHit],
        rows: usize,
        cx: &App,
    ) -> Task<Vec<Vec<String>>> {
        let root = root.to_owned();
        let hits: Vec<(PathBuf, Range<u32>)> = (hits.iter())
            .map(|hit| (hit.rel.clone(), hit.rows.clone()))
            .collect();
        cx.background_spawn(async move {
            let root = dunce::canonicalize(&root).unwrap_or(root);
            let mut files: HashMap<&Path, Option<Buffer>> = HashMap::new();
            (hits.iter())
                .map(|(rel, range)| {
                    let buffer = files
                        .entry(rel.as_path())
                        .or_insert_with(|| load(&root, rel).ok());
                    buffer
                        .as_ref()
                        .map(|buffer| first_lines(buffer, range.clone(), rows))
                        .unwrap_or_default()
                })
                .collect()
        })
    }
}

/// Reads the regular file at `rel` under `root` as the editor's loader
/// does ([`Buffer::from_reader_detecting`]), unless it's too large.
fn load(root: &Path, rel: &Path) -> io::Result<Buffer> {
    let file = fe_project::open_file_under(root, rel)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() > MAX_PREVIEW_FILE {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut raw = Vec::new();
    file.take(MAX_PREVIEW_FILE + 1).read_to_end(&mut raw)?;
    if raw.len() as u64 > MAX_PREVIEW_FILE {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Buffer::from_reader_detecting(raw.as_slice())
}

/// The first `count` lines of `rows` in `buffer` that aren't blank.
fn first_lines(buffer: &Buffer, rows: Range<u32>, count: usize) -> Vec<String> {
    let text = buffer.text();
    (rows.start..rows.end.min(text.row_count()))
        .map(|row| text.row_to_string(row))
        .filter(|line| !line.trim().is_empty())
        .take(count)
        .collect()
}
