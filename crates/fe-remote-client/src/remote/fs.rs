//! [`FsHost`] over channel 1: each call is the [`FsOp`] of its name, and
//! the server's reply is what the host's call returned (D § 5). Reads run
//! once more on the next connection if their link drops; writes never
//! (D § 7).

use super::RemoteHost;
use super::conn::{Failed, Retry};
use super::wire;
use fe_host::{
    Conflict, Created, DirEntry, DiskStamp, FsHost, ListReply, ListRequest, Placed, Stat,
    TrashRecord, WriteError, WriteExpect,
};
use fe_remote_proto::{CHUNK, Event, FsData, FsOp, Mux, MuxError, Status, Stream, chan};
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};

/// The longest file read from the host: past it, the error comes before a
/// byte is set aside. A window opens a longer local file only as a mapped,
/// read-only view (fe-workbench's `LARGE_FILE_BYTES`), never as one read.
const MAX_READ: u64 = 512 << 20;

/// The most memory a listing's entries may take, names included: some
/// 800,000 of them.
const MAX_LISTING: usize = 64 << 20;

/// Sends `op` on `chan`.
pub(super) fn request<T: serde::Serialize>(mux: &Mux, chan: u16, op: &T) -> Result<Stream, Failed> {
    mux.request(chan, op).map_err(mux_failed)
}

/// A send or a request the mux refused: the link's loss, or a body this
/// side shouldn't have made.
pub(super) fn mux_failed(error: MuxError) -> Failed {
    match error {
        MuxError::LinkLost(_) => Failed::Lost,
        error => Failed::Io(io::Error::other(error)),
    }
}

/// How a reply's `End` ends the call; `Ok` for `Status::Ok`.
pub(super) fn ended(status: Status) -> Result<(), Failed> {
    match status {
        Status::Ok => Ok(()),
        Status::Error(error) => Err(Failed::Io(error.into())),
        // Nothing here cancels a call before its end, but a host that
        // cancelled one gives no outcome.
        Status::Cancelled => Err(Failed::Io(io::Error::new(
            io::ErrorKind::Interrupted,
            "the host cancelled the call",
        ))),
        Status::LinkLost => Err(Failed::Lost),
    }
}

/// Takes the reply's data, each through `take`, until its end.
fn reply(mut stream: Stream, mut take: impl FnMut(FsData) -> io::Result<()>) -> Result<(), Failed> {
    loop {
        match stream.recv() {
            Some(Event::Data(bytes)) => {
                let data = (stream.decode::<FsData>(&bytes)).map_err(wire::invalid)?;
                take(data)?;
            }
            Some(Event::End(status)) => return ended(status),
            // A call's events end with its `End`, the link's loss included.
            None => return Err(Failed::Lost),
        }
    }
}

/// Sends the `bytes` an upload's request announced, each chunk as the
/// body `body` makes of it. A send the mux
/// refuses for anything but the link means the host has ended the reply
/// already: its end says why.
pub(super) fn upload<T: serde::Serialize>(
    stream: &Stream,
    bytes: &[u8],
    body: impl Fn(Vec<u8>) -> T,
) -> Result<(), Failed> {
    for chunk in bytes.chunks(CHUNK) {
        match stream.send(&body(chunk.to_vec())) {
            Ok(()) => {}
            Err(MuxError::LinkLost(_)) => return Err(Failed::Lost),
            Err(_) => break,
        }
    }
    Ok(())
}

fn unexpected(data: &FsData) -> io::Error {
    wire::invalid(format_args!("unexpected {data:?}"))
}

impl RemoteHost {
    /// Runs `op`, taking each body of its reply through `take`, which a
    /// run starts afresh: what a lost run took is dropped.
    fn fs_call<S>(
        &self,
        retry: Retry,
        op: &FsOp,
        upload_bytes: Option<&[u8]>,
        start: impl Fn() -> S,
        take: impl Fn(&mut S, FsData) -> io::Result<()>,
    ) -> io::Result<S> {
        self.conn.run(retry, |mux| {
            let stream = request(mux, chan::FS, op)?;
            if let Some(bytes) = upload_bytes {
                upload(&stream, bytes, FsData::Bytes)?;
            }
            let mut state = start();
            reply(stream, |data| take(&mut state, data))?;
            Ok(state)
        })
    }

