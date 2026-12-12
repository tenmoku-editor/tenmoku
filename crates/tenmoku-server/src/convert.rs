//! Between the wire's bodies (fe-remote-proto) and fe-host's types, which
//! the local impls take and return. Both are foreign here, so these are
//! functions rather than `From` impls.

use fe_remote_proto as wire;
use fe_remote_proto::PathBytes;
use std::ffi::OsString;
use std::io;
use std::os::unix::ffi::OsStringExt as _;
use std::path::{Path, PathBuf};

pub(crate) fn path(path: &PathBytes) -> PathBuf {
    path.to_path_buf()
}

pub(crate) fn name(name: &PathBytes) -> OsString {
    OsString::from_vec(name.0.clone())
}

pub(crate) fn bytes(path: &Path) -> PathBytes {
    PathBytes::from(path)
}

pub(crate) fn stamp(stamp: &fe_host::DiskStamp) -> wire::DiskStamp {
    wire::DiskStamp {
        len: stamp.len,
        modified: stamp.modified.into(),
        dev: stamp.dev,
        ino: stamp.ino,
    }
}

/// The host's stamp for a wire one; `InvalidInput` for a time this machine
/// can't hold, which no file here has.
pub(crate) fn host_stamp(stamp: &wire::DiskStamp) -> io::Result<fe_host::DiskStamp> {
    let modified = stamp.modified.to_system_time().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "a stamp's time {:?} is out of this host's range",
                stamp.modified
            ),
        )
    })?;
    Ok(fe_host::DiskStamp {
        len: stamp.len,
        modified,
        dev: stamp.dev,
        ino: stamp.ino,
    })
}

pub(crate) fn expect(expect: &wire::WriteExpect) -> io::Result<fe_host::WriteExpect> {
    Ok(match expect {
        wire::WriteExpect::Overwrite => fe_host::WriteExpect::Overwrite,
        wire::WriteExpect::AsFound => fe_host::WriteExpect::AsFound,
        wire::WriteExpect::Absent => fe_host::WriteExpect::Absent,
        wire::WriteExpect::Matches(s) => fe_host::WriteExpect::Matches(host_stamp(s)?),
    })
}

pub(crate) fn file_kind(kind: fe_host::FileKind) -> wire::FileKind {
    match kind {
        fe_host::FileKind::File => wire::FileKind::File,
        fe_host::FileKind::Dir => wire::FileKind::Dir,
        fe_host::FileKind::Symlink => wire::FileKind::Symlink,
        fe_host::FileKind::Other => wire::FileKind::Other,
    }
}

pub(crate) fn stat(stat: &fe_host::Stat) -> wire::Stat {
    wire::Stat {
        kind: file_kind(stat.kind),
        stamp: stamp(&stat.stamp),
    }
}

pub(crate) fn dir_entry(entry: &fe_host::DirEntry) -> wire::DirEntry {
    wire::DirEntry {
        name: PathBytes::from(entry.name.as_os_str()),
        kind: file_kind(entry.kind),
    }
}

/// The request a `ListTree` makes, with no global excludes: the host lists
/// with its own.
pub(crate) fn list_request(list: &wire::ListTree) -> fe_host::ListRequest {
    fe_host::ListRequest {
        root: path(&list.root),
        rel: path(&list.rel),
        show_ignored: list.show_ignored,
        parent_ignored: list.parent_ignored,
        ids: list.ids.clone(),
        global_excludes: None,
    }
}

pub(crate) fn entry(entry: &fe_host::Entry) -> wire::Entry {
    wire::Entry {
        name: PathBytes::from(entry.name.as_os_str()),
        kind: match entry.kind {
            fe_host::EntryKind::File => wire::EntryKind::File,
            fe_host::EntryKind::Dir => wire::EntryKind::Dir,
            fe_host::EntryKind::Symlink => wire::EntryKind::Symlink,
        },
        ignored: entry.ignored,
        id: entry.id,
    }
}

pub(crate) fn listing_lost(lost: fe_host::ListingLost) -> wire::ListingLost {
    match lost {
        fe_host::ListingLost::Itself => wire::ListingLost::Itself,
        fe_host::ListingLost::Above => wire::ListingLost::Above,
        fe_host::ListingLost::Root => wire::ListingLost::Root,
    }
}

