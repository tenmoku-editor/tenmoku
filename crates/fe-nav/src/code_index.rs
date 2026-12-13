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
    postings::{DROPPED, PostingList},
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

/// The chunks the other query words found are kept by id, for a common
/// word's list to skip to, while they're at most its length over this.
const SKIP_RATIO: usize = 64;

/// Free chunk ids are reclaimed once there are at least this many, and
/// they're at least a quarter of all ids.
const RECLAIM_MIN: usize = 4096;

/// A query word in more than half the live chunks, and in at least this
/// many, is common: it adds to the chunks the other words find, and finds
/// none of its own.
const COMMON_MIN_CHUNKS: usize = 4096;

/// Every chunk of the files added to it, by its search words, for
/// [`CodeIndex::search`].
///
/// No text is kept: a chunk is a fixed record of its place, its name and
/// its container (each distinct name stored once), and each distinct word
/// of the chunk is one posting `(chunk, weighted frequency)` in the word's
/// list, delta-encoded as varints. The weighted frequency folds the
/// word's count in each field into one, BM25F-style: name ×3, doc comment
/// ×2, container and the file's path ×1.5, body ×1.
///
/// Built and kept current as [`crate::SymbolIndex`] is, through the same
/// file set: [`CodeIndex::extend`] is [`crate::build_chunks`]'s sink, and
/// watcher batches go through [`CodeIndex::plan`], then
/// [`crate::extract_all_chunks`] from [`CodeIndex::canonical_root`]
/// without the lock, then [`CodeIndex::update`]. The ordering rules of
/// [`crate::SymbolIndex`]'s docs apply. [`CodeIndex::finish`] trims the
/// collections the build grew; watcher updates grow them again as needed.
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
    /// By name id: its [`name_shape`], so the name boost's pre-check rules
    /// most names out without reading them.
    name_shapes: Vec<u64>,
    /// Each word's id, which indexes `postings`.
    terms: HashMap<Box<str>, u32>,
    free_terms: Vec<u32>,
    /// By term id: the chunks with the word, and its weighted frequency in
    /// each. May hold postings of free chunks; see [`CodeIndex`].
    postings: Vec<PostingList>,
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
            name_shapes: Vec::new(),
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
    ///
    /// Trims the collections the build grew to what they hold, unless the
    /// index is capped: it stays at its limit then, so watcher updates
    /// don't add files past where the build stopped.
    pub fn finish(&mut self) -> Reindex {
        self.complete = true;
        let delta = self.file_set.finish();
        let reindex = self.reindex(delta);
        if !self.capped {
            self.shrink_to_fit();
        }
        reindex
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
    /// A word in more than half the live chunks, and in at least 4,096, is
    /// common, such as *fn* in a big Rust project: it adds its score to the
    /// chunks the question's other words find, but finds none of its own.
    /// When the other words find nothing, or there are none, it finds
    /// chunks as any word does.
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
        // With no free chunk, every posting is live.
        let all_live = self.free_chunks == 0;
        // By query word: its list, and how many live chunks have it.
        let mut lists: Vec<(&PostingList, usize)> = Vec::with_capacity(words.len());
        for word in &words {
            if cancelled() {
                return Vec::new();
            }
            let list = (self.terms.get(word.as_str()))
                .map_or(&EMPTY, |&term| &self.postings[term as usize]);
            let with = if all_live {
                list.len()
            } else {
                (list.iter())
                    .filter(|&(chunk, _)| self.is_live(chunk))
                    .count()
            };
            lists.push((list, with));
        }
        let common = (lists.iter().enumerate())
            .filter(|&(_, &(_, with))| with * 2 > self.live_chunks && with >= COMMON_MIN_CHUNKS)
            .fold(0u64, |bits, (ix, _)| bits | 1 << ix);

        // By chunk id: its score so far, and the query words it matched as
        // bits; a chunk with none wasn't found.
        let mut scores = vec![0f32; self.chunks.len()];
        let mut matched = vec![0u64; self.chunks.len()];
        // The other words find chunks first, so the common ones only add to
        // those. While the chunks found are few against the common words'
        // lists, their ids are kept too, so those lists skip to them.
        let mut found = false;
        let few = (lists.iter().enumerate())
            .filter(|&(ix, _)| common & 1 << ix != 0)
            .map(|(_, &(_, with))| with / SKIP_RATIO)
            .min()
            .unwrap_or(0);
        let mut found_ids = (common != 0).then(Vec::new);
        if common != 0 {
            for (ix, &(list, _)) in lists.iter().enumerate() {
                if common & 1 << ix != 0 {
                    continue;
                }
                if cancelled() {
                    return Vec::new();
                }
                for (chunk, _) in list.iter() {
                    if step() {
                        return Vec::new();
                    }
                    if all_live || self.is_live(chunk) {
                        let bits = &mut matched[chunk as usize];
                        if *bits == 0 {
                            if found_ids.as_ref().is_some_and(|ids| ids.len() >= few) {
                                found_ids = None;
                            } else if let Some(ids) = &mut found_ids {
                                ids.push(chunk);
                            }
                        }
                        *bits |= 1 << ix;
                        found = true;
                    }
                }
            }
        }
        if let Some(ids) = &mut found_ids {
            ids.sort_unstable();
        }
        // Scored in the query's order, so each chunk's sum is added up as
        // it always was.
        for (ix, &(list, with)) in lists.iter().enumerate() {
            if cancelled() {
                return Vec::new();
            }
            if with == 0 {
                continue;
            }
            let adds_only = found && common & 1 << ix != 0;
            let with = with as f32;
            let idf = (1.0 + (chunks - with + 0.5) / (with + 0.5)).ln();
            let bm25 = |frequency: u16, length: u32| {
                let tf = f32::from(frequency) / WEIGHT_SCALE;
                let length = length as f32 / WEIGHT_SCALE;
                idf * tf * (K1 + 1.0) / (tf + K1 * (1.0 - B + B * length / average))
            };
            if adds_only && let Some(ids) = &found_ids {
                // Each found chunk, live, looked up in the list in order.
                let mut postings = list.iter();
                let mut posting = None;
                for &chunk in ids {
                    if step() {
                        return Vec::new();
                    }
                    if posting.is_none_or(|(at, _)| at < chunk) {
                        posting = postings.seek(chunk);
                    }
                    let Some((at, frequency)) = posting else {
                        break;
                    };
                    if at == chunk {
                        let at = at as usize;
                        scores[at] += bm25(frequency, self.lengths[at]);
                        matched[at] |= 1 << ix;
                    }
                }
                continue;
            }
            for (chunk, frequency) in list.iter() {
                if step() {
                    return Vec::new();
                }
                let at = chunk as usize;
                if !(all_live || self.is_live(chunk)) || (adds_only && matched[at] == 0) {
                    continue;
                }
                scores[at] += bm25(frequency, self.lengths[at]);
                matched[at] |= 1 << ix;
            }
        }

        let keys = BoostKeys::new(&words);
        // By name id: whether it gets the boost, once decided.
        let mut boosted: Vec<Boost> = Vec::new();
        let mut scratch = String::with_capacity(64);
        let mut best = BinaryHeap::with_capacity(options.limit.min(1024));
        // The current file's best `per_file` chunks, worst on top.
        let mut in_file = BinaryHeap::with_capacity(options.per_file.min(1024));
        // A file's chunks are consecutive, so in chunk order each file's
        // found chunks come together.
        let mut file_id = NONE;
        let mut rel: &Path = Path::new("");
        let mut passes = false;
        for (chunk, &bits) in matched.iter().enumerate() {
            if bits == 0 {
                continue;
            }
            if step() {
                return Vec::new();
            }
            let record = self.chunks[chunk];
            if record.file != file_id {
                for candidate in in_file.drain() {
                    keep(&mut best, candidate, options.limit);
                }
                file_id = record.file;
                rel = &self.file(file_id).rel;
                passes = options.filter.is_none_or(|filter| filter(rel));
            }
            if !passes {
                continue;
            }
            let mut candidate = Candidate {
                score: scores[chunk],
                rel,
                row: record.row,
                chunk: to_u32(chunk),
                matched: bits,
            };
            if record.name != NONE {
                let score = candidate.score;
                candidate.score = score * NAME_BOOST;
                // The boost is only decided where it could matter.
                let could_matter = could_enter(&in_file, &candidate, options.per_file)
                    && could_enter(&best, &candidate, options.limit);
                let boost = could_matter && {
                    let at = record.name as usize;
                    if at >= boosted.len() {
                        boosted.resize(at + 1, Boost::Undecided);
                    }
                    if boosted[at] == Boost::Undecided {
                        // The shape first: reading the name would cost a
                        // cache miss for each of many.
                        let matches = could_match(self.name_shapes[at], &keys)
                            && name_matches(self.names.get(record.name), &keys, &mut scratch);
                        boosted[at] = if matches { Boost::Yes } else { Boost::No };
                    }
                    boosted[at] == Boost::Yes
                };
                if !boost {
                    candidate.score = score;
                }
            }
            keep(&mut in_file, candidate, options.per_file);
        }
        for candidate in in_file {
            keep(&mut best, candidate, options.limit);
        }
        (best.into_sorted_vec().into_iter())
            .map(|candidate| self.hit(&candidate, &words))
            .collect()
    }

    /// [`CodeIndex::search`]'s name boost for `question`, as a check of a
    /// chunk's name, for tests.
    #[doc(hidden)]
    pub fn name_boost(question: &str) -> impl FnMut(&str) -> bool {
        let mut words = terms::query_words(question);
        words.truncate(MAX_QUERY_WORDS);
        let keys = BoostKeys::new(&words);
        let mut scratch = String::with_capacity(64);
        move |name| !keys.keys.is_empty() && name_matches(name, &keys, &mut scratch)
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
            let name = (chunk.name.as_deref()).map_or(NONE, |name| self.intern(name));
            let container = (chunk.container.as_deref()).map_or(NONE, |name| self.intern(name));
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
                self.push_posting(term, chunk_id, frequency, swept);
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

    /// The id of a chunk's name or container, interned, with its shape.
    fn intern(&mut self, name: &str) -> u32 {
        let id = self.names.intern(name);
        let at = id as usize;
        if at >= self.name_shapes.len() {
            self.name_shapes.resize(at + 1, 0);
        }
        self.name_shapes[at] = name_shape(name);
        id
    }

    /// The id of `word`, added if it's new.
    fn term(&mut self, word: &str) -> u32 {
        if let Some(&id) = self.terms.get(word) {
            return id;
        }
        let id = match self.free_terms.pop() {
            Some(id) => id,
            None => {
                self.postings.push(PostingList::new());
                to_u32(self.postings.len() - 1)
            }
        };
        self.term_bytes += word.len();
        self.terms.insert(word.into(), id);
        id
    }

    /// Adds a posting to a word's list, sweeping the list of free chunks'
    /// postings first if it isn't in `swept` yet.
    fn push_posting(&mut self, term: u32, chunk: u32, frequency: u16, swept: &mut HashSet<u32>) {
        let list = &mut self.postings[term as usize];
        let before = list.heap_bytes();
        if self.free_chunks > 0 && swept.insert(term) {
            let chunks = &self.chunks;
            list.retain(|chunk| chunks[chunk as usize].file != NONE);
        }
        list.push(chunk, frequency);
        self.posting_bytes -= before;
        self.posting_bytes += list.heap_bytes();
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
        let mut renumbered = vec![DROPPED; self.chunks.len()];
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
            let before = list.heap_bytes();
            list.renumber(&renumbered);
            // Renumbering only shortens a list's bytes.
            if before > 2 * list.encoded_bytes() {
                list.shrink_to_fit();
            }
            self.posting_bytes += list.heap_bytes();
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
            + self.name_shapes.capacity() * size_of::<u64>()
            + self.terms.capacity() * (size_of::<(Box<str>, u32)>() + 1)
            + self.term_bytes
            + self.free_terms.capacity() * size_of::<u32>()
            + self.postings.capacity() * size_of::<PostingList>()
            + self.posting_bytes
    }

    /// Trims every collection to what it holds, once the build is done.
    fn shrink_to_fit(&mut self) {
        self.files.shrink_to_fit();
        self.free_files.shrink_to_fit();
        self.by_rel.shrink_to_fit();
        self.chunks.shrink_to_fit();
        self.lengths.shrink_to_fit();
        self.names.shrink_to_fit();
        self.name_shapes.shrink_to_fit();
        self.terms.shrink_to_fit();
        self.free_terms.shrink_to_fit();
        self.postings.shrink_to_fit();
        self.posting_bytes = 0;
        for list in &mut self.postings {
            list.shrink_to_fit();
            self.posting_bytes += list.heap_bytes();
        }
    }
}

