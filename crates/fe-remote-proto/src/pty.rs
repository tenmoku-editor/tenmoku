//! A pty's bodies (D § 5's `PtyHost`, § 2.2): `Open{Pty}` on channel 0
//! starts a shell on a new pty of the host's, on a dynamic channel of its
//! own, and the two ends then talk on that channel in [`PtyIn`] and
//! [`PtyOut`].
//!
//! The reply to the `Open` is the usual [`crate::Opened`], then `End(Ok)`;
//! a shell that can't start ends it with the host's error, and no channel.
//! The host's first body on the channel is [`PtyOut::Started`], so the
//! client knows the shell's pid before any of its output.
//!
//! A pty's bytes are opaque here (§ 2.2: the server never parses them).
//! They travel in a one-byte envelope, with the resize and the exit beside
//! them on the same channel, so the exit can never overtake the output
//! before it: the host sends [`PtyOut::Exited`] after the shell's last
//! output, then ends its direction. The client ending its own direction,
//! or dropping the channel, hangs the shell up.
//!
//! A lost link hangs it up too, unless the open asked for a resumable
//! channel ([`PtyOpen::resumable`]): both ends then make the channel a
//! [`crate::ResumableStream`], and the shell keeps running for the
//! session's grace. The host keeps the output the client hasn't
//! acknowledged, up to 1 MiB (§ 3), and the next link of the session
//! resumes the channel from the client's `recv_next` (§ 7). Past the cap
//! the oldest output goes and the resume answers with a `Gap`; the client
//! then sends a resize to the terminal's current size, and the host
//! toggles the pty's size so the program gets `SIGWINCH` and redraws.

use crate::{CHUNK, PathBytes};
use serde::{Deserialize, Serialize};

/// The most pty bytes one [`PtyIn::Input`] or [`PtyOut::Output`] carries:
/// with the envelope (a tag and a length), the body stays within a
/// [`CHUNK`].
pub const PTY_BYTES: usize = CHUNK - 8;

/// `OpenTarget::Pty`: what `PtyHost::open` asks for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PtyOpen {
    /// The program and its arguments; `None` is the host user's login
    /// shell, as a local terminal runs this machine's.
    pub shell: Option<(String, Vec<String>)>,
    /// The shell's working directory, absolute on the host. The open fails
    /// unless it's a directory the host's user can enter.
    pub cwd: PathBytes,
    /// Set over the environment the shell inherits on the host.
    pub env: Vec<(String, String)>,
    pub size: PtySize,
    /// The client makes the channel a [`crate::ResumableStream`], so the
    /// shell outlives a lost link for the session's grace and its output
    /// resumes on the next link. Otherwise the channel is a plain stream,
    /// and the shell belongs to the link.
    pub resumable: bool,
}

/// fe-host's `PtySize`: the grid in cells, and a cell in pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PtySize {
    pub rows: u16,
    pub cols: u16,
    pub cell_width: u16,
    pub cell_height: u16,
}

/// A `Data` body from the client on a pty's channel.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PtyIn {
    /// Bytes to write to the pty: what the user typed or pasted, at most
    /// [`PTY_BYTES`].
    Input(#[serde(with = "serde_bytes")] Vec<u8>),
    /// The terminal's new size, for the pty and the shell (`SIGWINCH`).
    Resize(PtySize),
}

/// A `Data` body from the host on a pty's channel.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PtyOut {
    /// The shell started: the first body on the channel.
    Started { pid: u32 },
    /// Bytes the pty wrote, at most [`PTY_BYTES`].
    Output(#[serde(with = "serde_bytes")] Vec<u8>),
    /// The shell exited, after its last output, with this code; `None`
    /// when a signal ended it. The host's direction ends next.
    Exited(Option<i32>),
}
