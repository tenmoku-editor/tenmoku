//! A raw byte channel over one stream of the connection it was opened on,
//! for a debug adapter's relayed TCP connection (D § 5, § 8): bytes go
//! both ways as they come, and the connection's loss fails the reads and
//! writes with [`super::LinkError::Lost`]. A program's channels in
//! `process.rs` resume on a later connection of the session; a relayed
//! connection to the adapter's port doesn't, since it's the adapter's own,
//! so this keeps to the one connection it began on.

use super::Wakeup;
use super::conn::{Attempt, Failed};
use super::fs::ended;
use fe_remote_proto::{CHUNK, Event, MuxError, Status, Stream};
use std::future::Future as _;
use std::io::{self, Read, Write};
use std::pin::pin;
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll, Waker};

/// A stream whose bytes go raw both ways, shared by its two halves.
pub(crate) struct Channel {
    /// Taken turns at; nobody waits holding it.
    stream: Mutex<Stream>,
    attempt: Arc<Attempt>,
    /// Wakes a read waiting for the host's bytes.
    reading: Arc<Wakeup>,
    /// Wakes a write waiting for credit.
    writing: Arc<Wakeup>,
}

impl Channel {
    pub(crate) fn new(stream: Stream, attempt: &Arc<Attempt>) -> Channel {
        Channel {
            stream: Mutex::new(stream),
            attempt: attempt.clone(),
            reading: Arc::default(),
            writing: Arc::default(),
        }
    }

    fn stream(&self) -> MutexGuard<'_, Stream> {
        self.stream.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Ends this side's direction.
    fn end(&self) {
        let _ = self.stream().end(Status::Ok);
    }

    /// Drops it both ways: asks the host to stop sending and ends this
    /// side `Cancelled`, which on a relayed connection drops the
    /// connection at the host too (fe-remote-proto's `relay`).
    pub(crate) fn close(&self) {
        let stream = self.stream();
        stream.cancel();
        let _ = stream.end(Status::Cancelled);
    }

    /// The host's next bytes, waiting for them: `None` at the end.
    fn recv(&self) -> io::Result<Option<Vec<u8>>> {
        let waker = Waker::from(self.reading.clone());
        let mut cx = Context::from_waker(&waker);
        loop {
            let event = self.stream().poll_recv(&mut cx);
            match event {
                Poll::Ready(Some(Event::Data(bytes))) => return Ok(Some(bytes)),
                Poll::Ready(Some(Event::End(Status::Ok)) | None) => return Ok(None),
                Poll::Ready(Some(Event::End(Status::LinkLost))) => return Err(self.attempt.lost()),
                Poll::Ready(Some(Event::End(status))) => {
                    return match ended(status) {
                        Err(Failed::Io(error)) => Err(error),
                        Ok(()) | Err(Failed::Lost) => Err(self.attempt.lost()),
                    };
                }
                Poll::Pending => self.reading.wait(None),
            }
        }
    }

    /// Sends `bytes`, at most a chunk, waiting for credit.
    fn send(&self, bytes: &[u8]) -> io::Result<()> {
        let waker = Waker::from(self.writing.clone());
        let mut cx = Context::from_waker(&waker);
        loop {
            {
                let stream = self.stream();
                let sent = pin!(stream.send_bytes_async(bytes));
                match sent.poll(&mut cx) {
                    Poll::Ready(Ok(())) => return Ok(()),
                    Poll::Ready(Err(MuxError::LinkLost(_))) => return Err(self.attempt.lost()),
                    // The peer has closed its end.
                    Poll::Ready(Err(_)) => return Err(io::ErrorKind::BrokenPipe.into()),
                    Poll::Pending => {}
                }
            }
            self.writing.wait(None);
        }
    }
}

/// A [`Channel`]'s writer. Dropped, it ends this side's direction.
pub(crate) struct ChildIn(pub(crate) Arc<Channel>);

impl Write for ChildIn {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = buf.len().min(CHUNK);
        if n > 0 {
            self.0.send(&buf[..n])?;
        }
        Ok(n)
    }

    /// What's written is on its way: the mux has it.
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for ChildIn {
    fn drop(&mut self) {
        self.0.end();
    }
}

/// A [`Channel`]'s reader. Dropped, it cancels the host's direction.
pub(crate) struct ChildOut {
    channel: Arc<Channel>,
    /// The host's last bytes, from `at` on not yet read.
    held: Vec<u8>,
    at: usize,
    /// The host's direction has ended.
    done: bool,
}

impl ChildOut {
    pub(crate) fn new(channel: Arc<Channel>) -> ChildOut {
        ChildOut {
            channel,
            held: Vec::new(),
            at: 0,
            done: false,
        }
    }
}

impl Read for ChildOut {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        while self.at == self.held.len() {
            if self.done {
                return Ok(0);
            }
            match self.channel.recv()? {
                Some(bytes) => (self.held, self.at) = (bytes, 0),
                None => self.done = true,
            }
        }
        let n = buf.len().min(self.held.len() - self.at);
        buf[..n].copy_from_slice(&self.held[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

impl Drop for ChildOut {
    /// The host closes the pipe, and the peer's next write to it fails.
    fn drop(&mut self) {
        self.channel.stream().cancel();
    }
}