pub(crate) fn entry_id(id: &fe_host::EntryId) -> wire::EntryId {
    wire::EntryId {
        dev: id.dev,
        ino: id.ino,
        born: id.born,
    }
}

pub(crate) fn host_entry_id(id: &wire::EntryId) -> fe_host::EntryId {
    fe_host::EntryId {
        dev: id.dev,
        ino: id.ino,
        born: id.born,
    }
}

pub(crate) fn placed(placed: &fe_host::Placed) -> wire::Placed {
    wire::Placed {
        path: bytes(&placed.path),
        id: entry_id(&placed.id),
    }
}

pub(crate) fn created(created: &fe_host::Created) -> wire::Created {
    wire::Created {
        path: bytes(&created.path),
        first: placed(&created.first),
    }
}

pub(crate) fn trash_record(record: &fe_host::TrashRecord) -> wire::TrashRecord {
    wire::TrashRecord {
        path: bytes(&record.path),
        at: record.at.as_deref().map(bytes),
        id: entry_id(&record.id),
    }
}

pub(crate) fn host_trash_record(record: &wire::TrashRecord) -> fe_host::TrashRecord {
    fe_host::TrashRecord {
        path: path(&record.path),
        at: record.at.as_ref().map(path),
        id: host_entry_id(&record.id),
    }
}

pub(crate) fn fs_change(change: &fe_host::FsChange) -> wire::FsChange {
    match change {
        fe_host::FsChange::Path(p) => wire::FsChange::Path(bytes(p)),
        fe_host::FsChange::Rescan => wire::FsChange::Rescan,
    }
}

pub(crate) fn query(query: &wire::SearchQuery) -> fe_host::SearchQuery {
    fe_host::SearchQuery {
        pattern: query.pattern.clone(),
        regex: query.regex,
        case_sensitive: query.case_sensitive,
        whole_word: query.whole_word,
    }
}

pub(crate) fn options(options: &wire::SearchOptions) -> fe_host::SearchOptions {
    fe_host::SearchOptions {
        max_matches: usize::try_from(options.max_matches).unwrap_or(usize::MAX),
        threads: usize::try_from(options.threads).unwrap_or(usize::MAX),
    }
}

pub(crate) fn filter(
    filter: &wire::PathFilter,
    excluded: Option<&PathBytes>,
) -> fe_host::SearchFilter {
    fe_host::SearchFilter {
        include: filter.include.clone(),
        exclude: filter.exclude.clone(),
        excluded: excluded.map(path),
    }
}

fn wide(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

pub(crate) fn line_match(line: &fe_host::LineMatch) -> wire::LineMatch {
    wire::LineMatch {
        line_number: line.line_number,
        line_offset: line.line_offset,
        ranges: (line.ranges.iter())
            .map(|r| wide(r.start)..wide(r.end))
            .collect(),
        preview: line.preview.clone(),
        preview_start: wide(line.preview_start),
    }
}

pub(crate) fn file_matches(file: &fe_host::FileMatches) -> wire::FileMatches {
    wire::FileMatches {
        path: bytes(&file.path),
        rel: file.rel.clone(),
        lines: file.lines.iter().map(line_match).collect(),
    }
}

pub(crate) fn summary(summary: &fe_host::SearchSummary) -> wire::SearchSummary {
    wire::SearchSummary {
        files_searched: wide(summary.files_searched),
        files_matched: wide(summary.files_matched),
        matches: wide(summary.matches),
        binary_skipped: wide(summary.binary_skipped),
        errors: (summary.errors.iter())
            .map(|(p, message)| (bytes(p), message.clone()))
            .collect(),
        truncated: summary.truncated,
        cancelled: summary.cancelled,
    }
}

/// A wire offset as one here; `InvalidInput` past this machine's `usize`.
fn narrow(n: u64) -> io::Result<usize> {
    usize::try_from(n).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("an offset {n} is out of this host's range"),
        )
    })
}

pub(crate) fn change(change: &fe_collab::ChangeSet) -> wire::WireChange {
    wire::WireChange {
        edits: (change.edits().iter())
            .map(|(range, text)| (wide(range.start), wide(range.end), text.to_string()))
            .collect(),
    }
}

