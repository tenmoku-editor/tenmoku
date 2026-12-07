use std::{
    cmp::Reverse,
    collections::{BinaryHeap, HashMap, HashSet, VecDeque},
    fs::File,
    io,
    ops::Range,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

use fe_host::DiskStamp;
use fe_text::{Bias, DecodedFile, EncodeError, FileEncoding, LineEnding, Text};

use crate::{
    Backup, BufferId, BufferSnapshot, Edit, Version,
    edit::{Mapping, normalize},
    log::{Collapse, EditLog},
    provenance::{Author, Provenance, ReplacedSpans, Runs},
    undo_store::{
        MAX_BYTES, MAX_ENTRIES, UndoBatch, UndoEdit, UndoEntry, UndoImportError, UndoRecord,
        text_hash,
    },
    undo_tree::{BranchError, UndoNode, UndoPath, UndoTree, UndoWalk},
};

/// Who made an edit. Undo can be scoped by origin, so the AI's edits can be
/// reverted without touching the user's.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Origin {
    User,
    Ai { agent: Arc<str>, session: Arc<str> },
    Lsp,
    Format,
    Host(Arc<str>),
}

impl Origin {
    pub fn is_ai(&self) -> bool {
        matches!(self, Origin::Ai { .. })
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TransactionId(u64);

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum EditKind {
    Edit,
    Undo,
    Redo,
}

#[derive(Clone, Debug)]
pub enum BufferEvent {
    /// One batch was applied, taking the buffer from `from` to `to`.
    Edited {
        transaction: TransactionId,
        origin: Origin,
        kind: EditKind,
        from: Version,
        to: Version,
        edits: Arc<[Edit]>,
        /// The text right after this batch.
        text: Text,
    },
    Saved {
        version: Version,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditError {
    ForeignSnapshot,
    /// The text an edit was meant to replace has changed since the snapshot.
    Conflict {
        index: usize,
    },
    /// [`Buffer::edit_in`] named a transaction that can't take more edits.
    NoSuchTransaction(TransactionId),
}

impl std::fmt::Display for EditError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ForeignSnapshot => f.write_str(&kiln_l10n::tr!("buffer-edit-foreign-snapshot")),
            Self::Conflict { index } => f.write_str(&kiln_l10n::tr!(
                "buffer-edit-conflict",
                index = *index as u64
            )),
            Self::NoSuchTransaction(_) => {
                f.write_str(&kiln_l10n::tr!("buffer-edit-no-such-transaction"))
            }
        }
    }
}

impl std::error::Error for EditError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UndoError {
    /// Text the transaction wrote has been changed by a later edit, so undoing
    /// (or redoing) it would clobber that edit.
    Conflict(TransactionId),
}

impl std::fmt::Display for UndoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Conflict(id) => f.write_str(&kiln_l10n::tr!(
                "buffer-undo-conflict",
                transaction = format!("{id:?}")
            )),
        }
    }
}

impl std::error::Error for UndoError {}

/// Receives the buffer's events. Drop it to unsubscribe.
pub struct Subscription(Arc<Mutex<Vec<BufferEvent>>>);

impl Subscription {
    /// Takes every event received since the last call.
    pub fn drain(&self) -> Vec<BufferEvent> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

/// What a save writes: the text as of one version with how to encode it.
/// `Send`, so the write can run off the thread that owns the buffer; take
/// it with [`Buffer::save_snapshot`], and once it's on disk report it with
/// [`Buffer::did_save_snapshot`].
#[derive(Clone)]
pub struct SaveSnapshot {
    buffer: BufferId,
    version: Version,
    text: Text,
    line_ending: LineEnding,
    encoding: FileEncoding,
    /// The encoding the file was read in, if reading decoded malformed
    /// bytes to U+FFFD.
    replaced_on_read: Option<FileEncoding>,
    /// The history as of the snapshot, for [`Buffer::history_writes`].
    write_mark: Arc<[OriginMark]>,
    /// [`Buffer::history_revision`] as of the snapshot: a node that gained
    /// a batch since no longer holds the text saved.
    write_revision: u64,
}

impl SaveSnapshot {
    pub fn version(&self) -> Version {
        self.version
    }

    pub fn text(&self) -> &Text {
        &self.text
    }

    pub fn line_ending(&self) -> LineEnding {
        self.line_ending
    }

    pub fn encoding(&self) -> FileEncoding {
        self.encoding
    }

    /// Writes the text with the snapshot's line endings in its encoding.
    ///
    /// Refuses with [`std::io::ErrorKind::InvalidData`] rather than lose data:
    /// before writing anything if the file had bytes that were invalid in its
    /// encoding and some of the U+FFFD they became are still in the text, and
    /// part-way through on a char the encoding can't represent. Output may
    /// have been written by then, so write to a temporary file and keep it
    /// only on success, as `EditorModel::save` does.
    pub fn write_to(&self, out: impl std::io::Write) -> std::io::Result<()> {
        let text = &self.text;
        if let Some(read_in) = self.replaced_on_read
            && text
                .chunks()
                .any(|chunk| chunk.contains(char::REPLACEMENT_CHARACTER))
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                kiln_l10n::tr!("buffer-save-replaced-on-read", encoding = read_in.label())
                    .to_string(),
            ));
        }
        text.write_encoded(self.line_ending, self.encoding, out)
            .map_err(|error| match error {
                EncodeError::Unmappable { ch, offset } => {
                    let point = text.offset_to_point(offset);
                    let row_start = text.row_start(point.row);
                    let column = text.offset_to_char(offset) - text.offset_to_char(row_start) + 1;
                    std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        kiln_l10n::tr!(
                            "buffer-save-unmappable",
                            ch = format!("{ch:?}"),
                            code = format!("{:04X}", u32::from(ch)),
                            line = (point.row + 1) as u64,
                            column = column as u64,
                            encoding = self.encoding.label()
                        )
                        .to_string(),
                    )
                }
                EncodeError::Io(error) => error,
            })
    }

    /// The same snapshot, to be written in `encoding`: what saving would
    /// write after [`Buffer::set_encoding`]. Writing it to
    /// [`std::io::sink`] tells whether that save would be refused, and why.
    pub fn in_encoding(mut self, encoding: FileEncoding) -> Self {
        self.encoding = encoding;
        self
    }
}

/// An editable text buffer.
///
/// Every change is a batch of edits applied atomically and recorded with its
/// [`Origin`] in a transaction. Transactions can be undone and redone
/// selectively by origin, even when later edits exist, as long as those edits
/// didn't change the transaction's text.
pub struct Buffer {
    snapshot: BufferSnapshot,
    line_ending: LineEnding,
    /// The encoding the file was read in, and is written back in.
    encoding: FileEncoding,
    /// Whether reading decoded malformed bytes to U+FFFD; see
    /// [`Buffer::write_to`].
    replaced_on_read: bool,
    history: VecDeque<HistoryEntry>,
    open: Option<OpenTransaction>,
    /// The caller's transaction while [`Buffer::with_transaction_aside`] has
    /// it set aside; still protected from history trimming.
    aside: Option<TransactionId>,
    next_transaction: u64,
    undo_clock: u64,
    /// See [`Buffer::history_revision`].
    history_revision: u64,
    /// How many undone (redoable) transactions each origin has, so edits only
    /// scan the history to discard redos when there are some. Never fewer
    /// than its current branch's undone entries.
    redoable: HashMap<Origin, usize>,
    /// Text bytes each origin's history entries hold; see [`entry_bytes`].
    history_bytes: HashMap<Origin, usize>,
    history_limit: usize,
    saved_version: Version,
    /// The text as of the last save (or load). Shares rope storage with the
    /// current text, so it holds only the leaves edited since.
    saved_text: Text,
    saved_line_ending: LineEnding,
    /// The encoding as of the last save (or load); see
    /// [`Buffer::is_dirty`].
    saved_encoding: FileEncoding,
    /// The line ending and encoding a save writes once the text has been
    /// edited, while they differ from the live ones: see
    /// [`Buffer::set_pending_format`].
    /// Each is `(live value when set, value to write)`: it applies only
    /// while the live value is still the first, so a temporary or explicit
    /// change to the live one wins over it.
    pending_line_ending: Option<(LineEnding, LineEnding)>,
    pending_encoding: Option<(FileEncoding, FileEncoding)>,
    /// Invariant: outside this range (current coordinates) the text and
    /// `saved_text` are byte-identical; `None` means they're equal.
    changed_since_save: Option<Range<usize>>,
    /// Whether the text differs from `saved_text`; see [`Buffer::is_dirty`].
    dirty: bool,
    /// The file as it was when last read or saved: `Some(None)` when it
    /// was missing, `None` when the buffer doesn't know (it wasn't read
    /// from a file it was told about).
    disk_stamp: Option<Option<DiskStamp>>,
    /// Set by [`Buffer::from_backup`] until the next save.
    restore: Option<Restore>,
    /// Set by [`Buffer::mark_unsaved`] until the next save.
    unsaved: bool,
    /// Who wrote which of the text; see [`Buffer::provenance`].
    provenance: Provenance,
    /// Who new text is by, instead of its batch's origin, while
    /// [`Buffer::with_author`] or a load has it set.
    authoring: Option<Option<Author>>,
    /// Where history entries' times come from; see [`Buffer::set_clock`].
    clock: Clock,
    /// The newest [`MAX_WRITES`] saves, oldest first: each the history as
    /// it was saved; see [`Buffer::history_writes`].
    writes: VecDeque<WriteMark>,
    /// How many saves there have been, numbering them.
    writes_made: u64,
    /// How many of each origin's transactions on its current branch the
    /// history limit or [`Buffer::compact_log`] dropped, so a save made
    /// before can tell that undo no longer reaches it. Abandoned branches'
    /// drops are counted in [`OriginTree::dropped`] only: before branches
    /// were kept, those entries were discarded, uncounted.
    dropped: HashMap<Origin, u64>,
    /// Each origin's undo tree bookkeeping; see [`Buffer::undo_tree`].
    trees: HashMap<Origin, OriginTree>,
    pub(crate) subscribers: Vec<Weak<Mutex<Vec<BufferEvent>>>>,
}

/// A restore from a backup; see [`Buffer::from_backup`].
struct Restore {
    transaction: TransactionId,
    /// Whether the transaction is applied (not undone). The buffer is dirty
    /// while it is, whatever its text: the backup was of unsaved changes.
    applied: bool,
    backup: SaveFormat,
    /// The file's, as it was read; undoing the restore returns to it.
    disk: SaveFormat,
}

/// How a save writes the text.
#[derive(Copy, Clone)]
struct SaveFormat {
    line_ending: LineEnding,
    encoding: FileEncoding,
    replaced_on_read: bool,
}

struct OpenTransaction {
    id: TransactionId,
    origin: Origin,
    depth: usize,
}

struct HistoryEntry {
    id: TransactionId,
    /// When the entry was made, in milliseconds since the Unix epoch, by
    /// [`Buffer::set_clock`]'s clock.
    at_unix_ms: u64,
    origin: Origin,
    batches: Vec<AppliedBatch>,
    undone: Option<Undone>,
    /// The line endings before and after, for the entry
    /// [`Buffer::change_line_ending`] records.
    line_ending: Option<(LineEnding, LineEnding)>,
    /// Its change number in its origin's undo tree ([`UndoNode::seq`]), or
    /// 0 while it isn't a node yet: an open transaction that hasn't
    /// changed anything.
    seq: u64,
    /// The state it was made from: its parent node's `seq`, 0 for the root.
    parent: u64,
    /// While undone, whether redo from its parent's state reapplies it:
    /// the entry undone last from there, or the one
    /// [`Buffer::set_redo_branch`] chose. A new change from that state
    /// clears it, abandoning the branch.
    chosen: bool,
    /// The saves made at the state it leaves, oldest first, at most
    /// [`MAX_WRITES`]: each one's number and the
    /// [`Buffer::history_revision`] as of its snapshot. A save holds the
    /// state's text only while no node on its path has gained a batch
    /// since (`grown_at`).
    saves: Vec<(u64, u64)>,
    /// The [`Buffer::history_revision`] at which it last gained a batch
    /// after becoming a node (an open transaction, or
    /// [`Buffer::edit_in`]); 0 if it never has.
    grown_at: u64,
    /// Nodes of its origin applied, off the path to its parent, when it was
    /// made ([`UndoNode::with`]): its state is its parent's, these and
    /// itself. Empty but for a change made while undo had taken back a
    /// node from under a later one (see [`Buffer::grow_entry`]).
    with: Vec<u64>,
}

impl HistoryEntry {
    fn new(
        id: TransactionId,
        at_unix_ms: u64,
        origin: Origin,
        batches: Vec<AppliedBatch>,
        line_ending: Option<(LineEnding, LineEnding)>,
    ) -> Self {
        Self {
            id,
            at_unix_ms,
            origin,
            batches,
            undone: None,
            line_ending,
            seq: 0,
            parent: 0,
            chosen: false,
            saves: Vec::new(),
            grown_at: 0,
            with: Vec::new(),
        }
    }

    fn applied(&self) -> bool {
        self.undone.is_none()
    }
}

/// One origin's undo tree, beyond what its entries hold.
#[derive(Default)]
struct OriginTree {
    /// The last change number given out; never reused.
    last: u64,
    /// The numbers of the saves made at the root state, oldest first, at
    /// most [`MAX_WRITES`].
    root_saves: Vec<u64>,
    /// How many of its nodes were dropped, from any branch.
    dropped: u64,
    /// Whether it may have nodes off its current branch. While it's
    /// false, the history limit drops entries without walking the tree.
    maybe_abandoned: bool,
    /// Whether a node may come before its parent in the history, or have
    /// `with` states ([`Buffer::grow_entry`]). While it's false, its
    /// applied nodes are the path to its newest applied one, in history
    /// order, and the quick ways of finding the current state and trimming
    /// hold.
    late: bool,
    /// The entry [`Buffer::set_redo_branch`] chose for this origin's next
    /// redo. The origin's own undo, redo or new change cancels it; another
    /// origin's doesn't. It holds only while that entry is still an undone
    /// child of the current state, chosen.
    redo_next: Option<TransactionId>,
}

struct Undone {
    batches: Vec<AppliedBatch>,
    at: u64,
}

#[derive(Clone)]
struct AppliedBatch {
    /// The version this batch produced.
    version: Version,
    edits: Arc<[Edit]>,
    old_texts: Vec<Arc<str>>,
    new_texts: Vec<Arc<str>>,
    /// The authored spans of `old_texts`, laid end to end: what undoing this
    /// batch gives back to who wrote them. They go when the batch does, so the
    /// history cap bounds them, though [`batch_bytes`] doesn't count them: a
    /// fresh batch's aren't known when it's charged, and each span takes at
    /// least a byte of `old_texts`, which it does count.
    old_authors: ReplacedSpans,
    /// For undo and redo batches: the log entries whose replacements
    /// collapsed positions this batch was computed from. If one of them is
    /// reverted, this batch's positions can no longer be trusted.
    collapsed_by: Arc<[Collapse]>,
}

/// A [`Buffer`]'s source of wall-clock time, in milliseconds since the Unix
/// epoch.
type Clock = Arc<dyn Fn() -> u64 + Send + Sync>;

/// The system's clock, in milliseconds since the Unix epoch (0 before it).
fn system_clock() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}

/// How many saves [`Buffer::history_writes`] remembers.
const MAX_WRITES: usize = 256;

/// A save, for [`Buffer::history_writes`].
struct WriteMark {
    /// Its [`HistoryWrite::number`].
    number: u64,
    /// The history as it was saved: one for each origin that had history,
    /// or had some dropped.
    origins: Arc<[OriginMark]>,
}

/// One origin's history as of a save.
#[derive(Clone, Debug, PartialEq, Eq)]
struct OriginMark {
    origin: Origin,
    /// Its newest applied transaction, if it had one.
    newest: Option<TransactionId>,
    /// How many batches its transactions up to `newest` held: if one of
    /// them gains another after the save, undo no longer reaches the text
    /// saved.
    batches: usize,
    /// How many of its transactions had been dropped from the history.
    dropped: u64,
    /// When its applied nodes were no state of its tree (undo had taken a
    /// node back from under a late one, [`UndoNode::with`]): the
    /// transactions applied, whose batches `batches` counts. Such a save
    /// is on no node.
    between: Option<Arc<[TransactionId]>>,
}

/// A save in [`Buffer::history_writes`].
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct HistoryWrite {
    /// The save's number: 1 for the buffer's first, and so on, whichever
    /// are still listed.
    pub number: u64,
    /// The newest transaction of the origins asked about that was applied
    /// as of the save, or `None` if none was.
    pub transaction: Option<TransactionId>,
}

