//! `tenmoku --diff <dirA> <dirB>`: two existing local folders parse as a
//! folder diff, opening on the right folder's parent; a folder with a file
//! stays an error.

use std::fs;

use super::{CliError, DiffError, Plan, tests::parse};

use super::diff_tests::folder;

#[test]
fn two_folders_parse_to_a_folder_diff() {
    let dir = folder();
    let cwd = dir.path();
    fs::create_dir(cwd.join("e")).unwrap();
    let cli = parse(&["--diff", "d", "e"], cwd).unwrap();
    assert_eq!(cli.diff, Some([cwd.join("d"), cwd.join("e")]));
    assert!(cli.targets.is_empty());
    // The root is the right folder's parent, as a launch on it would have
    // it, and nothing is opened.
    let plan = parse(&["-d", "e/../d", "e"], cwd).unwrap().plan();
    let expected = Plan {
        root: Some(cwd.to_owned()),
        files: Vec::new(),
    };
    assert_eq!(plan, expected);

    // A folder and a file is still an error, whichever side the file is.
    for args in [&["-d", "d", "a.txt"][..], &["-d", "a.txt", "d"]] {
        let refused = parse(args, cwd).unwrap_err();
        assert_eq!(refused, CliError::Diff(DiffError::Folder(cwd.join("d"))));
        let message = format!(
            "tenmoku: --diff can't compare {}: it's a folder\n",
            cwd.join("d").display()
        );
        assert_eq!(refused.text(), message);
    }
}
