//! [`CodeIndex`]: the project's code chunks by their search words, ranked
//! for a question with BM25F.

use std::{
    cmp::Ordering,
    collections::{BinaryHeap, HashMap, HashSet},
    fmt,
    mem::size_of,
    ops::Range,
    path::{Component, Path, PathBuf},
    sync::{
        Arc,
        atomic::{self, AtomicBool},
    },
    time::SystemTime,
};

use fe_project::{FileSetDelta, FsChange};

use crate::{
    ChunkKind, ExtractedChunks, FileChunks, Reindex,
    chunks::chunk_language,
    file_set::{FileSet, FileState},
    index::Names,
    terms,
};

/// No name or container; for a chunk's file, a free chunk id.
const NONE: u32 = u32::MAX;

/// BM25's term-frequency saturation.
const K1: f32 = 1.2;

/// BM25's length normalisation.
const B: f32 = 0.75;

/// A chunk whose name matches the whole question scores this much more.
const NAME_BOOST: f32 = 1.5;

/// The fields' weights, doubled so the ×1.5 ones are whole: a weighted
/// term frequency, and a weighted length, are twice the BM25F ones.
const NAME_WEIGHT: u32 = 6;
const DOC_WEIGHT: u32 = 4;
const CONTAINER_WEIGHT: u32 = 3;
const PATH_WEIGHT: u32 = 3;
const BODY_WEIGHT: u32 = 2;
const WEIGHT_SCALE: f32 = 2.0;

/// The most query words scored; the rest are ignored.
const MAX_QUERY_WORDS: usize = 64;

/// The cancel flag is checked once every this many postings or candidates.
const CANCEL_EVERY: usize = 4096;

/// Free chunk ids are reclaimed once there are at least this many, and
/// they're at least a quarter of all ids.
const RECLAIM_MIN: usize = 4096;

/// Every chunk of the files added to it, by its search words, for
/// [`CodeIndex::search`].
///
/// No text is kept: a chunk is a fixed record of its place, its name and
/// its container (each distinct name stored once), and each distinct word
/// of the chunk is one posting `(chunk, weighted frequency)` in the word's
/// list. The weighted frequency folds the word's count in each field into
/// one, BM25F-style: name ×3, doc comment ×2, container and the file's
/// path ×1.5, body ×1.
///
/// Built and kept current as [`crate::SymbolIndex`] is, through the same
/// file set: [`CodeIndex::extend`] is [`crate::build_chunks`]'s sink, and
/// watcher batches go through [`CodeIndex::plan`], then
/// [`crate::extract_all_chunks`] from [`CodeIndex::canonical_root`]
/// without the lock, then [`CodeIndex::update`]. The ordering rules of
/// [`crate::SymbolIndex`]'s docs apply.
///
/// Past [`CodeIndex::MAX_BYTES`], files are no longer added, and
/// [`CodeIndexStats::capped`] says so; searches still find what was added.
///
/// It's `Send + Sync`, so it can be shared behind an `RwLock` and queried
/// while a build extends it.
///
/// A removed file's chunk ids are freed, and its postings dropped lazily: a
/// posting whose chunk is free is skipped, and swept from a word's list
/// when the list is next written. Free chunk ids are reused once enough
/// have gathered, when every list is swept at once and the chunks renumbered;
/// one can't be reused sooner, as a list not yet swept would give its
/// stale postings to the new chunk.
#[derive(Debug)]
pub struct CodeIndex {
    root: PathBuf,
    file_set: FileSet,
    /// By file id; `None` for a free id, reused by the next file added.
    files: Vec<Option<File>>,
    free_files: Vec<u32>,
    by_rel: HashMap<Arc<Path>, u32>,
    /// By chunk id. A free chunk's `file` is [`NONE`].
    chunks: Vec<Record>,
    /// By chunk id: its weighted length, as its postings' frequencies are
    /// weighted; 0 for a free one.
    lengths: Vec<u32>,
    /// The weighted lengths of the live chunks, summed.
    total_length: u64,
    live_chunks: usize,
    /// Chunk ids freed since they were last reclaimed.
    free_chunks: usize,
    /// The chunks' names and containers.
    names: Names,
    /// Each word's id, which indexes `postings`.
    terms: HashMap<Box<str>, u32>,
    free_terms: Vec<u32>,
    /// By term id: the chunks with the word, and its weighted frequency in
    /// each. May hold postings of free chunks; see [`CodeIndex`].
    postings: Vec<Vec<Posting>>,
    /// The postings of the live chunks.
    live_postings: usize,
    /// The bytes of the keys in `terms`.
    term_bytes: usize,
    /// The bytes of the lists in `postings`, by capacity.
    posting_bytes: usize,
    /// The bytes of the files' paths.
    rel_bytes: usize,
    max_bytes: usize,
    capped: bool,
    complete: bool,
}