    /// Runs `op`, whose reply is one body that `pick` reads.
    fn fs_one<T>(
        &self,
        retry: Retry,
        op: FsOp,
        pick: impl Fn(FsData) -> io::Result<T>,
    ) -> io::Result<T> {
        let got = self.fs_call(
            retry,
            &op,
            None,
            || None,
            |got, data| {
                if got.is_some() {
                    return Err(unexpected(&data));
                }
                *got = Some(pick(data)?);
                Ok(())
            },
        )?;
        got.ok_or_else(|| wire::invalid(format_args!("{op:?} ended with no reply")))
    }

    fn fs_path(&self, retry: Retry, op: FsOp) -> io::Result<PathBuf> {
        self.fs_one(retry, op, |data| match data {
            FsData::Path(path) => Ok(wire::path(&path)),
            data => Err(unexpected(&data)),
        })
    }

    fn fs_placed(&self, op: FsOp) -> io::Result<Placed> {
        self.fs_one(Retry::Never, op, |data| match data {
            FsData::Placed(placed) => Ok(wire::placed(&placed)),
            data => Err(unexpected(&data)),
        })
    }

    fn fs_bool(&self, op: FsOp) -> io::Result<bool> {
        self.fs_one(Retry::Once, op, |data| match data {
            FsData::Bool(found) => Ok(found),
            data => Err(unexpected(&data)),
        })
    }
}

/// A `Read`'s reply as it comes: the file's stamp and length, then its
/// bytes.
#[derive(Default)]
struct File {
    head: Option<(DiskStamp, u64)>,
    bytes: Vec<u8>,
}

/// A listing as its batches come, held to [`MAX_LISTING`].
struct Listing<T> {
    entries: Vec<T>,
    bytes: usize,
}

impl<T> Default for Listing<T> {
    fn default() -> Self {
        Listing {
            entries: Vec::new(),
            bytes: 0,
        }
    }
}

impl<T> Listing<T> {
    /// Adds `batch`, each entry read by `make` and its name `name_len` bytes
    /// long, unless that goes past the cap.
    fn add<W>(
        &mut self,
        batch: &[W],
        name_len: impl Fn(&W) -> usize,
        make: impl Fn(&W) -> T,
    ) -> io::Result<()> {
        let names: usize = batch.iter().map(name_len).sum();
        self.bytes += batch.len() * size_of::<T>() + names;
        if self.bytes > MAX_LISTING {
            return Err(too_large(format_args!(
                "the host's listing is over {MAX_LISTING} bytes"
            )));
        }
        self.entries.extend(batch.iter().map(make));
        Ok(())
    }
}

fn too_large(what: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::FileTooLarge, what.to_string())
}

impl FsHost for RemoteHost {
    fn read(&self, path: &Path) -> io::Result<(Vec<u8>, DiskStamp)> {
        let op = FsOp::Read {
            path: wire::bytes(path),
        };
        let file = self.fs_call(Retry::Once, &op, None, File::default, |file, data| {
            match (data, &file.head) {
                (FsData::File { stamp, len }, None) => {
                    if len > MAX_READ {
                        return Err(too_large(format_args!(
                            "the host's file is {len} bytes, over the {MAX_READ} a remote read takes"
                        )));
                    }
                    // At most 4 MiB set aside before the bytes come, so a
                    // length alone can't make this side allocate.
                    let reserve = usize::try_from(len).unwrap_or(0).min(4 << 20);
                    file.bytes.reserve_exact(reserve);
                    file.head = Some((wire::host_stamp(&stamp)?, len));
                }
                (FsData::Bytes(chunk), Some((_, len)))
                    if file.bytes.len() as u64 + chunk.len() as u64 <= *len =>
                {
                    file.bytes.extend_from_slice(&chunk);
                }
                (data, _) => return Err(unexpected(&data)),
            }
            Ok(())
        })?;
        match file.head {
            Some((stamp, len)) if file.bytes.len() as u64 == len => Ok((file.bytes, stamp)),
            _ => Err(wire::invalid("a read ended short of its file")),
        }
    }

