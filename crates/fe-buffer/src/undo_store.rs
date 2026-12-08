//! Persistent undo: a file's undo history kept on disk between opens, as
//! nvim's `undofile` keeps it.
//!
//! [`Buffer::export_undo`](crate::Buffer::export_undo) takes the history as
//! an [`UndoRecord`], a plain value: the hash ([`text_hash`]) and length of
//! the text the history ends at, and its entries, oldest first, each with
//! its batches of edits and whether it's undone.
//! [`Buffer::import_undo`](crate::Buffer::import_undo) gives it back to a
//! buffer holding that same text, and to no other.
//!
//! An [`UndoStore`] keeps one record per file, in one or two files:
//!
//! ```text
//! <dir>/<key>.undo
//! <dir>/<key>.undotree
//! ```
//!
//! `<key>.undo` is the record's entries, the current branch, in the format
//! 0.4.0-preview.1 reads and writes (version 1), unchanged. `<key>.undotree`
//! is there only for a record with a [tree](UndoRecord::tree): the user's
//! undo tree whole, each node with its parent, its change and whether it's
//! applied, standing apart from the entries, with the checksum of the
//! `.undo` it was written with. It's written first, then the `.undo`, and read only while that
//! checksum is the `.undo`'s, so a build that knows only `.undo` (which
//! leaves `.undotree` alone) can rewrite the `.undo`, and the tree no longer
//! counts: the record reads as the one branch the `.undo` holds. See
//! `docs/decisions/fx5rh6k8bj-undo-tree-store.md`.
//!
//! `<key>` is the FNV-1a 64 of the file's absolute path's bytes as 16 hex
//! digits, as [`LocalHistory`](crate::LocalHistory) keys its files. That's
//! a local file's location's text form; a file on a remote host is keyed by
//! its location's `ssh://` URI instead ([`key_of_location`]), so it never
//! takes the record of the local file at the same path. The record holds
//! the path (or URI) too, so a file whose key another file's record holds reads
//! as having none, and its write replaces that record. A record appears by
//! renaming a finished temporary file over it, so it's always whole; writers
//! in other windows and processes each use their own temporary file, and the
//! last rename wins.
//!
//! `<dir>/.lock` is held exclusively, across processes, by each rename into
//! the store and by everything that removes from it ([`UndoStore::remove`],
//! a corrupt record's cleanup, [`UndoStore::prune`]), which decide what to
//! remove under it: none of them can remove a record renamed in after they
//! looked.
//!
//! Each file starts with a magic and a format version: a file of a version
//! this build doesn't know is ignored and left alone, for the build that
//! wrote it. One that doesn't read (truncated, or its checksum doesn't
//! match) is ignored and removed. A `.undotree` without its `.undo` is
//! ignored, and pruned.
//!
//! Records hold whatever the files held, so the directory is mode 0700 and
//! the files 0600. [`UndoStore::prune`] drops records not written for 30
//! days, then the oldest beyond 500.

use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::{self, Read as _, Write},
    ops::Range,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime},
};

use fe_host::ProjectLocation;
use fe_text::{LineEnding, Text};

/// The most entries a record keeps; older ones drop first.
pub const MAX_ENTRIES: usize = 1000;
/// The most bytes of edits a record keeps: their old and new texts, each
/// edit's offsets and lengths counted as [`EDIT_OVERHEAD`] more. Older
/// entries drop first.
pub const MAX_BYTES: usize = 4 << 20;
/// What an edit is charged towards [`MAX_BYTES`] besides its texts: what its
/// offsets and lengths take in the file.
pub const EDIT_OVERHEAD: usize = 24;
/// Records not written for this long go on a [`UndoStore::prune`].
pub const MAX_AGE: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// The most records a [`UndoStore::prune`] keeps, the newest.
pub const MAX_FILES: usize = 500;

const MAGIC: &[u8; 8] = b"feundo\0\n";
const VERSION: u32 = 1;
const EXTENSION: &str = "undo";
const TREE_MAGIC: &[u8; 8] = b"feundot\n";
const TREE_VERSION: u32 = 1;
const TREE_EXTENSION: &str = "undotree";
const LOCK_NAME: &str = ".lock";
const KEY_LEN: usize = 16;
/// A file longer than this isn't a record [`Buffer::export_undo`](crate::Buffer::export_undo)
/// could have written, `.undo` or `.undotree`.
const MAX_FILE_LEN: u64 = 4 * MAX_BYTES as u64 + (1 << 20);
/// A temporary file left this long is a crash's.
const TEMP_AGE: Duration = Duration::from_secs(60 * 60);

