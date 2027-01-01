//! A file that grows under a view: `check_growth` tells an append from a
//! rotation, `grow` extends the view and `LineIndex::extend` the index.

use std::fs::{self, File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use fe_fileview::{
    CHUNK_BYTES, FileText, FileView, Freshness, Growth, IndexState, LineIndex, Progress, ReadError,
};
use fe_text::TextSource;
use rand::{Rng, SeedableRng, rngs::StdRng};

/// Comfortably more than the 4 KiB kept at each end of a view.
const LONG: usize = 64 * 1024;

fn append(path: &Path, bytes: &[u8]) {
    let mut file = OpenOptions::new().append(true).open(path).unwrap();
    file.write_all(bytes).unwrap();
}

fn write_at(path: &Path, at: u64, bytes: &[u8]) {
    let mut file = OpenOptions::new().write(true).open(path).unwrap();
    file.seek(SeekFrom::Start(at)).unwrap();
    file.write_all(bytes).unwrap();
}

fn wait_until_done(index: &LineIndex) -> Progress {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let progress = index.progress();
        if progress.state != IndexState::Building {
            return progress;
        }
        assert!(Instant::now() < deadline, "still building: {progress:?}");
        thread::sleep(Duration::from_millis(1));
    }
}

/// `count` numbered lines of mixed lengths, ASCII and not, ending in `\n`.
fn lines(first: usize, count: usize) -> Vec<u8> {
    let mut bytes = Vec::new();
    for line in first..first + count {
        let pad = "é😀x".repeat(line % 7);
        bytes.extend_from_slice(format!("{line:06} INFO entry {pad}\n").as_bytes());
    }
    bytes
}

/// A view of `bytes` written at `dir/name`, and its complete index.
fn open_indexed(dir: &Path, name: &str, bytes: &[u8]) -> (PathBuf, Arc<FileView>, Arc<LineIndex>) {
    let path = dir.join(name);
    fs::write(&path, bytes).unwrap();
    let view = Arc::new(FileView::open(&path).unwrap());
    let index = Arc::new(LineIndex::build(Arc::clone(&view)));
    assert_eq!(wait_until_done(&index).state, IndexState::Complete);
    (path, view, index)
}

/// Asserts that `view` and `index` read exactly `bytes`.
fn assert_reads(view: &Arc<FileView>, index: &Arc<LineIndex>, bytes: &[u8], what: &str) {
    assert_eq!(view.len(), bytes.len() as u64, "{what}");
    assert_eq!(view.bytes(0..u64::MAX).unwrap(), bytes, "{what}");
    let starts: Vec<u64> = std::iter::once(0)
        .chain(
            (0..bytes.len())
                .filter(|&ix| bytes[ix] == b'\n')
                .map(|ix| ix as u64 + 1),
        )
        .collect();
    let progress = index.progress();
    assert_eq!(progress.state, IndexState::Complete, "{what}");
    assert_eq!(progress.scanned, bytes.len() as u64, "{what}");
    assert_eq!(progress.rows as usize + 1, starts.len(), "{what}");
    // The first and last rows, and every 61st: each query walks up to 63
    // rows, so all of them would be slow in a debug build.
    let rows = starts.len();
    let sample = (0..rows.min(70))
        .chain(rows.saturating_sub(70)..rows)
        .chain((0..rows).step_by(61));
    let text = FileText::new(Arc::clone(view), Arc::clone(index));
    for row in sample {
        let start = starts[row];
        assert_eq!(
            index.row_start(row as u32).unwrap(),
            Some(start),
            "{what}: row {row}"
        );
        let offset = start + (row as u64 % 5);
        if offset < bytes.len() as u64 {
            let found = index.row_for_offset(offset).unwrap();
            let expected = starts.partition_point(|&start| start <= offset) - 1;
            assert_eq!(found, Some(expected as u32), "{what}: offset {offset}");
        }
        let end = starts
            .get(row + 1)
            .map_or(bytes.len(), |&next| next as usize - 1);
        let line = &bytes[start as usize..end];
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        assert_eq!(
            text.row_len(row as u32) as usize,
            line.len(),
            "{what}: row {row}"
        );
        // Invalid UTF-8 reads as `?`s; the tests that cut chars check those.
        if let Ok(line) = std::str::from_utf8(line) {
            assert_eq!(text.row_to_string(row as u32), line, "{what}: row {row}");
        }
    }
    assert_eq!(text.len(), bytes.len(), "{what}");
    assert_eq!(text.row_count() as usize, starts.len(), "{what}");
    if let Ok(whole) = std::str::from_utf8(bytes) {
        let read = text.slice_to_string(0..bytes.len());
        assert_eq!(read, whole.replace("\r\n", "\n"), "{what}");
    }
    assert_eq!(text.error(), None, "{what}");
}

