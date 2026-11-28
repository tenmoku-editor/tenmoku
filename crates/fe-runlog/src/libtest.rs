//! `cargo test`'s human output.
//!
//! What it reads, in the order cargo and libtest write it:
//!
//! ```text
//!      Running unittests src/lib.rs (target/debug/deps/fe_runlog-7689c8cf0503661c)
//! running 3 tests
//! test a::passes ... ok
//! test a::fails ... FAILED
//! test a::later ... ignored, needs a network
//!
//! failures:
//!
//! ---- a::fails stdout ----
//! thread 'a::fails' panicked at src/lib.rs:7:5:
//! …
//!
//! failures:
//!     a::fails
//!
//! test result: FAILED. 1 passed; 1 failed; 1 ignored; …
//!    Doc-tests fe_runlog
//! running 1 test
//! test src/lib.rs - parse (line 5) ... ok
//! ```
//!
//! The `Running` and `Doc-tests` lines are cargo's (on stderr); the rest is
//! the test binary's (on stdout). A failure is reported once its
//! `---- name stdout ----` block has been read, or with no output at the
//! binary's `test result:` line if it had none.
//!
//! A test's captured output can say anything, `failures:`, a block header or
//! a cargo status line included, so a block ends only where libtest's own
//! framing is:
//!
//! - at the header of the block of another test that was reported with the
//!   same result and hasn't had its block yet; or
//! - at the list that closes the blocks: a blank line, `failures:` (or
//!   `successes:` after passing tests' blocks), the names indented by four
//!   spaces, every test reported with that result among them, a blank line,
//!   and then the next list or the `test result:` line. The lines from
//!   `failures:` on are held back until that last line shows what they are.
//!
//! A block cut off before its list runs to the end of the output.
//!
//! With `--nocapture --test-threads=1` a test's output isn't in a block: it
//! comes between its `test name ... ` and its result. The result is on a line
//! of its own, or at the end of the output's last line if that had no newline,
//! and libtest goes on after it: with the next test (the result is then the
//! last line saying only one), or with a blank line and then a list or the
//! `test result:` line (it is then the last line that isn't blank). What
//! comes before the result is a
//! failure's output. Until libtest goes on every line is the test's,
//! but cargo's `Doc-tests` line or a `Running` line that isn't a command in
//! backticks (`cargo run`'s), which mean the binary has ended. A result
//! written straight after `test name ... ` is taken at once, even if the test
//! printed it. With several threads libtest doesn't say whose uncaptured
//! output is whose, and a failure has none.

use std::collections::{HashMap, HashSet};

use crate::{TestEvent, TestEventKind, TestId, TestOutputParser, clean_line};

/// Reads `cargo test`'s human output (see the module docs) into
/// [`TestEvent`]s.
#[derive(Debug, Default)]
pub struct LibtestParser {
    /// The binary the tests now being reported belong to.
    binary: String,
    /// The tests of this binary reported as passed or failed, in the order
    /// they were: those that can have an output block.
    reported: Vec<Reported>,
    /// Each reported test's place in `reported`, by its name.
    places: HashMap<String, usize>,
    /// Whether a `failures:` or `successes:` line has been read outside a
    /// block since the binary started: blocks follow one.
    listing: bool,
    /// The `---- name stdout ----` block being read.
    block: Option<Block>,
    /// A test whose `test name ... ` line its own uncaptured output cut
    /// short: its result comes on a later line of its own.
    awaiting: Option<Awaiting>,
}

/// A test reported as passed or failed.
#[derive(Debug)]
struct Reported {
    name: String,
    failed: bool,
    /// Whether its failure's event has been given.
    given: bool,
    /// Whether its output block has started.
    blocked: bool,
}

/// An output block being read.
#[derive(Debug)]
struct Block {
    name: String,
    /// Whether it is a failed test's, if the test was reported.
    failed: Option<bool>,
    lines: Vec<String>,
    /// What may be the list that closes the blocks, among `lines`.
    closing: Option<Closing>,
}