#[derive(Debug)]
struct File {
    rel: Arc<Path>,
    len: u64,
    modified: Option<SystemTime>,
    /// Its chunks' ids, consecutive.
    chunks: Range<u32>,
    /// Its chunks' postings.
    postings: usize,
}

/// One chunk, as stored.
#[derive(Clone, Copy, Debug)]
struct Record {
    /// A file id, or [`NONE`] for a free chunk.
    file: u32,
    start: u32,
    end: u32,
    row: u32,
    end_row: u32,
    /// A name id, or [`NONE`].
    name: u32,
    /// A name id, or [`NONE`].
    container: u32,
    kind: ChunkKind,
}

/// A chunk with a word, and the word's weighted frequency in it.
type Posting = (u32, u16);

/// The size of a [`CodeIndex`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CodeIndexStats {
    pub files: usize,
    pub chunks: usize,
    /// Distinct words. A word only removed files had is counted until free
    /// chunk ids are reclaimed.
    pub terms: usize,
    /// Each chunk's distinct words, summed.
    pub postings: usize,
    /// The memory the index holds, estimated from its collections'
    /// capacities and strings. Its file set, a
    /// [`fe_project::FinderIndex`] of the project's paths, isn't counted.
    pub approx_bytes: usize,
    /// Whether a file was left out because the index had reached its
    /// limit, [`CodeIndex::MAX_BYTES`].
    pub capped: bool,
}

/// How [`CodeIndex::search`] ranks and cuts its results.
#[derive(Clone, Copy)]
pub struct SearchOptions<'a> {
    /// The most hits. 0 gives none.
    pub limit: usize,
    /// The most hits from one file. 0 gives none.
    pub per_file: usize,
    /// Keeps only the chunks of the paths (relative to the root) it
    /// passes, before `limit` and `per_file` are applied.
    pub filter: Option<&'a (dyn Fn(&Path) -> bool + Sync)>,
    /// Once set, the search gives up and returns nothing. It's checked
    /// before each query word, and every few thousand postings.
    pub cancel: Option<&'a AtomicBool>,
}

impl Default for SearchOptions<'_> {
    fn default() -> Self {
        Self {
            limit: 50,
            per_file: 3,
            filter: None,
            cancel: None,
        }
    }
}

impl fmt::Debug for SearchOptions<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SearchOptions")
            .field("limit", &self.limit)
            .field("per_file", &self.per_file)
            .field("filter", &self.filter.is_some())
            .field("cancel", &self.cancel)
            .finish()
    }
}

/// A chunk [`CodeIndex::search`] found, borrowed from the index.
#[derive(Clone, Debug, PartialEq)]
pub struct CodeHit<'a> {
    /// The file, relative to the root.
    pub rel: &'a Path,
    /// The chunk's rows, 0-based, end exclusive, as [`crate::Chunk::rows`].
    pub rows: Range<u32>,
    /// The chunk's bytes, as [`crate::Chunk::range`].
    pub range: Range<usize>,
    pub name: Option<&'a str>,
    pub container: Option<&'a str>,
    pub kind: ChunkKind,
    /// BM25F's score, with the name boost; higher is better.
    pub score: f32,
    /// The query words it matched, in the query's order, for highlighting.
    pub matched: Vec<String>,
}