#[test]
fn an_append_grows_the_view_and_the_index() {
    let dir = tempfile::tempdir().unwrap();
    // Not a whole number of chunks, so the last chunk is short.
    let mut bytes = lines(0, 3000);
    let (path, view, index) = open_indexed(dir.path(), "app.log", &bytes);
    assert!(!(bytes.len() as u64).is_multiple_of(CHUNK_BYTES));
    let old_len = view.len();
    // Cache the short last chunk, and take a snapshot.
    assert!(!view.read(old_len - 10..old_len).unwrap().is_empty());
    let before = FileText::new(Arc::clone(&view), Arc::clone(&index));
    let before_rows = before.row_count();

    // Past a chunk edge, so the extension scans more than one chunk.
    let more = lines(3000, 20_000);
    append(&path, &more);
    bytes.extend_from_slice(&more);
    let len = bytes.len() as u64;
    assert!(len / CHUNK_BYTES > old_len / CHUNK_BYTES + 1);
    assert_eq!(view.check_growth(), Growth::Grew { len });
    // Nothing moves until the caller grows the view.
    assert_eq!(view.len(), old_len);
    assert_eq!(view.bytes(old_len..len).unwrap(), b"");

    view.grow(len).unwrap();
    assert_eq!(view.len(), len);
    // The stale-short chunk isn't served for the new bytes.
    assert_eq!(
        view.bytes(old_len - 10..len).unwrap(),
        &bytes[old_len as usize - 10..]
    );
    let rows = view.rows_from(old_len, 2).unwrap();
    assert_eq!(
        rows.lines[0].as_bytes(),
        &more[..more.iter().position(|&b| b == b'\n').unwrap()]
    );

    // The index is complete up to where it was until extended.
    let progress = index.progress();
    assert_eq!(
        (progress.state, progress.scanned),
        (IndexState::Complete, old_len)
    );
    assert_eq!(index.row_for_offset(len - 1).unwrap(), None);
    index.extend();
    wait_until_done(&index);
    assert_reads(&view, &index, &bytes, "after the append");
    assert_eq!(view.check_growth(), Growth::Unchanged);
    assert_eq!(view.check(), Freshness::Unchanged);

    // The snapshot taken before still reads as it did.
    assert_eq!(before.row_count(), before_rows);
    assert_eq!(before.len(), old_len as usize);
    assert_eq!(
        before.slice_to_string(0..len as usize).as_bytes(),
        &bytes[..old_len as usize]
    );

    // A second append, and a grow to a length already reached does nothing.
    let more = lines(23_000, 10);
    append(&path, &more);
    bytes.extend_from_slice(&more);
    let Growth::Grew { len } = view.check_growth() else {
        panic!("not an append")
    };
    view.grow(len).unwrap();
    view.grow(len - 1).unwrap();
    view.grow(len).unwrap();
    assert_eq!(view.len(), len);
    index.extend();
    wait_until_done(&index);
    assert_reads(&view, &index, &bytes, "after the second append");
}

#[test]
fn extending_goes_back_to_building_until_the_new_end() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("stepped.log");
    let mut bytes = lines(0, 100);
    fs::write(&path, &bytes).unwrap();
    let view = Arc::new(FileView::open(&path).unwrap());
    let (index, mut step) = LineIndex::build_stepped(Arc::clone(&view));
    let index = Arc::new(index);
    assert_eq!(step.next().unwrap().state, IndexState::Complete);
    assert!(step.next().is_none());

    // Two chunks and a bit more.
    let more = vec![b'x'; 2 * CHUNK_BYTES as usize + 10];
    append(&path, &more);
    append(&path, b"\nlast");
    bytes.extend_from_slice(&more);
    bytes.extend_from_slice(b"\nlast");
    let Growth::Grew { len } = view.check_growth() else {
        panic!("not an append")
    };
    view.grow(len).unwrap();
    // A second call while the first's scan runs starts nothing more.
    index.extend();
    index.extend();
    let old_rows = 100;
    assert_eq!(index.progress().state, IndexState::Building);
    assert_eq!(
        index.row_start(old_rows).unwrap(),
        Some(lines(0, 100).len() as u64)
    );
    let states: Vec<_> = step.by_ref().map(|progress| progress.state).collect();
    assert_eq!(
        states,
        [
            IndexState::Building,
            IndexState::Building,
            IndexState::Complete
        ]
    );
    assert_reads(&view, &index, &bytes, "stepped");
    // Extending a complete index of the whole view does nothing.
    index.extend();
    assert_eq!(index.progress().state, IndexState::Complete);
    drop(index);
    assert!(step.exited_within(Duration::from_secs(5)));
}

