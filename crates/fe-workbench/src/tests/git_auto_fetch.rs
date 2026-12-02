//! Fetching in the background ([`super`]), on repositories built with the
//! `git` CLI in temporary directories, each with a local bare `origin`, so
//! no network, and time driven by the test executor's clock: a commit pushed
//! elsewhere showing as behind after one interval, each window's settings,
//! backing off, a manual command first, an auth failure stopping the loop,
//! windows closed mid-fetch, worktrees on different remotes, sleep, and the
//! app inactive.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    time::Duration,
};

use fe_config::{Settings, SettingsEvent, SettingsStore};
use fe_gpui::{EditorSettings, EditorTheme};
use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext};
use kiln::{
    Config,
    platform::config::{BatchSender, batch_channel},
};

use super::{CHECK_EVERY, MAX_WAIT, test_logs, test_sleep, test_state, test_watches, wait};
use crate::{
    GitPanel, Launch, Workbench,
    title_bar::Tracking,
    workbench::{git_commands::GitCommand, toast::Level},
};

const MINUTE: Duration = Duration::from_secs(60);

#[cfg(unix)]
#[path = "git_auto_fetch/untrusted_root.rs"]
mod untrusted_root;

/// Runs `git` in `dir`, with the developer's own config shut out; its output,
/// trimmed.
pub(super) fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .expect("run git");
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// What the workbench is rooted at, on main tracking a bare origin's main,
/// and another clone, to move the remote with.
struct Fixture {
    dir: tempfile::TempDir,
    work: PathBuf,
    other: PathBuf,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let base = dunce::canonicalize(dir.path()).unwrap();
    git(&base, &["init", "-q", "--bare", "origin.git"]);
    let work = base.join("work");
    fs::create_dir(&work).unwrap();
    git(&work, &["init", "-q"]);
    for (key, value) in [
        ("user.name", "t"),
        ("user.email", "t@t"),
        ("commit.gpgsign", "false"),
        ("fetch.prune", "false"),
    ] {
        git(&work, &["config", key, value]);
    }
    fs::write(work.join("a.txt"), "one\n").unwrap();
    git(&work, &["add", "."]);
    git(&work, &["commit", "-q", "-m", "init"]);
    git(&work, &["remote", "add", "origin", "../origin.git"]);
    git(&work, &["push", "-q", "-u", "origin", "main"]);
    git(&base, &["clone", "-q", "origin.git", "other"]);
    Fixture {
        other: base.join("other"),
        work,
        dir,
    }
}

impl Fixture {
    /// The repository's shared git directory, its loop's key.
    fn repository(&self) -> PathBuf {
        dunce::canonicalize(self.work.join(".git")).unwrap()
    }

    /// Commits `text` as `a.txt` from the other clone and pushes it.
    fn move_remote(&self, text: &str) {
        fs::write(self.other.join("a.txt"), text).unwrap();
        git(&self.other, &["commit", "-q", "-am", "upstream"]);
        git(&self.other, &["push", "-q", "origin", "main"]);
    }

    /// What `refs/remotes/origin/main` is in the work tree: what it fetched.
    fn fetched(&self) -> String {
        git(&self.work, &["rev-parse", "refs/remotes/origin/main"])
    }

    /// Origin's main.
    fn remote_head(&self) -> String {
        git(&self.other, &["rev-parse", "HEAD"])
    }
}

/// kiln's settings service over a user settings file holding `text`, and
/// the sender that reloads it.
fn settings(dir: &Path, text: &str, cx: &mut TestAppContext) -> (PathBuf, BatchSender) {
    let path = dir.join(fe_config::paths::SETTINGS_FILE);
    fs::write(&path, text).unwrap();
    let store = SettingsStore::load(Some(path.clone()), None);
    let (sender, batches) = batch_channel();
    let config = Config::new("dev.fastedit.test", "fastedit")
        .settings_store(store.into_inner())
        .watch_with(batches);
    cx.update(|cx| assert_eq!(kiln::init(cx, config), []));
    cx.run_until_parked();
    (path, sender)
}