/// The list of a word no chunk has.
static EMPTY: PostingList = PostingList::new();

/// The length and modification time file `id` had when it was read.
fn file_state(files: &[Option<File>], id: u32) -> FileState {
    let file = files[id as usize]
        .as_ref()
        .expect("an indexed file's id is used");
    (file.len, file.modified)
}

/// Whether a name gets the boost, as [`CodeIndex::search`] decides it once
/// per name.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Boost {
    Undecided,
    Yes,
    No,
}

/// A query's words without underscores, the keys of [`name_matches`].
struct BoostKeys {
    keys: Vec<String>,
    /// By key: the classes of the ASCII bytes a name must have, lowercased
    /// and as [`name_shape`] gives them, for the key to be one of its
    /// words: the key's own, but for a final *y*, which [`terms::fold`]
    /// may have added.
    needs: Vec<u64>,
    /// Whether a key has a Greek small sigma, either form: only then does
    /// lowercasing a capital one need [`str::to_lowercase`]'s word-final
    /// rule.
    sigma: bool,
}

impl BoostKeys {
    fn new(words: &[String]) -> Self {
        let keys: Vec<String> = words.iter().map(|word| word.replace('_', "")).collect();
        let needs = (keys.iter())
            .map(|key| {
                let stem = key.strip_suffix('y').unwrap_or(key);
                (stem.bytes())
                    .filter(u8::is_ascii)
                    .fold(0, |bits, b| bits | byte_class(b))
            })
            .collect();
        let sigma = keys.iter().any(|key| key.contains(['σ', 'ς']));
        Self { keys, needs, sigma }
    }
}