/// What may be the list that closes the blocks.
#[derive(Clone, Copy, Debug)]
struct Closing {
    /// Where its title is in the block's lines.
    at: usize,
    title: Title,
}

/// The title of one of libtest's lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Title {
    Failures,
    Successes,
    /// `failures (time limit exceeded):`.
    TimeLimit,
}

impl Title {
    fn parse(line: &str) -> Option<Self> {
        match line {
            "failures:" => Some(Self::Failures),
            "successes:" => Some(Self::Successes),
            "failures (time limit exceeded):" => Some(Self::TimeLimit),
            _ => None,
        }
    }
}

/// A test whose result is still to come after its uncaptured output.
#[derive(Debug)]
struct Awaiting {
    name: String,
    lines: Vec<String>,
    /// The last line that reads as a result, and how many of `lines` are the
    /// output before it.
    result: Option<(usize, String)>,
}

impl Awaiting {
    /// Whether the result has been said, now that libtest goes on: on a line
    /// of its own, or else at the end of the last line that isn't blank, the
    /// output having ended without a newline (`print!`). Before a list or the
    /// binary's result (`list`), only that line can say it, with a blank line
    /// after it, as libtest writes them.
    fn find_result(&mut self, list: bool) -> bool {
        if list && !self.lines.last().is_some_and(String::is_empty) {
            return false;
        }
        let end = self.lines.iter().rposition(|line| !line.is_empty());
        if let Some((at, _)) = self.result
            && (!list || end == Some(at))
        {
            return true;
        }
        let Some(end) = end else {
            return false;
        };
        let line = &mut self.lines[end];
        for result in ["FAILED", "ok"] {
            if let Some(output) = line.strip_suffix(result) {
                line.truncate(output.len());
                self.result = Some((end + 1, result.to_owned()));
                return true;
            }
        }
        false
    }
}

impl LibtestParser {
    /// A parser at the start of the output.
    pub fn new() -> Self {
        Self::default()
    }

    fn id(&self, name: &str) -> TestId {
        TestId::new(self.binary.clone(), name)
    }

    /// Keeps that `name` passed or failed, and for a failure whether its
    /// event has been given.
    fn report(&mut self, name: &str, failed: bool, given: bool) {
        self.places.insert(name.to_owned(), self.reported.len());
        self.reported.push(Reported {
            name: name.to_owned(),
            failed,
            given,
            blocked: false,
        });
    }

    fn reported(&self, name: &str) -> Option<&Reported> {
        self.places.get(name).map(|&at| &self.reported[at])
    }

    /// Starts reading the block of the test `name`.
    fn start_block(&mut self, name: &str) {
        let mut failed = None;
        if let Some(&at) = self.places.get(name) {
            let test = &mut self.reported[at];
            test.blocked = true;
            failed = Some(test.failed);
        }
        self.block = Some(Block {
            name: name.to_owned(),
            failed,
            lines: Vec::new(),
            closing: None,
        });
    }

    /// Ends the block being read: reports its test's failure with the block
    /// as the output, if it was a failure (with `--show-output`, passing
    /// tests have blocks too).
    fn end_block(&mut self) -> Vec<TestEvent> {
        let Some(block) = self.block.take() else {
            return Vec::new();
        };
        let Some(&at) = self.places.get(&block.name) else {
            return Vec::new();
        };
        let test = &mut self.reported[at];
        if !test.failed || test.given {
            return Vec::new();
        }
        test.given = true;
        vec![TestEvent::new(
            self.id(&block.name),
            TestEventKind::Failed {
                output: output(block.lines),
            },
        )]
    }