impl CodeIndex {
    /// The most memory the index takes, by
    /// [`CodeIndexStats::approx_bytes`], before it stops adding files.
    pub const MAX_BYTES: usize = 256 << 20;

    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self::with_max_bytes(root, Self::MAX_BYTES)
    }

    /// [`CodeIndex::new`] with its limit at `max_bytes` rather than
    /// [`CodeIndex::MAX_BYTES`], for tests.
    #[doc(hidden)]
    pub fn with_max_bytes(root: impl Into<PathBuf>, max_bytes: usize) -> Self {
        let root = root.into();
        Self {
            file_set: FileSet::new(&root),
            root,
            files: Vec::new(),
            free_files: Vec::new(),
            by_rel: HashMap::new(),
            chunks: Vec::new(),
            lengths: Vec::new(),
            total_length: 0,
            live_chunks: 0,
            free_chunks: 0,
            names: Names::default(),
            terms: HashMap::new(),
            free_terms: Vec::new(),
            postings: Vec::new(),
            live_postings: 0,
            term_bytes: 0,
            posting_bytes: 0,
            rel_bytes: 0,
            max_bytes,
            capped: false,
            complete: false,
        }
    }

    /// The root the files' paths are relative to.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The root as the file set resolved it, once, when the index was made;
    /// see [`crate::SymbolIndex::canonical_root`]. Pass it to
    /// [`crate::extract_all_chunks`].
    pub fn canonical_root(&self) -> &Path {
        self.file_set.root_path()
    }

    /// Adds a batch of files, as [`crate::build_chunks`] hands them over. A
    /// file already in the index, by its relative path, has its chunks
    /// replaced; within the batch the last copy of a path wins. Past the
    /// limit, files aren't added ([`CodeIndexStats::capped`]).
    pub fn extend(&mut self, batch: Vec<FileChunks>) {
        let mut last: HashMap<PathBuf, FileChunks> = HashMap::with_capacity(batch.len());
        let mut order: Vec<PathBuf> = Vec::with_capacity(batch.len());
        for file in batch {
            if !last.contains_key(&file.rel) {
                order.push(file.rel.clone());
            }
            last.insert(file.rel.clone(), file);
        }
        let mut replaced: Vec<u32> = (order.iter())
            .filter_map(|rel| self.by_rel.get(rel.as_path()).copied())
            .collect();
        replaced.sort_unstable();
        self.drop_files(&replaced);
        self.file_set.extend(order.iter().cloned());
        // The lists swept in this call, so each is swept once.
        let mut swept = HashSet::new();
        for rel in order {
            if let Some(file) = last.remove(&rel) {
                self.insert(file, &mut swept);
            }
        }
    }

    /// Marks the build complete, once its last batch is in. Returns the
    /// files to extract again for batches planned while building, whose
    /// removed files' chunks are dropped here; see [`CodeIndex::plan`].
    pub fn finish(&mut self) -> Reindex {
        self.complete = true;
        let delta = self.file_set.finish();
        self.reindex(delta)
    }

    /// Applies a batch of changes from a [`fe_project::ProjectWatcher`] to
    /// the file set, as [`crate::SymbolIndex::plan`] does. Drops the chunks
    /// of every file it removed, and returns the files to extract again:
    /// those it added or found changed whose language is chunked, and
    /// which aren't indexed or whose length or modification time differs
    /// from what was indexed.
    ///
    /// While building (before [`CodeIndex::finish`]) the batch is held,
    /// and the `Reindex` is empty: `finish` returns it.
    pub fn plan(&mut self, changes: &[FsChange]) -> Reindex {
        let delta = self.file_set.apply(changes);
        self.reindex(delta)
    }

    /// Puts in the files a [`Reindex`] asked for, once extracted with
    /// [`crate::extract_all_chunks`], by the rules of
    /// [`crate::SymbolIndex::update`]: a file that failed has its old
    /// chunks dropped, and one a batch planned since removed is left out,
    /// so a late result can't bring it back.
    pub fn update(&mut self, extracted: ExtractedChunks) {
        let (dead, files) =
            (self.file_set).admit(extracted.files, &extracted.failed, &self.by_rel, |file| {
                &file.rel
            });
        self.drop_files(&dead);
        self.extend(files);
    }

    pub fn is_complete(&self) -> bool {
        self.complete
    }

    /// How many files are indexed, and whether the build is complete.
    pub fn progress(&self) -> (usize, bool) {
        (self.by_rel.len(), self.complete)
    }

    pub fn stats(&self) -> CodeIndexStats {
        CodeIndexStats {
            files: self.by_rel.len(),
            chunks: self.live_chunks,
            terms: self.terms.len(),
            postings: self.live_postings,
            approx_bytes: self.approx_bytes(),
            capped: self.capped,
        }
    }

    /// The best chunks for `question`, best first.
    ///
    /// The question's words ([`terms::query_words`]) are scored with BM25
    /// (k1 = 1.2, b = 0.75) against each chunk's weighted frequencies and
    /// length, summed over the words, with idf
    /// `ln(1 + (N - n + 0.5) / (n + 0.5))`. A chunk whose name's words hold
    /// every query word, or whose whole name is a query word, scores 50%
    /// more; underscores are ignored there, so `retryRequest` (giving
    /// *retryrequest*) names `retry_request`. Ties go by path, then row.
    ///
    /// `options.filter` drops chunks first; then at most `options.per_file`
    /// are kept from each file, and the best `options.limit` of those are
    /// returned.
    pub fn search(&self, question: &str, options: &SearchOptions<'_>) -> Vec<CodeHit<'_>> {
        let mut words = terms::query_words(question);
        words.truncate(MAX_QUERY_WORDS);
        if words.is_empty() || options.limit == 0 || options.per_file == 0 || self.live_chunks == 0
        {
            return Vec::new();
        }
        let cancelled = || {
            options
                .cancel
                .is_some_and(|cancel| cancel.load(atomic::Ordering::Relaxed))
        };
        let mut steps = 0usize;
        let mut step = || {
            steps += 1;
            steps.is_multiple_of(CANCEL_EVERY) && cancelled()
        };

        let chunks = self.live_chunks as f32;
        let average = (self.total_length as f32 / chunks / WEIGHT_SCALE).max(f32::MIN_POSITIVE);
        // By chunk id: its score so far, and the query words it matched as
        // bits.
        let mut scores: HashMap<u32, (f32, u64)> = HashMap::new();
        for (ix, word) in words.iter().enumerate() {
            if cancelled() {
                return Vec::new();
            }
            let Some(&term) = self.terms.get(word.as_str()) else {
                continue;
            };
            let list = &self.postings[term as usize];
            let with = list
                .iter()
                .filter(|&&(chunk, _)| self.is_live(chunk))
                .count();
            if with == 0 {
                continue;
            }
            let with = with as f32;
            let idf = (1.0 + (chunks - with + 0.5) / (with + 0.5)).ln();
            for &(chunk, frequency) in list {
                if step() {
                    return Vec::new();
                }
                if !self.is_live(chunk) {
                    continue;
                }
                let tf = f32::from(frequency) / WEIGHT_SCALE;
                let length = self.lengths[chunk as usize] as f32 / WEIGHT_SCALE;
                let score = idf * tf * (K1 + 1.0) / (tf + K1 * (1.0 - B + B * length / average));
                let entry = scores.entry(chunk).or_default();
                entry.0 += score;
                entry.1 |= 1 << ix;
            }
        }

        let keys: Vec<String> = words.iter().map(|word| word.replace('_', "")).collect();
        let mut passes: HashMap<u32, bool> = HashMap::new();
        let mut boosted: HashMap<u32, bool> = HashMap::new();
        // By file id: its best `per_file` chunks, worst on top.
        let mut by_file: HashMap<u32, BinaryHeap<Candidate<'_>>> = HashMap::new();
        for (chunk, (score, matched)) in scores {
            if step() {
                return Vec::new();
            }
            let record = self.chunks[chunk as usize];
            let file = self.file(record.file);
            if let Some(filter) = options.filter
                && !*passes
                    .entry(record.file)
                    .or_insert_with(|| filter(&file.rel))
            {
                continue;
            }
            let boost = record.name != NONE
                && *(boosted.entry(record.name))
                    .or_insert_with(|| name_matches(self.names.get(record.name), &keys));
            let candidate = Candidate {
                score: if boost { score * NAME_BOOST } else { score },
                rel: &file.rel,
                row: record.row,
                chunk,
                matched,
            };
            keep(
                by_file.entry(record.file).or_default(),
                candidate,
                options.per_file,
            );
        }
        let mut best = BinaryHeap::with_capacity(options.limit.min(1024));
        for candidate in by_file.into_values().flatten() {
            keep(&mut best, candidate, options.limit);
        }
        (best.into_sorted_vec().into_iter())
            .map(|candidate| self.hit(&candidate, &words))
            .collect()
    }

    fn is_live(&self, chunk: u32) -> bool {
        self.chunks[chunk as usize].file != NONE
    }

    fn file(&self, id: u32) -> &File {
        self.files[id as usize]
            .as_ref()
            .expect("a live chunk's file is indexed")
    }

    fn hit(&self, candidate: &Candidate<'_>, words: &[String]) -> CodeHit<'_> {
        let record = self.chunks[candidate.chunk as usize];
        let name = |id: u32| (id != NONE).then(|| self.names.get(id));
        CodeHit {
            rel: &self.file(record.file).rel,
            rows: record.row..record.end_row,
            range: record.start as usize..record.end as usize,
            name: name(record.name),
            container: name(record.container),
            kind: record.kind,
            score: candidate.score,
            matched: (words.iter().enumerate())
                .filter(|&(ix, _)| candidate.matched & (1 << ix) != 0)
                .map(|(_, word)| word.clone())
                .collect(),
        }
    }

    /// Drops the chunks of the files `delta` removed, and lists the files
    /// it added or changed that need extracting.
    fn reindex(&mut self, delta: FileSetDelta) -> Reindex {
        let files = &self.files;
        let (removed, reindex) = self.file_set.reindex(
            delta,
            &self.by_rel,
            |id| file_state(files, id),
            chunk_language,
        );
        self.drop_files(&removed);
        reindex
    }

    /// Adds one file, unless the index is past its limit. `swept` holds the
    /// lists already swept of free chunks' postings in this call.
    fn insert(&mut self, file: FileChunks, swept: &mut HashSet<u32>) {
        if self.approx_bytes() >= self.max_bytes {
            self.capped = true;
            return;
        }
        let id = match self.free_files.pop() {
            Some(id) => id,
            None => {
                self.files.push(None);
                to_u32(self.files.len() - 1)
            }
        };
        let mut path_words = Vec::new();
        for component in file.rel.components() {
            if let Component::Normal(part) = component {
                terms::words(&part.to_string_lossy(), &mut path_words);
            }
        }
        let first = to_u32(self.chunks.len());
        let mut postings = 0;
        let mut frequencies: HashMap<&str, u32> = HashMap::new();
        for chunk in &file.chunks {
            let offset = |offset: usize| u32::try_from(offset).ok();
            let (Some(start), Some(end)) = (offset(chunk.range.start), offset(chunk.range.end))
            else {
                continue;
            };
            let fields = [
                (&chunk.words.name, NAME_WEIGHT),
                (&chunk.words.doc, DOC_WEIGHT),
                (&chunk.words.container, CONTAINER_WEIGHT),
                (&path_words, PATH_WEIGHT),
                (&chunk.words.body, BODY_WEIGHT),
            ];
            let mut length = 0u32;
            for (words, weight) in fields {
                for word in words {
                    *frequencies.entry(word.as_str()).or_default() += weight;
                    length = length.saturating_add(weight);
                }
            }
            let name = (chunk.name.as_deref()).map_or(NONE, |name| self.names.intern(name));
            let container =
                (chunk.container.as_deref()).map_or(NONE, |name| self.names.intern(name));
            let chunk_id = to_u32(self.chunks.len());
            self.chunks.push(Record {
                file: id,
                start,
                end,
                row: chunk.rows.start,
                end_row: chunk.rows.end,
                name,
                container,
                kind: chunk.kind,
            });
            self.lengths.push(length);
            self.total_length += u64::from(length);
            self.live_chunks += 1;
            postings += frequencies.len();
            for (word, frequency) in frequencies.drain() {
                let frequency = u16::try_from(frequency).unwrap_or(u16::MAX);
                let term = self.term(word);
                self.push_posting(term, (chunk_id, frequency), swept);
            }
        }
        self.live_postings += postings;
        let rel: Arc<Path> = Arc::from(file.rel);
        self.rel_bytes += rel.as_os_str().len();
        self.by_rel.insert(rel.clone(), id);
        self.files[id as usize] = Some(File {
            rel,
            len: file.len,
            modified: file.modified,
            chunks: first..to_u32(self.chunks.len()),
            postings,
        });
    }

    /// The id of `word`, added if it's new.
    fn term(&mut self, word: &str) -> u32 {
        if let Some(&id) = self.terms.get(word) {
            return id;
        }
        let id = match self.free_terms.pop() {
            Some(id) => id,
            None => {
                self.postings.push(Vec::new());
                to_u32(self.postings.len() - 1)
            }
        };
        self.term_bytes += word.len();
        self.terms.insert(word.into(), id);
        id
    }

    /// Adds a posting to a word's list, sweeping the list of free chunks'
    /// postings first if it isn't in `swept` yet.
    fn push_posting(&mut self, term: u32, posting: Posting, swept: &mut HashSet<u32>) {
        let list = &mut self.postings[term as usize];
        let before = list.capacity();
        if self.free_chunks > 0 && swept.insert(term) {
            let chunks = &self.chunks;
            list.retain(|&(chunk, _)| chunks[chunk as usize].file != NONE);
        }
        list.push(posting);
        self.posting_bytes -= before * size_of::<Posting>();
        self.posting_bytes += list.capacity() * size_of::<Posting>();
    }

    /// Removes the files with these ids, and frees their chunks; their
    /// postings go lazily.
    fn drop_files(&mut self, ids: &[u32]) {
        for &id in ids {
            let file = self.files[id as usize]
                .take()
                .expect("a dropped file is indexed");
            for chunk in file.chunks.clone() {
                let record = &mut self.chunks[chunk as usize];
                for name in [record.name, record.container] {
                    if name != NONE {
                        self.names.release(name);
                    }
                }
                record.file = NONE;
                self.total_length -= u64::from(self.lengths[chunk as usize]);
                self.lengths[chunk as usize] = 0;
            }
            let count = file.chunks.len();
            self.live_chunks -= count;
            self.free_chunks += count;
            self.live_postings -= file.postings;
            self.rel_bytes -= file.rel.as_os_str().len();
            self.by_rel.remove(&file.rel);
            self.free_files.push(id);
        }
        let reclaim = self.free_chunks >= RECLAIM_MIN && self.free_chunks * 4 >= self.chunks.len();
        if self.free_chunks > 0 && (self.live_chunks == 0 || reclaim) {
            self.reclaim();
        }
    }

    /// Reuses every free chunk id: sweeps every list of free chunks'
    /// postings, renumbers the live chunks in order, and drops the words
    /// left with no postings.
    fn reclaim(&mut self) {
        let mut renumbered = vec![NONE; self.chunks.len()];
        let mut next = 0;
        for (chunk, new_id) in renumbered.iter_mut().enumerate() {
            if self.chunks[chunk].file != NONE {
                *new_id = to_u32(next);
                self.chunks[next] = self.chunks[chunk];
                self.lengths[next] = self.lengths[chunk];
                next += 1;
            }
        }
        self.chunks.truncate(next);
        self.lengths.truncate(next);
        for file in self.files.iter_mut().flatten() {
            // A file's chunks are live and consecutive, so they stay so.
            let start = (file.chunks.clone())
                .next()
                .map_or(0, |first| renumbered[first as usize]);
            file.chunks = start..start + to_u32(file.chunks.len());
        }
        self.posting_bytes = 0;
        for list in &mut self.postings {
            list.retain_mut(|(chunk, _)| {
                *chunk = renumbered[*chunk as usize];
                *chunk != NONE
            });
            if list.capacity() > 2 * list.len() {
                list.shrink_to_fit();
            }
            self.posting_bytes += list.capacity() * size_of::<Posting>();
        }
        let (postings, free_terms) = (&mut self.postings, &mut self.free_terms);
        let mut freed_bytes = 0;
        self.terms.retain(|word, &mut id| {
            let used = !postings[id as usize].is_empty();
            if !used {
                freed_bytes += word.len();
                free_terms.push(id);
            }
            used
        });
        self.term_bytes -= freed_bytes;
        self.free_chunks = 0;
    }

    /// [`CodeIndexStats::approx_bytes`], kept cheap: it's checked before
    /// each file is added.
    fn approx_bytes(&self) -> usize {
        size_of::<Self>()
            + self.files.capacity() * size_of::<Option<File>>()
            + self.free_files.capacity() * size_of::<u32>()
            + self.by_rel.capacity() * (size_of::<(Arc<Path>, u32)>() + 1)
            // Each path, with its `Arc`'s two counts.
            + self.rel_bytes
            + self.by_rel.len() * 2 * size_of::<usize>()
            + self.chunks.capacity() * size_of::<Record>()
            + self.lengths.capacity() * size_of::<u32>()
            + self.names.approx_bytes()
            + self.terms.capacity() * (size_of::<(Box<str>, u32)>() + 1)
            + self.term_bytes
            + self.free_terms.capacity() * size_of::<u32>()
            + self.postings.capacity() * size_of::<Vec<Posting>>()
            + self.posting_bytes
    }
}

/// The length and modification time file `id` had when it was read.
fn file_state(files: &[Option<File>], id: u32) -> FileState {
    let file = files[id as usize]
        .as_ref()
        .expect("an indexed file's id is used");
    (file.len, file.modified)
}

/// Whether a chunk named `name` gets the name boost for a query whose
/// words, without underscores, are `keys`: its name's words, without
/// underscores, hold every key, or one key is its whole name, lowercased
/// and without underscores.
fn name_matches(name: &str, keys: &[String]) -> bool {
    let whole = name.to_lowercase().replace('_', "");
    if keys.contains(&whole) {
        return true;
    }
    let mut words = Vec::new();
    terms::words(name, &mut words);
    let words: HashSet<String> = (words.into_iter())
        .map(|word| word.replace('_', ""))
        .collect();
    keys.iter().all(|key| words.contains(key))
}

/// Pushes `candidate` onto `best`, a heap of at most `limit` with the worst
/// on top, if it's among the best `limit`.
fn keep<'a>(best: &mut BinaryHeap<Candidate<'a>>, candidate: Candidate<'a>, limit: usize) {
    if best.len() < limit {
        best.push(candidate);
    } else if let Some(mut worst) = best.peek_mut()
        && candidate < *worst
    {
        *worst = candidate;
    }
}

/// A chunk [`CodeIndex::search`] may return, ordered best first: by score,
/// then path, then row.
#[derive(Debug)]
struct Candidate<'a> {
    score: f32,
    rel: &'a Path,
    row: u32,
    chunk: u32,
    /// The query words matched, as bits.
    matched: u64,
}

impl Ord for Candidate<'_> {
    fn cmp(&self, other: &Self) -> Ordering {
        (other.score.total_cmp(&self.score))
            .then_with(|| self.rel.cmp(other.rel))
            .then(self.row.cmp(&other.row))
            .then(self.chunk.cmp(&other.chunk))
    }
}

impl PartialOrd for Candidate<'_> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Candidate<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Candidate<'_> {}

fn to_u32(n: usize) -> u32 {
    u32::try_from(n).expect("fewer than u32::MAX items")
}