fn init(cx: &mut TestAppContext) {
    cx.update(|cx| {
        fe_gpui::init(cx);
        crate::init(cx);
    });
}

/// A window of a workbench rooted at `root`, active and focused.
fn window(cx: &mut TestAppContext, root: &Path) -> (Entity<Workbench>, VisualTestContext) {
    open(cx, Some(root))
}

/// A window of a workbench rooted at `root`, if any, active and focused.
fn open(cx: &mut TestAppContext, root: Option<&Path>) -> (Entity<Workbench>, VisualTestContext) {
    cx.update(crate::tests::no_servers);
    let launch = Launch {
        root: root.map(Path::to_owned),
        file: None,
    };
    let window = cx.add_window(move |window, cx| {
        let theme = EditorTheme::default_dark(cx);
        Workbench::new(launch, theme, EditorSettings::default(), window, cx)
    });
    let workbench = window.root(cx).unwrap();
    let mut vcx = VisualTestContext::from_window(window.into(), cx);
    let cx = &mut vcx;
    cx.update(|window, _| window.activate_window());
    cx.update(|window, cx| window.focus(&workbench.focus_handle(cx), cx));
    draw(cx);
    crate::tests::trust(&workbench, cx);
    (workbench, vcx)
}

/// Lets background work land, then draws a frame.
fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.run_until_parked();
}

/// Moves the clock on by `by`, letting what comes due run.
fn pass(by: Duration, cx: &mut VisualTestContext) {
    cx.executor().advance_clock(by);
    draw(cx);
}

