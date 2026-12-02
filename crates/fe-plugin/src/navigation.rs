//! `fastedit:editor/navigation.open`: a plugin opens a place in an editor, only as the user
//! asked it to.
//!
//! The host marks the one kind of call that delivers a user's act (a panel's `activated` or
//! `submitted` event, a command the user ran, a status item's click) with
//! [`State::begin_user_action`] before it makes the call and [`State::end_user_action`] after,
//! and marks nothing else: at any other time `open` is denied, so a plugin can't pull the user's
//! focus around. One act opens one place ([`UserAct`]), however many calls deliver it. A worker
//! store's slice ([`State::worker`]) takes no mark at all.
//!
//! The path is a guest path, mapped back through [`kiln_plugin::paths`], and must name a file
//! inside a trusted root both as written and once its links are followed. The roots are the
//! app's, as its [`Navigator`] gives them at the time, which the plugin's `fs.read:workspace`
//! reaches.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use kiln_command::capability::{Capability, FsScope, Grants};
use kiln_plugin::bindings::{Error, unimplemented};
use kiln_plugin::paths::{self, Rules};

use crate::HostState;
use crate::fastedit::editor::language::{Location, Position};
use crate::fastedit::editor::navigation::Host;

/// Where an admitted `open` goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Destination {
    /// The trusted root it is inside, as the app spells it: it opens in that root's window.
    pub root: PathBuf,
    /// The file, links followed, spelt under `root`.
    pub path: PathBuf,
    /// What to select: line and byte in line, start not after end. Either may be past the
    /// file's text.
    pub start: Position,
    pub end: Position,
}

/// The app's editors, as one plugin's `open` reaches them.
pub trait Navigator: Send {
    /// The roots open in a window and trusted now, as the app spells them.
    fn trusted_roots(&mut self) -> Result<Vec<PathBuf>, Error>;

    /// Opens `destination` in an editor of its root's window, focused, with its range selected.
    /// A root closed or no longer trusted since is [`Error::Denied`].
    fn open(&mut self, destination: Destination) -> Result<(), Error>;
}

/// One act of the user's, which may open one place. A press that makes two calls (a panel
/// button's `activated` and its command) hands both the same one. Clones share it.
#[derive(Clone, Debug, Default)]
pub struct UserAct(Arc<AtomicBool>);

impl UserAct {
    /// Whether its one open is spent.
    pub fn is_spent(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }

    /// Spends its one open: false if it was spent already.
    pub fn spend(&self) -> bool {
        !self.0.swap(true, Ordering::AcqRel)
    }
}

/// The navigation slice of [`HostState`]. The default reaches no editors and answers `open`
/// with [`unimplemented`].
#[derive(Default)]
pub struct State {
    attached: Option<Attached>,
    /// The act the call under way delivers, if it delivers one.
    act: Option<UserAct>,
}

struct Attached {
    grants: Grants,
    /// None in a worker store, which opens nothing.
    navigator: Option<Box<dyn Navigator>>,
}

impl State {
    /// A plugin's interactive slice over `navigator`, as far as `grants` allow.
    pub fn new(grants: &Grants, navigator: Box<dyn Navigator>) -> Self {
        Self {
            attached: Some(Attached {
                grants: grants.clone(),
                navigator: Some(navigator),
            }),
            act: None,
        }
    }

    /// A worker store's slice: a job delivers no user's act, so its `open` is always denied.
    pub fn worker(grants: &Grants) -> Self {
        Self {
            attached: Some(Attached {
                grants: grants.clone(),
                navigator: None,
            }),
            act: None,
        }
    }

    /// A call that delivers the user's `act` begins: until [`State::end_user_action`], it may
    /// open one place, if the act's open isn't spent. Nothing in a worker store.
    pub fn begin_user_action(&mut self, act: &UserAct) {
        if (self.attached.as_ref()).is_some_and(|attached| attached.navigator.is_some()) {
            self.act = Some(act.clone());
        }
    }

    /// The call [`State::begin_user_action`] began is over.
    pub fn end_user_action(&mut self) {
        self.act = None;
    }

    /// [`Host::open`].
    pub fn open(&mut self, location: &Location) -> Result<(), Error> {
        const IMPORT: &str = "fastedit:editor/navigation.open";
        let Some(attached) = &mut self.attached else {
            return unimplemented(IMPORT);
        };
        let read = Capability::FsRead(FsScope::Workspace);
        // Writing the workspace reads it too, as its preopens do.
        if !attached.grants.allows(&read)
            && !(attached.grants).allows(&Capability::FsWrite(FsScope::Workspace))
        {
            return Err(Error::Denied(format!(
                "{IMPORT} needs the {read} capability"
            )));
        }
        let (Some(navigator), Some(act)) = (&mut attached.navigator, &self.act) else {
            return Err(Error::Denied("open needs a user action".to_owned()));
        };
        let used = || Error::Denied("open already used by this user action".to_owned());
        if act.is_spent() {
            return Err(used());
        }
        let (start, end) = (location.start, location.end);
        if (start.line, start.byte) > (end.line, end.byte) {
            return Err(Error::InvalidArgument(format!(
                "{IMPORT}: the range ends before it starts"
            )));
        }
        let roots = navigator.trusted_roots()?;
        let (root, path) = admitted(&location.path, Rules::HOST, roots)?;
        // Spent once the app is asked, whatever it answers.
        if !act.spend() {
            return Err(used());
        }
        navigator.open(Destination {
            root,
            path,
            start,
            end,
        })
    }
}

/// The root of `roots` that holds the file guest path `guest` names, and the file's path under
/// it with links followed: the innermost root holding it both as written and where it leads.
/// A path outside every root is `denied`, and so is one whose links lead out of the roots it
/// was named in, or that is no file: the answer says nothing of what lies outside.
fn admitted(guest: &str, rules: Rules, roots: Vec<PathBuf>) -> Result<(PathBuf, PathBuf), Error> {
    // A bad path is the same error whichever roots are open.
    paths::to_host(guest, rules)?;
    let mut refused = None;
    let mut found: Option<(usize, PathBuf, PathBuf)> = None;
    for root in roots {
        let Some(text) = root.to_str() else { continue };
        let host = match paths::to_host_within(guest, rules, [text]) {
            Ok(host) => PathBuf::from(host),
            Err(error @ Error::InvalidArgument(_)) => return Err(error),
            Err(error) => {
                refused = Some(error);
                continue;
            }
        };
        let (Ok(file), Ok(base)) = (fs::canonicalize(host), fs::canonicalize(&root)) else {
            continue;
        };
        let Ok(rest) = file.strip_prefix(&base) else {
            continue;
        };
        // Not a folder, nor a pipe or device, which reading could block on.
        if !file.is_file() {
            continue;
        }
        let depth = base.components().count();
        if found.as_ref().is_none_or(|(best, ..)| depth > *best) {
            let path = root.join(rest);
            found = Some((depth, root, path));
        }
    }
    match found {
        Some((_, root, path)) => Ok((root, path)),
        None => Err(refused.unwrap_or_else(|| {
            Error::Denied(format!("{guest:?} is not a file inside a trusted root"))
        })),
    }
}

impl Host for HostState {
    fn open(&mut self, location: Location) -> Result<(), Error> {
        self.navigation.open(&location)
    }
}