/// One transaction in [`Buffer::history_times`].
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct HistoryTime {
    pub transaction: TransactionId,
    /// When the transaction was made (opened, for one
    /// [`Buffer::start_transaction`] began), in milliseconds since the Unix
    /// epoch, by [`Buffer::set_clock`]'s clock.
    pub at_unix_ms: u64,
    /// Whether it's undone, so redo would reapply it.
    pub undone: bool,
}

static NEXT_BUFFER_ID: AtomicU64 = AtomicU64::new(1);

impl Buffer {
    /// Default for [`Buffer::set_history_limit`]: 16 MiB per origin, counting
    /// each batch's bookkeeping as well as its old and new text.
    ///
    /// A one-character transaction is charged a few hundred bytes, so this
    /// keeps tens of thousands of them undoable (at least 10,000), and bounds
    /// a long typing session's memory. A replace-all of 507k six-byte words
    /// with eight-byte ones (`examples/history_memory.rs`) is charged about
    /// 130 bytes per edit, so only the newest pass or two stay undoable.
    pub const DEFAULT_HISTORY_LIMIT: usize = 16 << 20;

    /// A buffer holding `text`, which must use `\n` line endings.
    pub fn new(text: &str) -> Self {
        Self::with_text(Text::new(text), LineEnding::Lf)
    }

    /// A buffer for text read from disk; line endings are normalised and
    /// restored by [`Buffer::write_to`].
    pub fn from_file_contents(contents: &str) -> Self {
        let (text, line_ending) = Text::from_file_contents(contents);
        Self::with_text(text, line_ending)
    }

    /// Streams a buffer from `reader` (e.g. a file) without an intermediate
    /// copy. Line endings are normalised; invalid UTF-8 becomes U+FFFD.
    pub fn from_reader(reader: impl std::io::Read) -> std::io::Result<Self> {
        let (text, line_ending) = Text::from_reader(reader)?;
        Ok(Self::with_text(text, line_ending))
    }

    /// Like [`Buffer::from_reader`], but detects the file's encoding (see
    /// [`Text::from_reader_detecting`]) and saves back in it.
    pub fn from_reader_detecting(reader: impl std::io::Read) -> std::io::Result<Self> {
        let decoded = Text::from_reader_detecting(reader)?;
        let mut buffer = Self::with_text(decoded.text, decoded.line_ending);
        buffer.encoding = decoded.encoding;
        buffer.saved_encoding = decoded.encoding;
        buffer.replaced_on_read = decoded.replaced;
        Ok(buffer)
    }

    /// Like [`Buffer::from_reader_detecting`], but decoded in `encoding`
    /// rather than the one detected (see [`Text::from_reader_with`]), and
    /// saves back in it, its BOM as read: what [`Buffer::from_file_with`]
    /// makes of a file, from bytes already read.
    pub fn from_reader_with(
        reader: impl std::io::Read,
        encoding: FileEncoding,
    ) -> std::io::Result<Self> {
        let decoded = Text::from_reader_with(reader, encoding)?;
        let mut buffer = Self::with_text(decoded.text, decoded.line_ending);
        buffer.encoding = decoded.encoding;
        buffer.saved_encoding = decoded.encoding;
        buffer.replaced_on_read = decoded.replaced;
        Ok(buffer)
    }

    /// Reads `file` as [`Buffer::from_reader_detecting`] does, recording
    /// its [`DiskStamp`] from the handle before reading.
    pub fn from_file(file: File) -> io::Result<Self> {
        let (decoded, stamp) = Self::read_file(file)?;
        Ok(Self::from_decoded(decoded, stamp))
    }

    /// A buffer of `bytes`, read from a file with `stamp` (by a host's
    /// `read`), decoded as [`Buffer::from_file`] decodes a file.
    pub fn from_bytes(bytes: &[u8], stamp: DiskStamp) -> io::Result<Self> {
        Ok(Self::from_decoded(Self::read_bytes(bytes)?, stamp))
    }

    /// [`Buffer::from_bytes`], decoded in `encoding` as
    /// [`Buffer::from_file_with`] decodes a file, and saving back in it.
    pub fn from_bytes_with(
        bytes: &[u8],
        encoding: FileEncoding,
        stamp: DiskStamp,
    ) -> io::Result<Self> {
        Ok(Self::from_decoded(
            Self::read_bytes_with(bytes, encoding)?,
            stamp,
        ))
    }

    fn from_decoded(decoded: DecodedFile, stamp: DiskStamp) -> Self {
        let mut buffer = Self::with_text(decoded.text, decoded.line_ending);
        buffer.encoding = decoded.encoding;
        buffer.saved_encoding = decoded.encoding;
        buffer.replaced_on_read = decoded.replaced;
        buffer.disk_stamp = Some(Some(stamp));
        buffer
    }

    /// Reads `file` as [`Buffer::from_file`] does, but decoded in
    /// `encoding` rather than the one detected (see
    /// [`Text::from_reader_with`]), and saves back in it.
    pub fn from_file_with(file: File, encoding: FileEncoding) -> io::Result<Self> {
        let (decoded, stamp) = Self::read_file_with(file, encoding)?;
        Ok(Self::from_decoded(decoded, stamp))
    }

    /// Restores `backup` (see [`BackupStore`](crate::BackupStore)) over
    /// `disk`, the file it was of as it is now, or `None` when the buffer
    /// was untitled or the file is gone.
    ///
    /// The file's text, or no text, is the saved base, and the backup's
    /// text is applied over it as one transaction of [`Origin::User`], so
    /// the user's first undo takes it back, empty when the texts are equal.
    /// The buffer saves in the backup's encoding, BOM and line ending, and
    /// is dirty while the transaction is applied, until a save, even when
    /// the backup saves just what the file holds. Undoing it returns to the
    /// file's text and save format, clean; redoing it restores the
    /// backup's. A backup
    /// of a file keeps the [`DiskStamp`] the buffer had when it was taken,
    /// so if the file changed on disk since, a save is refused as any stale
    /// save is.
    pub fn from_backup(disk: Option<File>, backup: &Backup) -> io::Result<Self> {
        let mut buffer = match disk {
            Some(file) => Self::from_file(file)?,
            None => Self::new(""),
        };
        let origin = Origin::User;
        let (old, new) = differing_ranges(&buffer.snapshot.text, &backup.text);
        let transaction = if old.is_empty() && new.is_empty() {
            buffer.record_empty(origin)
        } else {
            let new_text = backup.text.slice_to_string(new);
            // A backup doesn't say who wrote its text, so none of it is the
            // user's for being restored under their undo.
            buffer
                .with_authoring(None, |buffer| buffer.edit([(old, new_text)], origin))
                .expect("the texts differ")
        };
        let meta = &backup.meta;
        let restore = Restore {
            transaction,
            applied: false,
            backup: SaveFormat {
                line_ending: meta.line_ending,
                encoding: meta.encoding,
                replaced_on_read: meta.replaced,
            },
            disk: SaveFormat {
                line_ending: buffer.line_ending,
                encoding: buffer.encoding,
                replaced_on_read: buffer.replaced_on_read,
            },
        };
        buffer.restore = Some(restore);
        buffer.note_restore(transaction, true);
        buffer.disk_stamp = meta.path.is_some().then_some(meta.disk_stamp);
        Ok(buffer)
    }

    /// Records an empty transaction of `origin`, closed, for a restore
    /// that changes no text.
    fn record_empty(&mut self, origin: Origin) -> TransactionId {
        self.history_revision += 1;
        debug_assert!(self.open.is_none() && self.history.is_empty());
        let id = self.next_transaction_id();
        *self.history_bytes.entry(origin.clone()).or_default() += ENTRY_OVERHEAD;
        let at_unix_ms = self.now();
        self.history
            .push_back(HistoryEntry::new(id, at_unix_ms, origin, Vec::new(), None));
        self.make_node(self.history.len() - 1);
        id
    }

    /// Follows `transaction` being applied or undone: if it's the restore,
    /// switches to the backup's save format or back to the file's.
    fn note_restore(&mut self, transaction: TransactionId, applied: bool) {
        let Some(restore) = &mut self.restore else {
            return;
        };
        if restore.transaction != transaction {
            return;
        }
        restore.applied = applied;
        let format = if applied {
            restore.backup
        } else {
            restore.disk
        };
        self.line_ending = format.line_ending;
        self.encoding = format.encoding;
        self.replaced_on_read = format.replaced_on_read;
    }

    /// Whether reading the file decoded malformed bytes to U+FFFD.
    pub(crate) fn replaced_on_read(&self) -> bool {
        self.replaced_on_read
    }

    /// Reads and decodes `file` as [`Buffer::from_file`] does, for
    /// [`Buffer::reload`], with its stamp taken before reading.
    pub fn read_file(file: File) -> io::Result<(DecodedFile, DiskStamp)> {
        let stamp = DiskStamp::from_metadata(&file.metadata()?)?;
        let decoded = Text::from_reader_detecting(io::BufReader::with_capacity(256 * 1024, file))?;
        Ok((decoded, stamp))
    }

    /// Reads and decodes `file` in `encoding`, as
    /// [`Buffer::from_file_with`] does, for [`Buffer::reload`], with its
    /// stamp taken before reading.
    pub fn read_file_with(
        file: File,
        encoding: FileEncoding,
    ) -> io::Result<(DecodedFile, DiskStamp)> {
        let stamp = DiskStamp::from_metadata(&file.metadata()?)?;
        let reader = io::BufReader::with_capacity(256 * 1024, file);
        let decoded = Text::from_reader_with(reader, encoding)?;
        Ok((decoded, stamp))
    }

    /// Decodes `bytes`, a file's as a host read them, as
    /// [`Buffer::read_file`] decodes a file, for [`Buffer::reload`].
    pub fn read_bytes(bytes: &[u8]) -> io::Result<DecodedFile> {
        Text::from_reader_detecting(bytes)
    }

    /// Decodes `bytes` in `encoding`, as [`Buffer::read_file_with`] does a
    /// file, for [`Buffer::reload`].
    pub fn read_bytes_with(bytes: &[u8], encoding: FileEncoding) -> io::Result<DecodedFile> {
        Text::from_reader_with(bytes, encoding)
    }

    fn with_text(text: Text, line_ending: LineEnding) -> Self {
        Self {
            saved_text: text.clone(),
            saved_line_ending: line_ending,
            saved_encoding: FileEncoding::UTF8,
            pending_line_ending: None,
            pending_encoding: None,
            changed_since_save: None,
            dirty: false,
            disk_stamp: None,
            restore: None,
            unsaved: false,
            provenance: Provenance::unauthored(text.len()),
            authoring: None,
            clock: Arc::new(system_clock),
            writes: VecDeque::new(),
            writes_made: 0,
            dropped: HashMap::new(),
            trees: HashMap::new(),
            snapshot: BufferSnapshot {
                id: BufferId(NEXT_BUFFER_ID.fetch_add(1, Ordering::Relaxed)),
                text,
                log: EditLog::new(),
            },
            line_ending,
            encoding: FileEncoding::UTF8,
            replaced_on_read: false,
            history: VecDeque::new(),
            open: None,
            aside: None,
            next_transaction: 0,
            undo_clock: 0,
            history_revision: 0,
            redoable: HashMap::new(),
            history_bytes: HashMap::new(),
            history_limit: Self::DEFAULT_HISTORY_LIMIT,
            saved_version: Version::default(),
            subscribers: Vec::new(),
        }
    }

    pub fn id(&self) -> BufferId {
        self.snapshot.id
    }

    pub fn version(&self) -> Version {
        self.snapshot.version()
    }

    pub fn text(&self) -> &Text {
        &self.snapshot.text
    }

    /// Who wrote which of the text: each batch's new text is by its origin,
    /// or by the author [`Buffer::with_author`] gives. Undo and redo give the
    /// text they put back to who wrote it. Text as loaded or reloaded has no
    /// author, and neither has a restored backup's.
    pub fn provenance(&self) -> &Provenance {
        &self.provenance
    }

    /// Runs `f` with the text its batches write authored by `author`,
    /// whatever origin they apply under: the undo history follows the origin,
    /// the [`Buffer::provenance`] this. Each batch's history entry keeps the
    /// spans, so its redo authors the text the same way. Calls nest; the
    /// innermost author wins.
    pub fn with_author<R>(&mut self, author: Origin, f: impl FnOnce(&mut Self) -> R) -> R {
        self.with_authoring(Some(Author::from(&author)), f)
    }

    fn with_authoring<R>(&mut self, author: Option<Author>, f: impl FnOnce(&mut Self) -> R) -> R {
        /// Puts the outer author back when dropped, so a panic in `f` that
        /// its caller catches doesn't leave `f`'s author in place.
        struct Restore<'a> {
            buffer: &'a mut Buffer,
            outer: Option<Option<Author>>,
        }

