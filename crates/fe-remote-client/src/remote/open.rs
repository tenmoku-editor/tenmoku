//! The host's requests to open files (D § 6): `tenmoku file.rs` in a remote
//! terminal. They're the only requests a client takes from its host, and it
//! trusts nothing in them but that the host sent them: which window they go
//! to is the caller's to check, and one that breaks the protocol's bounds is
//! refused here.

use super::wire;
use crate::Connection;
use fe_remote_proto::{
    ControlOp, Event, FsData, FsOp, Incoming, IoError, IoKind, OPEN_BYTES, OPEN_FILES, OpenFiles,
    Status, Stream, chan,
};
use std::future::Future;
use std::io;
use std::path::{Path, PathBuf};
use std::task::{Context, Poll};

/// A request to open files, to be answered with [`OpenRequest::done`] or
/// [`OpenRequest::refuse`].
#[derive(Debug)]
pub struct OpenRequest {
    /// The window its terminal says it's in ([`fe_remote_proto::WINDOW_ENV`]),
    /// which may be any number.
    pub window: Option<u64>,
    pub files: Vec<OpenFile>,
    /// Answer once the files' tabs have closed.
    pub wait: bool,
    reply: Reply,
}

/// A file or folder the host asks to open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenFile {
    /// Absolute on the host.
    pub path: PathBuf,
    /// The host says it's a folder.
    pub folder: bool,
    /// 1-based.
    pub line: Option<u32>,
    pub column: Option<u32>,
}

/// Why a request's files aren't opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// There's no window to open them in.
    NoWindow,
    /// [`fe_remote_proto::OPEN_REQUESTS`] are unanswered already, which a
    /// server of this build keeps to.
    TooMany,
}

struct Reply(Stream);

impl std::fmt::Debug for Reply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Reply").field(&self.0.id()).finish()
    }
}

impl Connection {
    /// The host's next request to open files; `None` once the link is lost.
    /// Anything else it asks is refused. One task should take them: a
    /// connection whose requests nobody takes drops its link past
    /// [`fe_remote_proto::OPEN_REQUESTS`] of them.
    pub async fn next_open(&self) -> Option<OpenRequest> {
        loop {
            let incoming = self.mux().accept_async().await?;
            match files(&incoming) {
                Ok(open) => {
                    return Some(OpenRequest {
                        window: open.window,
                        files: (open.files.iter())
                            .map(|file| OpenFile {
                                path: wire::path(&file.path),
                                folder: file.folder,
                                line: file.line,
                                column: file.column,
                            })
                            .collect(),
                        wait: open.wait,
                        reply: Reply(incoming.stream),
                    });
                }
                // A link lost meanwhile needs no answer.
                Err(why) => drop(incoming.stream.end(Status::Error(why))),
            }
        }
    }
}

impl Connection {
    /// Which file a save to `path` writes on the host
    /// ([`FsOp::Identity`]), to tell two paths to one file from two files.
    /// Asked at once, and not again if the link is lost; holds no thread
    /// and, as a wait mustn't, not the connection.
    pub fn file_identity(&self, path: &Path) -> impl Future<Output = io::Result<PathBuf>> + use<> {
        let path = wire::bytes(path);
        let request = self.mux().request(chan::FS, &FsOp::Identity { path });
        async move {
            let mut reply = request.map_err(io::Error::other)?;
            let mut identity = None;
            loop {
                match reply.recv_async().await {
                    Some(Event::Data(body)) => match reply.decode(&body) {
                        Ok(FsData::Path(path)) => identity = Some(wire::path(&path)),
                        Ok(data) => return Err(wire::invalid(format!("{data:?} for a path"))),
                        Err(e) => return Err(wire::invalid(e)),
                    },
                    Some(Event::End(Status::Ok)) => {
                        return identity.ok_or_else(|| wire::invalid("no path"));
                    }
                    Some(Event::End(status)) => {
                        return Err(io::Error::other(format!("{status:?}")));
                    }
                    None => return Err(io::ErrorKind::ConnectionReset.into()),
                }
            }
        }
    }
}

/// What `incoming` asks to open, held to what a server of this build sends.
fn files(incoming: &Incoming) -> Result<OpenFiles, IoError> {
    let refused = |kind, message: &str| IoError {
        kind,
        message: message.into(),
    };
    if incoming.op.len() > OPEN_BYTES {
        return Err(refused(IoKind::InvalidInput, "too long a request"));
    }
    let open = match incoming.op() {
        Ok(ControlOp::OpenFiles(open)) => open,
        Ok(ControlOp::Open(_)) => {
            return Err(refused(IoKind::Unsupported, "channels open at the host"));
        }
        Err(e) => return Err(refused(IoKind::InvalidData, &e.to_string())),
    };
    if open.files.len() > OPEN_FILES {
        return Err(refused(IoKind::InvalidInput, "too many files"));
    }
    let absolute = |path: &[u8]| path.first() == Some(&b'/') && !path.contains(&0);
    if !(open.files.iter()).all(|file| absolute(file.path.as_bytes())) {
        return Err(refused(IoKind::InvalidInput, "a path that isn't absolute"));
    }
    Ok(open)
}

