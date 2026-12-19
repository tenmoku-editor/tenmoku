//! Which crate a diagnostic read from stderr is put on, for git (and
//! registry) sources: by the folders cargo's artifacts name, never by what a
//! folder in the file's path is called.

mod support;

use fe_runlog::CargoParser;
use support::{artifact, ms, spans_of};

const CHECKOUTS: &str = "/home/u/.cargo/git/checkouts";

/// A cached crate's artifact, with its manifest in `folder`.
fn cached(id: &str, folder: &str) -> String {
    let artifact = artifact(id, true);
    let fields = artifact.strip_suffix('}').unwrap();
    format!(r#"{fields},"manifest_path":"{folder}/Cargo.toml"}}"#)
}

fn warn(parser: &mut CargoParser, file: &str) {
    parser.feed_stderr("warning: odd", ms(2));
    parser.feed_stderr(&format!("  --> {file}:1:1"), ms(2));
}

fn spans(parser: CargoParser) -> Vec<Option<usize>> {
    let snapshot = spans_of(&parser.snapshot());
    let finished = spans_of(&parser.finish());
    assert_eq!(snapshot, finished);
    finished
}

#[test]
fn a_cached_git_warning_finds_its_crate_with_no_compiling_line() {
    let checkout = format!("{CHECKOUTS}/dup-0123456789abcdef/1a2b3c4");
    let mut parser = CargoParser::new();
    // Replayed before the artifact that says where the crate is.
    warn(&mut parser, &format!("{checkout}/src/lib.rs"));
    parser.feed_stdout(
        &cached("git+https://example.com/dup#dup@1.0.0", &checkout),
        ms(3),
    );
    let timeline = parser.finish();
    assert_eq!(spans_of(&timeline), [Some(0)]);
    assert!(timeline.spans[0].fresh);
}

#[test]
fn a_module_named_like_another_package_stays_its_own_packages() {
    let checkout = format!("{CHECKOUTS}/many-0123456789abcdef/9988776");
    let mut parser = CargoParser::new();
    for (name, folder) in [("one", "one"), ("two", "crates/second")] {
        let id = format!("git+https://example.com/many#{name}@0.1.0");
        parser.feed_stdout(&cached(&id, &format!("{checkout}/{folder}")), ms(1));
    }
    warn(&mut parser, &format!("{checkout}/one/src/two/mod.rs"));
    warn(&mut parser, &format!("{checkout}/crates/second/src/lib.rs"));
    warn(&mut parser, &format!("{checkout}/elsewhere/two/lib.rs"));
    assert_eq!(spans(parser), [Some(0), Some(1), None]);
}

#[test]
fn repositories_sharing_a_name_and_revision_stay_apart() {
    let first = format!("{CHECKOUTS}/dup-1111111111111111/1a2b3c4");
    let second = format!("{CHECKOUTS}/dup-2222222222222222/1a2b3c4");
    let mut parser = CargoParser::new();
    parser.feed_stdout(
        &cached("git+https://example.com/dup#dup@1.0.0", &first),
        ms(1),
    );
    parser.feed_stdout(
        &cached("git+https://example.org/dup#dup@1.0.0", &second),
        ms(1),
    );
    warn(&mut parser, &format!("{second}/src/lib.rs"));
    warn(&mut parser, &format!("{first}/src/lib.rs"));
    assert_eq!(spans(parser), [Some(1), Some(0)]);
}

#[test]
fn a_failed_git_crate_isnt_taken_for_a_cached_one_of_another_source() {
    let cached_at = format!("{CHECKOUTS}/dup-1111111111111111/1a2b3c4");
    let failed_at = format!("{CHECKOUTS}/dup-2222222222222222/1a2b3c4");
    let mut parser = CargoParser::new();
    parser.feed_stdout(
        &cached("git+https://example.com/dup#dup@1.0.0", &cached_at),
        ms(1),
    );
    parser.feed_stderr(
        "   Compiling dup v1.0.0 (https://example.org/dup#1a2b3c4d)",
        ms(1),
    );
    warn(&mut parser, &format!("{failed_at}/src/lib.rs"));
    warn(&mut parser, &format!("{cached_at}/src/lib.rs"));
    warn(&mut parser, &format!("{cached_at}/tests/a.rs"));
    assert_eq!(spans(parser), [Some(1), Some(0), Some(0)]);
}

#[test]
fn two_failed_repositories_sharing_a_name_and_revision_are_ambiguous() {
    let mut parser = CargoParser::new();
    for host in ["example.com", "example.org"] {
        parser.feed_stderr(
            &format!("   Compiling dup v1.0.0 (https://{host}/dup#1a2b3c4d)"),
            ms(1),
        );
    }
    warn(
        &mut parser,
        &format!("{CHECKOUTS}/dup-1111111111111111/1a2b3c4/src/lib.rs"),
    );
    assert_eq!(spans(parser), [None]);
}

#[test]
fn a_file_a_failed_package_could_hold_is_nobodys() {
    let checkout = format!("{CHECKOUTS}/many-0123456789abcdef/9988776");
    let mut parser = CargoParser::new();
    // The repository's root package is cached; a member nested in it fails.
    parser.feed_stdout(
        &cached("git+https://example.com/many#many@0.1.0", &checkout),
        ms(1),
    );
    parser.feed_stderr(
        "   Compiling member v0.1.0 (https://example.com/many#99887766)",
        ms(1),
    );
    warn(&mut parser, &format!("{checkout}/member/src/lib.rs"));
    assert_eq!(spans(parser), [None]);
}

#[test]
fn registries_sharing_a_name_and_version_are_told_apart_by_folder() {
    const SRC: &str = r"C:\\u\\.cargo\\registry\\src";
    let mut parser = CargoParser::new();
    for index in ["one-1111", "two-2222"] {
        let id = format!("registry+https://{index}.example.com#dup@1.0.0");
        parser.feed_stdout(&cached(&id, &format!(r"{SRC}\\{index}\\dup-1.0.0")), ms(1));
    }
    let plain = SRC.replace(r"\\", r"\");
    warn(
        &mut parser,
        &format!(r"{plain}\two-2222\dup-1.0.0\src\lib.rs"),
    );
    assert_eq!(spans(parser), [Some(1)]);
}