        impl Drop for Restore<'_> {
            fn drop(&mut self) {
                self.buffer.authoring = self.outer.take();
            }
        }

        let outer = self.authoring.replace(author);
        let restore = Restore {
            buffer: self,
            outer,
        };
        f(&mut *restore.buffer)
    }

    /// Follows a fresh `batch` of `origin` in the provenance.
    fn attribute(&mut self, batch: &mut AppliedBatch, origin: &Origin) {
        let author = match &self.authoring {
            Some(author) => author.clone(),
            None => Some(Author::from(origin)),
        };
        batch.old_authors = self.provenance.record(&batch.edits, author);
    }

    /// The current state, borrowed. Use [`Buffer::snapshot`] to keep it.
    pub fn current(&self) -> &BufferSnapshot {
        &self.snapshot
    }

    /// An immutable copy of the current state. O(1).
    pub fn snapshot(&self) -> BufferSnapshot {
        self.snapshot.clone()
    }

    pub fn len(&self) -> usize {
        self.snapshot.len()
    }

    pub fn is_empty(&self) -> bool {
        self.snapshot.is_empty()
    }

    pub fn line_ending(&self) -> LineEnding {
        self.line_ending
    }

    pub fn set_line_ending(&mut self, line_ending: LineEnding) {
        self.line_ending = line_ending;
    }

    /// Has saves write `line_ending` (or, with `None`, the buffer's own)
    /// once the text differs from the last save, without making the
    /// buffer dirty or changing [`Buffer::line_ending`]: for a format a
    /// project's .editorconfig asks for, which a save converts to but
    /// opening doesn't. Saving text that was never edited leaves the
    /// file's bytes alone. It applies only while [`Buffer::line_ending`]
    /// stays as it is now: a change to that wins.
    pub fn set_pending_line_ending(&mut self, line_ending: Option<LineEnding>) {
        self.pending_line_ending = line_ending
            .filter(|&ending| ending != self.line_ending)
            .map(|ending| (self.line_ending, ending));
    }

    /// As [`Buffer::set_pending_line_ending`], for [`Buffer::encoding`].
    pub fn set_pending_encoding(&mut self, encoding: Option<FileEncoding>) {
        self.pending_encoding = encoding
            .filter(|&encoding| encoding != self.encoding)
            .map(|encoding| (self.encoding, encoding));
    }

    /// Re-bases the pending formats on the live ones after they were
    /// replaced by what a file holds, dropping one the file already has.
    fn rebase_pending(&mut self) {
        let ending = self.pending_line_ending.map(|(_, to)| to);
        self.set_pending_line_ending(ending);
        let encoding = self.pending_encoding.map(|(_, to)| to);
        self.set_pending_encoding(encoding);
    }

    /// Changes the line ending as one undoable step of `origin`: undo
    /// returns the previous ending, redo sets this one again. Returns
    /// `None`, recording nothing, if the buffer already has it.
    pub fn change_line_ending(
        &mut self,
        line_ending: LineEnding,
        origin: Origin,
    ) -> Option<TransactionId> {
        if self.line_ending == line_ending {
            return None;
        }
        self.history_revision += 1;
        self.close_open_transaction();
        self.discard_redos(&origin);
        let id = self.next_transaction_id();
        *self.history_bytes.entry(origin.clone()).or_default() += ENTRY_OVERHEAD;
        let at_unix_ms = self.now();
        self.history.push_back(HistoryEntry::new(
            id,
            at_unix_ms,
            origin.clone(),
            Vec::new(),
            Some((self.line_ending, line_ending)),
        ));
        self.make_node(self.history.len() - 1);
        self.line_ending = line_ending;
        self.pending_line_ending = None;
        self.trim_history(&origin, None);
        Some(id)
    }

    /// Follows the entry at `ix` being undone or redone: sets the line
    /// ending it changed.
    fn note_line_ending(&mut self, ix: usize, applied: bool) {
        if let Some((before, after)) = self.history[ix].line_ending {
            self.line_ending = if applied { after } else { before };
        }
    }

    /// Whether the text, line ending or encoding differs from the last
    /// save, or the buffer holds a restored backup (see
    /// [`Buffer::from_backup`]). Undoing or retyping back to the saved text
    /// makes the buffer clean again.
    pub fn is_dirty(&self) -> bool {
        self.dirty
            || self.line_ending != self.saved_line_ending
            || self.encoding != self.saved_encoding
            || self.restore.as_ref().is_some_and(|restore| restore.applied)
            || self.unsaved
    }

    /// Makes the buffer dirty whatever its text, until the next save: for
    /// the text of a file that doesn't exist yet, which may be empty. Undo
    /// and redo don't clear it.
    pub fn mark_unsaved(&mut self) {
        self.unsaved = true;
    }

    /// Widens `changed_since_save` to cover `batch`, an edit just applied.
    fn note_batch(&mut self, edits: &[Edit]) {
        let (Some(first), Some(last)) = (edits.first(), edits.last()) else {
            return;
        };
        let old = first.old.start..last.old.end;
        let new_end = last.new.end;
        let delta = new_end as isize - old.end as isize;
        self.changed_since_save = Some(match self.changed_since_save.take() {
            None => old.start..new_end,
            Some(h) => {
                let end = (h.end.max(old.end) as isize + delta) as usize;
                h.start.min(old.start)..end
            }
        });
    }

    /// Recomputes `dirty` once all of an operation's batches are noted. A
    /// length change is dirty without comparing; otherwise only the changed
    /// region is compared.
    fn refresh_dirty(&mut self) {
        if self.len() != self.saved_text.len() {
            self.dirty = true;
            return;
        }
        let equal = match &self.changed_since_save {
            None => true,
            Some(r) => chunks_equal(
                self.snapshot.text.chunks_in_range(r.clone()),
                self.saved_text.chunks_in_range(r.clone()),
            ),
        };
        if equal {
            self.dirty = false;
            self.changed_since_save = None;
            // Drop the pre-save leaves.
            self.saved_text = self.snapshot.text.clone();
        } else {
            self.dirty = true;
        }
    }

    /// The encoding [`Buffer::write_to`] writes in: the one the file was read
    /// in, or UTF-8 without a BOM.
    pub fn encoding(&self) -> FileEncoding {
        self.encoding
    }

    /// Has the next save write in `encoding`, BOM included. The buffer
    /// needs saving until then, unless `encoding` is the one it was saved
    /// in (see [`Buffer::is_dirty`]). A save refuses text the encoding
    /// can't represent, leaving the buffer as it is, still in `encoding`;
    /// check first with [`SaveSnapshot::in_encoding`].
    pub fn set_encoding(&mut self, encoding: FileEncoding) {
        self.encoding = encoding;
    }

    /// Writes the text with the buffer's line endings in its encoding, as
    /// [`SaveSnapshot::write_to`] does, refusing as it does. Call
    /// [`Buffer::did_save`] once it's safely on disk.
    pub fn write_to(&self, out: impl std::io::Write) -> std::io::Result<()> {
        self.save_snapshot().write_to(out)
    }

    /// What saving now would write, to write on another thread. O(1).
    pub fn save_snapshot(&self) -> SaveSnapshot {
        let edited = self.dirty || self.unsaved;
        let line_ending = (self.pending_line_ending)
            .filter(|&(from, _)| edited && from == self.line_ending)
            .map(|(_, to)| to);
        let encoding = (self.pending_encoding)
            .filter(|&(from, _)| edited && from == self.encoding)
            .map(|(_, to)| to);
        SaveSnapshot {
            buffer: self.id(),
            version: self.version(),
            text: self.snapshot.text.clone(),
            line_ending: line_ending.unwrap_or(self.line_ending),
            encoding: encoding.unwrap_or(self.encoding),
            replaced_on_read: self.replaced_on_read.then_some(self.encoding),
            write_mark: self.write_mark(),
            write_revision: self.history_revision,
        }
    }

    /// The file as it was when last read, reloaded or saved: `None` when
    /// it was missing, or when that isn't known (see
    /// [`Buffer::disk_stamp_known`]).
    pub fn disk_stamp(&self) -> Option<DiskStamp> {
        self.disk_stamp.flatten()
    }

    /// Whether the buffer knows the file it was read from or saved to, as
    /// [`Buffer::from_file`], [`Buffer::set_disk_stamp`], a save or a
    /// reload tell it, even if the file was missing. One made from
    /// text or a reader doesn't.
    pub fn disk_stamp_known(&self) -> bool {
        self.disk_stamp.is_some()
    }

    /// Records the file the text was read from as `stamp`, or as missing.
    pub fn set_disk_stamp(&mut self, stamp: Option<DiskStamp>) {
        self.disk_stamp = Some(stamp);
    }

    /// Records that the current text is on disk. A save-as goes through
    /// here; see [`Buffer::reload`] for reading the file again. The save
    /// is one of [`Buffer::history_writes`].
    pub fn did_save(&mut self) {
        let mark = self.write_mark();
        self.note_write(mark, self.history_revision);
        self.mark_saved();
        self.rebase_pending();
    }

    /// Marks the current text as the file's, as a save or a reload does.
    fn mark_saved(&mut self) {
        self.saved_text = self.snapshot.text.clone();
        self.saved_line_ending = self.line_ending;
        self.saved_encoding = self.encoding;
        self.restore = None;
        self.unsaved = false;
        self.changed_since_save = None;
        self.dirty = false;
        self.saved_version = self.version();
        self.emit(BufferEvent::Saved {
            version: self.saved_version,
        });
    }

    /// Records that `snapshot`, taken from this buffer, is on disk as the
    /// file `stamp` describes. Edits made since it leave the buffer dirty
    /// until they're undone, or retyped back to the snapshot's text.
    pub fn did_save_snapshot(&mut self, snapshot: &SaveSnapshot, stamp: Option<DiskStamp>) {
        debug_assert_eq!(snapshot.buffer, self.id(), "another buffer's snapshot");
        self.note_write(snapshot.write_mark.clone(), snapshot.write_revision);
        // A pending format the snapshot wrote is the file's now.
        if self.pending_line_ending.map(|(_, to)| to) == Some(snapshot.line_ending) {
            self.pending_line_ending = None;
            self.line_ending = snapshot.line_ending;
        }
        if self.pending_encoding.map(|(_, to)| to) == Some(snapshot.encoding) {
            self.pending_encoding = None;
            self.encoding = snapshot.encoding;
        }
        if snapshot.version == self.version() {
            self.mark_saved();
            self.saved_line_ending = snapshot.line_ending;
            self.saved_encoding = snapshot.encoding;
        } else {
            self.saved_text = snapshot.text.clone();
            self.saved_line_ending = snapshot.line_ending;
            self.saved_encoding = snapshot.encoding;
            self.saved_version = snapshot.version;
            self.restore = None;
            self.unsaved = false;
            self.changed_since_save = Some(0..self.len());
            self.refresh_dirty();
            self.emit(BufferEvent::Saved {
                version: snapshot.version,
            });
        }
        self.disk_stamp = Some(stamp);
    }

    /// Replaces the text with `file`'s, read from disk, as one transaction
    /// of `origin`, so undo takes the reload back. The edit covers only the
    /// part that differs, so anchors before and after it keep their places.
    /// Adopts the file's encoding and line ending, then marks the buffer
    /// saved, as of `stamp`. Text equal to the file's makes no edit but is
    /// still marked saved.
    ///
    /// The reload never joins an open transaction. One of another origin is
    /// set aside meanwhile. One of `origin` is split: it closes before the
    /// reload, and a new one, as deeply nested, opens after it, so edits
    /// that follow come after the reload in undo order; the matching
    /// [`Buffer::end_transaction`]s close the new one.
    ///
    /// The text has no author after, even where the file's equals it. An
    /// undo of the reload gives the text it replaced back to who wrote it, as
    /// any undo does, and a redo leaves it with none again; the text outside
    /// that, which equals the file's, stays with none. Undoing an older
    /// transaction still gives back the spans it replaced.
    pub fn reload(
        &mut self,
        file: DecodedFile,
        stamp: Option<DiskStamp>,
        origin: Origin,
    ) -> Option<TransactionId> {
        let (old, new) = differing_ranges(&self.snapshot.text, &file.text);
        let id = if old.is_empty() && new.is_empty() {
            None
        } else {
            let new_text = file.text.slice_to_string(new);
            let split = match self.open.take() {
                Some(open) if open.origin == origin => {
                    self.finish_transaction(open.id);
                    Some(open.depth)
                }
                open => {
                    self.open = open;
                    None
                }
            };
            let id = self.with_authoring(None, |buffer| {
                buffer
                    .with_transaction_aside(|buffer| buffer.edit([(old, new_text)], origin.clone()))
            });
            if let Some(depth) = split {
                self.start_transaction(origin);
                if let Some(open) = &mut self.open {
                    open.depth = depth;
                }
            }
            id
        };
        // After the edit, which kept the authors of what it replaced for
        // undo, and before the save marks the text as the file's.
        self.provenance.clear(self.snapshot.text.len());
        self.line_ending = file.line_ending;
        self.encoding = file.encoding;
        self.replaced_on_read = file.replaced;
        self.mark_saved();
        self.rebase_pending();
        self.disk_stamp = Some(stamp);
        id
    }

    /// Caps each origin's undo history at `bytes`, counting each batch's old
    /// and new text plus the bookkeeping it holds (its edits, text handles
    /// and entry), so a long run of tiny edits is bounded too.
    /// Once a transaction closes, that origin's oldest transactions are
    /// dropped, and can no longer be undone or redone, until it's under the
    /// cap. The newest is always kept, however large. The edit log is
    /// unaffected; see [`Buffer::compact_log`].
    pub fn set_history_limit(&mut self, bytes: usize) {
        self.history_limit = bytes;
        let origins: Vec<Origin> = self.history_bytes.keys().cloned().collect();
        for origin in origins {
            self.trim_history(&origin, None);
        }
    }

    pub fn history_limit(&self) -> usize {
        self.history_limit
    }

    /// Bytes `origin`'s undo history is charged: its batches' old and new
    /// text plus their bookkeeping, undone batches included.
    pub fn history_bytes(&self, origin: &Origin) -> usize {
        self.history_bytes.get(origin).copied().unwrap_or(0)
    }

    /// [`Buffer::history_bytes`] summed over every origin: what the undo
    /// history holds in all. The text in it is exact; the bookkeeping is
    /// charged at a measured size a batch, edit and entry.
    pub fn history_bytes_total(&self) -> usize {
        self.history_bytes.values().sum()
    }

    /// Makes `clock` the source of the times history entries are given
    /// from now on (see [`Buffer::history_times`]): milliseconds since the
    /// Unix epoch. The system's clock is the default.
    pub fn set_clock(&mut self, clock: impl Fn() -> u64 + Send + Sync + 'static) {
        self.clock = Arc::new(clock);
    }

    fn now(&self) -> u64 {
        (self.clock)()
    }

    /// A number that changes whenever the undo history or the place in it
    /// does: a change recorded (or added to a transaction), an undo, a
    /// redo, a line ending changed as a step, or transactions dropped. Saves
    /// don't change it. Undoing and redoing back to the same state gives a
    /// new number, even when the text's [`Buffer::version`] stays (a
    /// line-ending step's).
    pub fn history_revision(&self) -> u64 {
        self.history_revision
    }

    /// The transactions of the origins `filter` matches that undo and redo
    /// can reach, with when each was made: first the applied ones, oldest
    /// first, then the undone ones in the order redo reapplies them. An
    /// open transaction that hasn't changed anything yet isn't one.
    ///
    /// Only each origin's current branch counts (see
    /// [`Buffer::undo_tree`]): for one origin, the applied ones are the
    /// steps undo takes back, newest first, and the undone ones those redo
    /// takes forward. Abandoned branches are left out.
    pub fn history_times(&self, filter: impl Fn(&Origin) -> bool) -> Vec<HistoryTime> {
        let time = |entry: &HistoryEntry| HistoryTime {
            transaction: entry.id,
            at_unix_ms: entry.at_unix_ms,
            undone: entry.undone.is_some(),
        };
        let on = self.branch_flags();
        let reachable: Vec<&HistoryEntry> = (self.history.iter().zip(&on))
            .filter(|(entry, on)| **on && filter(&entry.origin) && self.reachable(entry))
            .map(|(entry, _)| entry)
            .collect();
        let mut undone: Vec<&HistoryEntry> = reachable
            .iter()
            .copied()
            .filter(|entry| entry.undone.is_some())
            .collect();
        // Redo reapplies the most recently undone first.
        undone.sort_by_key(|entry| {
            std::cmp::Reverse(entry.undone.as_ref().map_or(0, |undone| undone.at))
        });
        reachable
            .iter()
            .copied()
            .filter(|entry| entry.undone.is_none())
            .chain(undone)
            .map(time)
            .collect()
    }

    /// The saves ([`Buffer::did_save`] and [`Buffer::did_save_snapshot`],
    /// not a reload) whose text undo and redo can still reach, as far as the
    /// changes of the origins `filter` matches go, oldest first, of the
    /// newest 256. For one origin, undoing or redoing until the save's
    /// [`HistoryWrite::transaction`] is its newest applied one (none at
    /// all for `None`) gives the text as it was saved; in a tree where undo
    /// took a node back from under a later one ([`UndoNode::with`]), the
    /// transaction is that of the saved state's node, which
    /// [`Buffer::undo_to`] reaches, and for a save made while the text was
    /// no state of the tree, the newest applied, as ever, with the
    /// transactions then applied making its state.
    ///
    /// A save is left out once that can't be: a transaction it had applied
    /// is off the current branch (a newer change abandoned it as a redo;
    /// [`Buffer::undo_tree`] still marks the save on its node), or one in
    /// the state saved (its newest's path, not by transaction order) gained
    /// a batch after it (an open transaction, or
    /// [`Buffer::edit_in`]), or the history limit or
    /// [`Buffer::compact_log`] dropped one of the origin's current-branch
    /// transactions since.
    pub fn history_writes(&self, filter: impl Fn(&Origin) -> bool) -> Vec<HistoryWrite> {
        let on = self.branch_flags();
        self.writes
            .iter()
            .filter_map(|write| {
                let matching: Vec<&OriginMark> = (write.origins.iter())
                    .filter(|mark| filter(&mark.origin))
                    .collect();
                // An origin the save has no mark for had no history then.
                let unmarked_dropped = self.dropped.iter().any(|(origin, &dropped)| {
                    dropped > 0
                        && filter(origin)
                        && !matching.iter().any(|mark| mark.origin == *origin)
                });
                let reached = matching.iter().all(|mark| self.still_reaches(mark, &on));
                (reached && !unmarked_dropped).then(|| HistoryWrite {
                    number: write.number,
                    transaction: matching.iter().filter_map(|mark| mark.newest).max(),
                })
            })
            .collect()
    }

    /// Whether undo and redo still reach the history `mark` saw: its newest
    /// transaction is on the current branch (`on`, from
    /// [`Buffer::branch_flags`]), as are the same batches up to it; for a
    /// save between states, every transaction then applied is.
    fn still_reaches(&self, mark: &OriginMark, on: &[bool]) -> bool {
        let dropped = self.dropped.get(&mark.origin).copied().unwrap_or(0);
        let on_branch = |id: &TransactionId| {
            (self.history.iter().zip(on)).any(|(entry, on)| *on && entry.id == *id)
        };
        dropped == mark.dropped
            && mark.newest.is_none_or(|newest| {
                on_branch(&newest)
                    && match &mark.between {
                        Some(ids) => {
                            ids.iter().all(on_branch) && self.batches_of(ids) == mark.batches
                        }
                        None => {
                            self.batches_through(&mark.origin, Some(newest), on) == mark.batches
                        }
                    }
            })
    }

    /// How many batches the transactions `ids` hold, applied or undone.
    fn batches_of(&self, ids: &[TransactionId]) -> usize {
        (self.history.iter())
            .filter(|entry| ids.contains(&entry.id))
            .map(|entry| {
                (entry.undone.as_ref()).map_or(entry.batches.len(), |undone| undone.batches.len())
            })
            .sum()
    }

    /// How many batches the state `newest` leaves holds, applied or
    /// undone: the transactions of `origin` in the tree's state of its node
    /// ([`Buffer::state_of`]), or for an entry that isn't a node, those on
    /// the current branch (`on`) up to it in the history.
    fn batches_through(
        &self,
        origin: &Origin,
        newest: Option<TransactionId>,
        on: &[bool],
    ) -> usize {
        let Some(newest) = newest else {
            return 0;
        };
        let Some(at) = (self.history.iter()).rposition(|entry| entry.id == newest) else {
            return 0;
        };
        let state = (self.history[at].seq > 0)
            .then(|| self.state_of(origin, self.history[at].seq))
            .flatten();
        (self.history.iter().enumerate().zip(on))
            .filter(|((ix, entry), on)| {
                entry.origin == *origin
                    && match &state {
                        Some(state) => entry.seq > 0 && state.contains(&entry.seq),
                        None => **on && *ix <= at,
                    }
            })
            .map(|((_, entry), _)| entry)
            .map(|entry| {
                entry
                    .undone
                    .as_ref()
                    .map_or(entry.batches.len(), |undone| undone.batches.len())
            })
            .sum()
    }

    /// The user's undo history, to keep on disk ([`undo_store`]): of the
    /// current branches (see [`Buffer::undo_tree`]), the newest run of
    /// [`Origin::User`] entries, back to the newest entry of
    /// another origin or the first that no longer undoes cleanly, then the
    /// undone ones redo would reapply, as far as they redo cleanly. Entries
    /// that change no text (a line-ending change, an empty restore) are left
    /// out. At most [`MAX_ENTRIES`] entries and [`MAX_BYTES`] of edits are
    /// kept: the undone ones first, as far as redo would reach, then the
    /// applied ones newest first, so the oldest drop. `None` when that leaves
    /// none.
    ///
    /// Each entry's edits are as undo and redo would apply them now, in the
    /// text before each batch: an entry's carets aren't kept.
    pub fn export_undo(&self) -> Option<UndoRecord> {
        let on = self.branch_flags();
        let entries: Vec<&HistoryEntry> = (self.history.iter().zip(&on))
            .filter(|(entry, on)| **on && self.reachable(entry) && !entry.batches.is_empty())
            .map(|(entry, _)| entry)
            .collect();
        let is_user = |entry: &HistoryEntry| entry.origin == Origin::User;
        let mut tail = entries.len();
        while tail > 0 && is_user(entries[tail - 1]) && entries[tail - 1].undone.is_some() {
            tail -= 1;
        }
        let mut head = tail;
        while head > 0 && is_user(entries[head - 1]) && entries[head - 1].undone.is_none() {
            head -= 1;
        }

        let mut room = (MAX_ENTRIES, MAX_BYTES);
        let mut fits = |entry: &UndoEntry| {
            let bytes = entry.bytes();
            let fits = room.0 > 0 && bytes <= room.1;
            if fits {
                room = (room.0 - 1, room.1 - bytes);
            }
            fits
        };

        // Redone in the order redo would, from the text as it is.
        let mut redone = Vec::new();
        let mut state = self.snapshot.clone();
        let mut runs = self.provenance.settled();
        for entry in &entries[tail..] {
            let undone = entry.undone.as_ref().expect("the tail is undone");
            let Ok(produced) = revert(&mut state, &mut runs, &undone.batches) else {
                break;
            };
            let batches: Vec<UndoBatch> = (produced.iter())
                .map(|(batch, _)| forward_batch(batch))
                .collect();
            let record = UndoEntry {
                at_unix_ms: entry.at_unix_ms,
                undone: true,
                batches,
            };
            if record.batches.is_empty() {
                continue;
            }
            if !fits(&record) {
                break;
            }
            redone.push(record);
        }

        // Undone newest first, from the text as it is.
        let mut kept = Vec::new();
        let mut state = self.snapshot.clone();
        let mut runs = self.provenance.settled();
        for entry in entries[head..tail].iter().rev() {
            let Ok(produced) = revert(&mut state, &mut runs, &entry.batches) else {
                break;
            };
            // Each inverse batch reversed, last first, applies the entry.
            let batches: Vec<UndoBatch> = (produced.iter().rev())
                .map(|(batch, _)| inverse_batch(batch))
                .collect();
            let record = UndoEntry {
                at_unix_ms: entry.at_unix_ms,
                undone: false,
                batches,
            };
            if record.batches.is_empty() {
                continue;
            }
            if !fits(&record) {
                break;
            }
            kept.push(record);
        }
        kept.reverse();
        kept.extend(redone);
        (!kept.is_empty()).then(|| UndoRecord {
            text_hash: text_hash(&self.snapshot.text),
            text_len: self.len() as u64,
            entries: kept,
        })
    }

    /// Gives the buffer `record`'s history, as [`Buffer::export_undo`] took
    /// it from a buffer whose text was this one's, so undo and redo walk it
    /// as they walked that one's: its entries are [`Origin::User`]'s, keeping
    /// their times, the undone ones redoable. Fails, changing nothing, with
    /// [`UndoImportError::Stale`] if the text's [`text_hash`] or length isn't
    /// the record's, [`UndoImportError::Edited`] if the buffer has history of
    /// its own (an open transaction that has changed nothing is not: the
    /// history goes in beneath it, which stays open), and [`UndoImportError::Invalid`] if the record's edits don't
    /// apply to its text.
    ///
    /// The history is rebuilt by real edits, which subscribers see: the text
    /// is taken back to where the history starts, the entries reapplied and
    /// the undone ones undone, so it ends as it began, as clean as it was.
    /// Anchors in the text the history changed may move. The text keeps no
    /// author, as when it was read. The buffer's history limit
    /// ([`Buffer::set_history_limit`]) applies once the history is whole:
    /// it drops the oldest entries, never changing the text.
    pub fn import_undo(&mut self, record: UndoRecord) -> Result<(), UndoImportError> {
        if record.text_len != self.len() as u64
            || record.text_hash != text_hash(&self.snapshot.text)
        {
            return Err(UndoImportError::Stale);
        }
        // An open transaction that has changed nothing doesn't count as an
        // edit: the history goes in beneath it, which stays open on top.
        let held = match &self.open {
            None if self.history.is_empty() => None,
            Some(open)
                if self.history.len() == 1
                    && self.history[0].id == open.id
                    && self.history[0].batches.is_empty()
                    && self.history[0].undone.is_none()
                    && self.history[0].line_ending.is_none() =>
            {
                Some(())
            }
            _ => return Err(UndoImportError::Edited),
        };
        let applied = record
            .entries
            .iter()
            .take_while(|entry| !entry.undone)
            .count();
        let (done, undone) = record.entries.split_at(applied);
        if undone.iter().any(|entry| !entry.undone)
            || (record.entries.iter()).any(|entry| {
                entry.batches.is_empty() || entry.batches.iter().any(|b| b.edits.is_empty())
            })
        {
            return Err(UndoImportError::Invalid);
        }
        // The saves made at the text as it is: the record's current state
        // is that text, so they're at its node (or root) once it's rebuilt.
        // A save at any other text is at no state the record is known to
        // have.
        let here = self.write_mark();
        let saved_here: Vec<u64> = (self.writes.iter())
            .filter(|write| {
                write.origins.len() == here.len()
                    && (write.origins.iter()).all(|mark| here.contains(mark))
            })
            .map(|write| write.number)
            .collect();
        let mut base = self.snapshot.text.clone();
        for batch in done
            .iter()
            .rev()
            .flat_map(|entry| entry.batches.iter().rev())
        {
            unapply(&mut base, batch)?;
        }
        let mut ahead = self.snapshot.text.clone();
        for batch in undone.iter().flat_map(|entry| &entry.batches) {
            reapply(&mut ahead, batch)?;
        }

        // No entry is trimmed while the history is rebuilt and the undone
        // ones undone, which would leave an entry's text behind; the limit
        // applies once it's whole, dropping only entries, never text.
        let limit = std::mem::replace(&mut self.history_limit, usize::MAX);
        let held = held.and_then(|()| {
            let open = self.open.take()?;
            let entry = self.history.pop_back()?;
            Some((open, entry))
        });
        self.with_authoring(None, |buffer| {
            let (old, new) = differing_ranges(&buffer.snapshot.text, &base);
            if !old.is_empty() || !new.is_empty() {
                buffer.edit([(old, base.slice_to_string(new))], Origin::User);
            }
            buffer.history.clear();
            buffer.history_bytes.clear();
            buffer.redoable.clear();
            // The trees start again from the record, but change numbers
            // given out are never reused.
            for tree in buffer.trees.values_mut() {
                *tree = OriginTree {
                    last: tree.last,
                    ..OriginTree::default()
                };
            }
            buffer.history_revision += 1;
            for entry in &record.entries {
                buffer.start_transaction(Origin::User);
                for batch in &entry.batches {
                    let edits = (batch.edits.iter())
                        .map(|edit| (edit.range.clone(), edit.new_text.as_str()));
                    buffer.edit(edits, Origin::User);
                }
                if let Some(id) = buffer.end_transaction()
                    && let Some(made) = buffer.history.iter_mut().rfind(|made| made.id == id)
                {
                    made.at_unix_ms = entry.at_unix_ms;
                }
            }
            for _ in undone {
                let undid = buffer.undo(|origin| *origin == Origin::User);
                debug_assert!(matches!(undid, Ok(Some(_))), "an imported entry undoes");
                if !matches!(undid, Ok(Some(_))) {
                    break;
                }
            }
            // The saves at this text are at each origin's current state:
            // the user's newest applied entry, every other origin's root.
            let revision = buffer.history_revision;
            let current = (buffer.history.iter_mut())
                .rfind(|entry| entry.origin == Origin::User && entry.seq > 0 && entry.applied());
            let user_node = current.is_some();
            if let Some(entry) = current {
                entry.saves = (saved_here.iter())
                    .map(|&number| (number, revision))
                    .collect();
            }
            for (origin, tree) in &mut buffer.trees {
                if !(user_node && *origin == Origin::User) {
                    tree.root_saves = saved_here.clone();
                }
            }
        });
        self.set_history_limit(limit);
        if let Some((open, entry)) = held {
            *self.history_bytes.entry(entry.origin.clone()).or_default() += ENTRY_OVERHEAD;
            self.history.push_back(entry);
            self.open = Some(open);
        }
        debug_assert_eq!(self.len() as u64, record.text_len, "the text is as it was");
        Ok(())
    }

    /// Whether undo or redo can reach `entry`: all can but an open
    /// transaction that hasn't changed anything yet, which closing drops.
    fn reachable(&self, entry: &HistoryEntry) -> bool {
        !entry.batches.is_empty()
            || entry.undone.is_some()
            || entry.line_ending.is_some()
            || self.open.as_ref().is_none_or(|open| open.id != entry.id)
    }

    /// The history as it is now, for a save.
    fn write_mark(&self) -> Arc<[OriginMark]> {
        let mark = |origin: &Origin, dropped: u64| OriginMark {
            origin: origin.clone(),
            newest: None,
            batches: 0,
            dropped,
            between: None,
        };
        let mut marks: Vec<OriginMark> = (self.dropped.iter())
            .map(|(origin, &dropped)| mark(origin, dropped))
            .collect();
        let on = self.branch_flags();
        let entries = (self.history.iter().zip(&on))
            .filter(|(entry, on)| **on && self.reachable(entry))
            .map(|(entry, _)| entry);
        for entry in entries {
            let ix = match marks.iter().position(|mark| mark.origin == entry.origin) {
                Some(ix) => ix,
                None => {
                    marks.push(mark(&entry.origin, 0));
                    marks.len() - 1
                }
            };
            if entry.undone.is_none() {
                marks[ix].newest = Some(entry.id);
            }
        }
        for mark in &mut marks {
            // In a late tree the newest applied in the history needn't be
            // the state's newest change: name the current state's node. If
            // what's applied is no state at all, keep the newest applied, as
            // undo and redo reach it, and the transactions applied.
            if self.trees.get(&mark.origin).is_some_and(|tree| tree.late) {
                let current = self.current_seq(&mark.origin);
                let state = self.state_of(&mark.origin, current).unwrap_or_default();
                let applied: Vec<&HistoryEntry> = (self.history.iter())
                    .filter(|entry| entry.origin == mark.origin && entry.seq > 0 && entry.applied())
                    .collect();
                if applied.len() == state.len()
                    && applied.iter().all(|entry| state.contains(&entry.seq))
                {
                    mark.newest = (applied.iter())
                        .find(|entry| entry.seq == current)
                        .map(|entry| entry.id);
                } else {
                    let ids: Arc<[TransactionId]> = applied.iter().map(|entry| entry.id).collect();
                    mark.batches = self.batches_of(&ids);
                    mark.between = Some(ids);
                    continue;
                }
            }
            mark.batches = self.batches_through(&mark.origin, mark.newest, &on);
        }
        marks.into()
    }

    fn note_write(&mut self, origins: Arc<[OriginMark]>, revision: u64) {
        self.writes_made += 1;
        let number = self.writes_made;
        let note = |saves: &mut Vec<(u64, u64)>| {
            if saves.len() == MAX_WRITES {
                saves.remove(0);
            }
            saves.push((number, revision));
        };
        // The save is at each origin's newest applied transaction then, or
        // at its root, or for an origin whose text was no state of its tree
        // then, on none.
        let mut at: HashSet<TransactionId> = HashSet::new();
        let mut at_root: Vec<Origin> = Vec::new();
        for origin in self.trees.keys() {
            match origins.iter().find(|mark| mark.origin == *origin) {
                Some(OriginMark {
                    between: Some(_), ..
                }) => {}
                Some(OriginMark {
                    newest: Some(id), ..
                }) => {
                    at.insert(*id);
                }
                _ => at_root.push(origin.clone()),
            }
        }
        for origin in at_root {
            if let Some(tree) = self.trees.get_mut(&origin) {
                if tree.root_saves.len() == MAX_WRITES {
                    tree.root_saves.remove(0);
                }
                tree.root_saves.push(number);
            }
        }
        if !at.is_empty() {
            for entry in &mut self.history {
                if entry.seq > 0 && at.contains(&entry.id) {
                    note(&mut entry.saves);
                }
            }
        }
        if self.writes.len() == MAX_WRITES {
            self.writes.pop_front();
        }
        self.writes.push_back(WriteMark {
            number: self.writes_made,
            origins,
        });
    }

    /// Drops edit-log entries below `floor` (clamped to the current version),
    /// which the caller promises no live anchor, snapshot or `edits_since`
    /// cursor still needs: the buffer can't see those, so whoever holds them
    /// picks the floor, typically the oldest version among them after
    /// [refreshing](BufferSnapshot::refresh) anchors. Version numbers don't
    /// change, and snapshots taken earlier keep their own log.
    ///
    /// Transactions with a batch below the floor, applied or undone, on the
    /// current branch or an abandoned one, are dropped from the history,
    /// with what [`Buffer::undo_tree`] can't keep without them: an
    /// abandoned branch forking at or before a dropped current-branch
    /// transaction, and an abandoned node's descendants. An open
    /// transaction is kept, but undoing it
    /// fails with [`UndoError::Conflict`]. So does undoing or redoing a kept
    /// transaction whose batches derive, through earlier undos and redos,
    /// from an edit below the floor.
    pub fn compact_log(&mut self, floor: Version) {
        // Batches waiting in the provenance hold their edits like the log does.
        self.provenance.settle();
        self.snapshot.log.compact(floor);
        let floor = self.snapshot.log.floor();
        let open = self.open.as_ref().map(|open| open.id);
        let drop = (self.history.iter())
            .map(|entry| {
                let undone = entry.undone.iter().flat_map(|undone| &undone.batches);
                Some(entry.id) != open
                    && !(entry.batches.iter().chain(undone)).all(|batch| batch.version > floor)
            })
            .collect();
        self.drop_entries(drop);
    }

    pub fn subscribe(&mut self) -> Subscription {
        let queue = Arc::new(Mutex::new(Vec::new()));
        self.subscribers.push(Arc::downgrade(&queue));
        Subscription(queue)
    }

    /// Applies `edits` atomically. Ranges are in the current coordinates and
    /// are clipped to the text; overlapping edits are merged. Returns `None`
    /// if nothing changed.
    pub fn edit<I, S>(&mut self, edits: I, origin: Origin) -> Option<TransactionId>
    where
        I: IntoIterator<Item = (Range<usize>, S)>,
        S: Into<Arc<str>>,
    {
        let text = &self.snapshot.text;
        let edits = edits
            .into_iter()
            .map(|(range, new_text)| (clip_range(text, range), normalize_newlines(new_text.into())))
            .collect();
        let mut batch = apply(&mut self.snapshot, edits, None)?;
        self.attribute(&mut batch, &origin);
        let id = self.record(origin.clone(), batch.clone());
        let text = self.snapshot.text.clone();
        self.note_batch(&batch.edits);
        self.refresh_dirty();
        self.emit_batch(id, &origin, EditKind::Edit, &batch, text);
        Some(id)
    }

    /// Applies `edits` as one more batch of the history entry `transaction`,
    /// open or closed, under that entry's origin. Undo and redo then treat the
    /// entry's batches as one unit. This is how a long-running edit (an AI
    /// stream) keeps one undo group while other origins edit, and hold their
    /// own open transactions, in between. The open transaction, of any origin,
    /// is left as it was: later edits of its origin still join it.
    ///
    /// Ranges are in the current coordinates, clipped as in [`Buffer::edit`].
    /// Returns `Ok(None)` if nothing changed. Fails with
    /// [`EditError::NoSuchTransaction`], changing nothing, if the entry is
    /// undone or no longer in the history.
    pub fn edit_in<I, S>(
        &mut self,
        transaction: TransactionId,
        edits: I,
    ) -> Result<Option<TransactionId>, EditError>
    where
        I: IntoIterator<Item = (Range<usize>, S)>,
        S: Into<Arc<str>>,
    {
        let origin = self
            .history
            .iter()
            .rfind(|entry| entry.id == transaction && entry.undone.is_none())
            .map(|entry| entry.origin.clone())
            .ok_or(EditError::NoSuchTransaction(transaction))?;
        let text = &self.snapshot.text;
        let edits = edits
            .into_iter()
            .map(|(range, new_text)| (clip_range(text, range), normalize_newlines(new_text.into())))
            .collect();
        let Some(mut batch) = apply(&mut self.snapshot, edits, None) else {
            return Ok(None);
        };
        self.attribute(&mut batch, &origin);
        self.charge_batch(&origin, &batch);
        let ix = (self.history.iter())
            .rposition(|entry| entry.id == transaction)
            .expect("entry checked above; charging drops nothing");
        self.grow_entry(ix, batch.clone());
        self.trim_history(&origin, Some(transaction));
        let text = self.snapshot.text.clone();
        self.note_batch(&batch.edits);
        self.refresh_dirty();
        self.emit_batch(transaction, &origin, EditKind::Edit, &batch, text);
        Ok(Some(transaction))
    }

    /// Applies edits computed against an older snapshot of this buffer, such
    /// as an AI proposal. Each range is mapped to the current text; if the
    /// text it covered has changed since `base`, nothing is applied and a
    /// conflict is returned. Text inserted at a range's edges since `base` is
    /// kept, not replaced.
    pub fn edit_from<I, S>(
        &mut self,
        base: &BufferSnapshot,
        edits: I,
        origin: Origin,
    ) -> Result<Option<TransactionId>, EditError>
    where
        I: IntoIterator<Item = (Range<usize>, S)>,
        S: Into<Arc<str>>,
    {
        if base.id != self.id()
            || base.version() > self.version()
            || base.version() < self.snapshot.oldest_version()
        {
            return Err(EditError::ForeignSnapshot);
        }
        let current = &self.snapshot;
        let mut mapped = Vec::new();
        for (index, (range, new_text)) in edits.into_iter().enumerate() {
            let range = clip_range(&base.text, range);
            let from = base.version();
            let start = current.map_offset(range.start, Bias::Right, from);
            let end = if range.is_empty() {
                start
            } else {
                current.map_offset(range.end, Bias::Left, from)
            };
            let expected = base.text.slice_to_string(range);
            if end < start || !current.text.range_eq(start..end, &expected) {
                return Err(EditError::Conflict { index });
            }
            mapped.push((start..end, new_text.into()));
        }
        Ok(self.edit(mapped, origin))
    }

    /// Groups subsequent edits with the same origin into one transaction,
    /// undone as a unit, until the matching [`Buffer::end_transaction`].
    /// Calls nest; edits from other origins get their own transactions.
    pub fn start_transaction(&mut self, origin: Origin) -> TransactionId {
        if let Some(open) = &mut self.open {
            debug_assert_eq!(
                open.origin, origin,
                "nested transaction with another origin"
            );
            open.depth += 1;
            return open.id;
        }
        let id = self.next_transaction_id();
        *self.history_bytes.entry(origin.clone()).or_default() += ENTRY_OVERHEAD;
        let at_unix_ms = self.now();
        self.history.push_back(HistoryEntry::new(
            id,
            at_unix_ms,
            origin.clone(),
            Vec::new(),
            None,
        ));
        self.open = Some(OpenTransaction {
            id,
            origin,
            depth: 1,
        });
        id
    }

    /// The transaction [`Buffer::start_transaction`] opened, until its
    /// matching [`Buffer::end_transaction`] (or an undo or redo) closes it.
    pub fn open_transaction(&self) -> Option<TransactionId> {
        self.open.as_ref().map(|open| open.id)
    }

    /// Runs `f` with any open transaction set aside, so its edits start
    /// transactions of their own even under the open one's origin, then
    /// restores it. The set-aside transaction is protected from history
    /// trimming meanwhile, so it comes back as the caller had it.
    pub fn with_transaction_aside<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        let open = self.open.take();
        let outer_aside = std::mem::replace(&mut self.aside, open.as_ref().map(|open| open.id));
        let result = f(self);
        self.aside = outer_aside;
        self.open = open;
        result
    }

    /// Closes the innermost open transaction. Returns its id once the
    /// outermost one closes, if it changed anything.
    pub fn end_transaction(&mut self) -> Option<TransactionId> {
        let open = self.open.as_mut()?;
        open.depth -= 1;
        if open.depth > 0 {
            return None;
        }
        let id = open.id;
        self.open = None;
        self.finish_transaction(id)
    }

    fn close_open_transaction(&mut self) {
        if let Some(open) = self.open.take() {
            self.finish_transaction(open.id);
        }
    }

    fn finish_transaction(&mut self, id: TransactionId) -> Option<TransactionId> {
        let origin = self.finish_untrimmed(id)?;
        self.trim_history(&origin, None);
        Some(id)
    }

    /// Closes transaction `id`, dropping it if it changed nothing, but
    /// leaves the history limit to the caller. Returns its origin if it's
    /// kept.
    fn finish_untrimmed(&mut self, id: TransactionId) -> Option<Origin> {
        let ix = self.history.iter().rposition(|entry| entry.id == id)?;
        if self.history[ix].batches.is_empty() {
            let entry = self.history.remove(ix).expect("index is in range");
            if let Some(held) = self.history_bytes.get_mut(&entry.origin) {
                *held -= ENTRY_OVERHEAD;
            }
            None
        } else {
            Some(self.history[ix].origin.clone())
        }
    }

    /// Undoes the most recent transaction whose origin matches `filter`.
    /// Returns `Ok(None)` if there is nothing to undo.
    pub fn undo(
        &mut self,
        filter: impl Fn(&Origin) -> bool,
    ) -> Result<Option<TransactionId>, UndoError> {
        self.close_open_transaction();
        let Some(ix) = self
            .history
            .iter()
            .rposition(|entry| entry.undone.is_none() && filter(&entry.origin))
        else {
            return Ok(None);
        };
        self.undo_at(ix).map(Some)
    }

    /// Undoes `origin`'s node `seq`, as [`Buffer::undo`] would undo it,
    /// for a walk ([`UndoPath`]) that takes its own steps. `Ok(None)` if
    /// `seq` isn't an applied node of the tree.
    pub fn undo_node(
        &mut self,
        origin: &Origin,
        seq: u64,
    ) -> Result<Option<TransactionId>, UndoError> {
        self.close_open_transaction();
        let Some(ix) = self
            .node_index(origin, seq)
            .filter(|&ix| self.history[ix].applied())
        else {
            return Ok(None);
        };
        self.undo_at(ix).map(Some)
    }

    /// The index of `origin`'s node `seq`.
    fn node_index(&self, origin: &Origin, seq: u64) -> Option<usize> {
        (seq > 0)
            .then(|| {
                (self.history.iter()).rposition(|entry| entry.origin == *origin && entry.seq == seq)
            })
            .flatten()
    }

    /// Undoes the applied entry at `ix`.
    fn undo_at(&mut self, ix: usize) -> Result<TransactionId, UndoError> {
        let mut state = self.snapshot.clone();
        let mut runs = self.provenance.settled();
        let entry = &self.history[ix];
        let (batches, texts): (Vec<_>, Vec<_>) = revert(&mut state, &mut runs, &entry.batches)
            .map_err(|()| UndoError::Conflict(entry.id))?
            .into_iter()
            .unzip();
        if let Some((_, after)) = entry.line_ending
            && self.line_ending != after
        {
            return Err(UndoError::Conflict(entry.id));
        }
        self.snapshot = state;
        self.provenance.set_settled(runs);
        self.undo_clock += 1;
        self.forget_redo_choice(ix);
        self.history_revision += 1;
        let entry = &mut self.history[ix];
        let added = batches_bytes(&batches);
        entry.undone = Some(Undone {
            batches: batches.clone(),
            at: self.undo_clock,
        });
        // Its parent's state is current now, and redo from there comes
        // back here.
        entry.chosen = true;
        let (id, origin) = (entry.id, entry.origin.clone());
        self.note_restore(id, false);
        self.note_line_ending(ix, false);
        *self.history_bytes.entry(origin.clone()).or_default() += added;
        *self.redoable.entry(origin.clone()).or_default() += 1;
        for batch in &batches {
            self.note_batch(&batch.edits);
        }
        self.refresh_dirty();
        for (batch, text) in batches.iter().zip(texts) {
            self.emit_batch(id, &origin, EditKind::Undo, batch, text);
        }
        Ok(id)
    }

    /// Redoes the most recently undone transaction whose origin matches
    /// `filter`, of those on each origin's current branch: the one redo
    /// from that origin's current state reapplies (see
    /// [`Buffer::undo_tree`]), or the one [`Buffer::set_redo_branch`] just
    /// chose. A new change from an origin leaves it none,
    /// as its redos become an abandoned branch; [`Buffer::set_redo_branch`]
    /// and [`Buffer::undo_to`] pick one again.
    pub fn redo(
        &mut self,
        filter: impl Fn(&Origin) -> bool,
    ) -> Result<Option<TransactionId>, UndoError> {
        self.close_open_transaction();
        let Some(ix) = self.redo_pick(filter) else {
            return Ok(None);
        };
        self.redo_at(ix).map(Some)
    }

    /// Redoes `origin`'s node `seq`, as [`Buffer::redo`] would redo it,
    /// for a walk ([`UndoPath`]) that takes its own steps, making it the
    /// branch redo takes from its parent's state, as
    /// [`Buffer::set_redo_branch`] does. `Ok(None)` if `seq` isn't an
    /// undone node of the tree.
    pub fn redo_node(
        &mut self,
        origin: &Origin,
        seq: u64,
    ) -> Result<Option<TransactionId>, UndoError> {
        self.close_open_transaction();
        let Some(ix) = self
            .node_index(origin, seq)
            .filter(|&ix| !self.history[ix].applied())
        else {
            return Ok(None);
        };
        let id = self.redo_at(ix)?;
        let parent = self.history[ix].parent;
        for entry in &mut self.history {
            if entry.origin == *origin
                && entry.parent == parent
                && entry.seq > 0
                && !entry.applied()
            {
                entry.chosen = false;
            }
        }
        self.history[ix].chosen = true;
        if let Some(tree) = self.trees.get_mut(origin) {
            tree.maybe_abandoned = true;
        }
        self.recount_redoable(origin);
        Ok(Some(id))
    }

    /// Redoes the undone entry at `ix`.
    fn redo_at(&mut self, ix: usize) -> Result<TransactionId, UndoError> {
        let mut state = self.snapshot.clone();
        let mut runs = self.provenance.settled();
        let entry = &self.history[ix];
        let undone = entry.undone.as_ref().expect("filtered on undone");
        let (batches, texts): (Vec<_>, Vec<_>) = revert(&mut state, &mut runs, &undone.batches)
            .map_err(|()| UndoError::Conflict(entry.id))?
            .into_iter()
            .unzip();
        if let Some((before, _)) = entry.line_ending
            && self.line_ending != before
        {
            return Err(UndoError::Conflict(entry.id));
        }
        self.snapshot = state;
        self.provenance.set_settled(runs);
        self.forget_redo_choice(ix);
        let entry = &mut self.history[ix];
        let removed = entry_bytes(entry);
        entry.undone = None;
        self.history_revision += 1;
        entry.batches = batches.clone();
        let added = entry_bytes(entry);
        let (id, origin) = (entry.id, entry.origin.clone());
        self.note_restore(id, true);
        self.note_line_ending(ix, true);
        let held = self.history_bytes.entry(origin.clone()).or_default();
        *held = *held - removed + added;
        if self.trees.get(&origin).is_some_and(|tree| tree.late) {
            // What it reapplied may have been off the branch.
            self.recount_redoable(&origin);
        } else if let Some(count) = self.redoable.get_mut(&origin) {
            *count = count.saturating_sub(1);
        }
        for batch in &batches {
            self.note_batch(&batch.edits);
        }
        self.refresh_dirty();
        for (batch, text) in batches.iter().zip(texts) {
            self.emit_batch(id, &origin, EditKind::Redo, batch, text);
        }
        Ok(id)
    }

    /// `origin`'s undo history as a tree: its transactions numbered in the
    /// order made, each the child of the state it was made from, with the
    /// current state and the branch redo takes. See [`crate::undo_tree`].
    pub fn undo_tree(&self, origin: &Origin) -> UndoTree {
        let mut tree = UndoTree::default();
        let ours =
            || (self.history.iter()).filter(|entry| entry.origin == *origin && entry.seq > 0);
        // When each state's text last changed: the newest batch gained by
        // a node on its path. A save from before then isn't at that state.
        let grown: HashMap<u64, (u64, u64, &[u64])> = ours()
            .map(|entry| {
                (
                    entry.seq,
                    (entry.parent, entry.grown_at, entry.with.as_slice()),
                )
            })
            .collect();
        let path_grown = |mut at: u64| {
            let mut newest = 0;
            let mut steps = 0;
            while let Some(&(parent, grown_at, with)) = grown.get(&at) {
                newest = newest.max(grown_at);
                for seq in with {
                    newest = newest.max(grown.get(seq).map_or(0, |&(_, grown_at, _)| grown_at));
                }
                at = parent;
                steps += 1;
                if steps > grown.len() {
                    break;
                }
            }
            newest
        };
        tree.current = self.current_seq(origin);
        for entry in ours() {
            let (inserted, removed) = (entry.batches.iter())
                .flat_map(|batch| batch.new_texts.iter().zip(&batch.old_texts))
                .fold((0, 0), |(inserted, removed), (new, old)| {
                    (inserted + new.len(), removed + old.len())
                });
            tree.nodes.push(UndoNode {
                seq: entry.seq,
                parent: entry.parent,
                transaction: entry.id,
                at_unix_ms: entry.at_unix_ms,
                inserted,
                removed,
                saves: {
                    let changed = path_grown(entry.seq);
                    (entry.saves.iter())
                        .filter(|&&(_, revision)| revision >= changed)
                        .map(|&(number, _)| number)
                        .collect()
                },
                with: entry.with.clone(),
            });
        }
        tree.redo = (self.redo_pick(|other| other == origin))
            .map(|ix| self.history[ix].seq)
            .filter(|&seq| seq > 0);
        tree.nodes.sort_by_key(|node| node.seq);
        if let Some(state) = self.trees.get(origin) {
            tree.last = state.last;
            tree.root_saves = state.root_saves.clone();
            tree.dropped = state.dropped;
        }
        tree
    }

    /// The text of `origin`'s state `seq` ([`UndoTree`]), as
    /// [`Buffer::undo_to`] would leave it, worked out on a copy: the buffer,
    /// its version, history and events don't change. `Ok(None)` if `seq`
    /// isn't a state of the tree; fails as `undo_to` would on a conflict.
    pub fn text_at(&self, origin: &Origin, seq: u64) -> Result<Option<Text>, UndoError> {
        Ok(self.plan_walk(origin, seq)?.map(|(_, text)| text))
    }

    /// The steps [`Buffer::undo_to`] takes to `origin`'s state `seq`,
    /// checked: `Ok(None)` if `seq` isn't a state of the tree, and the
    /// conflict `undo_to` would meet if a step can't be taken. For a caller
    /// that takes them itself, with [`Buffer::undo_node`] and
    /// [`Buffer::redo_node`].
    pub fn undo_path(&self, origin: &Origin, seq: u64) -> Result<Option<UndoPath>, UndoError> {
        Ok(self.plan_walk(origin, seq)?.map(|(path, _)| path))
    }

    /// Makes the branch through `child`, an undone child of `origin`'s
    /// current state, the one [`Buffer::redo`] reapplies from there,
    /// abandoning the one it reapplied before; the next redo of `origin`
    /// reapplies `child`, whatever other origins do in between (until
    /// `origin`'s own undo, redo or change). Changes no text. Refused with
    /// [`BranchError::NotAChild`] unless `child`'s parent is the current
    /// state.
    pub fn set_redo_branch(&mut self, origin: &Origin, child: u64) -> Result<(), BranchError> {
        let current = self.current_seq(origin);
        let is_child = |entry: &HistoryEntry| {
            entry.origin == *origin && entry.seq > 0 && entry.parent == current && !entry.applied()
        };
        let Some(ix) =
            (self.history.iter()).rposition(|entry| is_child(entry) && entry.seq == child)
        else {
            return Err(BranchError::NotAChild(child));
        };
        for entry in &mut self.history {
            if is_child(entry) {
                entry.chosen = entry.seq == child;
            }
        }
        self.history_revision += 1;
        let id = self.history[ix].id;
        if let Some(tree) = self.trees.get_mut(origin) {
            tree.maybe_abandoned = true;
            tree.redo_next = Some(id);
        }
        self.recount_redoable(origin);
        Ok(())
    }

    /// Takes `origin`'s history to its state `seq` ([`UndoTree`]): undoes
    /// its transactions up to the common ancestor of that state and the
    /// current one, then redoes those down to `seq`, choosing each redo's
    /// branch (see [`UndoPath`] for a tree with a late node), so [`Buffer::undo`] and [`Buffer::redo`] walk that branch
    /// after (as nvim's `:undo N`). Returns each step's transaction and
    /// kind, in order; `Ok(None)` if `seq` isn't a state of the tree.
    ///
    /// Atomic: every step is checked on a copy first, so if any would meet
    /// a conflict ([`UndoError::Conflict`], as [`Buffer::undo`] and
    /// [`Buffer::redo`] would) nothing changes, not even an open
    /// transaction, which a walk closes as undo does only once it's sure
    /// to go through. The history limit applies after the walk.
    #[allow(clippy::type_complexity)]
    pub fn undo_to(
        &mut self,
        origin: &Origin,
        seq: u64,
    ) -> Result<Option<Vec<(TransactionId, EditKind)>>, UndoError> {
        let Some(walk) = self.begin_undo_to(origin, seq)? else {
            return Ok(None);
        };
        let path = walk.path.clone();
        let mut steps = Vec::with_capacity(path.undo.len() + path.redo.len());
        for seq in path.undo {
            let Some(id) = self.undo_node(origin, seq)? else {
                debug_assert!(false, "a planned undo of {seq} has nothing to undo");
                break;
            };
            steps.push((id, EditKind::Undo));
        }
        for seq in path.redo {
            let Some(id) = self.redo_node(origin, seq)? else {
                debug_assert!(false, "a planned redo of {seq} has nothing to redo");
                break;
            };
            steps.push((id, EditKind::Redo));
        }
        self.end_undo_to(walk);
        Ok(Some(steps))
    }

    /// Begins a walk to `origin`'s state `seq` that the caller takes a step
    /// at a time, with [`Buffer::undo_node`] and [`Buffer::redo_node`], as
    /// `EditorModel::undo_to` does: checks it as
    /// [`Buffer::undo_path`] does and, only if every step can be taken,
    /// closes an open transaction as the first undo would. The history
    /// limit waits for [`Buffer::end_undo_to`], so no node on the path is
    /// dropped meanwhile. On `Ok(None)` or an error nothing changes.
    pub fn begin_undo_to(
        &mut self,
        origin: &Origin,
        seq: u64,
    ) -> Result<Option<UndoWalk>, UndoError> {
        let Some(path) = self.undo_path(origin, seq)? else {
            return Ok(None);
        };
        let mut closed = None;
        if !(path.undo.is_empty() && path.redo.is_empty())
            && let Some(open) = self.open.take()
        {
            closed = self.finish_untrimmed(open.id);
        }
        Ok(Some(UndoWalk { path, closed }))
    }

    /// Ends a walk [`Buffer::begin_undo_to`] began, once its steps are
    /// taken (or abandoned): applies the history limit it held off.
    pub fn end_undo_to(&mut self, walk: UndoWalk) {
        if let Some(origin) = walk.closed {
            self.trim_history(&origin, None);
        }
    }

    /// Plans the walk to `origin`'s state `seq` and takes it on a copy of
    /// the text: the path, and the text it ends with.
    ///
    /// It undoes the nodes applied that the target state
    /// ([`Buffer::state_of`]) doesn't hold, the last made first, then
    /// redoes those it holds that aren't applied, the first made first:
    /// up to the common ancestor and down again, the reverse of the order
    /// they were made in and that order. (Without a late node, that's the
    /// order [`Buffer::undo`] and [`Buffer::redo`] would take them in.)
    fn plan_walk(&self, origin: &Origin, seq: u64) -> Result<Option<(UndoPath, Text)>, UndoError> {
        let Some(target) = self.state_of(origin, seq) else {
            return Ok(None);
        };
        let mut nodes: Vec<(u64, usize)> = (self.history.iter().enumerate())
            .filter(|(_, entry)| entry.origin == *origin && entry.seq > 0)
            .map(|(ix, entry)| (entry.seq, ix))
            .collect();
        nodes.sort_unstable();
        let undo: Vec<(u64, usize)> = (nodes.iter().rev())
            .filter(|&&(seq, ix)| self.history[ix].applied() && !target.contains(&seq))
            .copied()
            .collect();
        let redo: Vec<(u64, usize)> = (nodes.iter())
            .filter(|&&(seq, ix)| !self.history[ix].applied() && target.contains(&seq))
            .copied()
            .collect();
        let mut state = self.snapshot.clone();
        let mut runs = self.provenance.settled();
        let mut line_ending = self.line_ending;
        let mut step = |ix: usize, redoing: bool| -> Result<(), UndoError> {
            let entry = &self.history[ix];
            let batches = entry
                .undone
                .as_ref()
                .map_or(&entry.batches, |undone| &undone.batches);
            revert(&mut state, &mut runs, batches).map_err(|()| UndoError::Conflict(entry.id))?;
            if let Some((before, after)) = entry.line_ending {
                let (from, to) = if redoing {
                    (before, after)
                } else {
                    (after, before)
                };
                if line_ending != from {
                    return Err(UndoError::Conflict(entry.id));
                }
                line_ending = to;
            }
            if let Some(restore) = &self.restore
                && restore.transaction == entry.id
            {
                let format = if redoing {
                    restore.backup
                } else {
                    restore.disk
                };
                line_ending = format.line_ending;
            }
            Ok(())
        };

        for &(_, ix) in &undo {
            step(ix, false)?;
        }
        for &(_, ix) in &redo {
            step(ix, true)?;
        }
        let seqs = |steps: Vec<(u64, usize)>| steps.into_iter().map(|(seq, _)| seq).collect();
        let path = UndoPath {
            undo: seqs(undo),
            redo: seqs(redo),
        };
        Ok(Some((path, state.text)))
    }

    /// What `origin`'s kept entries are charged, summed afresh, to check
    /// [`Buffer::history_bytes`]' running count against.
    #[cfg(test)]
    pub(crate) fn kept_entry_bytes(&self, origin: &Origin) -> usize {
        (self.history.iter())
            .filter(|entry| entry.origin == *origin)
            .map(entry_bytes)
            .sum()
    }

    fn next_transaction_id(&mut self) -> TransactionId {
        self.next_transaction += 1;
        TransactionId(self.next_transaction)
    }

    /// Bookkeeping for a fresh batch from `origin`: discards the origin's
    /// redo history and counts the batch's bytes.
    fn charge_batch(&mut self, origin: &Origin, batch: &AppliedBatch) {
        self.history_revision += 1;
        self.discard_redos(origin);
        *self.history_bytes.entry(origin.clone()).or_default() += batch_bytes(batch);
    }

    /// A fresh change leaves `origin` nothing to redo: its redo chain
    /// becomes an abandoned branch, kept in the tree off the current state.
    fn discard_redos(&mut self, origin: &Origin) {
        if let Some(tree) = self.trees.get_mut(origin) {
            tree.redo_next = None;
        }
        if self.redoable.remove(origin).is_some_and(|count| count > 0) {
            // Main discarded every redo: unchoose the undone entries on the
            // branch that hang from a state applied (the current one, or in
            // a late tree any). Deeper ones keep their choice, for when a
            // walk comes back to their state.
            let on = self.branch_flags();
            let undone: HashSet<u64> = (self.history.iter().zip(&on))
                .filter(|(entry, on)| **on && entry.origin == *origin && !entry.applied())
                .map(|(entry, _)| entry.seq)
                .collect();
            for (entry, on) in self.history.iter_mut().zip(on) {
                if on
                    && entry.origin == *origin
                    && !entry.applied()
                    && (entry.seq == 0 || entry.parent == 0 || !undone.contains(&entry.parent))
                {
                    entry.chosen = false;
                }
            }
            if let Some(tree) = self.trees.get_mut(origin) {
                tree.maybe_abandoned = true;
            }
        }
    }

    /// Makes the entry at `ix`, which has just changed something, a node of
    /// its origin's tree: numbered, its parent the origin's current state,
    /// with any of its nodes applied off that state's path ([`UndoNode::with`]).
    fn make_node(&mut self, ix: usize) {
        let origin = self.history[ix].origin.clone();
        let parent = self.current_seq(&origin);
        let late = self.trees.get(&origin).is_some_and(|tree| tree.late);
        let with = if late {
            let state = self.state_of(&origin, parent).unwrap_or_default();
            let mut with: Vec<u64> = (self.history.iter())
                .filter(|entry| entry.origin == origin && entry.seq > 0 && entry.applied())
                .map(|entry| entry.seq)
                .filter(|seq| !state.contains(seq))
                .collect();
            with.sort_unstable();
            with
        } else {
            Vec::new()
        };
        if !self.trees.contains_key(&origin) {
            // Every save so far was made before the origin's first change.
            let root_saves = self.writes.iter().map(|write| write.number).collect();
            let tree = OriginTree {
                root_saves,
                ..OriginTree::default()
            };
            self.trees.insert(origin.clone(), tree);
        }
        let tree = self.trees.get_mut(&origin).expect("inserted above");
        tree.last += 1;
        let entry = &mut self.history[ix];
        entry.seq = tree.last;
        entry.parent = parent;
        entry.with = with;
    }

    /// Adds `batch`, just applied and charged, to the entry at `ix`, which
    /// becomes a node if it wasn't one.
    ///
    /// An open transaction set aside while still empty
    /// ([`Buffer::with_transaction_aside`]) can get its first batch after
    /// newer transactions of its origin were made. It becomes a node then,
    /// a child of the current state like any new change, but stays where it
    /// was started in the history, as undo has always taken transactions
    /// back in history order: undo takes the newer ones back first, which
    /// leaves it applied while its parent isn't, a text no state was made
    /// with. Every state keeps the text it was made with, and the origin's
    /// tree is marked `late`, so the current state and trimming are worked
    /// out from the tree rather than from history order.
    fn grow_entry(&mut self, ix: usize, batch: AppliedBatch) {
        self.history[ix].batches.push(batch);
        if self.history[ix].seq > 0 {
            self.history[ix].grown_at = self.history_revision;
            return;
        }
        let origin = &self.history[ix].origin;
        let overtaken =
            (self.history.range(ix + 1..)).any(|entry| entry.origin == *origin && entry.seq > 0);
        self.make_node(ix);
        if overtaken && let Some(tree) = self.trees.get_mut(&self.history[ix].origin) {
            tree.late = true;
        }
    }

    /// `origin`'s current state: the deepest node whose state
    /// ([`Buffer::state_of`]) is all applied, or 0 for the root. Without a
    /// late node, that's its newest applied node.
    fn current_seq(&self, origin: &Origin) -> u64 {
        if !self.trees.get(origin).is_some_and(|tree| tree.late) {
            return (self.history.iter().rev())
                .find(|entry| entry.origin == *origin && entry.applied() && entry.seq > 0)
                .map_or(0, |entry| entry.seq);
        }
        let applied: HashSet<u64> = (self.history.iter())
            .filter(|entry| entry.origin == *origin && entry.seq > 0 && entry.applied())
            .map(|entry| entry.seq)
            .collect();
        let mut depth: HashMap<u64, usize> = HashMap::new();
        let mut best = (0, 0);
        for ix in self.parent_first() {
            let entry = &self.history[ix];
            if entry.origin != *origin || !entry.applied() {
                continue;
            }
            let Some(above) = (if entry.parent == 0 {
                Some(0)
            } else {
                depth.get(&entry.parent).copied()
            }) else {
                continue;
            };
            if entry.with.iter().all(|seq| applied.contains(seq)) {
                depth.insert(entry.seq, above + 1);
                best = best.max((above + 1, entry.seq));
            }
        }
        best.1
    }

    /// The nodes applied in `origin`'s state `seq`: its path from the root
    /// and their `with` states. `None` if `seq` isn't a state of the tree.
    fn state_of(&self, origin: &Origin, seq: u64) -> Option<HashSet<u64>> {
        let nodes: HashMap<u64, &HistoryEntry> = (self.history.iter())
            .filter(|entry| entry.origin == *origin && entry.seq > 0)
            .map(|entry| (entry.seq, entry))
            .collect();
        if seq != 0 && !nodes.contains_key(&seq) {
            return None;
        }
        let mut state = HashSet::new();
        let mut at = seq;
        while let Some(entry) = nodes.get(&at) {
            if !state.insert(at) {
                break;
            }
            state.extend(entry.with.iter().copied());
            at = entry.parent;
        }
        Some(state)
    }

    /// Every node's index, each origin's parents before their children,
    /// in history order otherwise. Without a late tree that's history
    /// order.
    fn parent_first(&self) -> Vec<usize> {
        let nodes = (self.history.iter().enumerate()).filter(|(_, entry)| entry.seq > 0);
        if !self.trees.values().any(|tree| tree.late) {
            return nodes.map(|(ix, _)| ix).collect();
        }
        let mut order = Vec::with_capacity(self.history.len());
        let mut placed: HashSet<(&Origin, u64)> = HashSet::new();
        let mut waiting: HashMap<(&Origin, u64), Vec<usize>> = HashMap::new();
        for (ix, entry) in nodes {
            if entry.parent != 0 && !placed.contains(&(&entry.origin, entry.parent)) {
                waiting
                    .entry((&entry.origin, entry.parent))
                    .or_default()
                    .push(ix);
                continue;
            }
            let mut stack = vec![ix];
            while let Some(ix) = stack.pop() {
                let entry = &self.history[ix];
                order.push(ix);
                placed.insert((&entry.origin, entry.seq));
                if let Some(children) = waiting.remove(&(&entry.origin, entry.seq)) {
                    stack.extend(children.into_iter().rev());
                }
            }
        }
        // Every kept node's parent is kept, so nothing is left waiting.
        let mut left: Vec<usize> = waiting.into_values().flatten().collect();
        left.sort_unstable();
        order.extend(left);
        order
    }

    fn record(&mut self, origin: Origin, batch: AppliedBatch) -> TransactionId {
        self.charge_batch(&origin, &batch);

        if let Some(open) = &self.open
            && open.origin == origin
        {
            let id = open.id;
            let ix = self
                .history
                .iter()
                .rposition(|entry| entry.id == id)
                .expect("open transaction is in the history");
            self.grow_entry(ix, batch);
            return id;
        }
        let id = self.next_transaction_id();
        *self.history_bytes.entry(origin.clone()).or_default() += ENTRY_OVERHEAD;
        let at_unix_ms = self.now();
        self.history.push_back(HistoryEntry::new(
            id,
            at_unix_ms,
            origin.clone(),
            vec![batch],
            None,
        ));
        self.make_node(self.history.len() - 1);
        self.trim_history(&origin, None);
        id
    }

    /// Drops `origin`'s entries until its history is under the limit:
    /// first the leaves of its abandoned branches, least recently made
    /// first (a node whose children all went is a leaf then), then its
    /// oldest closed transactions on the current branch, always keeping
    /// the newest of those, and `keep` if given.
    fn trim_history(&mut self, origin: &Origin, keep: Option<TransactionId>) {
        let Some(&held) = self.history_bytes.get(origin) else {
            return;
        };
        if held <= self.history_limit {
            return;
        }
        if self
            .trees
            .get(origin)
            .is_some_and(|tree| tree.maybe_abandoned)
        {
            self.drop_abandoned_leaves(origin);
            if self.history_bytes(origin) <= self.history_limit {
                return;
            }
        }
        // No abandoned branch is left, so the origin's entries are its
        // current branch, root side first: the applied path, then the redo
        // chain.
        let held = self.history_bytes(origin);
        let open = self.open.as_ref().map(|open| open.id);
        let aside = self.aside;
        let droppable = |entry: &HistoryEntry| {
            entry.origin == *origin
                && Some(entry.id) != open
                && Some(entry.id) != aside
                && Some(entry.id) != keep
        };
        // The origin's newest closed entry is never dropped; it is found
        // from the back, so this stops at once in practice.
        let Some(newest) = self.history.iter().rposition(&droppable) else {
            return;
        };
        let mut held = held;
        let mut undone = 0;
        let mut last = None;
        for (ix, entry) in self.history.iter().enumerate().take(newest) {
            if held <= self.history_limit {
                break;
            }
            if droppable(entry) {
                held -= entry_bytes(entry);
                undone += usize::from(entry.undone.is_some());
                last = Some(ix);
            }
        }
        let Some(last) = last else {
            return;
        };
        if self.trees.get(origin).is_some_and(|tree| tree.late) {
            // A node can come before its parent: close the tree up the
            // general way.
            let drop = (self.history.iter().enumerate())
                .map(|(ix, entry)| ix <= last && droppable(entry))
                .collect();
            self.drop_entries(drop);
            return;
        }
        // A kept node whose parent goes hangs from that parent's parent:
        // the branch closes up over what was dropped. Along one branch the
        // next node of the origin is the child, so this stops at the first
        // node past the dropped prefix.
        let mut spliced: Option<(u64, u64, u64)> = None;
        let mut root_dropped = false;
        for ix in 0..self.history.len() {
            let dropping = ix <= last && droppable(&self.history[ix]);
            let entry = &mut self.history[ix];
            if entry.origin != *origin || entry.seq == 0 {
                continue;
            }
            if let Some((seq, parent, grown_at)) = spliced
                && entry.parent == seq
            {
                // Its state's text changed when the dropped one's did.
                entry.parent = parent;
                entry.grown_at = entry.grown_at.max(grown_at);
            }
            if dropping {
                root_dropped |= entry.parent == 0;
                spliced = Some((entry.seq, entry.parent, entry.grown_at));
            } else if ix > last {
                break;
            }
        }
        // Only the prefix up to the last dropped entry is touched; every
        // droppable entry of the origin in it is dropped.
        let before = self.history.len();
        let mut prefix = last + 1;
        while prefix > 0 && self.history.front().is_some_and(&droppable) {
            self.history.pop_front();
            prefix -= 1;
        }
        if prefix > 0 {
            let kept: Vec<HistoryEntry> = self
                .history
                .drain(..prefix)
                .filter(|entry| !droppable(entry))
                .collect();
            for entry in kept.into_iter().rev() {
                self.history.push_front(entry);
            }
        }
        let dropped = (before - self.history.len()) as u64;
        self.history_revision += 1;
        *self.dropped.entry(origin.clone()).or_default() += dropped;
        if let Some(tree) = self.trees.get_mut(origin) {
            tree.dropped += dropped;
            if root_dropped {
                tree.root_saves.clear();
            }
        }
        self.history_bytes.insert(origin.clone(), held);
        if undone > 0
            && let Some(count) = self.redoable.get_mut(origin)
        {
            *count -= undone;
        }
    }

    /// Drops the leaves of `origin`'s abandoned branches, least recently
    /// made first, until its history is under the limit or none is left.
    fn drop_abandoned_leaves(&mut self, origin: &Origin) {
        let on = self.branch_flags();
        let mut held = self.history_bytes(origin);
        let mut drop = vec![false; self.history.len()];
        let mut left = 0;
        {
            let mut nodes: HashMap<u64, (usize, usize)> = HashMap::new();
            for (ix, entry) in self.history.iter().enumerate() {
                if entry.origin == *origin && entry.seq > 0 {
                    nodes.insert(entry.seq, (ix, 0));
                    left += usize::from(!on[ix]);
                }
            }
            // A node made with another (`with`) needs it as it needs its
            // parent.
            let needs =
                |entry: &HistoryEntry| std::iter::once(entry.parent).chain(entry.with.clone());
            for entry in &self.history {
                if entry.origin == *origin && entry.seq > 0 {
                    for seq in needs(entry) {
                        if let Some((_, children)) = nodes.get_mut(&seq) {
                            *children += 1;
                        }
                    }
                }
            }
            let mut leaves: BinaryHeap<Reverse<(u64, usize)>> = (nodes.iter())
                .filter(|&(_, &(ix, children))| !on[ix] && children == 0)
                .map(|(&seq, &(ix, _))| Reverse((seq, ix)))
                .collect();
            while held > self.history_limit
                && let Some(Reverse((_, ix))) = leaves.pop()
            {
                drop[ix] = true;
                left -= 1;
                let entry = &self.history[ix];
                held -= entry_bytes(entry);
                for seq in needs(entry) {
                    if let Some((parent_ix, children)) = nodes.get_mut(&seq) {
                        *children -= 1;
                        if *children == 0 && !on[*parent_ix] {
                            leaves.push(Reverse((seq, *parent_ix)));
                        }
                    }
                }
            }
        }
        if left == 0
            && let Some(tree) = self.trees.get_mut(origin)
        {
            tree.maybe_abandoned = false;
        }
        self.drop_entries(drop);
    }

    /// For each entry, whether it's on its origin's current branch: every
    /// applied entry (the path from the root to the current state), and
    /// each undone entry redo can reach: the chosen child of a state on it
    /// (the root, or a node on it), most recently undone should two be.
    /// Entries that aren't nodes yet (an open transaction that changed
    /// nothing) are applied, so on it. In a late tree a node also reaches
    /// the chosen `with` states it was made with.
    fn branch_flags(&self) -> Vec<bool> {
        let mut on = vec![false; self.history.len()];
        let mut chosen: HashMap<(&Origin, u64), (u64, usize)> = HashMap::new();
        for (ix, entry) in self.history.iter().enumerate() {
            match &entry.undone {
                None => on[ix] = true,
                Some(undone) if entry.chosen => {
                    let key = (&entry.origin, entry.parent);
                    // Redo takes the most recently undone, should two be.
                    if chosen.get(&key).is_none_or(|&(at, _)| at < undone.at) {
                        chosen.insert(key, (undone.at, ix));
                    }
                }
                Some(_) => {}
            }
        }
        if chosen.is_empty() {
            return on;
        }
        let late = self.trees.values().any(|tree| tree.late);
        let order = self.parent_first();
        let mut states: HashSet<(&Origin, u64)> = (order.iter())
            .filter(|&&ix| on[ix])
            .map(|&ix| (&self.history[ix].origin, self.history[ix].seq))
            .collect();
        // An entry that isn't a node yet was undone empty: it hangs from
        // the root.
        for (ix, entry) in self.history.iter().enumerate() {
            if entry.seq == 0
                && chosen
                    .get(&(&entry.origin, 0))
                    .is_some_and(|&(_, pick)| pick == ix)
            {
                on[ix] = true;
            }
        }
        loop {
            for &ix in &order {
                let entry = &self.history[ix];
                if on[ix] {
                    continue;
                }
                let reached = (entry.parent == 0
                    || states.contains(&(&entry.origin, entry.parent)))
                    && chosen
                        .get(&(&entry.origin, entry.parent))
                        .is_some_and(|&(_, pick)| pick == ix);
                if reached {
                    on[ix] = true;
                    states.insert((&entry.origin, entry.seq));
                }
            }
            if !late {
                return on;
            }
            let mut grew = false;
            for &ix in &order {
                let entry = &self.history[ix];
                if !on[ix] || entry.with.is_empty() {
                    continue;
                }
                for &seq in &entry.with {
                    let found = (order.iter()).find(|&&other| {
                        let other = &self.history[other];
                        other.origin == entry.origin && other.seq == seq
                    });
                    if let Some(&other) = found
                        && !on[other]
                        && self.history[other].chosen
                    {
                        on[other] = true;
                        states.insert((&self.history[other].origin, seq));
                        grew = true;
                    }
                }
            }
            if !grew {
                return on;
            }
        }
    }

    /// The entry [`Buffer::redo`] takes next of the origins `filter`
    /// matches: of the undone entries on their current branches, the most
    /// recently undone, or for an origin [`Buffer::set_redo_branch`] chose
    /// a branch of since its last undo, redo or change, the one it chose.
    fn redo_pick(&self, filter: impl Fn(&Origin) -> bool) -> Option<usize> {
        let chosen: HashMap<&Origin, usize> = (self.trees.iter())
            .filter(|(origin, _)| filter(origin))
            .filter_map(|(origin, tree)| {
                let id = tree.redo_next?;
                let current = self.current_seq(origin);
                let ix = (self.history.iter()).rposition(|entry| entry.id == id)?;
                let entry = &self.history[ix];
                (entry.undone.is_some() && entry.chosen && entry.parent == current)
                    .then_some((origin, ix))
            })
            .collect();
        let on = self.branch_flags();
        (self.history.iter().enumerate())
            .filter(|&(ix, entry)| {
                filter(&entry.origin)
                    && chosen
                        .get(&entry.origin)
                        .map_or(on[ix], |&chosen| ix == chosen)
            })
            .filter_map(|(ix, entry)| entry.undone.as_ref().map(|undone| (undone.at, ix)))
            .max()
            .map(|(_, ix)| ix)
    }

    /// The origin of the entry at `ix` undoes or redoes it: its
    /// [`Buffer::set_redo_branch`] choice is spent.
    fn forget_redo_choice(&mut self, ix: usize) {
        let origin = &self.history[ix].origin;
        if let Some(tree) = self.trees.get_mut(origin) {
            tree.redo_next = None;
        }
    }

    /// Recounts `origin`'s redo chain, after its tree changed shape.
    fn recount_redoable(&mut self, origin: &Origin) {
        let on = self.branch_flags();
        let count = (self.history.iter().zip(&on))
            .filter(|(entry, on)| **on && entry.origin == *origin && !entry.applied())
            .count();
        if count > 0 {
            self.redoable.insert(origin.clone(), count);
        } else {
            self.redoable.remove(origin);
        }
    }

    /// Drops the entries `drop` marks, with what has to go with them so
    /// every origin's tree stays whole: an abandoned node whose parent goes,
    /// and every abandoned branch forking at or before a current-branch
    /// node that goes (what it branched from is no longer reachable as it
    /// was). A kept current-branch node whose parent goes hangs from the
    /// nearest kept ancestor instead, or the root.
    fn drop_entries(&mut self, mut drop: Vec<bool>) {
        if !drop.contains(&true) {
            return;
        }
        let on = self.branch_flags();
        let order = self.parent_first();
        let mut splices: Vec<(usize, u64, u64)> = Vec::new();
        // Origins whose late nodes' effects the drop keeps for good, under
        // states made without them: those states' texts change.
        let mut baked: HashSet<Origin> = HashSet::new();
        {
            // Per node: its index, and its position along the current
            // branch (the root is 0), or for an abandoned one, the position
            // of the state its branch forks from. Taken parents first.
            let mut place: HashMap<(&Origin, u64), (usize, usize)> = HashMap::new();
            let mut deepest_drop: HashMap<&Origin, usize> = HashMap::new();
            for &ix in &order {
                let entry = &self.history[ix];
                let parent = (entry.parent != 0)
                    .then(|| place.get(&(&entry.origin, entry.parent)).copied())
                    .flatten();
                let parent_place = parent.map_or(0, |(_, place)| place);
                // An abandoned node's parent is on the branch, its fork, or
                // abandoned too, with the same fork.
                let place_here = if on[ix] {
                    let position = parent_place + 1;
                    if drop[ix] {
                        let deepest = deepest_drop.entry(&entry.origin).or_default();
                        *deepest = (*deepest).max(position);
                    }
                    position
                } else {
                    parent_place
                };
                place.insert((&entry.origin, entry.seq), (ix, place_here));
            }
            // Abandoned nodes go with their parent, or their fork, or an
            // undone node they were made with.
            let gone = |drop: &[bool], origin: &Origin, seq: u64| {
                seq != 0 && place.get(&(origin, seq)).is_none_or(|&(ix, _)| drop[ix])
            };
            for &ix in &order {
                let entry = &self.history[ix];
                if on[ix] || drop[ix] {
                    continue;
                }
                let (_, fork) = place[&(&entry.origin, entry.seq)];
                let parent_gone = gone(&drop, &entry.origin, entry.parent);
                let with_gone = (entry.with.iter()).any(|&seq| {
                    gone(&drop, &entry.origin, seq)
                        && place
                            .get(&(&entry.origin, seq))
                            .is_none_or(|&(ix, _)| !self.history[ix].applied())
                });
                let fork_gone = deepest_drop
                    .get(&entry.origin)
                    .is_some_and(|&deepest| fork <= deepest);
                drop[ix] = parent_gone || with_gone || fork_gone;
            }
            // An applied node dropped while its parent is kept is kept in
            // every state for good, those made without it too.
            for &ix in &order {
                let entry = &self.history[ix];
                if drop[ix]
                    && entry.applied()
                    && entry.parent != 0
                    && !gone(&drop, &entry.origin, entry.parent)
                {
                    baked.insert(entry.origin.clone());
                }
            }
            // Kept nodes close up over dropped parents: those on the
            // current branch, which in a late tree can hang from an
            // abandoned node. A dropped node's growth still dates its
            // descendants' texts; a dropped undone one's edit is gone from
            // them, so their texts change now (the drop bumps the
            // revision past this).
            let mut resolved: HashMap<(&Origin, u64), (u64, u64)> = HashMap::new();
            let gone_undone = self.history_revision + 1;
            for &ix in &order {
                let entry = &self.history[ix];
                let (parent, grown_at) = resolved
                    .get(&(&entry.origin, entry.parent))
                    .copied()
                    .unwrap_or((entry.parent, 0));
                let mut grown_at = grown_at.max(entry.grown_at);
                if drop[ix] && !entry.applied() {
                    grown_at = gone_undone;
                }
                if drop[ix] {
                    resolved.insert((&entry.origin, entry.seq), (parent, grown_at));
                } else if parent != entry.parent {
                    splices.push((ix, parent, grown_at));
                }
            }
        }
        for (ix, parent, grown_at) in splices {
            self.history[ix].parent = parent;
            self.history[ix].grown_at = grown_at;
        }
        // (bytes, nodes, current-branch nodes, root moved, undone)
        let mut freed: HashMap<Origin, (usize, u64, u64, bool, bool)> = HashMap::new();
        let mut ix = 0;
        let on_root = |entry: &HistoryEntry| entry.parent == 0;
        self.history.retain(|entry| {
            let (dropping, on) = (drop[ix], on[ix]);
            ix += 1;
            if dropping {
                let freed = freed.entry(entry.origin.clone()).or_default();
                freed.0 += entry_bytes(entry);
                freed.1 += 1;
                freed.2 += u64::from(on);
                freed.3 |= on && on_root(entry);
                freed.4 |= !entry.applied();
            }
            !dropping
        });
        for (origin, (bytes, nodes, branch, root_moved, undone)) in freed {
            self.history_revision += 1;
            if branch > 0 {
                *self.dropped.entry(origin.clone()).or_default() += branch;
            }
            if let Some(held) = self.history_bytes.get_mut(&origin) {
                *held -= bytes;
            }
            if let Some(tree) = self.trees.get_mut(&origin) {
                tree.dropped += nodes;
                if root_moved {
                    tree.root_saves.clear();
                }
            }
            if undone {
                self.recount_redoable(&origin);
            }
            if self.trees.get(&origin).is_some_and(|tree| tree.late) {
                self.settle_late(&origin, baked.contains(&origin));
            }
        }
    }

    /// After a drop from `origin`'s late tree: forgets dropped `with`
    /// states, and once no node comes before its parent or has `with`
    /// states, goes back to the quick ways. If `baked`, a dropped node's
    /// effect is now in states made without it, so the saves on every
    /// state are forgotten.
    fn settle_late(&mut self, origin: &Origin, baked: bool) {
        let kept: HashSet<u64> = (self.history.iter())
            .filter(|entry| entry.origin == *origin && entry.seq > 0)
            .map(|entry| entry.seq)
            .collect();
        let revision = self.history_revision;
        let mut placed: HashSet<u64> = HashSet::new();
        let mut late = false;
        for entry in &mut self.history {
            if entry.origin != *origin || entry.seq == 0 {
                continue;
            }
            entry.with.retain(|seq| kept.contains(seq));
            late |=
                !entry.with.is_empty() || (entry.parent != 0 && !placed.contains(&entry.parent));
            placed.insert(entry.seq);
            if baked {
                entry.grown_at = revision;
            }
        }
        if let Some(tree) = self.trees.get_mut(origin) {
            tree.late = late;
            if baked {
                tree.root_saves.clear();
            }
        }
    }

    fn emit_batch(
        &mut self,
        transaction: TransactionId,
        origin: &Origin,
        kind: EditKind,
        batch: &AppliedBatch,
        text: Text,
    ) {
        self.emit(BufferEvent::Edited {
            transaction,
            origin: origin.clone(),
            kind,
            from: Version(batch.version.0 - 1),
            to: batch.version,
            edits: batch.edits.clone(),
            text,
        });
    }

    fn emit(&mut self, event: BufferEvent) {
        self.subscribers
            .retain(|subscriber| match subscriber.upgrade() {
                Some(queue) => {
                    queue
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push(event.clone());
                    true
                }
                None => false,
            });
    }
}

