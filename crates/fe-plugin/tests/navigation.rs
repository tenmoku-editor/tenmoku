//! The `fastedit:editor/navigation.open` import, called as a plugin's store calls it: only
//! during a call the host marked as delivering a user's act, once per act, and only on a file
//! inside a trusted root, links followed.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use fe_plugin::HostState;
use fe_plugin::fastedit::editor::language::{Location, Position};
use fe_plugin::fastedit::editor::navigation::Host as _;
use fe_plugin::navigation::{Destination, Navigator, State, UserAct};
use kiln_command::capability::{Capability, Grants};
use kiln_plugin::bindings::Error;
use kiln_plugin::paths::{self, Rules};

/// A folder of its own holding the root `work`, with `a.rs` in it, and `outside.rs` beside it.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("navigation-{name}-{}", std::process::id()));
        drop(fs::remove_dir_all(&dir));
        fs::create_dir_all(dir.join("work/sub")).unwrap();
        fs::write(dir.join("work/a.rs"), "fn a() {}\n").unwrap();
        fs::write(dir.join("outside.rs"), "secret\n").unwrap();
        Self(dir)
    }

    fn root(&self) -> PathBuf {
        self.0.join("work")
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        drop(fs::remove_dir_all(&self.0));
    }
}

type Opened = Arc<Mutex<Vec<Destination>>>;

struct Editors {
    roots: Vec<PathBuf>,
    opened: Opened,
}

impl Navigator for Editors {
    fn trusted_roots(&mut self) -> Result<Vec<PathBuf>, Error> {
        Ok(self.roots.clone())
    }

    fn open(&mut self, destination: Destination) -> Result<(), Error> {
        self.opened.lock().unwrap().push(destination);
        Ok(())
    }
}

fn grants(grants: &[&str]) -> Grants {
    grants
        .iter()
        .map(|capability| Capability::parse(capability).unwrap())
        .collect()
}

/// A plugin's interactive store, granted `granted`, with `roots` open and trusted.
fn store(granted: &[&str], roots: Vec<PathBuf>) -> (HostState, Opened) {
    let opened = Opened::default();
    let editors = Editors {
        roots,
        opened: opened.clone(),
    };
    let state = HostState {
        navigation: State::new(&grants(granted), Box::new(editors)),
        ..HostState::default()
    };
    (state, opened)
}

fn reader(dir: &Dir) -> (HostState, Opened) {
    store(&["fs.read:workspace"], vec![dir.root()])
}

fn at(path: &Path) -> Location {
    let guest = paths::to_guest(path.to_str().unwrap(), Rules::HOST).unwrap();
    let position = |byte| Position { line: 0, byte };
    Location {
        path: guest,
        start: position(3),
        end: position(4),
    }
}

/// The call the host marks as delivering a user's act, which opens `location`.
fn user_call(store: &mut HostState, location: Location) -> Result<(), Error> {
    store.navigation.begin_user_action(&UserAct::default());
    let opened = store.open(location);
    store.navigation.end_user_action();
    opened
}

fn denied(result: &Result<(), Error>, why: &str) {
    assert!(
        matches!(result, Err(Error::Denied(text)) if text.contains(why)),
        "{result:?}, not denied for {why:?}"
    );
}

fn destination(dir: &Dir) -> Destination {
    let location = at(&dir.root().join("a.rs"));
    Destination {
        root: dir.root(),
        path: dir.root().join("a.rs"),
        start: location.start,
        end: location.end,
    }
}

#[test]
fn open_allowed_in_panel_activated_call() {
    let dir = Dir::new("activated");
    let (mut plugin, opened) = reader(&dir);
    user_call(&mut plugin, at(&dir.root().join("a.rs"))).unwrap();
    assert_eq!(*opened.lock().unwrap(), [destination(&dir)]);
    // The next act opens again.
    user_call(&mut plugin, at(&dir.root().join("a.rs"))).unwrap();
    assert_eq!(opened.lock().unwrap().len(), 2);
}

#[test]
fn open_allowed_in_user_command() {
    let dir = Dir::new("command");
    // Writing the workspace reads it too.
    let (mut plugin, opened) = store(&["fs.write:workspace"], vec![dir.root()]);
    user_call(&mut plugin, at(&dir.root().join("a.rs"))).unwrap();
    assert_eq!(*opened.lock().unwrap(), [destination(&dir)]);

    // Without a grant that reads the workspace, no act opens anything.
    let (mut bare, opened) = store(&["panels", "commands"], vec![dir.root()]);
    let refused = user_call(&mut bare, at(&dir.root().join("a.rs")));
    denied(&refused, "fs.read:workspace");
    assert!(opened.lock().unwrap().is_empty());
}

#[test]
fn open_denied_in_event_handler() {
    let dir = Dir::new("event");
    let (mut plugin, opened) = reader(&dir);
    // A call the host never marked.
    let refused = plugin.open(at(&dir.root().join("a.rs")));
    denied(&refused, "open needs a user action");
    // Nor after an act's call is over, though it opened nothing.
    plugin.navigation.begin_user_action(&UserAct::default());
    plugin.navigation.end_user_action();
    let refused = plugin.open(at(&dir.root().join("a.rs")));
    denied(&refused, "open needs a user action");
    assert!(opened.lock().unwrap().is_empty());
}