impl OpenRequest {
    /// Its files have opened or, for one that waits, have closed.
    pub fn done(self) {
        // Cancelled, or the link lost, meanwhile: there's no one to tell.
        let _ = self.reply.0.end(Status::Ok);
    }

    /// Its files aren't opened: the command prints why and fails.
    pub fn refuse(self, why: Refusal) {
        let (kind, message) = match why {
            Refusal::NoWindow => (IoKind::NotFound, "no Tenmoku window is open on this host"),
            Refusal::TooMany => (IoKind::Other, "too many tenmoku commands are waiting"),
        };
        let _ = self.reply.0.end(Status::Error(IoError {
            kind,
            message: message.into(),
        }));
    }

    /// Ready once the command has gone (it was interrupted), or the link
    /// has: there's no one to answer.
    pub fn poll_gone(&mut self, cx: &mut Context<'_>) -> Poll<()> {
        loop {
            match self.reply.0.poll_recv(cx) {
                Poll::Ready(None) => return Poll::Ready(()),
                // Nothing a server of this build sends.
                Poll::Ready(Some(_)) => {}
                Poll::Pending => return Poll::Pending,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fe_remote_proto::testing::{self, accept_any};
    use fe_remote_proto::{Config, Link, Mux, OpenTarget, PathBytes};
    use futures::executor::block_on;
    use std::future::poll_fn;
    use std::thread;

    /// A connection, and the server's end of it.
    fn connected() -> (Connection, Mux) {
        let (ours, theirs) = Link::pipe().unwrap();
        let quiet = Config {
            heartbeat: None,
            ..Config::default()
        };
        let config = quiet.clone();
        let server = thread::spawn(move || Mux::server(theirs, config, accept_any).unwrap().0);
        let (mux, welcome) = Mux::client(ours, quiet, testing::location(), None).unwrap();
        (Connection::over(mux, welcome), server.join().unwrap())
    }

    fn open(paths: &[&str], wait: bool) -> ControlOp {
        ControlOp::OpenFiles(OpenFiles {
            window: Some(3),
            files: (paths.iter())
                .map(|path| fe_remote_proto::OpenFile {
                    path: PathBytes::from(*path),
                    folder: false,
                    line: Some(2),
                    column: None,
                })
                .collect(),
            wait,
        })
    }

    #[test]
    fn a_request_is_taken_and_answered() {
        let (connection, server) = connected();
        let mut asked = server
            .request(chan::CONTROL, &open(&["/a.rs"], true))
            .unwrap();
        let request = block_on(connection.next_open()).unwrap();
        assert_eq!((request.window, request.wait), (Some(3), true));
        let file = OpenFile {
            path: "/a.rs".into(),
            folder: false,
            line: Some(2),
            column: None,
        };
        assert_eq!(request.files, [file]);
        request.done();
        assert_eq!(asked.recv(), Some(Event::End(Status::Ok)));
    }

    #[test]
    fn a_request_out_of_bounds_is_refused_and_the_next_is_taken() {
        let (connection, server) = connected();
        let many = vec!["/a"; OPEN_FILES + 1];
        let long = format!("/{}", "a".repeat(OPEN_BYTES));
        let refused = [
            open(&["a.rs"], false),
            open(&[""], false),
            open(&["/a\0b"], false),
            open(&many, false),
            open(&[&long], false),
            ControlOp::Open(OpenTarget::Tcp {
                host: "127.0.0.1".into(),
                port: 1,
            }),
        ];
        let mut asked: Vec<_> = (refused.iter())
            .map(|op| server.request(chan::CONTROL, op).unwrap())
            .collect();
        let good = server
            .request(chan::CONTROL, &open(&["/good"], false))
            .unwrap();
        let request = block_on(connection.next_open()).unwrap();
        assert_eq!(request.files[0].path, PathBuf::from("/good"));
        for (asked, op) in asked.iter_mut().zip(&refused) {
            let end = asked.recv();
            assert!(
                matches!(end, Some(Event::End(Status::Error(_)))),
                "{end:?} for {:.80}",
                format!("{op:?}")
            );
        }
        drop(good);
    }

    #[test]
    fn a_cancelled_request_is_gone() {
        let (connection, server) = connected();
        let asked = server.request(chan::CONTROL, &open(&["/a"], true)).unwrap();
        let mut request = block_on(connection.next_open()).unwrap();
        asked.cancel();
        block_on(poll_fn(|cx| request.poll_gone(cx)));
    }
}