/// Fixed cost of a history entry: the entry itself.
const ENTRY_OVERHEAD: usize = std::mem::size_of::<HistoryEntry>();
/// Fixed cost of a batch: the batch, plus the allocation headers (strong and
/// weak counts) of its `Arc<[Edit]>` and `Arc<[Collapse]>`.
const BATCH_OVERHEAD: usize = std::mem::size_of::<AppliedBatch>() + 2 * ARC_HEADER;
/// Cost of an edit: its `Edit`, plus an old and a new `Arc<str>` handle and
/// their allocation headers.
const EDIT_OVERHEAD: usize =
    std::mem::size_of::<Edit>() + 2 * (std::mem::size_of::<Arc<str>>() + ARC_HEADER);
const ARC_HEADER: usize = 2 * std::mem::size_of::<usize>();

/// Bytes a history entry is charged, including its undone batches.
fn entry_bytes(entry: &HistoryEntry) -> usize {
    ENTRY_OVERHEAD
        + batches_bytes(&entry.batches)
        + entry
            .undone
            .as_ref()
            .map_or(0, |undone| batches_bytes(&undone.batches))
}

fn batches_bytes(batches: &[AppliedBatch]) -> usize {
    batches.iter().map(batch_bytes).sum()
}

fn batch_bytes(batch: &AppliedBatch) -> usize {
    let text: usize = batch
        .old_texts
        .iter()
        .chain(&batch.new_texts)
        .map(|text| text.len())
        .sum();
    BATCH_OVERHEAD
        + batch.edits.len() * EDIT_OVERHEAD
        + batch.collapsed_by.len() * std::mem::size_of::<Collapse>()
        + text
}

