//! How a tree opened through a host learns whether names there match
//! regardless of case: from the host, or by probing what it lists, never by
//! comparing the host's files with this machine's.
#![cfg(unix)]

use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::Mutex,
    time::SystemTime,
};

use fe_host::{
    DirEntry, DiskStamp, Entry, EntryKind, FileKind, FsHost, ListReply, ListRequest, Stat,
    WriteError, WriteExpect,
};
use fe_project::{FileTree, LocalTreeFs, TreeOptions};

/// A host's files, held in memory: paths under its root, `""` the root.
struct Fake {
    root: PathBuf,
    /// The device and inode `stat` gives the root.
    root_id: (u64, u64),
    ignores_case: bool,
    /// What the host itself says of its case rule.
    says: Option<bool>,
    entries: Mutex<Vec<(PathBuf, EntryKind)>>,
}

impl Fake {
    fn new(ignores_case: bool, entries: &[(&str, EntryKind)]) -> Fake {
        Fake {
            root: PathBuf::from("/fake-host/project"),
            root_id: (7, 1),
            ignores_case,
            says: None,
            entries: Mutex::new(
                (entries.iter())
                    .map(|&(path, kind)| (PathBuf::from(path), kind))
                    .collect(),
            ),
        }
    }

    fn add(&self, path: &str) {
        (self.entries.lock().unwrap()).push((path.into(), EntryKind::File));
    }

    fn open(&self) -> FileTree {
        FileTree::open_on(&self.root, TreeOptions::default(), self).unwrap()
    }

    /// Lists folder `path` of `tree` here, as the project panel does.
    fn list(&self, tree: &mut FileTree, path: &str) {
        let dir = tree.find(path).unwrap();
        let listed = tree.listing(dir).unwrap().run_on(self);
        tree.fill(dir, listed);
    }
}

fn stat_of(kind: FileKind, (dev, ino): (u64, u64)) -> Stat {
    Stat {
        kind,
        stamp: DiskStamp {
            len: 0,
            modified: SystemTime::UNIX_EPOCH,
            dev,
            ino,
        },
    }
}

impl FsHost for Fake {
    fn read(&self, _: &Path) -> io::Result<(Vec<u8>, DiskStamp)> {
        Err(io::ErrorKind::Unsupported.into())
    }

    fn write_atomic(&self, _: &Path, _: &[u8], _: WriteExpect) -> Result<DiskStamp, WriteError> {
        Err(io::Error::from(io::ErrorKind::Unsupported).into())
    }

    /// A symlink here is a dangling one.
    fn stat(&self, path: &Path) -> io::Result<Option<Stat>> {
        if path == self.root {
            return Ok(Some(stat_of(FileKind::Dir, self.root_id)));
        }
        let Ok(rel) = path.strip_prefix(&self.root) else {
            return Ok(None);
        };
        let fold = |path: &Path| match self.ignores_case {
            true => path.to_str().unwrap().to_lowercase(),
            false => path.to_str().unwrap().to_owned(),
        };
        let entries = self.entries.lock().unwrap();
        let found = (entries.iter().enumerate()).find(|(_, (at, _))| fold(at) == fold(rel));
        Ok(found.and_then(|(ix, (_, kind))| {
            let kind = match kind {
                EntryKind::Dir => FileKind::Dir,
                EntryKind::File => FileKind::File,
                EntryKind::Symlink => return None,
            };
            Some(stat_of(kind, (self.root_id.0, 100 + ix as u64)))
        }))
    }

    fn ignores_case(&self, _: &Path) -> Option<bool> {
        self.says
    }

    fn list_dir(&self, _: &Path) -> io::Result<Vec<DirEntry>> {
        Err(io::ErrorKind::Unsupported.into())
    }

    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
        Ok(path.to_path_buf())
    }

    /// In the order the entries were added, which the tests choose.
    fn list_tree(&self, request: &ListRequest) -> ListReply {
        let entries = (self.entries.lock().unwrap().iter())
            .filter(|(path, _)| path.parent() == Some(&request.rel))
            .map(|(path, kind)| Entry {
                name: path.file_name().unwrap().to_owned(),
                kind: *kind,
                ignored: false,
                id: None,
            })
            .collect();
        ListReply {
            result: Ok(entries),
            id: None,
            lost: None,
        }
    }
}

#[test]
fn a_root_with_this_machines_device_and_inode_keeps_the_hosts_case_rule() {
    let dir = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(dir.path()).unwrap();
    let local = LocalTreeFs::new();
    let here = local.ignores_case(&root).unwrap();
    let stamp = local.stat(&root).unwrap().unwrap().stamp;
    let mut fake = Fake::new(!here, &[("Readme.md", EntryKind::File)]);
    fake.root = root;
    fake.root_id = (stamp.dev, stamp.ino);
    assert_eq!(
        fake.open().ignores_case(),
        !here,
        "the host's rule, not this machine's"
    );
}

#[test]
fn a_host_that_says_is_not_probed() {
    let mut fake = Fake::new(true, &[("Readme.md", EntryKind::File)]);
    fake.says = Some(false);
    assert!(!fake.open().ignores_case(), "the host's own answer");
}

#[test]
fn the_local_host_answers_as_open_finds() {
    let dir = tempfile::tempdir().unwrap();
    let local = LocalTreeFs::new();
    let here = FileTree::open(dir.path(), TreeOptions::default()).unwrap();
    let root = here.root_path();
    assert_eq!(
        local.ignores_case(root),
        Some(here.ignores_case()),
        "an empty folder's rule is known all the same"
    );
}

#[test]
fn an_empty_folder_stays_case_insensitive_until_an_entry_tells() {
    let fake = Fake::new(false, &[("2024", EntryKind::Dir)]);
    let mut tree = fake.open();
    assert!(tree.ignores_case(), "unknown, so taken to ignore case");
    fake.add("2024/notes.txt");
    fake.list(&mut tree, "2024");
    assert!(!tree.ignores_case(), "found out once a name has a letter");
}

#[test]
fn a_dangling_first_candidate_is_passed_over() {
    let entries = [("Broken", EntryKind::Symlink), ("Readme", EntryKind::File)];
    assert!(
        !Fake::new(false, &entries).open().ignores_case(),
        "sensitive"
    );
    assert!(
        Fake::new(true, &entries).open().ignores_case(),
        "insensitive"
    );
    let tree = Fake::new(false, &entries[..1]).open();
    assert!(tree.ignores_case(), "nothing usable to tell by");
}

#[test]
fn names_differing_only_in_case_tell_the_rule() {
    let entries = [("a", EntryKind::File), ("A", EntryKind::File)];
    assert!(
        !Fake::new(false, &entries).open().ignores_case(),
        "two files"
    );
}