/// A file's undo history, as [`Buffer::export_undo`](crate::Buffer::export_undo)
/// takes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UndoRecord {
    /// The [`text_hash`] of the text the history ends at.
    pub text_hash: u64,
    /// That text's length in bytes.
    pub text_len: u64,
    /// Oldest first. The undone ones come last, in the order redo
    /// reapplies them.
    pub entries: Vec<UndoEntry>,
    /// The user's undo tree ([`crate::undo_tree`]) the entries are the
    /// current branch of, whole, when it holds what the entries can't: an
    /// abandoned branch, a line-ending step or a node made out of order
    /// ([`UndoNode::with`](crate::UndoNode::with)). `None` for a history
    /// of one branch, as a v1 `.undo` holds it, which
    /// [`Buffer::import_undo`](crate::Buffer::import_undo) numbers from 1.
    pub tree: Option<UndoTreeRecord>,
}

/// The user's undo tree, as [`Buffer::undo_tree`](crate::Buffer::undo_tree)
/// has it, standing apart from the record's entries.
///
/// Its root, state 0, is the text the nodes were made on. Each node's
/// state is its parent's with its `with` nodes and itself applied, as in
/// [`UndoNode`](crate::UndoNode); it was made with exactly its state but
/// itself applied, and its `batches` and `line_ending` are what it did
/// there. The text now is the root's with the applied nodes applied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UndoTreeRecord {
    /// The last change number given out, kept or not.
    pub last: u64,
    /// The root's line ending.
    pub line_ending: LineEnding,
    /// Batches that, reapplied in turn, take the text now to the root's.
    /// Empty when undoing the applied nodes, newest made first, each by
    /// its own batches, gets there, as it does but for a node made out of
    /// order.
    pub unwind: Vec<UndoBatch>,
    /// The nodes kept, in the history's order: undo takes back the last
    /// applied one first.
    pub nodes: Vec<UndoTreeNode>,
}

/// A node of an [`UndoTreeRecord`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UndoTreeNode {
    /// Its change number ([`UndoNode::seq`](crate::UndoNode::seq)).
    pub seq: u64,
    /// The state it was made from: 0 for the root, or another node's `seq`.
    pub parent: u64,
    /// Nodes applied, off the path to `parent`, when it was made
    /// ([`UndoNode::with`](crate::UndoNode::with)), by `seq`.
    pub with: Vec<u64>,
    /// When it was made, in milliseconds since the Unix epoch.
    pub at_unix_ms: u64,
    /// 0 while it's applied; once undone, its place among the undone nodes
    /// in the order they were undone, from 1. Redo takes the latest undone
    /// of those on the current branch.
    pub undone: u64,
    /// While undone, whether redo from its parent's state takes it.
    pub chosen: bool,
    /// Its batches, applied in turn, each edit's `range` in the text as it
    /// was before its batch. Empty for a line-ending step.
    pub batches: Vec<UndoBatch>,
    /// The line ending before and after it, if it changed it: a step of
    /// [`Buffer::change_line_ending`](crate::Buffer::change_line_ending),
    /// or a restore from a backup in another line ending
    /// ([`Buffer::from_backup`](crate::Buffer::from_backup)).
    pub line_ending: Option<(LineEnding, LineEnding)>,
}

impl UndoTreeNode {
    /// What it's charged towards [`MAX_BYTES`].
    pub fn bytes(&self) -> usize {
        batches_bytes(&self.batches)
    }
}

impl UndoTreeRecord {
    /// What it's charged towards [`MAX_BYTES`]: its nodes' and `unwind`'s
    /// edits.
    pub fn bytes(&self) -> usize {
        batches_bytes(&self.unwind) + self.nodes.iter().map(UndoTreeNode::bytes).sum::<usize>()
    }

    /// Whether it's a tree [`Buffer::import_undo`](crate::Buffer::import_undo)
    /// can rebuild: nodes numbered apart, none 0 or after `last`, each made
    /// after its parent and `with` nodes (lower numbers, kept, or the root),
    /// with something to do (edits, a change of line ending, or both); the undone ones numbered 1 up in the order
    /// undone, only those chosen. (An applied node's parent can be undone:
    /// see [`UndoNode::with`](crate::UndoNode::with).)
    /// Whether its changes apply is for the import to find.
    pub fn fits(&self) -> bool {
        let known: HashMap<u64, &UndoTreeNode> =
            self.nodes.iter().map(|node| (node.seq, node)).collect();
        let made_after = |node: &UndoTreeNode, seq: u64| seq < node.seq && known.contains_key(&seq);
        let mut undone: Vec<u64> = (self.nodes.iter())
            .map(|node| node.undone)
            .filter(|&undone| undone > 0)
            .collect();
        undone.sort_unstable();
        known.len() == self.nodes.len()
            && (undone.iter().enumerate()).all(|(n, &undone)| undone == n as u64 + 1)
            && self.nodes.iter().all(|node| {
                node.seq > 0
                    && node.seq <= self.last
                    && (node.parent == 0 || made_after(node, node.parent))
                    && node.with.iter().all(|&seq| made_after(node, seq))
                    && node.with.windows(2).all(|pair| pair[0] < pair[1])
                    && !node.with.contains(&node.parent)
                    && (!node.chosen || node.undone > 0)
                    && (!node.batches.is_empty() || node.line_ending.is_some())
                    && node.batches.iter().all(|batch| !batch.edits.is_empty())
                    && node
                        .line_ending
                        .is_none_or(|(before, after)| before != after)
            })
    }
}

