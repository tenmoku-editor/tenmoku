//! Opening files from the host (D § 6's IPC handoff row): `tenmoku file.rs`
//! in a remote terminal. The server sends [`crate::ControlOp::OpenFiles`] on
//! channel 0, a request it originates (§ 2.2), and the client opens the files
//! in the window the terminal belongs to.
//!
//! The reply is no `Data` and one `End`: `Ok` once the files have opened or,
//! with `wait`, once their tabs have closed, else why not. A cancel (the
//! command was interrupted) ends a wait and leaves the tabs.
//!
//! Requests cost no credit, so both sides hold them to [`OPEN_REQUESTS`] at
//! once: the server asks no more, and the client, which takes no other
//! requests, drops a link that does.

use crate::{CHUNK, PathBytes};
use serde::{Deserialize, Serialize};

/// The most [`crate::ControlOp::OpenFiles`] one link has unanswered.
pub const OPEN_REQUESTS: usize = 64;
/// The most files one request opens.
pub const OPEN_FILES: usize = 256;
/// The most bytes a request's body takes.
pub const OPEN_BYTES: usize = CHUNK;

/// The variable a client sets in a terminal's environment to name the window
/// it's in, in decimal, so a request from that terminal says which window is
/// its own ([`OpenFiles::window`]). Only the client reads anything into it.
pub const WINDOW_ENV: &str = "TENMOKU_REMOTE_WINDOW";

/// `ControlOp::OpenFiles`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenFiles {
    /// The terminal's [`WINDOW_ENV`], if it has one.
    pub window: Option<u64>,
    /// At most [`OPEN_FILES`], in the order they were named. None brings the
    /// window to the front.
    pub files: Vec<OpenFile>,
    /// Answer once the files' tabs have closed.
    pub wait: bool,
}

/// One file or folder to open.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenFile {
    /// Absolute on the host. It may not exist: a new file.
    pub path: PathBytes,
    /// It's a folder there.
    pub folder: bool,
    /// Where to put the caret, 1-based; a column has a line.
    pub line: Option<u32>,
    pub column: Option<u32>,
}