    fn write_atomic(
        &self,
        path: &Path,
        bytes: &[u8],
        expect: WriteExpect,
    ) -> Result<DiskStamp, WriteError> {
        let op = FsOp::WriteAtomic {
            path: wire::bytes(path),
            len: bytes.len() as u64,
            expect: wire::expect(expect),
        };
        let written = self.fs_call(
            Retry::Never,
            &op,
            Some(bytes),
            || None,
            |got, data| {
                let outcome = match data {
                    FsData::Written(stamp) if got.is_none() => Ok(wire::host_stamp(&stamp)?),
                    FsData::Conflict { current } if got.is_none() => Err(Conflict {
                        current: current.as_ref().map(wire::host_stamp).transpose()?,
                    }),
                    data => return Err(unexpected(&data)),
                };
                *got = Some(outcome);
                Ok(())
            },
        )?;
        match written {
            Some(Ok(stamp)) => Ok(stamp),
            Some(Err(conflict)) => Err(WriteError::Conflict(conflict)),
            None => Err(wire::invalid("a write ended with no outcome").into()),
        }
    }

    fn stat(&self, path: &Path) -> io::Result<Option<Stat>> {
        let op = FsOp::Stat {
            path: wire::bytes(path),
        };
        self.fs_one(Retry::Once, op, |data| match data {
            FsData::Stat(stat) => stat.as_ref().map(wire::stat).transpose(),
            data => Err(unexpected(&data)),
        })
    }

