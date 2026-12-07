//! The command history behind the live prompt's suggestion.

use fe_terminal::history::{CAP, History};

#[test]
fn newest_match_by_prefix() {
    let history = History::new();
    history.record("git status");
    history.record("git stash");
    history.record("ls");
    assert_eq!(history.newest_match("git st").as_deref(), Some("git stash"));
    assert_eq!(history.remainder("git sta").as_deref(), Some("sh"));
    history.record("git stage .");
    assert_eq!(history.remainder("git sta").as_deref(), Some("ge ."));
    // Longer is required, and nothing typed suggests nothing.
    assert_eq!(history.newest_match("ls"), None);
    assert_eq!(history.newest_match(""), None);
    assert_eq!(history.newest_match("cargo"), None);
}

#[test]
fn duplicates_collapse() {
    let history = History::new();
    history.record("a one");
    history.record("b");
    history.record("a one");
    assert_eq!(history.lines(), ["a one", "b"]);
}

#[test]
fn lines_starting_with_a_space_are_skipped() {
    let history = History::new();
    history.record(" secret --token x");
    history.record("");
    history.record("   ");
    history.record("one\ntwo");
    assert!(history.lines().is_empty());
}

#[test]
fn the_cap_of_2000_drops_the_oldest() {
    let history = History::new();
    for n in 0..CAP + 5 {
        history.record(&format!("cmd {n}"));
    }
    let lines = history.lines();
    assert_eq!(CAP, 2000);
    assert_eq!(lines.len(), 2000);
    assert_eq!(lines[0], format!("cmd {}", CAP + 4));
    assert_eq!(lines[CAP - 1], "cmd 5");
}

#[test]
fn nothing_is_written_to_disk() {
    let dir = tempfile::tempdir().unwrap();
    let before = std::env::current_dir().unwrap();
    std::env::set_current_dir(dir.path()).unwrap();
    let history = History::new();
    history.record("echo hunter2");
    std::env::set_current_dir(before).unwrap();
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    // The type holds nothing but its lines: it has no path to write to.
    assert_eq!(history.lines(), ["echo hunter2"]);
}

#[cfg(unix)]
mod live {
    //! What the terminal reads off its screen for the history: the typed
    //! command at the live prompt, and the command lines of finished blocks.
    //! Drives `/bin/sh -c` scripts that print OSC 133 marks.

    use std::time::{Duration, Instant};

    use fe_terminal::history::History;
    use fe_terminal::{GridSize, Terminal, TerminalEvent, TerminalOptions};

    const DEADLINE: Duration = Duration::from_secs(10);
    const A: &str = r"\033]133;A\007";
    const B: &str = r"\033]133;B\007";
    const C: &str = r"\033]133;C\007";
    const D: &str = r"\033]133;D;0\007";

    struct Session {
        terminal: Terminal,
        _events: async_channel::Receiver<TerminalEvent>,
        _dir: tempfile::TempDir,
    }

    impl Session {
        fn sh(script: &str, cols: u16, rows: u16, scrollback: usize) -> Session {
            let dir = tempfile::tempdir().expect("temp dir");
            let options = TerminalOptions {
                cwd: dir.path().to_owned(),
                shell: Some((
                    "/bin/sh".to_owned(),
                    vec!["-c".to_owned(), script.to_owned()],
                )),
                scrollback,
                env: Default::default(),
            };
            let size = GridSize {
                cols,
                rows,
                cell_width: 8,
                cell_height: 16,
            };
            let (terminal, events) = Terminal::spawn(options, size).expect("spawn");
            Session {
                terminal,
                _events: events,
                _dir: dir,
            }
        }

        fn wait(&self, what: &str, done: impl Fn(&Terminal) -> bool) {
            let start = Instant::now();
            while !done(&self.terminal) {
                assert!(
                    start.elapsed() < DEADLINE,
                    "timed out waiting for {what}; screen:\n{}",
                    self.terminal.snapshot().text()
                );
                std::thread::sleep(Duration::from_millis(5));
            }
        }

        fn wait_for_text(&self, text: &str) {
            self.wait(text, |t| t.snapshot().text().contains(text));
        }

        /// The finished commands once the script printed `DONE`.
        fn finished(&self) -> Vec<String> {
            self.wait_for_text("DONE");
            // The marks are parsed in step with the text on screen.
            (self.terminal.finished_commands(None).into_iter())
                .map(|(_, line)| line)
                .collect()
        }
    }

    fn prompt() -> String {
        format!(r"printf '{A}$ {B}';")
    }

    #[test]
    fn typed_spaces_are_kept_also_inside_quotes() {
        for typed in ["git ", r#"echo "a "#, "ls  "] {
            let script = format!("{} printf '{typed}'; read x", prompt());
            let session = Session::sh(&script, 40, 10, 100);
            session.wait(typed, |t| t.typed_command().as_deref() == Some(typed));
        }
    }

    #[test]
    fn wide_and_combining_chars_are_intact() {
        let script = format!("{} printf '日本 e\u{301}x '; read x", prompt());
        let session = Session::sh(&script, 40, 10, 100);
        session.wait("the typed text", |t| {
            t.typed_command().as_deref() == Some("日本 e\u{301}x ")
        });
    }