fn clip_range(text: &Text, range: Range<usize>) -> Range<usize> {
    let (start, end) = if range.start <= range.end {
        (range.start, range.end)
    } else {
        (range.end, range.start)
    };
    text.clip_offset(start, Bias::Left)..text.clip_offset(end, Bias::Right)
}

fn normalize_newlines(text: Arc<str>) -> Arc<str> {
    if text.contains('\r') {
        text.replace("\r\n", "\n").replace('\r', "\n").into()
    } else {
        text
    }
}

/// Applies edits (in the current coordinates) as one batch and logs it.
/// `inverts` is the version produced by the batch this one exactly reverses.
fn apply(
    snapshot: &mut BufferSnapshot,
    edits: Vec<(Range<usize>, Arc<str>)>,
    inverts: Option<Version>,
) -> Option<AppliedBatch> {
    let edits = normalize(edits);
    if edits.is_empty() {
        return None;
    }
    let mut applied = Vec::with_capacity(edits.len());
    let mut old_texts = Vec::with_capacity(edits.len());
    let mut new_texts = Vec::with_capacity(edits.len());
    let mut delta = 0isize;
    for (range, new_text) in &edits {
        let new_start = range
            .start
            .checked_add_signed(delta)
            .expect("edits are sorted");
        applied.push(Edit {
            old: range.clone(),
            new: new_start..new_start + new_text.len(),
        });
        old_texts.push(snapshot.text.slice_to_string(range.clone()).into());
        new_texts.push(new_text.clone());
        delta += new_text.len() as isize - range.len() as isize;
    }
    for (range, new_text) in edits.iter().rev() {
        snapshot.text.replace(range.clone(), new_text);
    }
    let edits: Arc<[Edit]> = applied.into();
    snapshot.log.push(edits.clone(), inverts);
    Some(AppliedBatch {
        version: snapshot.version(),
        edits,
        old_texts,
        new_texts,
        old_authors: ReplacedSpans::default(),
        collapsed_by: Arc::from([]),
    })
}