#[test]
fn a_build_still_running_reaches_the_grown_length() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("running.log");
    let mut bytes = lines(0, 20_000);
    fs::write(&path, &bytes).unwrap();
    let view = Arc::new(FileView::open(&path).unwrap());
    let (index, mut step) = LineIndex::build_stepped(Arc::clone(&view));
    let index = Arc::new(index);
    assert_eq!(step.next().unwrap().state, IndexState::Building);

    let more = lines(20_000, 10);
    append(&path, &more);
    bytes.extend_from_slice(&more);
    let Growth::Grew { len } = view.check_growth() else {
        panic!("not an append")
    };
    view.grow(len).unwrap();
    index.extend();
    while step.next().is_some() {}
    assert_reads(&view, &index, &bytes, "grown mid-build");
}

#[test]
fn a_partial_last_line_completes() {
    let dir = tempfile::tempdir().unwrap();
    let (path, view, index) = open_indexed(dir.path(), "partial.log", b"first\r\nsecond ha");
    let text = FileText::new(Arc::clone(&view), Arc::clone(&index));
    assert_eq!(text.row_count(), 2);
    assert_eq!(text.row_to_string(1), "second ha");

    // The rest of the line, a whole line, and half of the next, cut inside
    // a char.
    let more = "lf done\r\nthird\nfourth é".as_bytes();
    append(&path, &more[..more.len() - 1]);
    let Growth::Grew { len } = view.check_growth() else {
        panic!("not an append")
    };
    view.grow(len).unwrap();
    index.extend();
    wait_until_done(&index);
    let grown = FileText::new(Arc::clone(&view), Arc::clone(&index));
    assert_eq!(grown.row_count(), 4);
    assert_eq!(grown.row_to_string(1), "second half done");
    assert_eq!(grown.row_to_string(2), "third");
    // The cut char reads as a `?` for its byte, as any cut char does.
    assert_eq!(grown.row_to_string(3), "fourth ?");
    // The old snapshot still ends where it did.
    assert_eq!(text.row_count(), 2);
    assert_eq!(text.row_to_string(1), "second ha");

    // The char's last byte completes it.
    append(&path, &more[more.len() - 1..]);
    let Growth::Grew { len } = view.check_growth() else {
        panic!("not an append")
    };
    view.grow(len).unwrap();
    index.extend();
    wait_until_done(&index);
    let done = FileText::new(Arc::clone(&view), Arc::clone(&index));
    assert_eq!(done.row_count(), 4);
    assert_eq!(done.row_to_string(3), "fourth é");
    let whole = b"first\r\nsecond half done\r\nthird\nfourth \xc3\xa9";
    assert_reads(&view, &index, whole, "completed");
}

#[test]
fn an_empty_file_grows() {
    let dir = tempfile::tempdir().unwrap();
    let (path, view, index) = open_indexed(dir.path(), "empty.log", b"");
    assert_eq!(view.check_growth(), Growth::Unchanged);
    append(&path, b"one\ntw");
    assert_eq!(view.check_growth(), Growth::Grew { len: 6 });
    view.grow(6).unwrap();
    index.extend();
    wait_until_done(&index);
    assert_reads(&view, &index, b"one\ntw", "from empty");
}

#[test]
fn truncation_is_changed() {
    let dir = tempfile::tempdir().unwrap();
    let bytes = lines(0, 2000);
    let (path, view, _) = open_indexed(dir.path(), "truncated.log", &bytes);
    let file = OpenOptions::new().write(true).open(&path).unwrap();
    file.set_len(bytes.len() as u64 - 100).unwrap();
    assert_eq!(view.check_growth(), Growth::Changed);
    file.set_len(0).unwrap();
    assert_eq!(view.check_growth(), Growth::Changed);
    // Grown past the old length again, its ends are zeros, not what the view
    // kept.
    file.set_len(bytes.len() as u64 + 10).unwrap();
    assert_eq!(view.check_growth(), Growth::Changed);
    assert!(matches!(
        view.grow(bytes.len() as u64 + 10),
        Err(ReadError::Changed)
    ));
    assert_eq!(view.len(), bytes.len() as u64);
}