/// One undo step: what `u` takes back, and `<C-r>` reapplies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UndoEntry {
    /// When it was made, in milliseconds since the Unix epoch.
    pub at_unix_ms: u64,
    /// Whether it's undone, so redo would reapply it.
    pub undone: bool,
    /// Its batches, in the order they were applied.
    pub batches: Vec<UndoBatch>,
}

/// Edits applied together, each `range` in the text as it was before the
/// batch: sorted, not overlapping.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UndoBatch {
    pub edits: Vec<UndoEdit>,
}

/// One replacement: `old_text`, at `range` before the batch, becomes
/// `new_text`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UndoEdit {
    pub range: Range<usize>,
    pub old_text: String,
    pub new_text: String,
}

impl UndoEdit {
    /// What it's charged towards [`MAX_BYTES`].
    pub fn bytes(&self) -> usize {
        self.old_text.len() + self.new_text.len() + EDIT_OVERHEAD
    }
}

impl UndoEntry {
    /// What it's charged towards [`MAX_BYTES`].
    pub fn bytes(&self) -> usize {
        batches_bytes(&self.batches)
    }
}

fn batches_bytes(batches: &[UndoBatch]) -> usize {
    (batches.iter())
        .flat_map(|batch| &batch.edits)
        .map(UndoEdit::bytes)
        .sum()
}

/// Why [`Buffer::import_undo`](crate::Buffer::import_undo) left a buffer as
/// it was.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UndoImportError {
    /// The buffer's text isn't the one the history ends at: the file changed
    /// since the record was written.
    Stale,
    /// The buffer already has undo history of its own.
    Edited,
    /// The record's edits don't apply to its own text.
    Invalid,
}

impl std::fmt::Display for UndoImportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&match self {
            Self::Stale => kiln_l10n::tr!("buffer-undo-import-stale"),
            Self::Edited => kiln_l10n::tr!("buffer-undo-import-edited"),
            Self::Invalid => kiln_l10n::tr!("buffer-undo-import-invalid"),
        })
    }
}

impl std::error::Error for UndoImportError {}

/// A 64-bit hash of `text`'s bytes, written here so it stays the same across
/// Rust versions and builds: FNV-1a's multiply over eight bytes at a time,
/// with a shift folding the high bits back down.
pub fn text_hash(text: &Text) -> u64 {
    hash_chunks(text.chunks().map(str::as_bytes))
}

fn hash_chunks<'a>(chunks: impl IntoIterator<Item = &'a [u8]>) -> u64 {
    fn step(hash: u64, value: u64) -> u64 {
        let hash = (hash ^ value).wrapping_mul(0x0000_0100_0000_01b3);
        hash ^ (hash >> 29)
    }
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    let mut word = [0u8; 8];
    let mut filled = 0;
    for mut bytes in chunks {
        if filled > 0 {
            let take = (8 - filled).min(bytes.len());
            word[filled..filled + take].copy_from_slice(&bytes[..take]);
            filled += take;
            bytes = &bytes[take..];
            if filled < 8 {
                continue;
            }
            hash = step(hash, u64::from_le_bytes(word));
        }
        let (words, rest) = bytes.as_chunks::<8>();
        for chunk in words {
            hash = step(hash, u64::from_le_bytes(*chunk));
        }
        word[..rest.len()].copy_from_slice(rest);
        filled = rest.len();
    }
    for &byte in &word[..filled] {
        hash = step(hash, u64::from(byte));
    }
    hash
}

/// A directory of undo records, one per file; see the [module docs](self).
#[derive(Clone, Debug)]
pub struct UndoStore {
    dir: PathBuf,
}

impl UndoStore {
    /// A store in `dir`, created mode 0700 on the first write.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Where `path`'s record is kept.
    pub fn file_of(&self, path: &Path) -> io::Result<PathBuf> {
        self.file_of_location(&local(path))
    }

    /// Where the record of the file at `location` is kept: a local file's
    /// as [`file_of`](Self::file_of) has it.
    pub fn file_of_location(&self, location: &ProjectLocation) -> io::Result<PathBuf> {
        Ok(self.record_file(&key_of(&owner_bytes(location)?)))
    }