/// Applies the inverse of `batches`, newest first, mapping each through the
/// edits made since. Fails without a partial result if any text the batches
/// wrote has since changed. Returns the inverse batches, which `revert` can
/// take again to redo, each with the text right after it. `runs` follows, each
/// batch's replaced spans going back with its old text and the spans the
/// inverse replaces kept in it for the redo.
fn revert(
    state: &mut BufferSnapshot,
    runs: &mut Runs,
    batches: &[AppliedBatch],
) -> Result<Vec<(AppliedBatch, Text)>, ()> {
    let mut produced = Vec::with_capacity(batches.len());
    for batch in batches.iter().rev() {
        let mut inverse = Vec::with_capacity(batch.edits.len());
        // Collapses this batch's positions inherited, plus any found now.
        let mut collapsed_by = batch.collapsed_by.to_vec();
        for ((edit, old_text), new_text) in batch
            .edits
            .iter()
            .zip(&batch.old_texts)
            .zip(&batch.new_texts)
        {
            let mut map = |offset, mapping| {
                state
                    .map_for_history(offset, mapping, batch.version, &mut collapsed_by)
                    .ok_or(())
            };
            let range = if edit.new.is_empty() {
                let at = map(edit.new.start, Mapping::RESTORE)?;
                at..at
            } else {
                let start = map(edit.new.start, Bias::Right.into())?;
                let end = map(edit.new.end, Bias::Left.into())?;
                if end < start {
                    return Err(());
                }
                start..end
            };
            if !state.text.range_eq(range.clone(), new_text) {
                return Err(());
            }
            inverse.push((range, old_text.clone()));
        }
        if let Some(mut applied) = apply(state, inverse, Some(batch.version)) {
            // Mapping keeps a batch's edits in order, so however `apply`
            // merged them, its new texts end to end are `old_texts` end to
            // end, which is what `old_authors` counts in.
            applied.old_authors = runs.restore(&applied.edits, &batch.old_authors);
            collapsed_by.sort_unstable();
            collapsed_by.dedup();
            applied.collapsed_by = collapsed_by.into();
            produced.push((applied, state.text.clone()));
        }
    }
    Ok(produced)
}