#[test]
fn copytruncate_then_regrow_is_changed() {
    let dir = tempfile::tempdir().unwrap();
    let bytes = lines(0, 2000);
    let (path, view, _) = open_indexed(dir.path(), "copied.log", &bytes);
    let len = bytes.len();

    // logrotate's copytruncate: copy, truncate in place, and the writer
    // carries on, past the old length before the next check.
    fs::copy(&path, dir.path().join("copied.log.1")).unwrap();
    OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(0)
        .unwrap();
    append(&path, &lines(5000, 3000));
    assert!(fs::metadata(&path).unwrap().len() > len as u64);
    assert_eq!(view.check_growth(), Growth::Changed);

    // The tail before the old end can by chance be the same: the head tells.
    let mut regrown = lines(7000, 10);
    regrown.resize(len - LONG, b'.');
    regrown.extend_from_slice(&bytes[len - LONG..]);
    regrown.extend_from_slice(b"more\n");
    fs::write(&path, &regrown).unwrap();
    assert_eq!(view.check_growth(), Growth::Changed);
    assert!(matches!(
        view.grow(regrown.len() as u64),
        Err(ReadError::Changed)
    ));
    assert_eq!(view.len(), len as u64);
}

#[test]
fn rename_and_create_is_changed() {
    let dir = tempfile::tempdir().unwrap();
    let bytes = lines(0, 2000);
    let (path, view, _) = open_indexed(dir.path(), "renamed.log", &bytes);

    // logrotate's create: the old file is renamed, a new one made at the
    // path. Even a new file that reads as an append of the old one is a
    // rotation, since the view's descriptor reads the old file.
    fs::rename(&path, dir.path().join("renamed.log.1")).unwrap();
    let mut next = bytes.clone();
    next.extend_from_slice(b"appended\n");
    fs::write(&path, &next).unwrap();
    assert_eq!(view.check_growth(), Growth::Changed);
    assert_eq!(view.check(), Freshness::Changed);

    // Gone altogether.
    fs::remove_file(&path).unwrap();
    assert_eq!(view.check_growth(), Growth::Changed);
}

#[test]
fn an_in_place_rewrite_is_changed() {
    let dir = tempfile::tempdir().unwrap();
    let bytes = lines(0, 2000);
    let len = bytes.len() as u64;
    let (path, view, _) = open_indexed(dir.path(), "rewritten.log", &bytes);

    // Same length, new mtime: only a rewrite gives that. The mtime is set,
    // since a coarse clock could leave it as it was.
    write_at(&path, len / 2, b"REWRITTEN");
    let later = SystemTime::now() + Duration::from_secs(5);
    File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(later)
        .unwrap();
    assert_eq!(view.check_growth(), Growth::Changed);

    // A rewrite of the last bytes, then an append.
    fs::write(&path, &bytes).unwrap();
    write_at(&path, len - 20, b"rewritten");
    append(&path, b"appended\n");
    assert_eq!(view.check_growth(), Growth::Changed);

    // A rewrite of the first bytes, then an append.
    fs::write(&path, &bytes).unwrap();
    write_at(&path, 100, b"rewritten");
    append(&path, b"appended\n");
    assert_eq!(view.check_growth(), Growth::Changed);

    // Put back as it was and appended to, it is an append after all.
    fs::write(&path, &bytes).unwrap();
    append(&path, b"appended\n");
    assert_eq!(view.check_growth(), Growth::Grew { len: len + 9 });

    // Rewritten between the check and the grow: the grow refuses and the view
    // stays as it was.
    write_at(&path, len - 4, b"!!!!");
    assert!(matches!(view.grow(len + 9), Err(ReadError::Changed)));
    assert_eq!(view.len(), len);
    assert_eq!(view.check_growth(), Growth::Changed);
}

#[test]
fn check_still_answers_changed_for_an_append() {
    let dir = tempfile::tempdir().unwrap();
    let bytes = lines(0, 100);
    let (path, view, _) = open_indexed(dir.path(), "reload.log", &bytes);
    assert_eq!(view.check(), Freshness::Unchanged);

    append(&path, b"appended\n");
    // A viewer not in log mode, or the hex viewer, calls `check` and offers
    // Reload; only a log-mode viewer asks `check_growth`.
    assert_eq!(view.check(), Freshness::Changed);
    assert!(matches!(view.check_growth(), Growth::Grew { .. }));
    assert_eq!(view.check(), Freshness::Changed, "asking doesn't grow");

    // A grown view is checked against what it grew to.
    let Growth::Grew { len } = view.check_growth() else {
        unreachable!()
    };
    view.grow(len).unwrap();
    assert_eq!(view.check(), Freshness::Unchanged);
    append(&path, b"again\n");
    assert_eq!(view.check(), Freshness::Changed);
}

