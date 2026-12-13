// SPDX-License-Identifier: Apache-2.0

//! Which buffers the plugin checks, and when (`src/schedule.rs`), and when its settings are
//! read again: driven as the host drives the plugin, which calls with a delivery of events or
//! when a job ends and never otherwise, with a stand-in for the host's reads, and a clock that
//! charges each check in a call what a large file costs.

#[path = "../src/ruff_core.rs"]
#[allow(dead_code)]
mod ruff_core;
#[path = "../src/schedule.rs"]
mod schedule;

use std::cell::Cell;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use ruff_core::SettingsCache;
use schedule::{BUDGET, Event, PYTHON, Probe, Schedule};

/// The host's deadline for one call.
const DEADLINE: Duration = Duration::from_millis(100);

/// A new empty folder for a test's project, by its canonical path.
fn folder(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("ruff-schedule-{}-{name}", std::process::id()));
    drop(fs::remove_dir_all(&folder));
    fs::create_dir_all(&folder).unwrap();
    fs::canonicalize(folder).unwrap()
}

fn opened(buffer: u64, path: &str) -> Event {
    Event::Opened {
        buffer,
        path: Some(path.into()),
        language: Some(PYTHON.into()),
    }
}

fn saved(buffer: u64, path: &str) -> Event {
    Event::Saved {
        buffer,
        path: path.into(),
    }
}

/// The host's buffers, as paths and languages.
type Buffers = HashMap<u64, (Option<&'static str>, Option<&'static str>)>;

/// The host's read of what a buffer is now.
fn probe(buffers: &Buffers) -> impl FnMut(u64) -> Option<Probe> {
    let buffers = buffers.clone();
    move |buffer| {
        let (path, language) = buffers.get(&buffer)?;
        Some(Probe {
            path: path.map(String::from),
            language: language.map(String::from),
        })
    }
}

/// The plugin as the host calls it, wired as `src/lib.rs` wires the schedule.
struct Host {
    schedule: Schedule,
    settings: SettingsCache,
    buffers: Buffers,
    /// What a check costs a call.
    cost: Duration,
    /// The job out: the buffers it checks, in the background, off any call's clock.
    job: Option<Vec<u64>>,
    /// The buffers checked, in calls and jobs, in order.
    checked: Vec<u64>,
    /// Whether `jobs.start` fails, as past the host's queue limits.
    refuse: bool,
}

impl Host {
    fn new(cost: Duration) -> Self {
        Self {
            schedule: Schedule::default(),
            settings: SettingsCache::default(),
            buffers: Buffers::new(),
            cost,
            job: None,
            checked: Vec::new(),
            refuse: false,
        }
    }

    /// Whether a check finds `buffer` Python.
    fn python(buffers: &Buffers, buffer: u64) -> bool {
        (buffers.get(&buffer)).is_some_and(|(_, language)| *language == Some(PYTHON))
    }

    /// Delivers `events`, as `handle-events`: returns the buffers whose diagnostics go. The
    /// call must end inside the budget and one check, well inside the deadline.
    fn deliver(&mut self, events: impl IntoIterator<Item = Event>) -> Vec<u64> {
        let gone = (self.schedule).take(events, &mut self.settings, probe(&self.buffers));
        let spent = Cell::new(Duration::ZERO);
        let (buffers, checked, cost) = (&self.buffers, &mut self.checked, self.cost);
        let check = |buffer| {
            checked.push(buffer);
            spent.set(spent.get() + cost);
            Self::python(buffers, buffer)
        };
        let rest = self.schedule.run(check, || spent.get());
        let spent = spent.get();
        assert!(
            spent <= BUDGET + cost && spent < DEADLINE,
            "a call took {spent:?}"
        );
        self.start(rest);
        gone
    }

    fn start(&mut self, buffers: Option<Vec<u64>>) {
        let Some(buffers) = buffers else {
            return;
        };
        if self.refuse {
            self.schedule.not_started(buffers);
        } else {
            assert!(self.job.is_none(), "two jobs out");
            self.job = Some(buffers);
        }
    }

    /// Runs the jobs out to their ends, each followed by the host's `job-finished` call, which
    /// may start another: no events between.
    fn settle(&mut self) {
        for _ in 0..10 {
            let Some(buffers) = self.job.take() else {
                return;
            };
            let gone: Vec<u64> = (buffers.into_iter())
                .filter(|&buffer| {
                    self.checked.push(buffer);
                    !Self::python(&self.buffers, buffer)
                })
                .collect();
            let next = self.schedule.job_ended(&gone);
            self.start(next);
        }
        panic!("jobs never ran out");
    }