/// Whether a chunk named `name` gets the name boost for a query whose
/// words, without underscores, are `keys`: its name's words, without
/// underscores, hold every key, or one key is its whole name, lowercased
/// and without underscores.
///
/// An ASCII name is ruled out first from its shape ([`could_match`]).
/// Otherwise it walks the name's words in place, lowercasing each into
/// `scratch` ([`lowercase_into`]), so it allocates nothing once `scratch`
/// has grown to the name.
fn name_matches(name: &str, keys: &BoostKeys, scratch: &mut String) -> bool {
    if !could_match(name_shape(name), keys) {
        return false;
    }
    let (sigma, keys) = (keys.sigma, &keys.keys);
    lowercase_into(name, sigma, scratch);
    if keys.iter().any(|key| is_key(scratch, key)) {
        return true;
    }
    let all = u64::MAX >> (64 - keys.len());
    let mut held = 0u64;
    terms::pieces(name, |piece| {
        if held == all {
            return;
        }
        match piece {
            terms::Piece::Whole(token) => lowercase_into(token, sigma, scratch),
            terms::Piece::Part(part) => {
                lowercase_into(part, sigma, scratch);
                let (stem, tail) = terms::fold_split(scratch);
                let stem = stem.len();
                scratch.truncate(stem);
                scratch.push_str(tail);
            }
        }
        if terms::kept(scratch) {
            for (ix, key) in keys.iter().enumerate() {
                if is_key(scratch, key) {
                    held |= 1 << ix;
                }
            }
        }
    });
    held == all
}

