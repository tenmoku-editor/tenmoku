//! The ports the session's programs listen on (D § 8, "Detected"), over
//! channel 7: a `Watch` the server answers with the whole set at once and
//! again each time it changes, looking every 2 s.

use super::follow::{Follow, follow};
use super::{RemoteHost, wire};
use fe_host::Subscription;
use fe_remote_proto::{Listening, PortsOp, Stream, chan};
use std::io;

impl RemoteHost {
    /// The TCP ports that programs of this window's session (its
    /// terminals', tasks' and runs' processes, and what they start) listen
    /// on, on the host's loopback or every address: each item the whole
    /// set, sorted by port, the first at once. After a lost link the next
    /// connection's set follows. Dropping it stops the host looking.
    pub fn listening_ports(&self) -> io::Result<Subscription<Vec<Listening>>> {
        follow(
            &self.conn,
            Follow {
                chan: chan::PORTS,
                op: PortsOp::Watch,
                name: "remote-ports",
                decode: report,
                delivered: |_, _| {},
                again: |_| {},
            },
        )
    }
}

fn report(stream: &Stream, bytes: &[u8]) -> io::Result<Option<Vec<Listening>>> {
    stream.decode(bytes).map(Some).map_err(wire::invalid)
}

#[cfg(test)]
#[path = "ports_tests.rs"]
mod tests;