    /// The buffers checked since last asked.
    fn checked(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.checked)
    }
}

/// A save of the settings, or a lag, with many large buffers open: the focused buffer is
/// checked in the call, every other one in a job, and they all finish with no further events.
/// No call takes longer than the budget and one check.
#[test]
fn settings_saves_and_lag_check_every_buffer_with_no_further_events() {
    let root = folder("bulk");
    fs::write(root.join("pyproject.toml"), "[tool.ruff]\n").unwrap();
    let mut host = Host::new(Duration::from_millis(38));
    let paths: Vec<&'static str> = (1..=6)
        .map(|n| &*format!("{}/m{n}.py", root.display()).leak())
        .collect();
    for (n, path) in (1..=6).zip(&paths) {
        host.buffers.insert(n, (Some(path), Some(PYTHON)));
    }

    host.deliver((1..=6).zip(&paths).map(|(n, path)| opened(n, path)));
    assert_eq!(host.checked(), [1], "one large check fills a call");
    host.settle();
    assert_eq!(host.checked(), [2, 3, 4, 5, 6]);
    assert_eq!(host.schedule.waiting(), 0);

    // The folder's settings resolved, then its pyproject saved: all six again, 4 first.
    host.settings.get(Some(Path::new(paths[0]))).unwrap();
    let pyproject = format!("{}/pyproject.toml", root.display());
    host.deliver([Event::Focused(Some(4)), saved(99, &pyproject)]);
    assert_eq!(host.checked(), [4]);
    host.settle();
    assert_eq!(host.checked(), [1, 2, 3, 5, 6]);
    let (_, fresh) = host.settings.get(Some(Path::new(paths[0]))).unwrap();
    assert!(fresh, "the save dropped the settings");

    // A lag while a job is out: a change is checked in its own call, a closed buffer's check
    // finds it gone, and a second lag's checks wait for the job, then go in the next one.
    host.deliver([Event::Lagged]);
    host.buffers.remove(&6);
    host.deliver([Event::Changed(5), Event::Closed(6)]);
    host.deliver([Event::Lagged]);
    assert_eq!(host.checked(), [4, 5, 4]);
    host.settle();
    assert_eq!(host.checked(), [1, 2, 3, 5, 6, 1, 2, 3, 5]);
    assert_eq!(host.schedule.waiting(), 0);

    // Small buffers share a call, the focused one still first, and need no job.
    host.cost = Duration::from_millis(3);
    host.deliver([Event::Lagged]);
    assert_eq!(host.checked(), [4, 1, 2, 3, 5]);
    assert!(host.job.is_none());
    fs::remove_dir_all(&root).unwrap();
}

/// A lag may have hidden a settings save: the settings are read again.
#[test]
fn lag_drops_the_settings() {
    let root = folder("lag");
    fs::write(root.join("ruff.toml"), "line-length = 50\n").unwrap();
    let file = root.join("a.py");
    let mut settings = SettingsCache::default();
    let (resolved, _) = settings.get(Some(&file)).unwrap();
    assert_eq!(resolved.settings.formatter.line_width.value(), 50);

    fs::write(root.join("ruff.toml"), "line-length = 60\n").unwrap();
    Schedule::default().take([Event::Lagged], &mut settings, |_| None);
    let (resolved, fresh) = settings.get(Some(&file)).unwrap();
    assert!(fresh);
    assert_eq!(resolved.settings.formatter.line_width.value(), 60);
    fs::remove_dir_all(&root).unwrap();
}