    #[test]
    fn a_wrapped_command_reads_whole_and_whitespace_before_the_wrap_is_not_its_end() {
        // 10 columns: "$ ab" and six spaces fill the row, "cd" wraps.
        let script = format!("{} printf 'ab      cd'; read x", prompt());
        let session = Session::sh(&script, 10, 10, 100);
        session.wait("the wrapped command", |t| {
            t.typed_command().as_deref() == Some("ab      cd")
        });
        // Back into the spaces of the first row: the command goes on below.
        let script = format!(
            "{} printf 'ab      cd'; printf '\\033[1;7H'; read x",
            prompt()
        );
        let session = Session::sh(&script, 10, 10, 100);
        session.wait_for_text("cd");
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(session.terminal.typed_command(), None);
    }

    #[test]
    fn a_command_survives_output_that_scrolls_it_out_of_the_scrollback() {
        let script = format!(
            "{} printf 'make all'; printf '{C}'; seq 1 500; printf '{D}DONE'; read x",
            prompt()
        );
        let session = Session::sh(&script, 40, 10, 20);
        assert_eq!(session.finished(), ["make all"]);
    }

    #[test]
    fn a_command_survives_cleared_scrollback() {
        let script = format!(
            "{} printf 'make all'; printf '{C}'; seq 1 100; printf '\\033[3J{D}DONE'; read x",
            prompt()
        );
        let session = Session::sh(&script, 40, 10, 50);
        assert_eq!(session.finished(), ["make all"]);
    }

    #[test]
    fn a_command_with_a_leading_space_is_never_recorded() {
        // Whole: kept by the terminal, refused by the history.
        let script = format!(
            "{} printf ' secret'; printf '{C}'; seq 1 100; printf '{D}DONE'; read x",
            prompt()
        );
        let session = Session::sh(&script, 40, 10, 20);
        let lines = session.finished();
        let history = History::new();
        for line in &lines {
            history.record(line);
        }
        assert!(history.lines().is_empty(), "{lines:?}");

        // Partly evicted before `C`: only a truncated suffix is left, which
        // must not pass for the command.
        let script = format!(
            "{} printf ' secret'; seq 1 100; printf '{C}{D}DONE'; read x",
            prompt()
        );
        let session = Session::sh(&script, 40, 10, 20);
        let lines = session.finished();
        assert!(lines.is_empty(), "{lines:?}");
    }

    /// Runs `typing` after the prompt, waits for `shown` on screen, and
    /// checks the terminal reads no typed command.
    fn no_typed_command(typing: &str, shown: &str) {
        let script = format!("{} {typing} read x", prompt());
        let session = Session::sh(&script, 20, 10, 100);
        session.wait_for_text(shown);
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(session.terminal.typed_command(), None, "{typing}");
    }

    #[test]
    fn a_multiline_command_gets_no_suggestion() {
        // Spaces before the newline, cursor at the end.
        no_typed_command(r"printf 'echo a \\\r\n> b ';", "> b");
        // The cursor back on the first line.
        no_typed_command(r"printf 'echo a \\\r\n> b '; printf '\033[1A';", "> b");
        // A continuation row of only spaces, with the cursor back above it.
        no_typed_command(r"printf 'echo a \\\r\n   '; printf '\033[1A';", "echo a");
        // The same, with the cursor on it.
        no_typed_command(r"printf 'echo a \\\r\n   ';", "echo a");
    }

    #[test]
    fn commands_outlive_the_pruning_of_their_blocks_in_any_number() {
        // More than 100,000 completions before the first poll, all kept.
        let script = r#"awk 'BEGIN { for (i = 0; i < 100100; i++) printf "\033]133;A\007$ \033]133;B\007cmd %d\033]133;C\007\033]133;D;0\007", i }'; printf DONE; read x"#;
        let session = Session::sh(script, 40, 10, 100);
        let lines = session.finished();
        assert_eq!(lines.len(), 100_100);
        assert_eq!(lines[0], "cmd 0");
        assert_eq!(lines[100_099], "cmd 100099");
    }

    #[test]
    fn erased_cells_are_not_part_of_the_prefix() {
        // Typed `git s`, then backspaced over the `s`.
        let script = format!("{} printf 'git s\\b \\b'; read x", prompt());
        let session = Session::sh(&script, 40, 10, 100);
        session.wait("the prefix", |t| {
            t.typed_command().as_deref() == Some("git ")
        });
    }

    #[test]
    fn a_line_break_at_the_cursor_makes_a_command_multiline() {
        no_typed_command(r"printf 'echo a \\\r\n';", "echo a");
    }

    #[test]
    fn a_command_run_with_its_enter_is_recorded_and_a_multiline_one_is_not() {
        let script = format!(
            "{p} printf 'ls -l\\r\\n{C}'; printf '{D}'; {p} printf 'echo a \\\\\\r\\n> b\\r\\n{C}'; printf '{D}'; \
             {p} printf 'echo a \\\\\\r\\n\\r\\n{C}'; printf '{D}DONE'; read x",
            p = prompt()
        );
        let session = Session::sh(&script, 40, 10, 100);
        assert_eq!(session.finished(), ["ls -l"]);
    }
}