/// `batch`, as [`revert`] produced it to redo an entry, as the record's
/// batch that applies it.
fn forward_batch(batch: &AppliedBatch) -> UndoBatch {
    let edits = (batch
        .edits
        .iter()
        .zip(&batch.old_texts)
        .zip(&batch.new_texts))
    .map(|((edit, old_text), new_text)| UndoEdit {
        range: edit.old.clone(),
        old_text: old_text.to_string(),
        new_text: new_text.to_string(),
    })
    .collect();
    UndoBatch { edits }
}

/// `batch`, as [`revert`] produced it to undo an entry, as the record's
/// batch that applies the entry again: each edit put back where the undo
/// left it.
fn inverse_batch(batch: &AppliedBatch) -> UndoBatch {
    let edits = (batch
        .edits
        .iter()
        .zip(&batch.old_texts)
        .zip(&batch.new_texts))
    .map(|((edit, old_text), new_text)| UndoEdit {
        range: edit.new.clone(),
        old_text: new_text.to_string(),
        new_text: old_text.to_string(),
    })
    .collect();
    UndoBatch { edits }
}

/// Whether `edit` can follow an edit ending at `previous_end` in a batch
/// [`Buffer::edit`] applies as given: in order, not overlapping, changing
/// something, with text a buffer can hold.
fn well_formed(edit: &UndoEdit, previous_end: usize) -> bool {
    edit.range.start >= previous_end
        && edit.range.start <= edit.range.end
        && edit.range.len() == edit.old_text.len()
        && !(edit.old_text.is_empty() && edit.new_text.is_empty())
        && !edit.old_text.contains('\r')
        && !edit.new_text.contains('\r')
}