    /// Reads a line while a block is being read: whether the block takes it.
    /// If not, the block has ended (its events are added to `events`) and the
    /// line is libtest's.
    fn block_line(&mut self, line: &str, events: &mut Vec<TestEvent>) -> bool {
        let Some(mut block) = self.block.take() else {
            return false;
        };
        if let Some(closing) = block.closing {
            let list = &block.lines[closing.at + 1..];
            if list.last().is_some_and(String::is_empty) {
                if is_follower(line) {
                    block.lines.truncate(closing.at);
                    self.block = Some(block);
                    events.extend(self.end_block());
                    self.listing = true;
                    return false;
                }
                block.closing = None;
            } else if line.starts_with("    ")
                || line.is_empty() && self.lists_all(list, closing.title)
            {
                block.lines.push(line.to_owned());
                self.block = Some(block);
                return true;
            } else {
                block.closing = None;
            }
        }
        if let Some(name) = block_header(line)
            && name != block.name
            && self.reported(name).is_some_and(|test| {
                !test.blocked && block.failed.is_none_or(|failed| failed == test.failed)
            })
        {
            self.block = Some(block);
            events.extend(self.end_block());
            self.start_block(name);
            return true;
        }
        // libtest writes a newline before each list's title.
        if let Some(title) = Title::parse(line)
            && block.lines.last().is_some_and(String::is_empty)
            && block.failed.is_none_or(|failed| title == list_of(failed))
        {
            block.closing = Some(Closing {
                at: block.lines.len(),
                title,
            });
        }
        block.lines.push(line.to_owned());
        self.block = Some(block);
        true
    }

    /// Whether `list`, a list's indented lines, names a test, and every test
    /// reported with the result its `title` lists.
    fn lists_all(&self, list: &[String], title: Title) -> bool {
        let names: HashSet<&str> = list
            .iter()
            .filter_map(|line| line.strip_prefix("    "))
            .collect();
        !names.is_empty()
            && self
                .reported
                .iter()
                .filter(|test| list_of(test.failed) == title)
                .all(|test| names.contains(test.name.as_str()))
    }

    /// Reports the awaited test's result, if a line has said it, with the
    /// output before that line.
    fn end_awaiting(&mut self) -> Vec<TestEvent> {
        let Some(Awaiting {
            name,
            mut lines,
            result: Some((at, result)),
        }) = self.awaiting.take()
        else {
            return Vec::new();
        };
        if split_time(&result).0 != "FAILED" {
            return self.result(&name, &result);
        }
        lines.truncate(at);
        self.report(&name, true, true);
        vec![TestEvent::new(
            self.id(&name),
            TestEventKind::Failed {
                output: output(lines),
            },
        )]
    }

    /// Reads a line while a test's result is awaited: whether it is the
    /// test's (its output, or its result). If not, the line is libtest's or
    /// cargo's.
    fn awaiting_line(&mut self, line: &str, events: &mut Vec<TestEvent>) -> bool {
        let Some(awaiting) = &mut self.awaiting else {
            return false;
        };
        if is_result(line) {
            awaiting.result = Some((awaiting.lines.len(), line.trim().to_owned()));
        } else if cargo_status(line, "Running").is_some_and(|rest| !rest.starts_with('`'))
            || cargo_status(line, "Doc-tests").is_some()
        {
            // The binary has ended, with or without saying the result.
            events.extend(self.end_awaiting());
            return false;
        } else if result_line(line).is_some() && awaiting.find_result(false)
            || is_follower(line) && awaiting.find_result(true)
        {
            events.extend(self.end_awaiting());
            return false;
        }
        awaiting.lines.push(line.to_owned());
        true
    }

    /// Reports the failures whose output never came, and forgets an
    /// unfinished block and result: the binary's report has ended.
    fn end_binary(&mut self) -> Vec<TestEvent> {
        let mut events = self.end_awaiting();
        if let Some(block) = &mut self.block
            && let Some(closing) = block.closing
            && block.lines.last().is_some_and(String::is_empty)
        {
            // The output ended right after the closing list.
            block.lines.truncate(closing.at);
        }
        events.extend(self.end_block());
        for test in std::mem::take(&mut self.reported) {
            if test.failed && !test.given {
                events.push(TestEvent::new(
                    self.id(&test.name),
                    TestEventKind::Failed {
                        output: String::new(),
                    },
                ));
            }
        }
        self.places.clear();
        self.listing = false;
        events
    }