#[test]
fn open_denied_in_a_job() {
    let dir = Dir::new("job");
    let mut worker = HostState {
        navigation: State::worker(&grants(&["fs.read:workspace", "jobs"])),
        ..HostState::default()
    };
    let refused = worker.open(at(&dir.root().join("a.rs")));
    denied(&refused, "open needs a user action");
    // A worker takes no mark.
    let refused = user_call(&mut worker, at(&dir.root().join("a.rs")));
    denied(&refused, "open needs a user action");
}

#[test]
fn second_open_in_same_action_denied() {
    let dir = Dir::new("second");
    let (mut plugin, opened) = reader(&dir);
    let act = UserAct::default();
    plugin.navigation.begin_user_action(&act);
    // An open refused for what it names spends nothing.
    denied(&plugin.open(at(&dir.0.join("outside.rs"))), "outside.rs");
    let mut backwards = at(&dir.root().join("a.rs"));
    backwards.end.byte = 0;
    let refused = plugin.open(backwards);
    assert!(
        matches!(refused, Err(Error::InvalidArgument(_))),
        "{refused:?}"
    );
    plugin.open(at(&dir.root().join("a.rs"))).unwrap();
    let second = plugin.open(at(&dir.root().join("a.rs")));
    denied(&second, "already used");
    plugin.navigation.end_user_action();
    assert_eq!(*opened.lock().unwrap(), [destination(&dir)]);
    // Nor in another call that delivers the same act, as a button's press makes two.
    assert!(act.is_spent());
    plugin.navigation.begin_user_action(&act);
    let other = plugin.open(at(&dir.root().join("a.rs")));
    denied(&other, "already used");
    plugin.navigation.end_user_action();
    assert_eq!(opened.lock().unwrap().len(), 1);
}

#[test]
fn open_outside_roots_denied() {
    let dir = Dir::new("outside");
    let (mut plugin, opened) = reader(&dir);
    for path in [
        dir.0.join("outside.rs"),
        dir.0.join("missing.rs"),
        // In the root, but no file.
        dir.root().join("missing.rs"),
        dir.root().join("sub"),
        dir.root(),
    ] {
        let refused = user_call(&mut plugin, at(&path));
        assert!(
            matches!(refused, Err(Error::Denied(_))),
            "{}: {refused:?}",
            path.display()
        );
    }
    let mut dotted = at(&dir.root().join("a.rs"));
    dotted.path = dotted.path.replace("/a.rs", "/../outside.rs");
    let mut relative = at(&dir.root().join("a.rs"));
    relative.path = "a.rs".to_owned();
    for location in [dotted, relative] {
        let refused = user_call(&mut plugin, location);
        assert!(
            matches!(refused, Err(Error::InvalidArgument(_))),
            "{refused:?}"
        );
    }
    // With no trusted root open, nothing is inside one.
    let (mut untrusted, none) = store(&["fs.read:workspace"], Vec::new());
    let refused = user_call(&mut untrusted, at(&dir.root().join("a.rs")));
    assert!(matches!(refused, Err(Error::Denied(_))), "{refused:?}");
    assert!(opened.lock().unwrap().is_empty());
    assert!(none.lock().unwrap().is_empty());
}

/// Makes `link` a symbolic link to the file or folder `target`.
fn symlink(target: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
    #[cfg(windows)]
    if target.is_dir() {
        std::os::windows::fs::symlink_dir(target, link).unwrap();
    } else {
        std::os::windows::fs::symlink_file(target, link).unwrap();
    }
}

#[test]
fn open_symlink_out_of_root_denied() {
    let dir = Dir::new("symlink");
    symlink(&dir.0.join("outside.rs"), &dir.root().join("out.rs"));
    symlink(&dir.0, &dir.root().join("up"));
    symlink(&dir.root().join("a.rs"), &dir.root().join("in.rs"));
    symlink(&dir.root(), &dir.0.join("alias"));
    let (mut plugin, opened) = reader(&dir);
    for path in [dir.root().join("out.rs"), dir.root().join("up/outside.rs")] {
        let refused = user_call(&mut plugin, at(&path));
        assert!(
            matches!(refused, Err(Error::Denied(_))),
            "{}: {refused:?}",
            path.display()
        );
    }
    assert!(opened.lock().unwrap().is_empty());
    // A link that stays inside opens where it leads.
    user_call(&mut plugin, at(&dir.root().join("in.rs"))).unwrap();
    assert_eq!(*opened.lock().unwrap(), [destination(&dir)]);
    // A root that is itself a link keeps its own spelling.
    let alias = dir.0.join("alias");
    let (mut aliased, opened) = store(&["fs.read:workspace"], vec![alias.clone()]);
    user_call(&mut aliased, at(&alias.join("a.rs"))).unwrap();
    assert_eq!(opened.lock().unwrap()[0].path, alias.join("a.rs"));
}
