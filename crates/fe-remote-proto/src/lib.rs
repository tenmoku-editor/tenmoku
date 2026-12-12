//! The remote development wire protocol: a 12-byte frame header, postcard
//! bodies, and the build id the handshake compares
//! (docs/decisions/j8wvgszah0-remote-development.md § 2).
//!
//! Client and server are always one build (§ 2.5), so a body type may change
//! in any release with no compatibility rule. On top of the frames, [`Mux`]
//! multiplexes requests and streams over a [`Link`] with per-channel
//! credit, cancel, a heartbeat and the strict handshake. A [`Relay`]
//! splices a dynamic channel's stream to a TCP connection, for forwarded
//! ports (§ 8), [`PtyIn`] and [`PtyOut`] are a remote pty's (§ 5),
//! [`ProcOpen`] and [`ProcessOp`] a remote program's (§ 5), and
//! [`OpenFiles`] is a remote terminal's `tenmoku file.rs` (§ 6), and
//! [`PortsOp`] reports the ports the session listens on (§ 8).

pub mod clock;
mod collab;
mod control;
mod frame;
mod fs;
pub mod heartbeat;
mod link;
mod mux;
mod open;
mod path;
mod ports;
mod process;
mod pty;
pub mod relay;
mod resume;
mod search;
#[cfg(feature = "test-support")]
pub mod testing;
mod watch;
pub mod window;

pub use collab::{
    CollabEvent, CollabOp, DropReason, EndReason, MAX_NAME, MAX_PATH, MAX_SELECTIONS, WireChange,
    WirePeer, WirePresence,
};
pub use control::{
    Chunk, ControlOp, Credit, Hello, IoError, IoKind, Location, OpenTarget, Opened, Refused,
    Resume, SessionToken, Status, StreamOffset, StreamResume, Welcome,
};
pub use frame::{
    CHUNK, FrameError, HEADER, Header, Kind, MAX_BODY, SERVER_ORIGINATED, body, decode_all,
    decode_frame, decode_header, encode, encode_header, encode_raw, encoded_len, read_frame,
};
pub use fs::{
    Created, DirEntry, DiskStamp, Entry, EntryId, EntryKind, FileKind, FsData, FsOp, ListTree,
    ListingLost, Placed, Stat, Time, TrashRecord, WriteExpect,
};
pub use link::Link;
pub use mux::{
    Accept, Config, Event, HandshakeError, Incoming, Lost, Mux, MuxError, ResumableStream,
    ResumeHandle, StopSignal, Stream, WRITE_BUFFER,
};
pub use open::{OPEN_BYTES, OPEN_FILES, OPEN_REQUESTS, OpenFile, OpenFiles, WINDOW_ENV};
pub use path::PathBytes;
pub use ports::{Bind, Listening, PORTS_EVERY, PORTS_MOST, PortsOp};
pub use process::{
    ProcId, ProcOpen, ProcSignal, ProcStarted, ProcStatus, ProcStderr, ProcStdio, ProcessData,
    ProcessOp,
};
pub use pty::{PTY_BYTES, PtyIn, PtyOpen, PtyOut, PtySize};
pub use relay::{Relay, Wakeup, relay};
pub use resume::StreamEvent;
pub use search::{
    FILES_BATCH, FileMatches, LineMatch, PathFilter, SearchData, SearchFailure, SearchOp,
    SearchOptions, SearchQuery, SearchSummary,
};
pub use watch::{FsChange, WatchOp};

/// The protocol version. Both peers must send the same one (§ 2.5).
pub const PROTOCOL: u32 = 1;

/// This build's id, `<version>+<commit>[-dirty]`, from the build script.
/// Both peers must send the same one (§ 2.5).
pub const BUILD: &str = env!("TENMOKU_BUILD");

/// The channel numbers of § 2.2.
pub mod chan {
    /// The handshake, pings, `Open`, session resume and shutdown.
    pub const CONTROL: u16 = 0;
    /// [`crate::FsOp`] requests.
    pub const FS: u16 = 1;
    /// [`crate::WatchOp`] subscriptions.
    pub const WATCH: u16 = 2;
    /// [`crate::SearchOp`] requests.
    pub const SEARCH: u16 = 3;
    /// Git (phase 8).
    pub const GIT: u16 = 4;
    /// [`crate::ProcessOp`] requests: process control (§ 2.2).
    pub const PROCESS: u16 = 5;
    /// [`crate::CollabOp`] requests: live pairing's rooms, one per folder
    /// among a daemon's sessions, each joined participant's
    /// [`crate::CollabEvent`]s streamed on its `Join`.
    pub const COLLAB: u16 = 6;
    /// [`crate::PortsOp`] subscriptions: the ports the session's programs
    /// listen on (§ 8, "Detected"), each report a `Vec<`[`crate::Listening`]`>`.
    pub const PORTS: u16 = 7;
    /// The first channel `Open` hands out. Each language server, adapter,
    /// pty, process and forwarded connection gets its own.
    pub const FIRST_DYNAMIC: u16 = 64;
}

pub type Result<T, E = FrameError> = std::result::Result<T, E>;