    /// Where `path`'s record keeps its tree, beside its
    /// [`file_of`](Self::file_of).
    pub fn tree_file_of(&self, path: &Path) -> io::Result<PathBuf> {
        Ok(self.tree_file(&key_of(&owner_bytes(&local(path))?)))
    }

    /// `path`'s record, or `None` if it has none: none was written, it's of
    /// another file whose key is the same, or of a format version this build
    /// doesn't know. A record that doesn't read is removed, and is none:
    /// under the store's lock, and only if it's still the bytes that didn't
    /// read, so a record written meanwhile stays.
    ///
    /// Its [tree](UndoRecord::tree) is the `.undotree`'s, if that reads, is
    /// the same file's, and was written with the `.undo` as it is now;
    /// otherwise it's `None`, the `.undo`'s one branch. A `.undotree` of a
    /// format version this build doesn't know is left alone; one that
    /// doesn't read is removed as a `.undo` would be.
    pub fn read(&self, path: &Path) -> io::Result<Option<UndoRecord>> {
        self.read_location(&local(path))
    }

    /// The record of the file at `location`, as [`read`](Self::read) has
    /// it.
    pub fn read_location(&self, location: &ProjectLocation) -> io::Result<Option<UndoRecord>> {
        let owner = owner_bytes(location)?;
        let key = key_of(&owner);
        let file = self.record_file(&key);
        let Some(bytes) = read_record_file(&file)? else {
            return Ok(None);
        };
        let mut record = match decode(&bytes) {
            Decoded::Record(record_path, record) if record_path == owner => record,
            Decoded::Record(..) | Decoded::UnknownVersion => return Ok(None),
            Decoded::Corrupt => {
                self.remove_unchanged(&file, &bytes)?;
                return Ok(None);
            }
        };
        // The tree is the record's only while it's linked to this `.undo`;
        // whatever is wrong with it, the `.undo` still reads.
        record.tree = self
            .read_tree(&key, &owner, checksum_of(&bytes))
            .unwrap_or(None);
        Ok(Some(record))
    }

    /// The tree of the `.undo` whose checksum is `link`, from `<key>.undotree`.
    fn read_tree(&self, key: &str, owner: &[u8], link: u64) -> io::Result<Option<UndoTreeRecord>> {
        let file = self.tree_file(key);
        let Some(bytes) = read_record_file(&file)? else {
            return Ok(None);
        };
        match decode_tree(&bytes) {
            DecodedTree::Tree(file) if file.owner == owner && file.link == link => {
                Ok(file.tree.fits().then_some(file.tree))
            }
            DecodedTree::Tree(_) | DecodedTree::UnknownVersion => Ok(None),
            DecodedTree::Corrupt => {
                self.remove_unchanged(&file, &bytes)?;
                Ok(None)
            }
        }
    }

    /// Removes `file` if it still holds `bytes`, which didn't read: under
    /// the store's lock, so a file renamed in meanwhile stays.
    fn remove_unchanged(&self, file: &Path, bytes: &[u8]) -> io::Result<()> {
        let _lock = self.lock()?;
        if read_record_file(file)?.is_some_and(|now| now == bytes) {
            remove_if_present(file)?;
        }
        Ok(())
    }

    /// Writes `record` as `path`'s, replacing any record its key had. The
    /// temporary files are written unlocked; the renames take the store's
    /// lock, so no removal decided under it can take the new record.
    ///
    /// The `.undo` is the record's entries, as ever. With a
    /// [tree](UndoRecord::tree), the `.undotree` is renamed in first, linked to that `.undo`, then
    /// the `.undo`: a crash between leaves a tree whose link doesn't match,
    /// which [`read`](Self::read) ignores. Without one, a `.undotree` of
    /// the file's is removed instead.
    pub fn write(&self, path: &Path, record: &UndoRecord) -> io::Result<()> {
        self.write_location(&local(path), record)
    }

    /// Writes `record` as the file at `location`'s, as
    /// [`write`](Self::write) does.
    pub fn write_location(
        &self,
        location: &ProjectLocation,
        record: &UndoRecord,
    ) -> io::Result<()> {
        let owner = owner_bytes(location)?;
        let key = key_of(&owner);
        create_private_dir(&self.dir)?;
        let bytes = encode(&owner, record);
        let tree = (record.tree.as_ref())
            .filter(|tree| tree.fits())
            .map(|tree| encode_tree(&owner, checksum_of(&bytes), tree))
            // One a read would refuse isn't written: the `.undo` alone is.
            .filter(|tree| tree.len() as u64 <= MAX_FILE_LEN);
        let (file, tree_file) = (self.record_file(&key), self.tree_file(&key));
        let temp = self.temp_file(&key, false);
        write_temp(&temp, &bytes)?;
        let tree_temp = match tree {
            Some(tree) => {
                let tree_temp = self.temp_file(&key, true);
                if let Err(error) = write_temp(&tree_temp, &tree) {
                    let _ = fs::remove_file(&temp);
                    return Err(error);
                }
                Some(tree_temp)
            }
            None => None,
        };
        let renamed = self.lock().and_then(|_lock| {
            match &tree_temp {
                Some(tree_temp) => fs::rename(tree_temp, &tree_file)?,
                None => remove_tree_of(&tree_file, &owner)?,
            }
            fs::rename(&temp, &file)
        });
        if renamed.is_err() {
            for temp in std::iter::once(&temp).chain(&tree_temp) {
                let _ = fs::remove_file(temp);
            }
        }
        renamed?;
        sync_dir(&self.dir)
    }