/// How many commits behind its upstream the title bar says HEAD's branch is.
fn behind(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> u32 {
    workbench.read_with(cx, |workbench, _| match &workbench.title_upstream {
        Tracking::Upstream(upstream) => upstream.behind,
        other => panic!("no upstream in the title bar: {other:?}"),
    })
}

fn changes(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Entity<GitPanel> {
    workbench.read_with(cx, |workbench, cx| {
        workbench.dock().read(cx).changes().clone()
    })
}

/// The Changes panel's sync counts, and whether all its buttons are on.
fn panel_sync(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> (Option<String>, bool) {
    let panel = changes(workbench, cx);
    let header = panel.read_with(cx, |panel, cx| panel.sync_header(cx));
    let header = header.expect("the sync header shows");
    let on = header.buttons.iter().all(|(_, _, on)| *on);
    (header.counts, on)
}

/// The shown toasts' levels and messages, emptied.
fn toasts(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> Vec<(Level, String)> {
    let layer = workbench.read_with(cx, |workbench, _| workbench.toasts().clone());
    let shown = layer.read_with(cx, |layer, _| {
        (layer.queue().shown().iter())
            .map(|entry| (entry.toast.level, entry.toast.message.clone()))
            .collect()
    });
    cx.update(|_, cx| layer.update(cx, |layer, cx| layer.dismiss_all(cx)));
    shown
}

/// How many failures `fixture`'s loop has logged.
fn logs(fixture: &Fixture, cx: &mut VisualTestContext) -> usize {
    let repository = fixture.repository();
    cx.update(|_, cx| test_logs(&repository, cx))
}

/// (fetches started, failures in a row, stopped) of `fixture`'s loop.
fn state(fixture: &Fixture, cx: &mut VisualTestContext) -> (usize, u32, bool) {
    let repository = fixture.repository();
    cx.update(|_, cx| test_state(&repository, cx))
        .expect("a loop")
}

fn run(workbench: &Entity<Workbench>, command: GitCommand, cx: &mut VisualTestContext) {
    cx.update(|window, cx| {
        workbench.update(cx, |workbench, cx| {
            workbench.run_git_command(command, window, cx)
        })
    });
    draw(cx);
}

/// Gives `workbench`'s window settings with `git.auto_fetch` `on`, every
/// `minutes`, as its root's would be.
fn give(workbench: &Entity<Workbench>, on: bool, minutes: u32, cx: &mut VisualTestContext) {
    let mut settings = Settings::default();
    settings.git.auto_fetch = on;
    settings.git.auto_fetch_minutes = minutes;
    let event = SettingsEvent {
        settings: Arc::new(settings),
        previous: Arc::new(Settings::default()),
        diagnostics: Vec::new(),
    };
    workbench.update(cx, |workbench, cx| workbench.reload_settings(&event, cx));
    draw(cx);
}

/// Makes `fixture`'s origin an ssh remote, through a script standing in for
/// ssh, which writes to the log returned what it could prompt with, then
/// refuses the key, the first time only if `once`, or serves origin.
#[cfg(unix)]
fn ssh_remote(fixture: &Fixture, once: bool) -> PathBuf {
    let base = dunce::canonicalize(fixture.dir.path()).unwrap();
    let (ssh, log, refuse) = (
        base.join("ssh.sh"),
        base.join("ssh.log"),
        base.join("refuse"),
    );
    fs::write(&refuse, "").unwrap();
    let forget = if once { "rm \"$refuse\"" } else { ":" };
    let script = format!(
        "#!/bin/sh\n\
         refuse='{refuse}'\n\
         tty=no\n\
         if (: </dev/tty) 2>/dev/null; then tty=yes; fi\n\
         echo \"askpass=${{SSH_ASKPASS_REQUIRE-}} tty=$tty\" >> '{log}'\n\
         if [ -e \"$refuse\" ]; then\n\
         \x20 {forget}\n\
         \x20 echo 'git@example.invalid: Permission denied (publickey).' >&2\n\
         \x20 exit 255\n\
         fi\n\
         exec sh -c \"$2\"\n",
        refuse = refuse.display(),
        log = log.display(),
    );
    fs::write(&ssh, script).unwrap();
    let mut perms = fs::metadata(&ssh).unwrap().permissions();
    std::os::unix::fs::PermissionsExt::set_mode(&mut perms, 0o755);
    fs::set_permissions(&ssh, perms).unwrap();
    let work = &fixture.work;
    git(work, &["config", "core.sshCommand", ssh.to_str().unwrap()]);
    git(work, &["config", "ssh.variant", "simple"]);
    let url = format!(
        "ssh://git@example.invalid{}",
        base.join("origin.git").display()
    );
    git(work, &["remote", "set-url", "origin", &url]);
    log
}

/// What the ssh script has written, a line each time it ran.
#[cfg(unix)]
fn ssh_runs(log: &Path) -> Vec<String> {
    let text = fs::read_to_string(log).unwrap_or_default();
    text.lines().map(str::to_owned).collect()
}

#[gpui::test]
fn a_commit_pushed_elsewhere_shows_as_behind_after_one_interval(cx: &mut TestAppContext) {
    let fixture = fixture();
    init(cx);
    let (workbench, mut vcx) = window(cx, &fixture.work);
    let vcx = &mut vcx;
    // A second window, into a linked worktree: the same repository.
    let linked = fixture.dir.path().join("linked");
    let linked = linked.to_str().unwrap();
    git(
        &fixture.work,
        &["worktree", "add", "-q", "-b", "side", linked],
    );
    let (second, mut second_cx) = window(cx, Path::new(linked));
    draw(&mut second_cx);
    assert_eq!(behind(&workbench, vcx), 0);

    fixture.move_remote("two\n");
    pass(3 * MINUTE - Duration::from_secs(1), vcx);
    assert_eq!(
        state(&fixture, vcx),
        (0, 0, false),
        "not before the interval"
    );
    assert_eq!(behind(&workbench, vcx), 0);

    pass(Duration::from_secs(1), vcx);
    draw(&mut second_cx);
    assert_eq!(state(&fixture, vcx).0, 1, "one loop for both windows");
    assert_eq!(fixture.fetched(), fixture.remote_head());
    assert_eq!(behind(&workbench, vcx), 1, "read again after the fetch");
    assert_eq!(panel_sync(&workbench, vcx), (Some("↓1".to_owned()), true));
    assert_eq!(toasts(&workbench, vcx), [], "silent");
    assert_eq!(toasts(&second, &mut second_cx), [], "silent");

    // Every interval after.
    fixture.move_remote("three\n");
    pass(3 * MINUTE, vcx);
    assert_eq!(state(&fixture, vcx), (2, 0, false));
    assert_eq!(behind(&workbench, vcx), 2);
}

#[gpui::test]
fn the_settings_turn_it_off_and_change_the_interval(cx: &mut TestAppContext) {
    let fixture = fixture();
    let config = tempfile::tempdir().unwrap();
    let (path, sender) = settings(config.path(), "[git]\nauto_fetch = false\n", cx);
    init(cx);
    let (workbench, mut vcx) = window(cx, &fixture.work);
    let vcx = &mut vcx;

    fixture.move_remote("two\n");
    pass(30 * MINUTE, vcx);
    assert_eq!(state(&fixture, vcx).0, 0, "off: nothing fetches");
    assert_eq!(behind(&workbench, vcx), 0);

    // On, every minute, without a restart: it's long overdue, so at once.
    fs::write(&path, "[git]\nauto_fetch = true\nauto_fetch_minutes = 1\n").unwrap();
    sender.send(vec![path.clone()]);
    draw(vcx);
    assert_eq!(state(&fixture, vcx).0, 1);
    assert_eq!(behind(&workbench, vcx), 1);
    pass(MINUTE, vcx);
    assert_eq!(state(&fixture, vcx).0, 2, "a minute apart");

    // Off again: the timer's gone.
    fs::write(&path, "[git]\nauto_fetch = false\n").unwrap();
    sender.send(vec![path]);
    draw(vcx);
    pass(10 * MINUTE, vcx);
    assert_eq!(state(&fixture, vcx).0, 2);
}

#[gpui::test]
fn failures_back_off_and_a_success_resets(cx: &mut TestAppContext) {
    assert_eq!(wait(3, 0), 3 * MINUTE);
    assert_eq!(wait(3, 1), 6 * MINUTE);
    assert_eq!(wait(3, 4), MAX_WAIT);
    assert_eq!(wait(3, 40), MAX_WAIT);
    assert_eq!(wait(60, 3), 60 * MINUTE, "never under the interval");

    let fixture = fixture();
    init(cx);
    let (workbench, mut vcx) = window(cx, &fixture.work);
    let vcx = &mut vcx;
    // Offline, as far as git can tell.
    git(
        &fixture.work,
        &["remote", "set-url", "origin", "../missing.git"],
    );

    pass(3 * MINUTE, vcx);
    assert_eq!(state(&fixture, vcx), (1, 1, false));
    // 6, 12, 24, then 30 (not 48) minutes apart, whatever the error says.
    for (step, minutes) in [6, 12, 24, 30, 30].into_iter().enumerate() {
        let url = ["../absent.git", "../missing.git"][step % 2];
        git(&fixture.work, &["remote", "set-url", "origin", url]);
        let fetches = state(&fixture, vcx).0;
        pass((minutes - 1) * MINUTE, vcx);
        assert_eq!(state(&fixture, vcx).0, fetches, "not yet, step {step}");
        pass(MINUTE, vcx);
        assert_eq!(state(&fixture, vcx).0, fetches + 1, "step {step}");
    }
    assert_eq!(state(&fixture, vcx), (6, 6, false));
    // Once per step: 6, 12, 24 and 30 minutes, not again at 30 though the
    // error changed.
    assert_eq!(logs(&fixture, vcx), 4);
    assert_eq!(toasts(&workbench, vcx), [], "silent");

    // Back online: the next works, and resets the wait.
    git(
        &fixture.work,
        &["remote", "set-url", "origin", "../origin.git"],
    );
    fixture.move_remote("two\n");
    pass(30 * MINUTE, vcx);
    assert_eq!(state(&fixture, vcx), (7, 0, false));
    assert_eq!(behind(&workbench, vcx), 1);
    pass(3 * MINUTE, vcx);
    assert_eq!(state(&fixture, vcx), (8, 0, false));
}

#[gpui::test]
fn a_tick_skips_while_a_manual_fetch_runs(cx: &mut TestAppContext) {
    let fixture = fixture();
    init(cx);
    let (workbench, mut vcx) = window(cx, &fixture.work);
    let vcx = &mut vcx;
    fixture.move_remote("two\n");

    vcx.update(|_, cx| Workbench::hold_git_work(cx));
    run(&workbench, GitCommand::Fetch, vcx);
    let toasts_going = toasts(&workbench, vcx);
    assert_eq!(toasts_going.len(), 1, "{toasts_going:?}");
    pass(3 * MINUTE, vcx);
    assert_eq!(state(&fixture, vcx).0, 0, "skipped for the manual one");

    vcx.update(|_, cx| Workbench::release_git_work(0, cx));
    draw(vcx);
    assert_eq!(behind(&workbench, vcx), 1);
    // The next is an interval after the manual one.
    pass(3 * MINUTE - Duration::from_secs(1), vcx);
    assert_eq!(state(&fixture, vcx).0, 0);
    pass(Duration::from_secs(1), vcx);
    assert_eq!(state(&fixture, vcx).0, 1);
}

#[gpui::test]
fn a_manual_command_waits_for_a_background_fetch(cx: &mut TestAppContext) {
    let fixture = fixture();
    init(cx);
    let (workbench, mut vcx) = window(cx, &fixture.work);
    let vcx = &mut vcx;
    fixture.move_remote("two\n");

    vcx.update(|_, cx| Workbench::hold_git_work(cx));
    pass(3 * MINUTE, vcx);
    assert_eq!(state(&fixture, vcx).0, 1);
    assert_eq!(vcx.update(|_, cx| Workbench::git_work_held(cx)), 1);
    // The panel's buttons stay on while it runs.
    assert_eq!(panel_sync(&workbench, vcx), (None, true));

    // Not refused: it waits.
    run(&workbench, GitCommand::Fetch, vcx);
    let shown = toasts(&workbench, vcx);
    assert_eq!(shown, [(Level::Info, "Fetching…".to_owned())]);
    assert_eq!(vcx.update(|_, cx| Workbench::git_work_held(cx)), 2);

    // Once the background one's done, it runs.
    vcx.update(|_, cx| Workbench::release_git_work(0, cx));
    draw(vcx);
    assert_eq!(behind(&workbench, vcx), 1);
    vcx.update(|_, cx| Workbench::release_git_work(0, cx));
    draw(vcx);
    let shown = toasts(&workbench, vcx);
    assert!(
        shown.iter().all(|(level, _)| *level == Level::Info),
        "{shown:?}"
    );
    assert!(
        (shown.iter()).any(|(_, message)| message.starts_with("Fetched")),
        "{shown:?}"
    );
    assert_eq!(state(&fixture, vcx).0, 1);
}

#[cfg(unix)]
#[gpui::test]
fn an_auth_failure_stops_the_loop_until_a_manual_fetch(cx: &mut TestAppContext) {
    let fixture = fixture();
    init(cx);
    let (workbench, mut vcx) = window(cx, &fixture.work);
    let vcx = &mut vcx;
    // An ssh remote, through an ssh command of the user's own, whose server
    // refuses the key, as git reports it.
    let log = ssh_remote(&fixture, false);
    let work = &fixture.work;

    pass(3 * MINUTE, vcx);
    assert_eq!(state(&fixture, vcx), (1, 0, true));
    // Their command may not take `-o BatchMode=yes`, yet it can't prompt: no
    // askpass, and no terminal to ask on.
    assert_eq!(ssh_runs(&log), ["askpass=never tty=no"]);
    pass(MAX_WAIT * 4, vcx);
    assert_eq!(state(&fixture, vcx), (1, 0, true), "stopped");
    assert_eq!(logs(&fixture, vcx), 1);
    assert_eq!(toasts(&workbench, vcx), [], "silent");

    // A manual fetch that fails too leaves it stopped.
    run(&workbench, GitCommand::Fetch, vcx);
    let shown = toasts(&workbench, vcx);
    assert!(matches!(shown.as_slice(), [(Level::Error, _)]), "{shown:?}");
    pass(MAX_WAIT, vcx);
    assert_eq!(state(&fixture, vcx), (1, 0, true));

    // One that succeeds starts it again.
    git(work, &["remote", "set-url", "origin", "../origin.git"]);
    run(&workbench, GitCommand::Fetch, vcx);
    toasts(&workbench, vcx);
    assert_eq!(state(&fixture, vcx), (1, 0, false));
    pass(3 * MINUTE, vcx);
    assert_eq!(state(&fixture, vcx), (2, 0, false));
}

#[gpui::test]
fn it_fetches_once_on_reactivation_after_a_longer_absence(cx: &mut TestAppContext) {
    let fixture = fixture();
    init(cx);
    let (workbench, mut vcx) = window(cx, &fixture.work);
    let vcx = &mut vcx;
    fixture.move_remote("two\n");

    // Away for less than the interval: the timer goes on.
    vcx.deactivate_window();
    pass(MINUTE, vcx);
    vcx.update(|window, _| window.activate_window());
    draw(vcx);
    assert_eq!(state(&fixture, vcx).0, 0);
    pass(2 * MINUTE, vcx);
    assert_eq!(state(&fixture, vcx).0, 1);

    // Away for many intervals: nothing while away, then one fetch.
    fixture.move_remote("three\n");
    vcx.deactivate_window();
    pass(20 * MINUTE, vcx);
    assert_eq!(state(&fixture, vcx).0, 1, "not while the app's inactive");
    assert_eq!(behind(&workbench, vcx), 1);
    vcx.update(|window, _| window.activate_window());
    draw(vcx);
    assert_eq!(state(&fixture, vcx).0, 2, "once, on reactivation");
    assert_eq!(behind(&workbench, vcx), 2);
    pass(3 * MINUTE - Duration::from_secs(1), vcx);
    assert_eq!(state(&fixture, vcx).0, 2, "an interval after that one");
}

#[gpui::test]
fn each_window_follows_its_own_settings(cx: &mut TestAppContext) {
    let (off, on) = (fixture(), fixture());
    init(cx);
    let (quiet, mut quiet_cx) = window(cx, &off.work);
    let (_, mut vcx) = window(cx, &on.work);
    let vcx = &mut vcx;
    // Its root's settings turn it off there, and only there.
    give(&quiet, false, 3, &mut quiet_cx);
    off.move_remote("two\n");
    on.move_remote("two\n");

    pass(3 * MINUTE, vcx);
    assert_eq!(state(&off, vcx).0, 0, "off in its window");
    assert_eq!(state(&on, vcx).0, 1, "the other's on");
    assert_eq!(behind(&quiet, &mut quiet_cx), 0);

    // On there, every minute, without a restart: overdue, so at once.
    give(&quiet, true, 1, &mut quiet_cx);
    draw(vcx);
    assert_eq!(state(&off, vcx).0, 1);
    assert_eq!(behind(&quiet, &mut quiet_cx), 1);
    pass(MINUTE, vcx);
    assert_eq!(state(&off, vcx).0, 2, "a minute apart");
    assert_eq!(state(&on, vcx).0, 1);

    // Off again, but on in another window into the same repository: one
    // window saying so is enough, at its interval.
    give(&quiet, false, 3, &mut quiet_cx);
    let (_, mut again_cx) = window(cx, &off.work);
    draw(&mut again_cx);
    pass(3 * MINUTE, vcx);
    assert_eq!(state(&off, vcx).0, 3);
}

#[cfg(unix)]
#[gpui::test]
fn a_manual_success_queued_behind_an_auth_failure_starts_it_again(cx: &mut TestAppContext) {
    let fixture = fixture();
    init(cx);
    let (workbench, mut vcx) = window(cx, &fixture.work);
    let vcx = &mut vcx;
    // The background fetch is refused; the manual one after it isn't.
    ssh_remote(&fixture, true);
    fixture.move_remote("two\n");

    vcx.update(|_, cx| Workbench::hold_git_work(cx));
    pass(3 * MINUTE, vcx);
    assert_eq!(state(&fixture, vcx), (1, 0, false));
    run(&workbench, GitCommand::Fetch, vcx);
    toasts(&workbench, vcx);
    // The manual one waits only for the background one now.
    vcx.update(|_, cx| Workbench::release_git_work(1, cx));
    draw(vcx);
    assert_eq!(vcx.update(|_, cx| Workbench::git_work_held(cx)), 1);

    // The refusal lands before the manual one runs, so its success has the
    // last word.
    vcx.update(|_, cx| Workbench::release_git_work(0, cx));
    draw(vcx);
    let shown = toasts(&workbench, vcx);
    assert!(
        (shown.iter()).any(|(_, message)| message.starts_with("Fetched")),
        "{shown:?}"
    );
    assert_eq!(state(&fixture, vcx), (1, 0, false), "started again");
    assert_eq!(logs(&fixture, vcx), 1);
    assert_eq!(behind(&workbench, vcx), 1);
    pass(3 * MINUTE, vcx);
    assert_eq!(state(&fixture, vcx).0, 2);
}

#[gpui::test]
fn a_window_closed_mid_fetch_leaves_it_running_for_the_next(cx: &mut TestAppContext) {
    let fixture = fixture();
    init(cx);
    let (_, mut vcx) = window(cx, &fixture.work);
    fixture.move_remote("two\n");
    vcx.update(|_, cx| Workbench::hold_git_work(cx));
    pass(3 * MINUTE, &mut vcx);
    assert_eq!(state(&fixture, &mut vcx).0, 1);

    // The repository's last window closes while its fetch runs.
    vcx.update(|window, _| window.remove_window());
    cx.run_until_parked();
    let repository = fixture.repository();
    assert_eq!(cx.update(|cx| test_watches(&repository, cx)), 0);
    assert_eq!(cx.update(|cx| test_state(&repository, cx)).unwrap().0, 1);
    let (workbench, mut vcx) = window(cx, &fixture.work);
    let vcx = &mut vcx;
    assert_eq!(state(&fixture, vcx).0, 1, "the same loop, still fetching");

    // A manual fetch in the window opened since waits for it still.
    run(&workbench, GitCommand::Fetch, vcx);
    assert_eq!(vcx.update(|_, cx| Workbench::git_work_held(cx)), 2);
    vcx.update(|_, cx| Workbench::release_git_work(1, cx));
    draw(vcx);
    assert_eq!(vcx.update(|_, cx| Workbench::git_work_held(cx)), 1);
    vcx.update(|_, cx| Workbench::release_git_work(0, cx));
    draw(vcx);
    assert_eq!(behind(&workbench, vcx), 1, "it landed in the new window");
    let shown = toasts(&workbench, vcx);
    assert!(
        (shown.iter()).any(|(_, message)| message.starts_with("Fetched")),
        "{shown:?}"
    );
    assert_eq!(state(&fixture, vcx).0, 1);

    // With its last window gone and nothing running, the loop goes.
    drop(workbench);
    vcx.update(|window, _| window.remove_window());
    cx.run_until_parked();
    assert_eq!(cx.update(|cx| test_state(&repository, cx)), None);
}

#[gpui::test]
fn worktrees_tracking_different_remotes_fetch_each(cx: &mut TestAppContext) {
    let fixture = fixture();
    let base = dunce::canonicalize(fixture.dir.path()).unwrap();
    // A linked worktree whose branch tracks another remote.
    git(&base, &["init", "-q", "--bare", "upstream.git"]);
    git(
        &fixture.work,
        &["remote", "add", "upstream", "../upstream.git"],
    );
    let linked = base.join("linked");
    let linked_arg = linked.to_str().unwrap();
    git(
        &fixture.work,
        &["worktree", "add", "-q", "-b", "side", linked_arg],
    );
    git(&linked, &["push", "-q", "-u", "upstream", "side"]);
    git(
        &base,
        &["clone", "-q", "-b", "side", "upstream.git", "other-up"],
    );
    init(cx);
    let (workbench, mut vcx) = window(cx, &fixture.work);
    let vcx = &mut vcx;
    let (side, mut side_cx) = window(cx, &linked);
    draw(&mut side_cx);

    fixture.move_remote("two\n");
    let other_up = base.join("other-up");
    fs::write(other_up.join("a.txt"), "side\n").unwrap();
    git(&other_up, &["commit", "-q", "-am", "upstream side"]);
    git(&other_up, &["push", "-q", "origin", "side"]);

    pass(3 * MINUTE, vcx);
    draw(&mut side_cx);
    assert_eq!(state(&fixture, vcx).0, 1, "one tick for both");
    assert_eq!(behind(&workbench, vcx), 1, "origin fetched");
    assert_eq!(behind(&side, &mut side_cx), 1, "upstream fetched");

    // Upstream gone: origin's fetch still shows, and the loop backs off.
    git(
        &fixture.work,
        &["remote", "set-url", "upstream", "../gone.git"],
    );
    fixture.move_remote("three\n");
    pass(3 * MINUTE, vcx);
    draw(&mut side_cx);
    assert_eq!(state(&fixture, vcx), (2, 1, false));
    assert_eq!(
        behind(&workbench, vcx),
        2,
        "origin fetched, upstream failing"
    );
}

#[gpui::test]
fn a_fetch_due_while_asleep_runs_soon_after_waking(cx: &mut TestAppContext) {
    let fixture = fixture();
    init(cx);
    let (workbench, mut vcx) = window(cx, &fixture.work);
    let vcx = &mut vcx;
    fixture.move_remote("two\n");
    pass(MINUTE, vcx);

    // Asleep for ten minutes, which the app's clock doesn't count.
    vcx.update(|_, cx| test_sleep(10 * MINUTE, cx));
    pass(CHECK_EVERY, vcx);
    assert_eq!(state(&fixture, vcx).0, 1, "due by the wall clock");
    assert_eq!(behind(&workbench, vcx), 1);
    // Once, then an interval after it.
    pass(3 * MINUTE - Duration::from_secs(1), vcx);
    assert_eq!(state(&fixture, vcx).0, 1);
    pass(Duration::from_secs(1), vcx);
    assert_eq!(state(&fixture, vcx).0, 2);
}

#[gpui::test]
fn any_window_becoming_active_wakes_it(cx: &mut TestAppContext) {
    let fixture = fixture();
    init(cx);
    let (workbench, mut vcx) = window(cx, &fixture.work);
    let (_, mut rootless) = open(cx, None);
    draw(&mut vcx);
    fixture.move_remote("two\n");

    // The app inactive past the interval: the fetch waits.
    rootless.deactivate_window();
    pass(20 * MINUTE, &mut vcx);
    assert_eq!(state(&fixture, &mut vcx).0, 0);

    // Back through a window with no repository.
    rootless.update(|window, _| window.activate_window());
    draw(&mut rootless);
    draw(&mut vcx);
    assert_eq!(state(&fixture, &mut vcx).0, 1);
    assert_eq!(behind(&workbench, &mut vcx), 1);
}

/// A background fetch started before the root was untrusted, still waiting
/// to run git, fetches nothing: the folder's git being its own program
/// (T787).
#[gpui::test]
fn a_fetch_waiting_as_the_root_is_untrusted_fetches_nothing(cx: &mut TestAppContext) {
    let fixture = fixture();
    init(cx);
    let (workbench, mut vcx) = window(cx, &fixture.work);
    let vcx = &mut vcx;
    let before = fixture.fetched();
    fixture.move_remote("two\n");

    vcx.update(|_, cx| Workbench::hold_git_work(cx));
    pass(3 * MINUTE, vcx);
    assert_eq!(state(&fixture, vcx).0, 1, "a fetch started");
    assert_eq!(vcx.update(|_, cx| Workbench::git_work_held(cx)), 1);
    workbench.update(vcx, |workbench, cx| workbench.set_root_trust(false, cx));
    draw(vcx);
    vcx.update(|_, cx| Workbench::release_git_work(0, cx));
    draw(vcx);
    assert_eq!(fixture.fetched(), before, "nothing was fetched");
}