    /// The events of a test's result, `rest` being what follows its
    /// `test name ... `.
    fn result(&mut self, name: &str, rest: &str) -> Vec<TestEvent> {
        let (result, secs) = split_time(rest.trim());
        let kind = match result {
            "ok" => {
                self.report(name, false, false);
                TestEventKind::Passed { secs }
            }
            "FAILED" => {
                self.report(name, true, false);
                return Vec::new();
            }
            "ignored" => TestEventKind::Ignored,
            _ if result.starts_with("ignored, ") => TestEventKind::Ignored,
            // A benchmark run as a benchmark: it passed. libtest doesn't
            // list it among the successes.
            _ if result.starts_with("bench:") => TestEventKind::Passed { secs },
            _ => {
                // Not a result: the test's own output, uncaptured, after
                // the `test name ... ` libtest wrote when it started.
                self.awaiting = Some(Awaiting {
                    name: name.to_owned(),
                    lines: if rest.is_empty() {
                        Vec::new()
                    } else {
                        vec![rest.to_owned()]
                    },
                    result: None,
                });
                return vec![TestEvent::new(self.id(name), TestEventKind::Started)];
            }
        };
        vec![TestEvent::new(self.id(name), kind)]
    }
}

impl TestOutputParser for LibtestParser {
    fn feed_line(&mut self, line: &str) -> Vec<TestEvent> {
        let line = clean_line(line);
        let line = line.as_ref();
        let mut events = Vec::new();

        if self.block_line(line, &mut events) || self.awaiting_line(line, &mut events) {
            return events;
        }

        if let Some(rest) = cargo_status(line, "Running") {
            events.extend(self.end_binary());
            self.binary = binary_from_running(rest);
        } else if let Some(krate) = cargo_status(line, "Doc-tests") {
            events.extend(self.end_binary());
            self.binary = format!("Doc-tests {}", krate.trim());
        } else if let Some(planned) = planned(line) {
            events.push(TestEvent::new(self.id(""), TestEventKind::Planned(planned)));
        } else if let Some(name) = block_header(line)
            && (self.listing || self.reported(name).is_some_and(|test| !test.blocked))
        {
            self.start_block(name);
        } else if Title::parse(line).is_some() {
            self.listing = true;
        } else if line.starts_with("test result: ") {
            events.extend(self.end_binary());
        } else if let Some((name, rest)) = result_line(line) {
            events.extend(self.result(name, rest));
        }
        events
    }

    fn finish(&mut self) -> Vec<TestEvent> {
        self.end_binary()
    }
}

/// A failure's output, from the lines it was read as.
fn output(mut lines: Vec<String>) -> String {
    // libtest writes the output, then a newline to separate it from the
    // next block (two before the closing `failures:` list): the blank
    // lines at the end are its, not the test's.
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    let mut output = lines.join("\n");
    if !output.is_empty() {
        output.push('\n');
    }
    output
}

/// The title of the list that names the tests with a result.
fn list_of(failed: bool) -> Title {
    if failed {
        Title::Failures
    } else {
        Title::Successes
    }
}

/// Whether `line` is one libtest can write after a result or a list: the next
/// list's title, or the binary's result.
fn is_follower(line: &str) -> bool {
    Title::parse(line).is_some()
        || line.starts_with("test result: ok. ")
        || line.starts_with("test result: FAILED. ")
}

/// What follows cargo's right-aligned status `word` (`     Running …`), if
/// `line` is that status line.
fn cargo_status<'a>(line: &'a str, word: &str) -> Option<&'a str> {
    let rest = line.trim_start_matches(' ');
    // Cargo right-aligns its status words in 12 columns.
    if line.len() - rest.len() != 12usize.saturating_sub(word.len()) {
        return None;
    }
    rest.strip_prefix(word)?.strip_prefix(' ')
}