/// A name with a byte that isn't ASCII has this shape: nothing is ruled out.
const SHAPE_UNKNOWN: u64 = 1 << 63;
/// A shape's length, from this bit.
const SHAPE_LEN_SHIFT: u32 = 48;
/// The longest length a shape holds; one this long may be longer.
const SHAPE_LONG: u64 = 0xff;

/// A name's shape, for the name boost's pre-check: the classes of its bytes
/// but underscores, lowercased ([`byte_class`]), and how many there are,
/// up to [`SHAPE_LONG`]; [`SHAPE_UNKNOWN`] for a name that isn't ASCII.
fn name_shape(name: &str) -> u64 {
    if !name.is_ascii() {
        return SHAPE_UNKNOWN;
    }
    let (mut classes, mut len) = (0u64, 0u64);
    for b in name.bytes().filter(|&b| b != b'_') {
        classes |= byte_class(b.to_ascii_lowercase());
        len += 1;
    }
    classes | len.min(SHAPE_LONG) << SHAPE_LEN_SHIFT
}

/// An ASCII byte's class, as a bit below [`SHAPE_LEN_SHIFT`]: one each for
/// the lowercase letters and the digits, and 12 shared by the rest.
fn byte_class(b: u8) -> u64 {
    1 << match b {
        b'a'..=b'z' => b - b'a',
        b'0'..=b'9' => 26 + (b - b'0'),
        _ => 36 + b % 12,
    }
}