    /// Removes `path`'s record, as when there's no history left to keep:
    /// one of another file whose key is the same, or of a format version
    /// this build doesn't know, stays. Its `.undo` and `.undotree` are each
    /// decided on alike. Under the store's lock.
    pub fn remove(&self, path: &Path) -> io::Result<()> {
        self.remove_location(&local(path))
    }

    /// Removes the record of the file at `location`, as
    /// [`remove`](Self::remove) does.
    pub fn remove_location(&self, location: &ProjectLocation) -> io::Result<()> {
        let owner = owner_bytes(location)?;
        let key = key_of(&owner);
        let (file, tree_file) = (self.record_file(&key), self.tree_file(&key));
        if !file.exists() && !tree_file.exists() {
            return Ok(());
        }
        let _lock = self.lock()?;
        remove_tree_of(&tree_file, &owner)?;
        let Some(bytes) = read_record_file(&file)? else {
            return Ok(());
        };
        match decode(&bytes) {
            Decoded::Record(record_path, _) if record_path != owner => Ok(()),
            Decoded::UnknownVersion => Ok(()),
            Decoded::Record(..) | Decoded::Corrupt => remove_if_present(&file),
        }
    }

    fn record_file(&self, key: &str) -> PathBuf {
        self.dir.join(format!("{key}.{EXTENSION}"))
    }

    fn tree_file(&self, key: &str) -> PathBuf {
        self.dir.join(format!("{key}.{TREE_EXTENSION}"))
    }

    /// A temporary file for `<key>.undo`, or `<key>.undotree` for a
    /// `tree`, this writer's own: `.<key>.undo.<pid>-<n>.tmp`, or
    /// `.<key>.undotree.<pid>-<n>.tmp`.
    fn temp_file(&self, key: &str, tree: bool) -> PathBuf {
        static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);
        let (pid, n) = (
            std::process::id(),
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed),
        );
        self.dir.join(if tree {
            format!(
                kiln_l10n::verbatim!(".{}.{}.{}-{}.tmp"),
                key, TREE_EXTENSION, pid, n
            )
        } else {
            format!(".{key}.{EXTENSION}.{}-{}.tmp", pid, n)
        })
    }

    /// Holds the store's `.lock` file exclusively until dropped: renames
    /// into the store and removals from it take it, across processes.
    fn lock(&self) -> io::Result<File> {
        create_private_dir(&self.dir)?;
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let lock = options.open(self.dir.join(LOCK_NAME))?;
        lock.lock()?;
        Ok(lock)
    }

    /// Removes the records last written over [`MAX_AGE`] before `now`, then
    /// the oldest beyond [`MAX_FILES`], and temporary files a crash left.
    /// A `.undotree` goes with its `.undo`, or when it has none: its own age
    /// doesn't count, as an older build can rewrite the `.undo` to the same
    /// bytes, which the tree is still linked to. Files the store didn't name
    /// are left alone. Returns how many records (`.undo`s) went.
    ///
    /// It holds the store's lock throughout, so a record written meanwhile
    /// is either seen as it is or written after.
    pub fn prune(&self, now: SystemTime) -> io::Result<usize> {
        if !self.dir.exists() {
            return Ok(0);
        }
        let _lock = self.lock()?;
        let items = match fs::read_dir(&self.dir) {
            Ok(items) => items,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
            Err(error) => return Err(error),
        };
        let mut records = Vec::new();
        let mut trees = Vec::new();
        let mut removed = 0;
        for item in items {
            let item = item?;
            let name = item.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            let (record, tree, temp) =
                (is_record_name(name), is_tree_name(name), is_temp_name(name));
            if !record && !tree && !temp {
                continue;
            }
            let metadata = match item.metadata() {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error),
            };
            if !metadata.is_file() {
                continue;
            }
            // A file from the future (the clock moved back) has no age yet.
            let age = metadata
                .modified()
                .ok()
                .and_then(|modified| now.duration_since(modified).ok());
            if temp {
                if age.is_some_and(|age| age > TEMP_AGE) {
                    remove_if_present(&item.path())?;
                }
            } else if tree {
                trees.push(item.path());
            } else if age.is_some_and(|age| age > MAX_AGE) {
                remove_if_present(&item.path())?;
                removed += 1;
            } else {
                records.push((metadata.modified().ok(), item.path()));
            }
        }
        if records.len() > MAX_FILES {
            records.sort_by_key(|(modified, _)| std::cmp::Reverse(*modified));
            for (_, path) in &records[MAX_FILES..] {
                remove_if_present(path)?;
                removed += 1;
            }
        }
        // Each tree left whose `.undo` isn't.
        for tree in trees {
            let record = tree.with_extension(EXTENSION);
            match fs::symlink_metadata(&record) {
                Ok(_) => {}
                Err(error) if is_gone(&error) => remove_if_present(&tree)?,
                Err(error) => return Err(error),
            }
        }
        Ok(removed)
    }
}