/// The binary a `Running` line names: its artifact's file name, cargo's
/// hash kept (`fe_runlog-7689c8cf0503661c`, `.exe` left off), or what the
/// line says if it names no file.
fn binary_from_running(rest: &str) -> String {
    let rest = rest.trim();
    // `unittests src/lib.rs (target/debug/deps/fe_runlog-7689c8cf0503661c)`;
    // older cargo wrote the path alone.
    let path = match rest.strip_suffix(')').and_then(|r| r.rsplit_once(" (")) {
        Some((_, path)) => path,
        None => rest,
    };
    let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let file = file.strip_suffix(".exe").unwrap_or(file);
    if file.is_empty() {
        rest.to_owned()
    } else {
        file.to_owned()
    }
}

/// The count in `running 3 tests` or `running 1 test`.
fn planned(line: &str) -> Option<usize> {
    let rest = line.strip_prefix("running ")?;
    let count = rest
        .strip_suffix(" tests")
        .or_else(|| rest.strip_suffix(" test"))?;
    count.parse().ok()
}

/// The test named in a `---- name stdout ----` line.
fn block_header(line: &str) -> Option<&str> {
    line.strip_prefix("---- ")?.strip_suffix(" stdout ----")
}

/// The test name and what follows it in `test name ... ok`.
fn result_line(line: &str) -> Option<(&str, &str)> {
    let (name, rest) = line.strip_prefix("test ")?.split_once(" ...")?;
    // The modes libtest appends to the name when it reports the result; a
    // block's header and the lists leave them out.
    let name = [" - should panic", " - compile fail", " - compile"]
        .iter()
        .find_map(|mode| name.strip_suffix(mode))
        .unwrap_or(name);
    // libtest writes one space after the dots; the rest is the result, or
    // the start of the test's uncaptured output, kept as it is.
    Some((name.trim_end(), rest.strip_prefix(' ').unwrap_or(rest)))
}

/// Whether `line` is a bare result, as it comes after a test's uncaptured
/// output.
fn is_result(line: &str) -> bool {
    let (line, _) = split_time(line.trim());
    matches!(line, "ok" | "FAILED" | "ignored") || line.starts_with("ignored, ")
}

/// `rest` without the `<0.003s>` `--report-time` appends, and those seconds.
fn split_time(rest: &str) -> (&str, Option<f64>) {
    let Some((before, time)) = rest.rsplit_once(" <") else {
        return (rest, None);
    };
    match time.strip_suffix("s>").and_then(|secs| secs.parse().ok()) {
        Some(secs) => (before.trim_end(), Some(secs)),
        None => (rest, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn running_lines_name_the_artifact() {
        assert_eq!(
            binary_from_running(
                "unittests src/lib.rs (target/debug/deps/fe_runlog-7689c8cf0503661c)"
            ),
            "fe_runlog-7689c8cf0503661c"
        );
        assert_eq!(
            binary_from_running(r"tests\a.rs (target\debug\deps\a_b-0123456789abcdef.exe)"),
            "a_b-0123456789abcdef"
        );
        assert_eq!(
            binary_from_running("target/debug/deps/old-0123456789abcdef"),
            "old-0123456789abcdef"
        );
    }

    #[test]
    fn report_time_is_read() {
        assert_eq!(split_time("ok <0.25s>"), ("ok", Some(0.25)));
        assert_eq!(split_time("ok"), ("ok", None));
    }

    #[test]
    fn status_words_must_be_cargo_aligned() {
        assert_eq!(cargo_status("     Running x", "Running"), Some("x"));
        assert_eq!(cargo_status("   Doc-tests c", "Doc-tests"), Some("c"));
        assert_eq!(cargo_status("Running x", "Running"), None);
    }
}