/// Whether a name of this [`name_shape`] could get the boost, as far as
/// its shape tells: a key can only be one of its words if the name has
/// the key's byte classes (a word is a part of it, lowercased, perhaps
/// folded to a prefix and a *y*), and only its whole name if it's as long.
fn could_match(shape: u64, keys: &BoostKeys) -> bool {
    if shape & SHAPE_UNKNOWN != 0 {
        return true;
    }
    let len = shape >> SHAPE_LEN_SHIFT & SHAPE_LONG;
    len == SHAPE_LONG
        || keys.keys.iter().any(|key| key.len() as u64 == len)
        || keys.needs.iter().all(|&needs| needs & !shape == 0)
}

/// Puts `text` lowercased in `out`, char by char, allocating nothing once
/// `out` has grown to it.
///
/// That's [`str::to_lowercase`]'s text but for a capital sigma, which it
/// lowers to *ς* at the end of a word and *σ* elsewhere, by Unicode
/// properties std doesn't expose; here it's always *σ*. The two forms are
/// the same length, and [`terms::kept`] and [`terms::fold_split`] only
/// look at ASCII endings and lengths, so the difference only shows where a
/// key holds a small sigma. For those (`sigma`), a text with a capital one
/// is lowercased by [`str::to_lowercase`] itself, the one case that
/// allocates.
fn lowercase_into(text: &str, sigma: bool, out: &mut String) {
    out.clear();
    if text.is_ascii() {
        out.extend(text.chars().map(|c| c.to_ascii_lowercase()));
    } else if sigma && text.contains('Σ') {
        out.push_str(&text.to_lowercase());
    } else {
        out.extend(text.chars().flat_map(char::to_lowercase));
    }
}

/// Whether `word`, without underscores, is `key`.
fn is_key(word: &str, key: &str) -> bool {
    word.bytes().filter(|&b| b != b'_').eq(key.bytes())
}

/// Whether `candidate` would get into `best`, a heap of at most `limit`
/// with the worst on top, as [`keep`] keeps it.
fn could_enter(best: &BinaryHeap<Candidate<'_>>, candidate: &Candidate<'_>, limit: usize) -> bool {
    best.len() < limit || best.peek().is_some_and(|worst| candidate < worst)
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