    fn list_dir(&self, path: &Path) -> io::Result<Vec<DirEntry>> {
        let op = FsOp::ListDir {
            path: wire::bytes(path),
        };
        let listing =
            self.fs_call(
                Retry::Once,
                &op,
                None,
                Listing::default,
                |listing, data| match data {
                    FsData::Entries(batch) => {
                        listing.add(&batch, |e| e.name.0.len(), wire::dir_entry)
                    }
                    data => Err(unexpected(&data)),
                },
            )?;
        Ok(listing.entries)
    }

    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
        let op = FsOp::Canonicalize {
            path: wire::bytes(path),
        };
        self.fs_path(Retry::Once, op)
    }

    fn list_tree(&self, request: &ListRequest) -> ListReply {
        // Refused here as the host would, reading nothing.
        if let Err(error) = request.check() {
            return ListReply {
                result: Err(error),
                id: None,
                lost: None,
            };
        }
        let op = FsOp::ListTree(wire::list_tree(request));
        // The entries, then the directory's id; or why it's gone, before
        // the error.
        let mut lost = None;
        let listed = self.conn.run(Retry::Once, |mux| {
            let stream = request_fs(mux, &op)?;
            let mut listing = Listing::default();
            let mut id = None;
            lost = None;
            reply(stream, |data| {
                match data {
                    FsData::Tree(batch) if id.is_none() => {
                        listing.add(&batch, |e| e.name.0.len(), wire::entry)?;
                    }
                    FsData::Listed { id: listed } if id.is_none() => id = Some(listed),
                    FsData::Unlisted { lost: why } => lost = why.map(wire::listing_lost),
                    data => return Err(unexpected(&data)),
                }
                Ok(())
            })?;
            match id {
                Some(id) => Ok((listing.entries, id)),
                None => Err(Failed::Io(wire::invalid("a listing ended with no id"))),
            }
        });
        match listed {
            Ok((entries, id)) => ListReply {
                result: Ok(entries),
                id,
                lost: None,
            },
            Err(error) => ListReply {
                result: Err(error),
                id: None,
                lost,
            },
        }
    }

    fn create_recorded(
        &self,
        root: &Path,
        dir: &Path,
        name: &str,
        contents: &[u8],
        folder: bool,
    ) -> io::Result<Created> {
        let op = FsOp::CreateRecorded {
            root: wire::bytes(root),
            dir: wire::bytes(dir),
            name: name.to_owned(),
            len: contents.len() as u64,
            folder,
        };
        let created = self.fs_call(
            Retry::Never,
            &op,
            Some(contents),
            || None,
            |got, data| match data {
                FsData::Created(created) if got.is_none() => {
                    *got = Some(wire::created(&created));
                    Ok(())
                }
                data => Err(unexpected(&data)),
            },
        )?;
        created.ok_or_else(|| wire::invalid("a create ended with no record"))
    }

    fn rename(&self, root: &Path, from: &Path, new_name: &str) -> io::Result<PathBuf> {
        let op = FsOp::Rename {
            root: wire::bytes(root),
            from: wire::bytes(from),
            new_name: new_name.to_owned(),
        };
        self.fs_path(Retry::Never, op)
    }

    fn duplicate_recorded(&self, root: &Path, path: &Path) -> io::Result<Placed> {
        self.fs_placed(FsOp::DuplicateRecorded {
            root: wire::bytes(root),
            path: wire::bytes(path),
        })
    }

    fn copy_into_recorded(&self, root: &Path, path: &Path, dir: &Path) -> io::Result<Placed> {
        self.fs_placed(FsOp::CopyIntoRecorded {
            root: wire::bytes(root),
            path: wire::bytes(path),
            dir: wire::bytes(dir),
        })
    }

    fn paste_name(
        &self,
        root: &Path,
        path: &Path,
        dir: &Path,
        planned: &[OsString],
    ) -> io::Result<OsString> {
        let op = FsOp::PasteName {
            root: wire::bytes(root),
            path: wire::bytes(path),
            dir: wire::bytes(dir),
            planned: planned.iter().map(|n| n.as_os_str().into()).collect(),
        };
        self.fs_one(Retry::Once, op, |data| match data {
            FsData::Name(name) => Ok(wire::name(&name)),
            data => Err(unexpected(&data)),
        })
    }

    fn move_into(&self, root: &Path, from: &Path, dir: &Path, name: &OsStr) -> io::Result<PathBuf> {
        let op = FsOp::MoveInto {
            root: wire::bytes(root),
            from: wire::bytes(from),
            dir: wire::bytes(dir),
            name: name.into(),
        };
        self.fs_path(Retry::Never, op)
    }

    fn trash_recorded(&self, root: &Path, paths: &[PathBuf]) -> io::Result<Vec<TrashRecord>> {
        let op = FsOp::TrashRecorded {
            root: wire::bytes(root),
            paths: paths.iter().map(|p| wire::bytes(p)).collect(),
        };
        self.fs_call(Retry::Never, &op, None, Vec::new, |records, data| {
            match data {
                // At most a record for each path.
                FsData::Trashed(batch) if records.len() + batch.len() <= paths.len() => {
                    records.extend(batch.iter().map(wire::host_trash_record));
                }
                data => return Err(unexpected(&data)),
            }
            Ok(())
        })
    }

    /// `false` when the host can't be asked.
    fn restores_from_trash(&self) -> bool {
        self.fs_bool(FsOp::RestoresFromTrash).unwrap_or(false)
    }

    fn restore(&self, root: &Path, trashed: &mut TrashRecord) -> io::Result<PathBuf> {
        let op = FsOp::Restore {
            root: wire::bytes(root),
            trashed: wire::trash_record(trashed),
        };
        // The record as it is now comes first, on failure too.
        let mut record = None;
        let restored = self.conn.run(Retry::Never, |mux| {
            let stream = request_fs(mux, &op)?;
            let mut path = None;
            reply(stream, |data| {
                match data {
                    FsData::Record(now) if record.is_none() => {
                        record = Some(wire::host_trash_record(&now));
                    }
                    FsData::Path(to) if record.is_some() && path.is_none() => {
                        path = Some(wire::path(&to));
                    }
                    data => return Err(unexpected(&data)),
                }
                Ok(())
            })?;
            path.ok_or_else(|| Failed::Io(wire::invalid("a restore ended with no path")))
        });
        if let Some(record) = record {
            *trashed = record;
        }
        restored
    }

    fn in_trash(&self, trashed: &TrashRecord) -> io::Result<bool> {
        self.fs_bool(FsOp::InTrash {
            trashed: wire::trash_record(trashed),
        })
    }

    fn exists(&self, root: &Path, path: &Path) -> io::Result<bool> {
        self.fs_bool(FsOp::Exists {
            root: wire::bytes(root),
            path: wire::bytes(path),
        })
    }

    fn truncate(&self, root: &Path, path: &Path) -> io::Result<()> {
        let op = FsOp::Truncate {
            root: wire::bytes(root),
            path: wire::bytes(path),
        };
        self.fs_call(
            Retry::Never,
            &op,
            None,
            || (),
            |(), data| Err(unexpected(&data)),
        )
    }
}