/// The room's changeset for a wire one, sorted and merged as
/// `ChangeSet::new` has it. The room checks its ranges against the text.
pub(crate) fn host_change(change: &wire::WireChange) -> io::Result<fe_collab::ChangeSet> {
    let edits = (change.edits.iter())
        .map(|(start, end, text)| Ok((narrow(*start)?..narrow(*end)?, text.as_str().into())))
        .collect::<io::Result<_>>()?;
    Ok(fe_collab::ChangeSet::new(edits))
}

pub(crate) fn presence(presence: &fe_collab::Presence) -> wire::WirePresence {
    wire::WirePresence {
        path: bytes(&presence.path),
        rev: presence.rev,
        selections: (presence.selections.iter())
            .map(|&(anchor, head)| (wide(anchor), wide(head)))
            .collect(),
        line: presence.line,
        top_line: presence.top_line,
        active: presence.active,
    }
}

pub(crate) fn host_presence(presence: &wire::WirePresence) -> io::Result<fe_collab::Presence> {
    Ok(fe_collab::Presence {
        path: path(&presence.path),
        rev: presence.rev,
        selections: (presence.selections.iter())
            .map(|&(anchor, head)| Ok((narrow(anchor)?, narrow(head)?)))
            .collect::<io::Result<_>>()?,
        line: presence.line,
        top_line: presence.top_line,
        active: presence.active,
    })
}

pub(crate) fn peer(peer: &fe_collab::Peer) -> wire::WirePeer {
    wire::WirePeer {
        id: peer.id,
        name: peer.name.clone(),
        color: peer.color,
        presence: peer.presence.as_ref().map(presence),
    }
}

/// `event` for participant `me`, as its join stream sends it. An
/// `Opened`'s text isn't in it: only its length, which the caller sends
/// after it as `OpenedText` chunks. A `Joined`'s peers and a `Changed`'s
/// edits are all in it, `more` 0, for the caller to split to fit frames.
pub(crate) fn collab_event(event: &fe_collab::RoomEvent, me: u64) -> wire::CollabEvent {
    use fe_collab::RoomEvent as E;
    use wire::CollabEvent as W;
    match event {
        E::Joined { peers } => W::Joined {
            me,
            peers: peers.iter().map(peer).collect(),
            more: 0,
        },
        E::PeerJoined(joined) => W::PeerJoined(peer(joined)),
        E::PeerLeft(id) => W::PeerLeft(*id),
        E::Opened { path, rev, text } => W::Opened {
            path: bytes(path),
            rev: *rev,
            len: text.as_ref().map(|text| wide(text.len())),
        },
        E::Changed {
            path,
            rev,
            by,
            changes,
            check,
        } => W::Changed {
            path: bytes(path),
            rev: *rev,
            by: *by,
            changes: change(changes),
            check: *check,
            more: 0,
        },
        E::Acked { path, rev, check } => W::Acked {
            path: bytes(path),
            rev: *rev,
            check: *check,
        },
        E::Presence { peer, presence: p } => W::Presence {
            peer: *peer,
            presence: presence(p),
        },
        E::Saved {
            path,
            rev,
            by,
            stamp: s,
        } => W::Saved {
            path: bytes(path),
            rev: *rev,
            by: *by,
            stamp: stamp(s),
        },
        E::Dropped { path, reason } => W::Dropped {
            path: bytes(path),
            reason: match reason {
                fe_collab::DropReason::Stale => wire::DropReason::Stale,
                fe_collab::DropReason::Invalid => wire::DropReason::Invalid,
                fe_collab::DropReason::TooLarge => wire::DropReason::TooLarge,
                fe_collab::DropReason::NotUnderRoot => wire::DropReason::NotUnderRoot,
            },
        },
        E::Ended(reason) => W::Ended(match reason {
            fe_collab::EndReason::FellBehind => wire::EndReason::FellBehind,
            // `Lost` is a client's own: this side's rooms never send it.
            fe_collab::EndReason::Closed | fe_collab::EndReason::Lost => wire::EndReason::Closed,
        }),
        // A client's own too: on the wire it is a join like any other.
        E::Rejoined { me, peers } => W::Joined {
            me: *me,
            peers: peers.iter().map(peer).collect(),
            more: 0,
        },
    }
}