/// Saving a file the settings extend, whatever its name, reads them again; saving another file
/// doesn't.
#[test]
fn saving_an_extended_settings_file_drops_the_settings() {
    let root = folder("extend");
    fs::create_dir_all(root.join("config")).unwrap();
    fs::write(
        root.join("pyproject.toml"),
        "[tool.ruff]\nextend = \"config/base.toml\"\n",
    )
    .unwrap();
    fs::write(root.join("config/base.toml"), "line-length = 50\n").unwrap();
    let file = root.join("a.py");
    let mut settings = SettingsCache::default();
    let (resolved, _) = settings.get(Some(&file)).unwrap();
    assert_eq!(
        resolved.files,
        [root.join("pyproject.toml"), root.join("config/base.toml")]
    );
    assert_eq!(resolved.settings.formatter.line_width.value(), 50);

    assert!(!settings.saved(&root.join("notes.txt")));
    assert!(!settings.get(Some(&file)).unwrap().1, "still kept");

    fs::write(root.join("config/base.toml"), "line-length = 60\n").unwrap();
    assert!(settings.saved(&root.join("config/base.toml")));
    let (resolved, fresh) = settings.get(Some(&file)).unwrap();
    assert!(fresh);
    assert_eq!(resolved.settings.formatter.line_width.value(), 60);
    fs::remove_dir_all(&root).unwrap();
}

/// Which buffers are Python follows what the host says now: a buffer saved as Python, a change
/// after a missed open, a buffer saved as, or switched to and then saved as, another language,
/// and one switched with no save, which its next check finds.
#[test]
fn python_membership_follows_the_buffers_language() {
    let mut host = Host::new(Duration::from_millis(1));

    // An untitled plain-text buffer, then saved as a .py file.
    host.buffers.insert(1, (None, Some("plaintext")));
    let open = Event::Opened {
        buffer: 1,
        path: None,
        language: Some("plaintext".into()),
    };
    host.deliver([open, Event::Changed(1)]);
    assert!(host.checked().is_empty());
    host.buffers.insert(1, (Some("/p/a.py"), Some(PYTHON)));
    host.deliver([saved(1, "/p/a.py")]);
    assert_eq!(host.checked(), [1]);
    host.deliver([Event::Changed(1)]);
    assert_eq!(host.checked(), [1], "tracked now");
    host.deliver([saved(1, "/p/a.py")]);
    assert!(host.checked().is_empty(), "a save as it was needs no check");

    // A Python buffer whose open was lost: its change finds it.
    host.buffers.insert(2, (Some("/p/b.py"), Some(PYTHON)));
    host.deliver([Event::Changed(2)]);
    assert_eq!(host.checked(), [2]);

    // Saved as Markdown: no longer Python, and its diagnostics go.
    host.buffers.insert(2, (Some("/p/b.md"), Some("markdown")));
    assert_eq!(host.deliver([saved(2, "/p/b.md")]), [2]);
    host.deliver([Event::Changed(2)]);
    assert!(host.checked().is_empty());

    // Switched to plain text with no edit (which sends no event), then saved at the same path.
    host.buffers.insert(1, (Some("/p/a.py"), Some("plaintext")));
    assert_eq!(host.deliver([saved(1, "/p/a.py")]), [1]);
    host.deliver([Event::Changed(1)]);
    assert!(host.checked().is_empty());

    // Switched with no save: its next change's check reads that, and it isn't checked again.
    host.buffers.insert(3, (Some("/p/c.py"), Some(PYTHON)));
    host.deliver([opened(3, "/p/c.py")]);
    host.buffers.insert(3, (Some("/p/c.py"), Some("plaintext")));
    host.deliver([Event::Changed(3)]);
    assert_eq!(host.checked(), [3, 3]);
    host.deliver([Event::Changed(3), Event::Lagged]);
    assert!(host.checked().is_empty());
    assert_eq!(host.schedule.waiting(), 0);
}

/// A job the host won't start leaves its checks waiting: the next delivery checks one in its
/// call and hands the rest to a job again.
#[test]
fn checks_a_refused_job_had_wait_for_the_next_delivery() {
    let mut host = Host::new(Duration::from_millis(38));
    for (n, path) in [(1, "/p/a.py"), (2, "/p/b.py"), (3, "/p/c.py")] {
        host.buffers.insert(n, (Some(path), Some(PYTHON)));
    }
    host.refuse = true;
    host.deliver([
        opened(1, "/p/a.py"),
        opened(2, "/p/b.py"),
        opened(3, "/p/c.py"),
    ]);
    assert_eq!(host.checked(), [1]);
    assert_eq!(host.schedule.waiting(), 2);

    host.refuse = false;
    host.deliver([Event::Focused(Some(3))]);
    assert_eq!(host.checked(), [3]);
    host.settle();
    assert_eq!(host.checked(), [2]);
    assert_eq!(host.schedule.waiting(), 0);
}
