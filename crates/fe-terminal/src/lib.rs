//! Terminal sessions for the terminal pane: a pty running a shell, the VT grid
//! its output draws (with scrollback and selection), and xterm key encoding.
//! Built on alacritty_terminal (Apache-2.0; docs/decisions/terminal.md), whose
//! types never appear in this crate's API, so the GPUI view (`fe-terminal-view`)
//! doesn't name it. Must not depend on GPUI.

pub mod history;
pub mod keys;
mod links;
pub mod profiles;
mod pty_loop;
mod search;
mod session;
mod shell;
mod snapshot;
mod vi;

/// What [`Terminal::spawn_on`] opens its pty through (D § 5): fe-host's.
pub use fe_host::PtyHost;
/// What a [`PtyHost`] that reaches its pty through a stream gives back.
#[cfg(unix)]
pub use fe_host::{LinkNotice, LinkWatch, PtyControl, PtyStream};
pub use fe_host::{PtyEnds, PtyIo, PtySize};
pub use links::{Link, LinkTarget, link_at};
pub use search::{GridPoint, QueryError, TerminalMatch, TerminalQuery};
pub use session::{
    GridSize, LocalPty, OutputTap, SelectionKind, Side, Terminal, TerminalEvent, TerminalOptions,
};
pub use shell::{CommandBlock, CommandStatus, GridMemory};
pub use snapshot::{
    Cell, CellFlags, Color, Cursor, CursorShape, Modes, SelectionSpan, Snapshot, indexed_rgb,
};
pub use vi::ViMove;
