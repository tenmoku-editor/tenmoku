//! `tenmoku --diff <left> <right>` (`-d`): two existing local files, made
//! absolute, or an error saying why not, which exits 1.

use std::fs;

use super::{CliError, DiffError, Plan, tests::parse};

/// A folder of `a.txt`, `b.txt` and a folder `d`.
pub(super) fn folder() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("a.txt"), "a\n").unwrap();
    fs::write(dir.path().join("b.txt"), "b\n").unwrap();
    fs::create_dir(dir.path().join("d")).unwrap();
    dir
}

#[test]
fn diff_parses_to_the_two_absolute_paths() {
    let dir = folder();
    let cwd = dir.path();
    let pair = [cwd.join("a.txt"), cwd.join("b.txt")];
    for args in [
        &["--diff", "a.txt", "b.txt"][..],
        &["-d", "a.txt", "b.txt"],
        &["a.txt", "--diff", "./b.txt"],
        &["--wait", "-d", "--", "a.txt", "b.txt"],
    ] {
        let cli = parse(args, cwd).unwrap();
        assert_eq!(cli.diff.as_ref(), Some(&pair), "{args:?}");
        assert!(cli.targets.is_empty(), "{args:?}");
    }
    let cli = parse(&["--new-window", "--wait", "-d", "a.txt", "b.txt"], cwd).unwrap();
    assert!(cli.new_window && cli.wait);
    // A path's `:line` isn't a position here, but part of its name.
    let missing = parse(&["-d", "a.txt:3", "b.txt"], cwd).unwrap_err();
    let at_three = cwd.join("a.txt:3");
    assert_eq!(missing, CliError::Diff(DiffError::Missing(at_three)));

    // It opens on the right file's folder, with no file of its own.
    let plan = parse(&["-d", "d/../a.txt", "b.txt"], cwd).unwrap().plan();
    let expected = Plan {
        root: Some(cwd.to_owned()),
        files: Vec::new(),
    };
    assert_eq!(plan, expected);

    // Without it, nothing to compare.
    assert_eq!(parse(&["a.txt", "b.txt"], cwd).unwrap().diff, None);
}

#[test]
fn diff_refuses_anything_but_two_local_files() {
    let dir = folder();
    let cwd = dir.path();
    let shown = |name: &str| cwd.join(name).display().to_string();
    let cases = [
        (
            &["--diff", "a.txt"][..],
            DiffError::Count(1),
            "--diff compares two files, not 1".to_owned(),
        ),
        (
            &["--diff"],
            DiffError::Count(0),
            "--diff compares two files, not 0".to_owned(),
        ),
        (
            &["-d", "a.txt", "b.txt", "a.txt"],
            DiffError::Count(3),
            "--diff compares two files, not 3".to_owned(),
        ),
        (
            &["-d", "d", "b.txt"],
            DiffError::Folder(cwd.join("d")),
            format!("--diff can't compare {}: it's a folder", shown("d")),
        ),
        (
            &["-d", "a.txt", "missing.txt"],
            DiffError::Missing(cwd.join("missing.txt")),
            format!(
                "--diff can't compare {}: no such file",
                shown("missing.txt")
            ),
        ),
        (
            &["-d", "ssh://neon/home/me/a.txt", "b.txt"],
            DiffError::Remote("ssh://neon/home/me/a.txt".to_owned()),
            "--diff can't compare ssh://neon/home/me/a.txt: it isn't a local file".to_owned(),
        ),
    ];
    for (args, error, message) in cases {
        let refused = parse(args, cwd).unwrap_err();
        assert_eq!(refused, CliError::Diff(error), "{args:?}");
        assert_eq!(refused.exit_code(), 1, "{args:?}");
        assert_eq!(refused.text(), format!("tenmoku: {message}\n"), "{args:?}");
    }
}

/// A device, which a read never finishes, and a FIFO, which a read blocks
/// on, are refused unread; a link to a file is a file.
#[cfg(unix)]
#[test]
fn diff_refuses_a_device_or_fifo_and_takes_a_link() {
    let dir = folder();
    let cwd = dir.path();
    let fifo = cwd.join("fifo");
    let made = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap();
    assert!(made.success());
    for special in [std::path::PathBuf::from("/dev/zero"), fifo] {
        let arg = special.to_str().unwrap();
        let refused = parse(&["--diff", arg, "b.txt"], cwd).unwrap_err();
        assert_eq!(refused, CliError::Diff(DiffError::Special(special.clone())));
        assert_eq!(refused.exit_code(), 1);
        let message = format!(
            "tenmoku: --diff can't compare {}: it isn't a regular file\n",
            special.display()
        );
        assert_eq!(refused.text(), message);
    }
    std::os::unix::fs::symlink(cwd.join("a.txt"), cwd.join("link.txt")).unwrap();
    let cli = parse(&["--diff", "link.txt", "b.txt"], cwd).unwrap();
    assert_eq!(cli.diff, Some([cwd.join("link.txt"), cwd.join("b.txt")]));
}

#[test]
fn help_lists_diff() {
    let help = parse(&["--help"], std::path::Path::new("/"))
        .unwrap_err()
        .text();
    assert!(help.contains("tenmoku --diff <left> <right>"), "{help}");
    assert!(help.contains("-d, --diff"), "{help}");
}
