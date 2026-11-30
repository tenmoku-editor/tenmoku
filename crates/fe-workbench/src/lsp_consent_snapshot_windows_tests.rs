//! The package's link checks on a real Windows filesystem: absolute targets
//! with a missing end, by drive letter and as `\\?\` verbatim paths, through
//! an intermediate link or standing alone.

use std::{
    fs, io,
    os::windows::fs::{symlink_dir, symlink_file},
    path::{Component, Path, PathBuf, Prefix},
};

use fe_lsp::ServerSpec;
use gpui::TestAppContext;
use tempfile::TempDir;

use super::{check_links, check_live_links, copy_tree};
use crate::{
    CONSENT_FILE, ExtensionServer, grant_extension_server, pending_extension_consents,
    set_extension_consent_file, set_extension_servers,
};

/// Windows' ERROR_PRIVILEGE_NOT_HELD: no right to create symlinks.
const PRIVILEGE_NOT_HELD: i32 = 1314;

/// How a link's target is written.
#[derive(Clone, Copy, Debug)]
enum Spelling {
    /// `C:\…`
    Drive,
    /// `\\?\C:\…`
    Verbatim,
}

impl Spelling {
    fn of(self, path: &Path) -> PathBuf {
        match self {
            Self::Drive => path.to_owned(),
            Self::Verbatim => PathBuf::from(format!(r"\\?\{}", path.display())),
        }
    }
}

/// What the intermediate link, outside the package, points at.
#[derive(Clone, Copy, Debug)]
enum Hop {
    /// The missing file in the live package.
    File,
    /// The live package, which the package's link names the file through.
    Folder,
}

/// A live package and a directory beside it, in a directory of their own.
struct Fixture {
    _dir: TempDir,
    root: PathBuf,
    live: PathBuf,
    elsewhere: PathBuf,
}

impl Fixture {
    /// `None`, with a note, where symlinks can't be created.
    fn new() -> Option<Self> {
        let dir = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(dir.path()).unwrap();
        assert!(
            matches!(prefix(&root), Some(Prefix::Disk(_))),
            "{} isn't a drive-letter path",
            root.display()
        );
        let probe = root.join("probe");
        match symlink_file(root.join("missing"), &probe) {
            Ok(()) => fs::remove_file(probe).unwrap(),
            Err(error) if error.raw_os_error() == Some(PRIVILEGE_NOT_HELD) => {
                eprintln!(
                    "skipped: symlinks can't be created without Developer Mode or the \
                     privilege: {error}"
                );
                return None;
            }
            Err(error) => panic!("creating a symlink: {error}"),
        }
        let live = root.join("ext");
        let elsewhere = root.join("elsewhere");
        fs::create_dir(&live).unwrap();
        fs::create_dir(&elsewhere).unwrap();
        fs::write(live.join("server.js"), "").unwrap();
        Some(Self {
            _dir: dir,
            root,
            live,
            elsewhere,
        })
    }

    /// The live package copied as a snapshot's staging copies it, and the
    /// copy's links checked.
    fn check_staged(&self) -> io::Result<()> {
        let staged = self.root.join("staged");
        fs::create_dir(&staged).unwrap();
        copy_tree(&self.live, &self.live, &staged, Path::new("")).unwrap();
        check_links(&self.live, &staged, &staged)
    }

    /// Grants the server of the package as it is now.
    fn grant(&self, cx: &mut TestAppContext) -> io::Result<()> {
        let file = self.root.join(CONSENT_FILE);
        cx.update(|cx| set_extension_consent_file(cx, file));
        cx.run_until_parked();
        let server = ExtensionServer {
            extension_id: "acme.js".into(),
            extension_name: "Js".into(),
            extension_version: "1.0.0".into(),
            extension_license: "MIT".into(),
            extension_dir: self.live.clone(),
            spec: ServerSpec {
                languages: vec!["javascript".into()],
                ..ServerSpec::new("jsls", "node")
            },
        };
        cx.update(|cx| set_extension_servers(cx, vec![server]));
        cx.run_until_parked();
        let asked = cx.update(|cx| pending_extension_consents(cx)).remove(0);
        let granted = cx.update(|cx| grant_extension_server(cx, &asked));
        cx.run_until_parked();
        granted
    }
}

fn prefix(path: &Path) -> Option<Prefix<'_>> {
    match path.components().next() {
        Some(Component::Prefix(prefix)) => Some(prefix.kind()),
        _ => None,
    }
}

/// A file name long enough that a path to it is past 260 characters, where
/// `read_link` can't drop a target's `\\?\`.
fn long_name() -> String {
    format!("{}.js", "a".repeat(250))
}

/// Each spelling of a short target, and verbatim ones that stay verbatim
/// when read back.
fn targets() -> [(Spelling, String); 3] {
    [
        (Spelling::Drive, "future.js".to_owned()),
        (Spelling::Verbatim, "future.js".to_owned()),
        (Spelling::Verbatim, long_name()),
    ]
}

#[gpui::test]
fn a_chain_through_an_absolute_link_to_a_missing_live_file_is_not_grantable(
    cx: &mut TestAppContext,
) {
    for (spelling, name) in targets() {
        for hop in [Hop::File, Hop::Folder] {
            let Some(fixture) = Fixture::new() else {
                return;
            };
            let case = format!("{spelling:?} {hop:?} {} characters", name.len());
            let missing = fixture.live.join(&name);
            let between = fixture.elsewhere.join("hop");
            let escape = fixture.live.join("escape");
            match hop {
                Hop::File => {
                    symlink_file(spelling.of(&missing), &between).unwrap();
                    symlink_file(spelling.of(&between), &escape).unwrap();
                }
                Hop::Folder => {
                    symlink_dir(spelling.of(&fixture.live), &between).unwrap();
                    symlink_file(spelling.of(&between.join(&name)), &escape).unwrap();
                }
            }
            assert!(!missing.exists(), "{case}");
            if name == long_name() {
                // The resolver really is given a verbatim path.
                let long = match hop {
                    Hop::File => &between,
                    Hop::Folder => &escape,
                };
                let read = fs::read_link(long).unwrap();
                assert!(
                    matches!(prefix(&read), Some(Prefix::VerbatimDisk(_))),
                    "{case}: {}",
                    read.display()
                );
            }

            let live = check_live_links(&fixture.live, &fixture.live, Path::new(""))
                .expect_err(&case)
                .to_string();
            assert!(
                live.contains("escape reaches outside the package or the live directory"),
                "{case}: {live}"
            );
            let staged = fixture.check_staged().expect_err(&case).to_string();
            assert!(
                staged.contains("resolves outside the package"),
                "{case}: {staged}"
            );
            let refused = fixture.grant(cx).expect_err(&case).to_string();
            assert!(
                refused.contains("reaches outside the package or the live directory"),
                "{case}: {refused}"
            );
        }
    }
}

#[gpui::test]
fn an_absolute_link_elsewhere_with_a_missing_end_stays_grantable(cx: &mut TestAppContext) {
    for (spelling, name) in targets() {
        let Some(fixture) = Fixture::new() else {
            return;
        };
        let case = format!("{spelling:?} {} characters", name.len());
        let missing = fixture.elsewhere.join(&name);
        let link = fixture.live.join("elsewhere");
        symlink_file(spelling.of(&missing), &link).unwrap();
        assert!(!missing.exists(), "{case}");

        check_live_links(&fixture.live, &fixture.live, Path::new("")).expect(&case);
        fixture.check_staged().expect(&case);
        fixture.grant(cx).expect(&case);
    }
}