enum Decoded {
    Record(Vec<u8>, UndoRecord),
    UnknownVersion,
    Corrupt,
}

fn put_u64(out: &mut Vec<u8>, value: u64) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    put_u64(out, bytes.len() as u64);
    out.extend_from_slice(bytes);
}

fn put_batches(out: &mut Vec<u8>, batches: &[UndoBatch]) {
    put_u64(out, batches.len() as u64);
    for batch in batches {
        put_u64(out, batch.edits.len() as u64);
        for edit in &batch.edits {
            put_u64(out, edit.range.start as u64);
            put_bytes(out, edit.old_text.as_bytes());
            put_bytes(out, edit.new_text.as_bytes());
        }
    }
}

/// Ends `out` with its checksum.
fn seal(mut out: Vec<u8>) -> Vec<u8> {
    let checksum = hash_chunks([out.as_slice()]);
    put_u64(&mut out, checksum);
    out
}

/// A sealed file's checksum, its last eight bytes: what a `.undotree`
/// links to.
fn checksum_of(bytes: &[u8]) -> u64 {
    let (_, checksum) = bytes.split_at(bytes.len().saturating_sub(8));
    checksum.try_into().map_or(0, u64::from_le_bytes)
}

/// The `.undo`: version 1, as 0.4.0-preview.1 writes it.
fn encode(path: &[u8], record: &UndoRecord) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    put_bytes(&mut out, path);
    put_u64(&mut out, record.text_hash);
    put_u64(&mut out, record.text_len);
    put_u64(&mut out, record.entries.len() as u64);
    for entry in &record.entries {
        put_u64(&mut out, entry.at_unix_ms);
        out.push(u8::from(entry.undone));
        put_batches(&mut out, &entry.batches);
    }
    seal(out)
}

/// The `.undotree` of `tree`, whose `.undo`'s checksum is `link`.
fn encode_tree(path: &[u8], link: u64, tree: &UndoTreeRecord) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(TREE_MAGIC);
    out.extend_from_slice(&TREE_VERSION.to_le_bytes());
    put_bytes(&mut out, path);
    put_u64(&mut out, link);
    put_u64(&mut out, tree.last);
    out.push(line_ending_byte(tree.line_ending));
    put_batches(&mut out, &tree.unwind);
    put_u64(&mut out, tree.nodes.len() as u64);
    for node in &tree.nodes {
        put_u64(&mut out, node.seq);
        put_u64(&mut out, node.parent);
        put_u64(&mut out, node.with.len() as u64);
        for &seq in &node.with {
            put_u64(&mut out, seq);
        }
        put_u64(&mut out, node.at_unix_ms);
        put_u64(&mut out, node.undone);
        out.push(u8::from(node.chosen));
        match node.line_ending {
            None => out.push(0),
            Some((before, after)) => {
                out.push(1);
                out.push(line_ending_byte(before));
                out.push(line_ending_byte(after));
            }
        }
        put_batches(&mut out, &node.batches);
    }
    seal(out)
}

fn line_ending_byte(line_ending: LineEnding) -> u8 {
    match line_ending {
        LineEnding::Lf => 0,
        LineEnding::CrLf => 1,
    }
}

/// The checked body of a file `magic` and `version` begin, after them.
fn open_file<'a>(bytes: &'a [u8], magic: &[u8; 8], version: u32) -> Result<&'a [u8], bool> {
    let head = bytes.get(..magic.len() + 4).ok_or(false)?;
    if &head[..magic.len()] != magic {
        return Err(false);
    }
    if u32::from_le_bytes(head[magic.len()..].try_into().expect("four bytes")) != version {
        // Unknown, not corrupt.
        return Err(true);
    }
    let split = bytes.len().checked_sub(8).ok_or(false)?;
    let (body, checksum) = bytes.split_at(split);
    if hash_chunks([body]).to_le_bytes() != checksum {
        return Err(false);
    }
    Ok(&body[head.len()..])
}