#[test]
fn reads_during_grows_see_the_old_or_the_new_length() {
    let dir = tempfile::tempdir().unwrap();
    // The file only ever holds a prefix of `all`.
    let all = Arc::new(lines(0, 60_000));
    let start = 5000;
    let (path, view, index) = open_indexed(dir.path(), "racing.log", &all[..start]);
    let done = Arc::new(AtomicBool::new(false));
    // The appends start once every reader is running.
    let racing = Arc::new(Barrier::new(4));
    let readers: Vec<_> = (0..3u64)
        .map(|seed| {
            let (all, view, index, done, racing) = (
                Arc::clone(&all),
                Arc::clone(&view),
                Arc::clone(&index),
                Arc::clone(&done),
                Arc::clone(&racing),
            );
            thread::spawn(move || {
                let mut rng = StdRng::seed_from_u64(seed);
                racing.wait();
                loop {
                    let len = view.len();
                    let from = rng.random_range(0..=len);
                    let to = from + rng.random_range(0..2 * CHUNK_BYTES);
                    let bytes = view.bytes(from..to).unwrap();
                    assert_eq!(
                        bytes,
                        &all[from as usize..from as usize + bytes.len()],
                        "{from}..{to}"
                    );
                    assert!(from + bytes.len() as u64 >= to.min(len), "{from}..{to}");
                    let text = FileText::new(Arc::clone(&view), Arc::clone(&index));
                    let row = rng.random_range(0..text.row_count());
                    let start = text.row_start(row);
                    let line = &all[start..start + text.row_len(row) as usize];
                    // A row cut inside a char reads it as `?`s.
                    if let Ok(line) = std::str::from_utf8(line) {
                        assert_eq!(text.row_to_string(row), line, "row {row}");
                    }
                    assert_eq!(text.error(), None);
                    // Asked after a read: a reader that gets no turn until
                    // the last append still reads.
                    if done.load(Ordering::Relaxed) {
                        break;
                    }
                }
            })
        })
        .collect();

    racing.wait();
    let mut rng = StdRng::seed_from_u64(9);
    let mut at = start;
    while at < all.len() {
        let next = (at + rng.random_range(1..LONG)).min(all.len());
        append(&path, &all[at..next]);
        at = next;
        assert_eq!(view.check_growth(), Growth::Grew { len: at as u64 });
        view.grow(at as u64).unwrap();
        index.extend();
    }
    wait_until_done(&index);
    done.store(true, Ordering::Relaxed);
    for reader in readers {
        reader.join().unwrap();
    }
    assert_reads(&view, &index, &all, "after the race");
}

/// What one stress iteration does to the file.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Op {
    Nothing,
    /// One append or several, maybe ending mid-line or mid-char.
    Append,
    /// Cut short, keeping a prefix.
    Truncate,
    /// Cut to nothing and written past the old length.
    CopyTruncate,
    /// Renamed away and a new file made at the path.
    RenameAndCreate,
    /// Bytes at one end rewritten, then appended to.
    Rewrite,
}

