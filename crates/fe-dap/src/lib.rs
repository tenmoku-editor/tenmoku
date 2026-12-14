// SPDX-License-Identifier: Apache-2.0

//! A Debug Adapter Protocol client's foundation, with no GPUI
//! (docs/decisions/r1b9dw3g0g-debugger.md §2, card D1).
//!
//! - [`transport`]: `Content-Length` framing over an adapter's stdio or a
//!   TCP connection to it, with a 64 MB body limit.
//! - [`protocol`]: hand-written serde types for the requests, events and
//!   reverse requests the client uses, keeping every field they don't name.
//! - [`AdapterLauncher`]: the launch seam, and [`LocalLauncher`], which
//!   starts an adapter in its own process group and, for a TCP adapter,
//!   substitutes `${port}` and connects with retries on an injected
//!   [`Clock`]; or, for an adapter the host started
//!   ([`AdapterTransport::Port`]), only connects.
//! - [`Registry`]: which adapter a configuration gets (§3, card D3): the
//!   host's specs, the user's `[debug.adapters]`, extensions' and the
//!   built-in lldb-dap, codelldb, debugpy and delve, found on the login
//!   shell's `PATH`.
//! - [`Session`]: a session's lifecycle (§2 items 1-3, 6, 7; card D2):
//!   startup in each ordering, configuration with a `configurationDone`
//!   timeout, restart, termination, request timeouts and `cancel`, and
//!   the redacted protocol log ([`log`]); and its stops and resumes (§2
//!   items 4-5, §13 F2 and F11; card D2b): stop [`Epoch`]s, lazily fetched
//!   [`StopData`], the resume guard, Uncertain and its probe, Pause, and
//!   the [`Controls`] a host's toolbar reads; and the child sessions an
//!   adapter asks for with `startDebugging` (card D23), which the host
//!   starts.
//! - [`Breakpoint`]: a source breakpoint as the user set it (§5, card
//!   D5), which a host's store keeps and persists.
//! - `fake` (feature `test-support`): a scripted in-process adapter, and
//!   the `fe-dap-fake` binary serving it over TCP.
//!
//! Its runtime is fe-lsp's: a thread per session under `async-io`, the
//! adapter through `async-process`, no tokio. No public item names a
//! dependency's type, apart from `futures`' I/O traits and `serde_json`'s
//! values.

pub mod breakpoint;
pub mod clock;
#[cfg(any(test, feature = "test-support"))]
pub mod fake;
pub mod l10n;
pub mod launcher;
pub mod log;
pub mod protocol;
pub mod registry;
pub mod session;
pub mod transport;

#[cfg(test)]
mod tests;

pub use breakpoint::Breakpoint;
#[cfg(any(test, feature = "test-support"))]
pub use clock::ManualClock;
pub use clock::{Clock, SystemClock};
pub use launcher::{
    AdapterIo, AdapterLauncher, AdapterProcess, AdapterSpec, AdapterTransport, CONNECT_RETRY,
    CONNECT_TIMEOUT, Closing, Connection, ExitInfo, LaunchCancel, LocalLauncher, PORT_PLACEHOLDER,
    STARTUP_OUTPUT_LIMIT, connect_draining, connect_within,
};
pub use log::{EnvExpansion, LogEntry, LogMode};
pub use protocol::Message;
pub use registry::{Adapter, Context, HostOs, Registry, Runner, Source, Status, SystemRunner};
pub use session::{
    ChildReply, Control, Controls, DapEvent, Disabled, EndReason, Ended, Epoch, FRAME_PAGE,
    PendingRequest, RequestError, Resume, Session, SessionError, SessionOptions, SessionState,
    StartRequest, StopData, StopRef, TerminalReply, TerminalStarted, Timeouts,
};
pub use transport::{FrameReader, FrameWriter, MAX_BODY, ProtocolError, TransportError};