fn decode(bytes: &[u8]) -> Decoded {
    let body = match open_file(bytes, MAGIC, VERSION) {
        Ok(body) => body,
        Err(true) => return Decoded::UnknownVersion,
        Err(false) => return Decoded::Corrupt,
    };
    let mut reader = Reader { bytes: body };
    match reader.record() {
        Some((path, record)) if reader.bytes.is_empty() => Decoded::Record(path, record),
        _ => Decoded::Corrupt,
    }
}

enum DecodedTree {
    Tree(TreeFile),
    UnknownVersion,
    Corrupt,
}

/// A `.undotree` as read, before it's checked against its `.undo`.
struct TreeFile {
    owner: Vec<u8>,
    /// The checksum of the `.undo` it was written with.
    link: u64,
    tree: UndoTreeRecord,
}

fn decode_tree(bytes: &[u8]) -> DecodedTree {
    let body = match open_file(bytes, TREE_MAGIC, TREE_VERSION) {
        Ok(body) => body,
        Err(true) => return DecodedTree::UnknownVersion,
        Err(false) => return DecodedTree::Corrupt,
    };
    let mut reader = Reader { bytes: body };
    match reader.tree() {
        Some(tree) if reader.bytes.is_empty() => DecodedTree::Tree(tree),
        _ => DecodedTree::Corrupt,
    }
}

/// Removes `file`, a `.undotree`, if it's `owner`'s or doesn't read; one
/// of another file, or of a version this build doesn't know, stays. The
/// caller holds the store's lock.
fn remove_tree_of(file: &Path, owner: &[u8]) -> io::Result<()> {
    let Some(bytes) = read_record_file(file)? else {
        return Ok(());
    };
    match decode_tree(&bytes) {
        DecodedTree::Tree(tree) if tree.owner != owner => Ok(()),
        DecodedTree::UnknownVersion => Ok(()),
        DecodedTree::Tree(_) | DecodedTree::Corrupt => remove_if_present(file),
    }
}

/// Reads what [`encode`] and [`encode_tree`] write, refusing counts the
/// bytes left can't hold.
struct Reader<'a> {
    bytes: &'a [u8],
}

impl Reader<'_> {
    fn record(&mut self) -> Option<(Vec<u8>, UndoRecord)> {
        let path = self.bytes()?.to_vec();
        let text_hash = self.u64()?;
        let text_len = self.u64()?;
        let mut entries = Vec::with_capacity(self.count(17)?);
        for _ in 0..entries.capacity() {
            let at_unix_ms = self.u64()?;
            let undone = match self.u8()? {
                0 => false,
                1 => true,
                _ => return None,
            };
            let batches = self.batches()?;
            entries.push(UndoEntry {
                at_unix_ms,
                undone,
                batches,
            });
        }
        Some((
            path,
            UndoRecord {
                text_hash,
                text_len,
                entries,
                tree: None,
            },
        ))
    }

    fn tree(&mut self) -> Option<TreeFile> {
        let owner = self.bytes()?.to_vec();
        let link = self.u64()?;
        let last = self.u64()?;
        let line_ending = self.line_ending()?;
        let unwind = self.batches()?;
        let mut nodes = Vec::with_capacity(self.count(50)?);
        for _ in 0..nodes.capacity() {
            let seq = self.u64()?;
            let parent = self.u64()?;
            let mut with = Vec::with_capacity(self.count(8)?);
            for _ in 0..with.capacity() {
                with.push(self.u64()?);
            }
            let at_unix_ms = self.u64()?;
            let undone = self.u64()?;
            let chosen = match self.u8()? {
                0 => false,
                1 => true,
                _ => return None,
            };
            let line_ending = match self.u8()? {
                0 => None,
                1 => Some((self.line_ending()?, self.line_ending()?)),
                _ => return None,
            };
            let batches = self.batches()?;
            nodes.push(UndoTreeNode {
                seq,
                parent,
                with,
                at_unix_ms,
                undone,
                chosen,
                batches,
                line_ending,
            });
        }
        Some(TreeFile {
            owner,
            link,
            tree: UndoTreeRecord {
                last,
                line_ending,
                unwind,
                nodes,
            },
        })
    }

    fn line_ending(&mut self) -> Option<LineEnding> {
        match self.u8()? {
            0 => Some(LineEnding::Lf),
            1 => Some(LineEnding::CrLf),
            _ => None,
        }
    }

    fn batches(&mut self) -> Option<Vec<UndoBatch>> {
        let mut batches = Vec::with_capacity(self.count(8)?);
        for _ in 0..batches.capacity() {
            let mut edits = Vec::with_capacity(self.count(24)?);
            for _ in 0..edits.capacity() {
                let start = usize::try_from(self.u64()?).ok()?;
                let old_text = String::from_utf8(self.bytes()?.to_vec()).ok()?;
                let new_text = String::from_utf8(self.bytes()?.to_vec()).ok()?;
                let end = start.checked_add(old_text.len())?;
                edits.push(UndoEdit {
                    range: start..end,
                    old_text,
                    new_text,
                });
            }
            batches.push(UndoBatch { edits });
        }
        Some(batches)
    }

    fn take(&mut self, len: usize) -> Option<&[u8]> {
        if len > self.bytes.len() {
            return None;
        }
        let (taken, rest) = self.bytes.split_at(len);
        self.bytes = rest;
        Some(taken)
    }

    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }

    /// A count of items each at least `min_len` bytes long.
    fn count(&mut self, min_len: usize) -> Option<usize> {
        let count = usize::try_from(self.u64()?).ok()?;
        (count.checked_mul(min_len)? <= self.bytes.len()).then_some(count)
    }

    fn bytes(&mut self) -> Option<&[u8]> {
        let len = usize::try_from(self.u64()?).ok()?;
        self.take(len)
    }
}