#[test]
fn a_thousand_appends_and_truncations_never_misread() {
    let mut rng = StdRng::seed_from_u64(2554);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("stress.log");
    // Every write takes the next bytes of a stream of numbered lines, so no
    // write repeats what was there.
    let mut stream = Vec::new();
    let mut numbered = 0;
    let mut take = |n: usize| {
        while stream.len() < n {
            stream.extend_from_slice(&lines(numbered, 1000));
            numbered += 1000;
        }
        stream.drain(..n).collect::<Vec<u8>>()
    };

    let mut bytes = take(LONG);
    let (_, mut view, mut index) = open_indexed(dir.path(), "stress.log", &bytes);
    let mut counts = [0; 6];
    for i in 0..1000 {
        let op = match rng.random_range(0..20) {
            0 => Op::Nothing,
            1..=10 => Op::Append,
            11..=14 if !bytes.is_empty() => Op::Truncate,
            15 | 16 => Op::CopyTruncate,
            17 => Op::RenameAndCreate,
            18 | 19 if !bytes.is_empty() => Op::Rewrite,
            _ => Op::Append,
        };
        counts[op as usize] += 1;
        let old = bytes.clone();
        let size = |rng: &mut StdRng| {
            if rng.random_bool(0.05) {
                rng.random_range(1..2 * CHUNK_BYTES as usize)
            } else {
                rng.random_range(1..300)
            }
        };
        match op {
            Op::Nothing => {}
            Op::Append => {
                for _ in 0..rng.random_range(1..4) {
                    let more = take(size(&mut rng));
                    append(&path, &more);
                    bytes.extend_from_slice(&more);
                }
            }
            Op::Truncate => {
                let len = rng.random_range(0..bytes.len());
                bytes.truncate(len);
                let file = OpenOptions::new().write(true).open(&path).unwrap();
                file.set_len(len as u64).unwrap();
            }
            Op::CopyTruncate => {
                bytes = take(old.len() + size(&mut rng));
                let file = OpenOptions::new().write(true).open(&path).unwrap();
                file.set_len(0).unwrap();
                append(&path, &bytes);
            }
            Op::RenameAndCreate => {
                fs::rename(&path, dir.path().join("stress.log.1")).unwrap();
                if rng.random_bool(0.5) {
                    // Even as an append of the old one.
                    bytes.extend_from_slice(&take(size(&mut rng)));
                } else {
                    bytes = take(size(&mut rng));
                }
                fs::write(&path, &bytes).unwrap();
            }
            Op::Rewrite => {
                let span = rng.random_range(1..=bytes.len().min(4096));
                let at = if rng.random_bool(0.5) {
                    rng.random_range(0..=bytes.len().min(4096) - span)
                } else {
                    bytes.len() - span - rng.random_range(0..=bytes.len().min(4096) - span)
                };
                for byte in &mut bytes[at..at + span] {
                    *byte ^= 0x20;
                }
                write_at(&path, at as u64, &bytes[at..at + span]);
                let more = take(size(&mut rng));
                append(&path, &more);
                bytes.extend_from_slice(&more);
            }
        }

        // Before any check, the view reads what it recorded, or says it
        // can't: an append and a truncation leave what's left in place.
        for _ in 0..4 {
            let from = rng.random_range(0..=old.len() as u64);
            let to = from + rng.random_range(0..CHUNK_BYTES);
            match (view.bytes(from..to), op) {
                (Ok(read), Op::Nothing | Op::Append | Op::Truncate) => {
                    let end = (to as usize).min(old.len());
                    assert_eq!(read, &old[from as usize..end], "{i} {op:?}: {from}..{to}");
                }
                (Err(ReadError::Changed), Op::Truncate) => {}
                (Err(ReadError::Changed), _) if op != Op::Nothing && op != Op::Append => {}
                (Ok(_), _) => {}
                (Err(error), _) => panic!("{i} {op:?}: {from}..{to}: {error}"),
            }
        }
        if op == Op::Nothing || op == Op::Append {
            let row = rng.random_range(0..=index.progress().rows);
            assert!(index.row_start(row).unwrap().is_some(), "{i} {op:?}");
        }

        let what = format!("iteration {i}, {op:?}");
        match (view.check_growth(), op) {
            (Growth::Unchanged, Op::Nothing) => {}
            (Growth::Grew { len }, Op::Append) => {
                assert_eq!(len, bytes.len() as u64, "{what}");
                view.grow(len).unwrap();
                index.extend();
                wait_until_done(&index);
            }
            (
                Growth::Changed,
                Op::Truncate | Op::CopyTruncate | Op::RenameAndCreate | Op::Rewrite,
            ) => {
                // Follow the name, as `tail -F` does.
                view = Arc::new(FileView::open(&path).unwrap());
                index = Arc::new(LineIndex::build(Arc::clone(&view)));
                wait_until_done(&index);
            }
            (growth, _) => panic!("{what}: {growth:?}"),
        }
        assert_reads(&view, &index, &bytes, &what);

        // Keep the file small enough to check whole every time.
        if bytes.len() > 2 * CHUNK_BYTES as usize {
            bytes = take(LONG);
            fs::write(&path, &bytes).unwrap();
            view = Arc::new(FileView::open(&path).unwrap());
            index = Arc::new(LineIndex::build(Arc::clone(&view)));
            wait_until_done(&index);
        }
    }
    assert!(counts.iter().all(|&count| count > 10), "{counts:?}");
}