fn request_fs(mux: &Mux, op: &FsOp) -> Result<Stream, Failed> {
    request(mux, chan::FS, op)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Conn, Connection};
    use fe_remote_proto::testing::{self, accept_any};
    use fe_remote_proto::{Config, DirEntry as WireDirEntry, DiskStamp as WireStamp, Entry, Link};
    use fe_remote_proto::{EntryKind, FileKind, PathBytes, Time};
    use std::thread;

    /// A remote host whose server sends `replies` to its one request, until
    /// the client cancels, and then ends it.
    fn host(replies: impl Iterator<Item = FsData> + Send + 'static) -> RemoteHost {
        let (ours, theirs) = Link::pipe().unwrap();
        let config = Config {
            heartbeat: None,
            ..Config::default()
        };
        let server = config.clone();
        thread::spawn(move || {
            let (mux, _) = Mux::server(theirs, server, accept_any).unwrap();
            let incoming = mux.accept().unwrap();
            let sent = (replies.into_iter()).try_for_each(|data| incoming.stream.send(&data));
            let _ = incoming.stream.end(match sent {
                Ok(()) => Status::Ok,
                Err(_) => Status::Cancelled,
            });
            mux.wait_lost();
        });
        let (mux, welcome) = Mux::client(ours, config, testing::location(), None).unwrap();
        RemoteHost::new(Conn::new(Connection::over(mux, welcome)))
    }

    fn file(len: u64) -> FsData {
        let stamp = WireStamp {
            len,
            modified: Time { secs: 0, nanos: 0 },
            dev: 1,
            ino: 1,
        };
        FsData::File { stamp, len }
    }

    fn name() -> PathBytes {
        PathBytes(vec![b'n'; CHUNK / 2])
    }

    fn too_large(result: io::Result<impl Sized>, what: &str) {
        let error = result.err().unwrap();
        assert_eq!(error.kind(), io::ErrorKind::FileTooLarge, "{error}");
        assert!(error.to_string().contains(what), "{error}");
    }

    /// `Conn::shutdown` hangs the link up while another clone of its
    /// connection and a read in flight hold it: the read ends with a
    /// `LinkError`.
    #[test]
    fn shutdown_ends_a_read_in_flight_on_a_link_others_hold() {
        let (release, parked) = std::sync::mpsc::channel::<()>();
        let (began, started) = std::sync::mpsc::channel::<()>();
        let remote = host(std::iter::from_fn(move || {
            let _ = began.send(());
            let _ = parked.recv();
            None
        }));
        let conn = remote.conn.clone();
        let held = conn.current().unwrap();
        let reading = thread::spawn(move || remote.read(Path::new("/f")));
        started.recv().unwrap();
        conn.shutdown();
        conn.disconnected();
        let error = reading.join().unwrap().expect_err("the read fails");
        assert!(crate::LinkError::of(&error).is_some(), "{error}");
        assert!(held.mux().lost().is_some(), "hung up despite the clone");
        drop(release);
    }

    /// A session of this machine's files, served in this process.
    fn served() -> Connection {
        use fe_remote_proto::{Location, Mux as ClientMux};
        let (client, server) = std::os::unix::net::UnixStream::pair().unwrap();
        let server = tenmoku_server::socket_link(server).unwrap();
        thread::spawn(move || tenmoku_server::serve(server, tenmoku_server::Config::default()));
        let config = Config {
            heartbeat: None,
            ..Config::default()
        };
        let location = Location {
            destination: "test".into(),
            path: PathBytes(b"/".to_vec()),
        };
        let link = tenmoku_server::socket_link(client).unwrap();
        let (mux, welcome) = ClientMux::client(link, config, location, None).unwrap();
        Connection::over(mux, welcome)
    }

    /// `Conn::shutdown` with a watch and a forward live and another clone of
    /// the connection held: the link goes, the watch and the forward end,
    /// and calls after it fail with `LinkError::Disconnected`.
    #[test]
    fn shutdown_ends_a_watch_and_a_forward_and_later_calls_fail() {
        use crate::{Forwards, LinkError, PortSpec};
        use fe_host::WatchHost as _;
        use std::io::{Read as _, Write as _};
        use std::net::TcpListener;
        use std::time::Duration;

        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let conn = Conn::new(served());
        let remote = RemoteHost::new(conn.clone());
        let watch = remote.watch(&root).unwrap();
        let app = TcpListener::bind("127.0.0.1:0").unwrap();
        let free = TcpListener::bind("127.0.0.1:0").unwrap();
        let spec = PortSpec {
            host: app.local_addr().unwrap().port(),
            local: free.local_addr().unwrap().port(),
        };
        drop(free);
        let forwards = Forwards::new(conn.clone(), vec![spec]);
        assert_eq!(forwards.list().len(), 1, "{:?}", forwards.unbound());
        // A relay through the forward, with traffic flowing both ways: the
        // host's app echoes a byte.
        let echo = thread::spawn(move || {
            let (mut host_side, _) = app.accept().unwrap();
            let mut byte = [0u8; 1];
            host_side.read_exact(&mut byte).unwrap();
            host_side.write_all(&byte).unwrap();
            // Held until the relay is cut: the read ends at EOF or a reset.
            let mut rest = Vec::new();
            let _ = host_side.read_to_end(&mut rest);
        });
        let mut through = std::net::TcpStream::connect(("127.0.0.1", spec.local)).unwrap();
        through
            .set_read_timeout(Some(Duration::from_secs(30)))
            .unwrap();
        through.write_all(b"x").unwrap();
        let mut got = [0u8; 1];
        through.read_exact(&mut got).unwrap();
        assert_eq!(&got, b"x", "traffic flows through the forward");
        let held = conn.current().unwrap();

        conn.shutdown();
        conn.disconnected();
        held.mux().wait_lost();

        // The watch ends, in bounded time.
        let (done, ended) = std::sync::mpsc::channel();
        thread::spawn(move || {
            for _ in watch {}
            let _ = done.send(());
        });
        ended
            .recv_timeout(Duration::from_secs(30))
            .expect("the watch ends");
        // The relay ends: our end reads EOF or a reset, and the host's end
        // of it is closed too, so its thread finishes.
        let mut rest = Vec::new();
        match through.read_to_end(&mut rest) {
            Ok(_) => {}
            Err(error) => assert_ne!(error.kind(), io::ErrorKind::WouldBlock, "{error}"),
        }
        echo.join().unwrap();
        // The forward goes with the disconnect.
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        while !forwards.list().is_empty() {
            assert!(std::time::Instant::now() < deadline, "the forward stays");
            thread::yield_now();
        }
        let error = remote.read(Path::new("/f")).unwrap_err();
        assert_eq!(LinkError::of(&error), Some(&LinkError::Disconnected));
    }

    #[test]
    fn a_read_whose_length_is_past_the_cap_is_an_error_before_its_bytes() {
        // No bytes follow: the length alone is refused.
        for len in [MAX_READ + 1, u64::MAX] {
            let read = host([file(len)].into_iter()).read(Path::new("/f"));
            too_large(read, &format!("{len} bytes, over the 536870912"));
        }
        // A length under it is taken, and the bytes it lacks are missed.
        let short = host([file(MAX_READ)].into_iter()).read(Path::new("/f"));
        assert_eq!(short.err().unwrap().kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn a_dir_listing_past_the_cap_is_an_error() {
        let entry = WireDirEntry {
            name: name(),
            kind: FileKind::File,
        };
        let endless = std::iter::repeat(FsData::Entries(vec![entry]));
        too_large(host(endless).list_dir(Path::new("/d")), "67108864 bytes");
    }

    #[test]
    fn a_tree_listing_past_the_cap_is_an_error() {
        let entry = Entry {
            name: name(),
            kind: EntryKind::File,
            ignored: false,
            id: None,
        };
        let endless = std::iter::repeat(FsData::Tree(vec![entry]));
        let request = ListRequest {
            root: "/d".into(),
            rel: PathBuf::new(),
            show_ignored: false,
            parent_ignored: false,
            global_excludes: None,
            ids: vec![None],
        };
        too_large(host(endless).list_tree(&request).result, "67108864 bytes");
    }

    #[test]
    fn a_batch_past_the_cap_is_refused_before_it_is_kept() {
        let batch = vec![(); MAX_LISTING / size_of::<u64>()];
        let mut listing = Listing::<u64>::default();
        listing.add(&batch, |()| 0, |()| 0).unwrap();
        let kept = listing.entries.capacity();
        too_large(listing.add(&[()], |()| 0, |()| 0), "over 67108864");
        assert_eq!(listing.entries.len(), batch.len());
        assert_eq!(listing.entries.capacity(), kept);
    }

    #[test]
    fn more_trash_records_than_paths_is_an_error() {
        let record = fe_remote_proto::TrashRecord {
            path: name(),
            at: None,
            id: fe_remote_proto::EntryId {
                dev: 1,
                ino: 1,
                born: None,
            },
        };
        let endless = std::iter::repeat(FsData::Trashed(vec![record]));
        let error = host(endless)
            .trash_recorded(Path::new("/d"), &["/d/a".into()])
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }
}