/// The bytes that identify a file: its absolute path's, on Unix whatever they
/// are, including non-UTF-8.
fn absolute_bytes(path: &Path) -> io::Result<Vec<u8>> {
    Ok(std::path::absolute(path)?
        .into_os_string()
        .into_encoded_bytes())
}

fn local(path: &Path) -> ProjectLocation {
    ProjectLocation::Local(path.to_owned())
}

/// The bytes the record of the file at `location` is keyed by, and holds:
/// a local file's absolute path's, and a remote one's `ssh://` URI's, its
/// location's text form.
fn owner_bytes(location: &ProjectLocation) -> io::Result<Vec<u8>> {
    match location {
        ProjectLocation::Local(path) => absolute_bytes(path),
        remote => Ok(remote.text().into_encoded_bytes()),
    }
}

/// The key the record of the file at `location` is kept under, the `<key>`
/// of `<key>.undo`: see the [module docs](self).
pub fn key_of_location(location: &ProjectLocation) -> io::Result<String> {
    Ok(key_of(&owner_bytes(location)?))
}

/// The FNV-1a 64 of `path`, as 16 hex digits: the key of the location
/// whose text form's bytes it is.
pub(crate) fn key_of(path: &[u8]) -> String {
    let hash = path.iter().fold(0xcbf2_9ce4_8422_2325_u64, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    });
    format!("{hash:016x}")
}

fn is_record_name(name: &str) -> bool {
    name.strip_suffix(EXTENSION)
        .and_then(|stem| stem.strip_suffix('.'))
        .is_some_and(|key| {
            key.len() == KEY_LEN
                && key
                    .bytes()
                    .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        })
}

/// `<key>.undotree`.
fn is_tree_name(name: &str) -> bool {
    name.strip_suffix(TREE_EXTENSION)
        .and_then(|stem| stem.strip_suffix('.'))
        .is_some_and(|key| is_record_name(&format!("{key}.{EXTENSION}")))
}

/// `.<key>.undo.<pid>-<n>.tmp` and `.<key>.undotree.<pid>-<n>.tmp`, as
/// [`UndoStore::write`] names them.
fn is_temp_name(name: &str) -> bool {
    name.strip_prefix('.')
        .and_then(|name| name.strip_suffix(".tmp"))
        .and_then(|name| name.rsplit_once('.'))
        .is_some_and(|(file, _writer)| is_record_name(file) || is_tree_name(file))
}

/// Writes `temp`, mode 0600, and syncs it, for renaming into place.
fn write_temp(temp: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let result = (|| {
        let mut file = options.open(temp)?;
        file.write_all(bytes)?;
        file.sync_all()
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

/// A record file's bytes, up to one more than a record can hold; `None`
/// when there's none.
fn read_record_file(file: &Path) -> io::Result<Option<Vec<u8>>> {
    let mut bytes = Vec::new();
    match File::open(file) {
        Ok(opened) => {
            opened.take(MAX_FILE_LEN + 1).read_to_end(&mut bytes)?;
            Ok(Some(bytes))
        }
        Err(error) if is_gone(&error) => Ok(None),
        Err(error) => Err(error),
    }
}

fn create_private_dir(dir: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        builder.mode(0o700);
        builder.create(dir)?;
        // The mode is masked by the umask, and an existing directory keeps
        // its own.
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
    }
    #[cfg(not(unix))]
    builder.create(dir)
}

/// Makes the renames into `dir` durable.
fn sync_dir(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    File::open(dir)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = dir;
    Ok(())
}

/// A path that doesn't lead to a file: removed, or under something that
/// isn't a directory.
fn is_gone(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
    )
}

fn remove_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}
