//! The remote development client's connect
//! (docs/decisions/j8wvgszah0-remote-development.md § 1, § 2.5, § 4; the
//! workflow in docs/designs/remote-development.md § 2.2–§ 3).
//!
//! A [`RemoteTransport`] runs a command on the host with its stdio as the
//! link: [`SshTransport`] runs the system `ssh -T`, its prompts going through
//! fe-git's askpass. Over it, a [`Connector`] runs the [`bootstrap`] script,
//! which reports the host and whether this build's `tenmoku-server` is
//! installed, takes an upload when it isn't, and execs it. Then the
//! handshake, whose refusal reinstalls once. Each step is a [`State`] for
//! the connect dialog, and a failure is one of the error table's messages,
//! with the connection log behind Show Log.
//!
//! Where the server comes from is a [`ServerSource`]: a release archive the
//! caller has downloaded and verified, a `remote.dev_server` binary, or, for
//! a development build without one, nowhere. A [`Download`] is a release's:
//! it fetches the archive from the GitHub release, checks it against the
//! sums file signed with the update key, and caches it per build.
//!
//! Once connected, a [`RemoteHost`] is a remote window's fe-host
//! `FsHost`, `WatchHost`, `SearchHost`, `PtyHost` and `ProcessHost`
//! (D § 5), and fe-collab's `RoomHost` for pairing sessions, over a
//! [`Conn`]: the
//! connection now, which whoever reconnects the window replaces. A read
//! whose link drops runs once more on the next connection, and a write
//! fails with [`LinkError::Lost`] (D § 7). A reconnect waits out a
//! [`Backoff`] and connects again with [`Connector::connect_resuming`]. Its [`Forwards`] forward ports
//! through the protocol to `127.0.0.1` here (D § 8). A [`RemoteLauncher`]
//! is fe-lsp's launcher over a window's `ProcessHost`: its language
//! servers run on the host (D § 5). A [`RemoteAdapterLauncher`] is
//! fe-dap's: its debug adapters run there too, and one over TCP is reached
//! through the host's relay (D § 5, § 8). An [`OpenRequest`] is
//! a remote terminal's `tenmoku file.rs` (D § 6).

pub mod bootstrap;
mod connect;
#[cfg(unix)]
mod dap_launcher;
mod fetch;
mod lsp_launcher;
mod reconnect;
#[cfg(unix)]
mod remote;
mod source;
#[cfg(unix)]
mod ssh;
#[cfg(all(unix, feature = "test-support"))]
pub mod testing;
mod transport;
// T1427's Ed25519 code, shared with the app's update check rather than a
// second implementation of the scheme. The app's copy has helpers this
// crate doesn't call, hence the allow.
#[allow(dead_code)]
#[path = "../../fastedit/src/update_signature.rs"]
mod update_signature;

pub use bootstrap::{Asset, Probe};
pub use connect::{
    Answer, Cancel, ConnectError, Connection, Connector, Failed, Log, SignIn, State, server_build,
};
#[cfg(unix)]
pub use dap_launcher::{ADAPTER_PORTS, RemoteAdapterLauncher};
pub use fetch::{
    CACHE_DIR, Download, DownloadError, FetchError, Fetching, GRANTED_HOSTS, PUBLIC_KEY, RELEASES,
    VerifyError,
};
pub use lsp_launcher::{RemoteLauncher, SERVER_FIND_WITHIN};
pub use reconnect::Backoff;
#[cfg(unix)]
pub use remote::{
    BadPortSpec, Conn, Forward, ForwardSource, Forwards, LinkError, OpenFile, OpenRequest,
    PortSpec, Refusal, RemoteHost, Unbound,
};
pub use source::{Archive, DevServer, Payload, Release, ServerSource, is_dev_build, pack};
#[cfg(unix)]
pub use ssh::{OPTIONS, SshTransport, remote_word};
pub use transport::{Cut, Link, RemoteTransport};