/// Whether `range` is in `text`, on char boundaries, and holds `expected`.
fn holds(text: &Text, range: Range<usize>, expected: &str) -> bool {
    range.end <= text.len()
        && text.is_char_boundary(range.start)
        && text.is_char_boundary(range.end)
        && text.range_eq(range, expected)
}

/// Takes `text`, as `batch` left it, back to what it was before.
fn unapply(text: &mut Text, batch: &UndoBatch) -> Result<(), UndoImportError> {
    let mut written = Vec::with_capacity(batch.edits.len());
    let (mut previous_end, mut delta) = (0, 0isize);
    for edit in &batch.edits {
        let start = edit.range.start.checked_add_signed(delta);
        let Some(start) = start.filter(|_| well_formed(edit, previous_end)) else {
            return Err(UndoImportError::Invalid);
        };
        let Some(end) = start.checked_add(edit.new_text.len()) else {
            return Err(UndoImportError::Invalid);
        };
        let range = start..end;
        if !holds(text, range.clone(), &edit.new_text) {
            return Err(UndoImportError::Invalid);
        }
        written.push(range);
        previous_end = edit.range.end;
        let change = isize::try_from(edit.new_text.len())
            .ok()
            .zip(isize::try_from(edit.old_text.len()).ok())
            .and_then(|(new, old)| new.checked_sub(old))
            .and_then(|change| delta.checked_add(change));
        let Some(change) = change else {
            return Err(UndoImportError::Invalid);
        };
        delta = change;
    }
    for (range, edit) in written.into_iter().zip(&batch.edits).rev() {
        text.replace(range, &edit.old_text);
    }
    Ok(())
}

/// Applies `batch` to `text`, which must hold its old texts.
fn reapply(text: &mut Text, batch: &UndoBatch) -> Result<(), UndoImportError> {
    let mut previous_end = 0;
    for edit in &batch.edits {
        if !well_formed(edit, previous_end) || !holds(text, edit.range.clone(), &edit.old_text) {
            return Err(UndoImportError::Invalid);
        }
        previous_end = edit.range.end;
    }
    for edit in batch.edits.iter().rev() {
        text.replace(edit.range.clone(), &edit.new_text);
    }
    Ok(())
}

/// The ranges of `old` and `new` between their longest common prefix and
/// suffix, on char boundaries: replacing the first with the second's text
/// turns `old` into `new`. Walks both texts without copying either.
fn differing_ranges(old: &Text, new: &Text) -> (Range<usize>, Range<usize>) {
    let prefix = common_prefix(old, new);
    // The bytes before `prefix` are the same in both, so a char boundary in
    // one is one in the other.
    let prefix = old.clip_offset(prefix, Bias::Left);
    let suffix = common_suffix(old, new, old.len().min(new.len()) - prefix);
    // Likewise for the bytes after.
    let old_end = old.clip_offset(old.len() - suffix, Bias::Right);
    let suffix = old.len() - old_end;
    (prefix..old_end, prefix..new.len() - suffix)
}

/// How many leading bytes `a` and `b` share.
fn common_prefix(a: &Text, b: &Text) -> usize {
    let (mut a, mut b) = (a.chunks().map(str::as_bytes), b.chunks().map(str::as_bytes));
    let (mut x, mut y): (&[u8], &[u8]) = (&[], &[]);
    let mut shared = 0;
    loop {
        if x.is_empty() {
            match a.next() {
                Some(chunk) => x = chunk,
                None => return shared,
            }
            continue;
        }
        if y.is_empty() {
            match b.next() {
                Some(chunk) => y = chunk,
                None => return shared,
            }
            continue;
        }
        let n = x.len().min(y.len());
        let same = x[..n]
            .iter()
            .zip(&y[..n])
            .take_while(|(p, q)| p == q)
            .count();
        shared += same;
        if same < n {
            return shared;
        }
        (x, y) = (&x[n..], &y[n..]);
    }
}

/// How many trailing bytes, up to `limit`, `a` and `b` share. Compares a
/// window at a time from the end, since the rope's chunks only go forward.
fn common_suffix(a: &Text, b: &Text, limit: usize) -> usize {
    const WINDOW: usize = 64 * 1024;
    let (mut x, mut y) = (Vec::new(), Vec::new());
    let mut shared = 0;
    while shared < limit {
        let take = (limit - shared).min(WINDOW);
        read_bytes(a, a.len() - shared - take, take, &mut x);
        read_bytes(b, b.len() - shared - take, take, &mut y);
        let same = x
            .iter()
            .rev()
            .zip(y.iter().rev())
            .take_while(|(p, q)| p == q)
            .count();
        shared += same;
        if same < take {
            break;
        }
    }
    shared
}

/// Copies `len` bytes of `text` from `start`, which needn't be a char
/// boundary, into `out`.
fn read_bytes(text: &Text, start: usize, len: usize, out: &mut Vec<u8>) {
    out.clear();
    while out.len() < len {
        let bytes = text.bytes_at(start + out.len());
        let n = bytes.len().min(len - out.len());
        out.extend_from_slice(&bytes[..n]);
    }
}

/// Whether two chunk sequences hold the same bytes, however they're split.
fn chunks_equal<'a>(a: impl Iterator<Item = &'a str>, b: impl Iterator<Item = &'a str>) -> bool {
    let (mut a, mut b) = (a.map(str::as_bytes), b.map(str::as_bytes));
    let (mut x, mut y): (&[u8], &[u8]) = (&[], &[]);
    loop {
        while x.is_empty() {
            match a.next() {
                Some(c) => x = c,
                None => break,
            }
        }
        while y.is_empty() {
            match b.next() {
                Some(c) => y = c,
                None => break,
            }
        }
        if x.is_empty() || y.is_empty() {
            return x.is_empty() && y.is_empty();
        }
        let n = x.len().min(y.len());
        if x[..n] != y[..n] {
            return false;
        }
        (x, y) = (&x[n..], &y[n..]);
    }
}

#[cfg(test)]
mod encoding_tests {
    use fe_text::{Encoding, FileEncoding};

    use super::Buffer;

    fn windows_1252() -> FileEncoding {
        FileEncoding {
            encoding: Encoding::for_label(b"windows-1252").unwrap(),
            bom: false,
        }
    }

    #[test]
    fn a_file_read_with_an_encoding_saves_back_in_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("latin.txt");
        std::fs::write(&path, b"caf\xe9\n").unwrap();

        let file = std::fs::File::open(&path).unwrap();
        let buffer = Buffer::from_file_with(file, windows_1252()).unwrap();
        assert_eq!(buffer.text().to_string(), "café\n");
        assert_eq!(buffer.encoding(), windows_1252());
        assert!(!buffer.is_dirty());
        assert!(buffer.disk_stamp().is_some());
        let mut out = Vec::new();
        buffer.write_to(&mut out).unwrap();
        assert_eq!(out, b"caf\xe9\n");
    }

    #[test]
    fn setting_the_encoding_needs_a_save() {
        let mut buffer = Buffer::new("café");
        buffer.set_encoding(windows_1252());
        assert!(buffer.is_dirty());
        let mut out = Vec::new();
        buffer.write_to(&mut out).unwrap();
        assert_eq!(out, b"caf\xe9");
        buffer.did_save();
        assert!(!buffer.is_dirty());
        // Back to what it was saved in.
        buffer.set_encoding(FileEncoding::UTF8);
        assert!(buffer.is_dirty());
        buffer.set_encoding(windows_1252());
        assert!(!buffer.is_dirty());
    }

    #[test]
    fn a_snapshot_in_another_encoding_tells_why_it_would_be_refused() {
        let buffer = Buffer::new("ok\na€");
        let latin = buffer.save_snapshot().in_encoding(windows_1252());
        latin.write_to(std::io::sink()).unwrap();
        assert_eq!(buffer.encoding(), FileEncoding::UTF8);

        let latin2 = FileEncoding {
            encoding: Encoding::for_label(b"iso-8859-2").unwrap(),
            bom: false,
        };
        let error = (buffer.save_snapshot().in_encoding(latin2))
            .write_to(std::io::sink())
            .unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        assert_eq!(
            error.to_string(),
            "'€' (U+20AC) on line 2, column 2 can't be saved in ISO-8859-2"
        );
    }

    #[test]
    fn a_lossy_read_is_refused_naming_the_encoding_it_was_read_in() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("latin.txt");
        std::fs::write(&path, b"caf\xe9").unwrap();
        let file = std::fs::File::open(&path).unwrap();
        let buffer = Buffer::from_file_with(file, FileEncoding::UTF8).unwrap();
        assert_eq!(buffer.text().to_string(), "caf\u{FFFD}");

        let error = (buffer.save_snapshot().in_encoding(windows_1252()))
            .write_to(std::io::sink())
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            "the file had bytes that aren't valid UTF-8, shown as U+FFFD; \
             saving would replace them"
        );
    }

    #[test]
    fn pending_formats_are_independent_and_survive_temporary_overrides() {
        use fe_text::LineEnding;

        use super::Origin;
        let bom = FileEncoding {
            bom: true,
            ..FileEncoding::UTF8
        };
        let written = |buffer: &Buffer| {
            let mut out = Vec::new();
            buffer.write_to(&mut out).unwrap();
            out
        };
        let mut buffer = Buffer::from_file_contents("a\n");
        buffer.set_pending_encoding(Some(bom));
        buffer.set_pending_line_ending(Some(LineEnding::CrLf));
        // Neither setter touches the other's value.
        buffer.set_pending_line_ending(Some(LineEnding::CrLf));
        assert!(!buffer.is_dirty());
        assert_eq!(written(&buffer), b"a\n");
        buffer.edit([(0..0, "x")], Origin::User);
        assert_eq!(written(&buffer), b"\xEF\xBB\xBFxa\r\n");

        // A temporary override, as a save in another encoding makes, wins
        // and leaves the pending one.
        let latin1 = FileEncoding {
            encoding: Encoding::for_label(b"windows-1252").unwrap(),
            bom: false,
        };
        buffer.set_encoding(latin1);
        assert_eq!(written(&buffer), b"xa\r\n");
        buffer.set_encoding(FileEncoding::UTF8);
        assert_eq!(written(&buffer), b"\xEF\xBB\xBFxa\r\n");

        // The configuration dropping end_of_line clears only that one.
        buffer.set_pending_line_ending(None);
        assert_eq!(written(&buffer), b"\xEF\xBB\xBFxa\n");
    }
}
