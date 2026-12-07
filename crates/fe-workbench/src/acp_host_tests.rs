//! The Claude Agent session host ([`super`]): permission requests through
//! the policy and the hard rules, and, against fe-acp's fake agent run as
//! the adapter, the lane per chat and its permission requests end to end.
//!
//! **The fake as a process.** `CARGO_BIN_EXE_fe-acp-fake-agent` is set only
//! for fe-acp's own tests, so this file includes the fake ([`fake_agent`])
//! and the adapter is this test binary itself, running the ignored test
//! [`fake_agent_process`] through a small `sh` wrapper. fe-acp's launcher
//! spawns it, so it gets the environment a real adapter gets
//! (`CLAUDE_CODE_DISABLE_BACKGROUND_TASKS=1`). The wrapper hands the client's
//! pipe over as fd 3 and points the test runner's own stdout at stderr, so
//! nothing but the protocol reaches the client.

use std::path::Path;

use fe_acp::schema::{
    PermissionOption, PermissionOptionKind, ToolCallLocation, ToolCallUpdate, ToolCallUpdateFields,
    ToolKind,
};
use fe_chat::{
    ChatId,
    permissions::{Class, Level, Policy, Request, Target},
};
use fe_chat_view::{PermissionAnswer, PermissionChoices};
use serde_json::{Value, json};

use super::{Answered, Choice, SANDBOX_NETWORK_ACCESS, Triage, answered, remembers, triage};
use crate::{agent_audit::Verdict, agent_command::Decider};

/// The options Claude Code offers for a tool call.
fn options() -> Vec<PermissionOption> {
    vec![
        PermissionOption::new("allow-once", "Allow", PermissionOptionKind::AllowOnce),
        PermissionOption::new(
            "allow-with-updates",
            "Always allow",
            PermissionOptionKind::AllowAlways,
        ),
        PermissionOption::new("reject-once", "Reject", PermissionOptionKind::RejectOnce),
    ]
}

/// A tool call `title`, of `kind`, with `input`.
fn call(title: &str, kind: ToolKind, input: Value) -> ToolCallUpdate {
    ToolCallUpdate::new(
        "call-1",
        ToolCallUpdateFields::new()
            .title(title)
            .kind(kind)
            .raw_input(input),
    )
}

/// Claude Code's live sandbox network request for `host`: kind `Other`.
fn network(host: &str) -> ToolCallUpdate {
    call(
        SANDBOX_NETWORK_ACCESS,
        ToolKind::Other,
        json!({ "host": host }),
    )
}

fn worktree() -> &'static Path {
    Path::new("/lanes/key/1")
}

/// The user's `answer` to the ask about `asked`, sent: remembered for the
/// chat where it is, as the host does.
fn sent(policy: &mut Policy, asked: &Request, answer: PermissionAnswer) -> Answered {
    let answered = answered(asked, &answer, &options());
    if remembers(asked, &answer) {
        policy.remember(asked);
    }
    answered
}

fn asks(triaged: &Triage) -> bool {
    matches!(triaged, Triage::Ask { .. })
}

/// Refused at once by a hard rule, as a `reject_once`.
fn refused(triaged: &Triage) -> bool {
    matches!(
        triaged,
        Triage::Answer(Answered {
            choice: Choice::RejectOnce,
            verdict: Verdict::Deny,
            by: Decider::Hard,
            ..
        })
    )
}

/// Carried F7: with `other = "allow"` and a remembered `other` answer, a
/// `SandboxNetworkAccess` request still prompts, with no "Allow for this
/// chat"; one for a loopback host is refused without a prompt; and
/// neither leaves a remembered answer.
#[test]
fn sandbox_network_access_always_prompts_and_is_never_remembered() {
    let chat = ChatId::new();
    let mut policy = Policy::new();
    policy.set_level(Class::Other, Level::Allow);
    let mcp = Request::plain(chat, Class::Other, "mcp__docs__search");
    assert!(policy.remember(&mcp), "an `other` answer remembered");

    let triaged = triage(
        &network("example.com"),
        &options(),
        chat,
        worktree(),
        &policy,
    );
    let Triage::Ask { asked, prompt } = triaged else {
        panic!("asked: {triaged:?}");
    };
    assert_eq!(
        asked.target,
        Target::SandboxNetworkAccess {
            host: "example.com".into()
        }
    );
    assert_eq!(prompt.choices, PermissionChoices::Once);
    assert!(!prompt.offers(&PermissionAnswer::AllowForChat));
    assert_eq!(prompt.target, "example.com");

    // Named by its `name` or `_meta` alone, it is still that request.
    let mut named = call(
        "Network access",
        ToolKind::Other,
        json!({ "host": "a.dev" }),
    );
    named.fields.name = Some(SANDBOX_NETWORK_ACCESS.into());
    assert!(asks(&triage(&named, &options(), chat, worktree(), &policy)));
    let mut meta = call(
        "Network access",
        ToolKind::Other,
        json!({ "host": "a.dev" }),
    );
    meta.meta = json!({ "claudeCode": { "toolName": SANDBOX_NETWORK_ACCESS } })
        .as_object()
        .cloned();
    assert!(asks(&triage(&meta, &options(), chat, worktree(), &policy)));

    // Allowed once: nothing is remembered, even asked for.
    let allowed = sent(&mut policy, &asked, PermissionAnswer::AllowForChat);
    assert_eq!(allowed.choice, Choice::AllowOnce);
    assert_eq!(allowed.by, Decider::User);
    assert!(asks(&triage(
        &network("example.com"),
        &options(),
        chat,
        worktree(),
        &policy
    )));

    // A loopback host is refused, without a prompt.
    for host in [
        "localhost",
        "LOCALHOST.",
        "localhost:8080",
        "api.localhost",
        "127.0.0.1",
        "127.1.2.3:3000",
        "[::1]:443",
        "::1",
        "0.0.0.0",
        "http://user@127.0.0.1:9/x",
        "*",
        "",
    ] {
        let triaged = triage(&network(host), &options(), chat, worktree(), &policy);
        assert!(refused(&triaged), "{host:?}: {triaged:?}");
    }

    // Neither leaves a remembered answer: in a chat with nothing
    // remembered, under `other = "ask"`, after one network request was
    // answered "for this chat" and a loopback one refused, an `other`
    // request still asks, and so does the network request again.
    policy.set_level(Class::Other, Level::Ask);
    let second = ChatId::new();
    let Triage::Ask { asked, .. } = triage(
        &network("example.com"),
        &options(),
        second,
        worktree(),
        &policy,
    ) else {
        panic!("asked");
    };
    sent(&mut policy, &asked, PermissionAnswer::AllowForChat);
    assert!(refused(&triage(
        &network("localhost"),
        &options(),
        second,
        worktree(),
        &policy
    )));
    let other = call("mcp__docs__search", ToolKind::Other, json!({}));
    assert!(asks(&triage(
        &other,
        &options(),
        second,
        worktree(),
        &policy
    )));
    assert!(asks(&triage(
        &network("example.com"),
        &options(),
        second,
        worktree(),
        &policy
    )));
}

/// File writes outside the worktree or on a deny-list path, and reads of
/// a deny-list path, are refused; the rest go by the policy.
#[test]
fn hard_rules_refuse_edits_outside_the_worktree_and_deny_listed_paths() {
    let chat = ChatId::new();
    let policy = Policy::new();
    let edit = |path: &str| {
        call(
            "Edit",
            ToolKind::Edit,
            json!({ "file_path": path, "old_string": "a", "new_string": "b" }),
        )
    };
    let decide = |call: &ToolCallUpdate| triage(call, &options(), chat, worktree(), &policy);

    let inside = decide(&edit("/lanes/key/1/src/a.txt"));
    assert!(matches!(
        inside,
        Triage::Answer(Answered {
            choice: Choice::AllowOnce,
            by: Decider::Policy,
            class: Class::ProposeEdit,
            ..
        })
    ));
    for path in [
        "/etc/passwd",
        "/lanes/key/1/../2/a.txt",
        "../outside.txt",
        "/lanes/key/1/.env",
        "/lanes/key/1/keys/id_ed25519",
        "/lanes/key/1/.git/config",
    ] {
        assert!(refused(&decide(&edit(path))), "{path}");
    }
    // A location outside, whatever the input says.
    let mut located = edit("/lanes/key/1/a.txt");
    located.fields.locations = Some(vec![ToolCallLocation::new("/tmp/elsewhere.txt")]);
    assert!(refused(&decide(&located)));

    let read = |path: &str| call("Read", ToolKind::Read, json!({ "file_path": path }));
    assert!(refused(&decide(&read("/home/me/.ssh/id_rsa"))));
    assert!(refused(&decide(&read("/lanes/key/1/server.pem"))));
    // A read elsewhere goes by the policy.
    assert!(matches!(
        decide(&read("/usr/share/dict/words")),
        Triage::Answer(Answered {
            choice: Choice::AllowOnce,
            class: Class::Read,
            ..
        })
    ));
}

/// Bash asks with the worktree as its working directory; "Allow for this
/// chat" then allows the same program and first argument by itself.
#[test]
fn commands_ask_and_are_remembered_for_the_chat() {
    let chat = ChatId::new();
    let mut policy = Policy::new();
    let bash = |command: &str| call("Bash", ToolKind::Execute, json!({ "command": command }));

    let triaged = triage(&bash("cargo test"), &options(), chat, worktree(), &policy);
    let Triage::Ask { asked, prompt } = triaged else {
        panic!("asked: {triaged:?}");
    };
    assert_eq!(prompt.class, Class::RunCommand);
    assert_eq!(prompt.cwd.as_deref(), Some("/lanes/key/1"));
    assert_eq!(prompt.choices, PermissionChoices::Standard);
    let allowed = sent(&mut policy, &asked, PermissionAnswer::AllowForChat);
    assert_eq!(allowed.choice, Choice::AllowOnce);
    assert!(matches!(
        triage(
            &bash("cargo test -p x"),
            &options(),
            chat,
            worktree(),
            &policy
        ),
        Triage::Answer(Answered {
            choice: Choice::AllowOnce,
            by: Decider::Session,
            ..
        })
    ));
    // Shell syntax always asks; another chat has nothing remembered.
    assert!(asks(&triage(
        &bash("cargo test && rm -rf x"),
        &options(),
        chat,
        worktree(),
        &policy
    )));
    assert!(asks(&triage(
        &bash("cargo test"),
        &options(),
        ChatId::new(),
        worktree(),
        &policy
    )));
    let denied = sent(&mut policy, &asked, PermissionAnswer::Deny);
    assert_eq!(denied.choice, Choice::RejectOnce);
    assert_eq!(denied.verdict, Verdict::Deny);
}

/// A request with no `allow_once` (`ExitPlanMode`'s choices) shows its own
/// options, never `allow_always`, and the pick is sent as is.
#[test]
fn requests_without_allow_once_offer_their_own_options() {
    let chat = ChatId::new();
    let mut policy = Policy::new();
    let offered = [
        PermissionOption::new("default", "Yes, and ask", PermissionOptionKind::AllowAlways),
        PermissionOption::new("plan", "Keep planning", PermissionOptionKind::RejectOnce),
        PermissionOption::new("acceptEdits", "Yes", PermissionOptionKind::AllowOnce),
    ];
    let plan = call("ExitPlanMode", ToolKind::SwitchMode, json!({ "plan": "…" }));
    let without_once = &offered[..2];
    let triaged = triage(&plan, without_once, chat, worktree(), &policy);
    let Triage::Ask { asked, prompt } = triaged else {
        panic!("asked: {triaged:?}");
    };
    let PermissionChoices::Offered(choices) = &prompt.choices else {
        panic!("offered: {:?}", prompt.choices);
    };
    assert_eq!(choices.len(), 1);
    assert_eq!(choices[0].id, "plan");
    let picked = answered(
        &asked,
        &PermissionAnswer::Option("plan".into()),
        without_once,
    );
    assert_eq!(picked.choice, Choice::Offered("plan".into()));
    assert_eq!(picked.verdict, Verdict::Deny);

    // `other` at deny refuses it.
    policy.set_level(Class::Other, Level::Deny);
    assert!(matches!(
        triage(&plan, without_once, chat, worktree(), &policy),
        Triage::Answer(Answered {
            choice: Choice::RejectOnce,
            ..
        })
    ));
}

/// Review F2: a path is checked where it resolves, its links followed
/// before a `..` after them applies, and by the deny list under the name
/// it resolves to; one that can't be resolved is refused.
#[cfg(unix)]
#[test]
fn paths_are_checked_where_they_resolve() {
    use std::os::unix::fs::symlink;

    let temp = tempfile::tempdir().unwrap();
    let lane = temp.path().join("lane");
    let away = temp.path().join("away/deep");
    std::fs::create_dir_all(&lane).unwrap();
    std::fs::create_dir_all(&away).unwrap();
    std::fs::write(lane.join(".env"), "SECRET=1\n").unwrap();
    symlink(&away, lane.join("link")).unwrap();
    symlink(lane.join(".env"), lane.join("notes.txt")).unwrap();
    symlink(temp.path().join("away/nothing"), lane.join("dangling")).unwrap();
    let chat = ChatId::new();
    let policy = Policy::new();
    let decide = |call: &ToolCallUpdate| triage(call, &options(), chat, &lane, &policy);
    let edit = |path: &Path| {
        call(
            "Edit",
            ToolKind::Edit,
            json!({ "file_path": path, "old_string": "a", "new_string": "b" }),
        )
    };
    let read = |path: &Path| call("Read", ToolKind::Read, json!({ "file_path": path }));

    // `lane/link/../victim.txt` is `away/victim.txt`, not `lane/victim.txt`.
    assert!(refused(&decide(&edit(&lane.join("link/../victim.txt")))));
    // An innocent name for the deny-listed `.env`.
    assert!(refused(&decide(&edit(&lane.join("notes.txt")))));
    assert!(refused(&decide(&read(&lane.join("notes.txt")))));
    // A link to a file not there yet is where it leads: outside.
    assert!(refused(&decide(&edit(&lane.join("dangling")))));
    // A missing folder's `..` can't be resolved, so it's refused.
    assert!(refused(&decide(&edit(&lane.join("new/../a.txt")))));
    assert!(!refused(&decide(&edit(&lane.join("new/a.txt")))));
}

#[cfg(unix)]
#[allow(
    dead_code,
    reason = "the fake's binary-only parts and the scripts no test here plays"
)]
#[path = "../../fe-acp/src/bin/fe-acp-fake-agent.rs"]
mod fake_agent;

#[cfg(unix)]
mod process {
    use std::{
        cell::RefCell,
        os::unix::fs::PermissionsExt as _,
        path::{Path, PathBuf},
        rc::Rc,
        sync::Arc,
        thread,
        time::{Duration, Instant},
    };

    use fe_acp::{
        AgentState, ClaudeAgent,
        claude_settings::Environment,
        launch::LaunchSpec,
        schema::{ContentBlock, SessionId, StopReason},
    };
    use fe_chat::{
        ChatId,
        permissions::{Class, Level, Request},
    };
    use fe_chat_view::{PermissionAnswer, PermissionChoices};
    use fe_editor::lane::{LaneId, LaneState};
    use gpui::{Entity, Task, TestAppContext, VisualTestContext};
    use serde_json::{Value, json};

    use crate::{
        Workbench,
        acp_host::{AcpHost, AcpHostEvent, AcpLauncher, Slot},
        lane_record::lane_record_tests::{draw, set_root, setup},
        tests::{committed_repo, git, open_root, settings_file, trust},
    };

    /// The variable naming the script [`fake_agent_process`] plays.
    const FAKE_SCRIPT: &str = "FE_ACP_HOST_FAKE_SCRIPT";

    /// The fake agent, as the adapter's process: plays the script
    /// [`FAKE_SCRIPT`] names on fd 3 and stdin. Does nothing in a test run.
    #[test]
    #[ignore = "the fake agent's process, which the host's tests launch as their adapter"]
    fn fake_agent_process() {
        let Some(script) = std::env::var_os(FAKE_SCRIPT) else {
            return;
        };
        // SAFETY: fd 3 is the client's pipe, open since the wrapper exec'd
        // this process with it; it replaces stdout, which the test runner's
        // own output no longer uses (the wrapper sent it to stderr).
        assert_eq!(unsafe { libc::dup2(3, 1) }, 1);
        super::fake_agent::run(&[script.into_string().unwrap()]);
        // Before the test runner writes its result where the client reads.
        std::process::exit(0);
    }

    /// A fake adapter in `dir` playing `script` (the fake's script, less
    /// its record): the launcher, and the file it records in. Claude Code's
    /// settings are `dir/claude`'s, and no managed ones.
    fn launcher(dir: &Path, mut script: Value) -> (AcpLauncher, PathBuf) {
        let record = dir.join("record.jsonl");
        let file = dir.join("script.json");
        script["record"] = json!(record);
        std::fs::write(&file, script.to_string()).unwrap();
        let wrapper = dir.join("adapter.sh");
        let exe = std::env::current_exe().unwrap();
        std::fs::write(
            &wrapper,
            format!(
                "#!/bin/sh\n{FAKE_SCRIPT}=\"$1\" exec '{}' --exact \
                 acp_host::tests::process::fake_agent_process --ignored --nocapture \
                 --test-threads=1 3>&1 1>&2\n",
                exe.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
        let claude_config = dir.join("claude");
        std::fs::create_dir_all(&claude_config).unwrap();
        let launcher = AcpLauncher {
            connect: Arc::new(move |root, _| {
                let mut spec =
                    LaunchSpec::new(Some(wrapper.clone()), Some(PathBuf::from("/bin/sh")), root);
                spec.args = vec![file.clone().into()];
                Ok(fe_acp::launch::launch(&spec)?.into())
            }),
            // No managed settings, and a user config dir of its own: the
            // machine's Claude Code settings never decide a test.
            environment: Environment {
                managed_dirs: Vec::new(),
                managed_preferences: Vec::new(),
                user_config_dir: Some(claude_config),
                uninspectable_platform: None,
            },
            git: PathBuf::from("git"),
        };
        (launcher, record)
    }

    /// A test's folders: the repository, the lanes' state, and the fake's.
    struct Dirs {
        root: tempfile::TempDir,
        state: tempfile::TempDir,
        fake: tempfile::TempDir,
    }

    fn dirs() -> Dirs {
        Dirs {
            root: committed_repo(&[("a.txt", "one\n")]),
            state: tempfile::tempdir().unwrap(),
            fake: tempfile::tempdir().unwrap(),
        }
    }

    /// A trusted workbench on `root`, its lanes recorded in `state`, whose
    /// Claude Agent is `launcher`'s.
    fn workbench<'a>(
        dirs: &Dirs,
        launcher: AcpLauncher,
        cx: &'a mut TestAppContext,
    ) -> (
        Entity<Workbench>,
        Entity<AcpHost>,
        &'a mut VisualTestContext,
    ) {
        // The adapter's pipes wake the app from async-io's thread.
        cx.executor().allow_parking();
        setup(cx, dirs.state.path(), dirs.root.path());
        cx.update(|cx| cx.set_global(launcher));
        let (workbench, cx) = open_root(cx, dirs.root.path());
        trust(&workbench, cx);
        draw(cx);
        let host = cx.update(|_, cx| AcpHost::of(&workbench, cx));
        (workbench, host, cx)
    }

    /// Runs the app, with real time passing for the adapter, until `done`.
    fn until(cx: &mut VisualTestContext, mut done: impl FnMut(&mut VisualTestContext) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            draw(cx);
            if done(cx) {
                return;
            }
            assert!(Instant::now() < deadline, "timed out");
            thread::sleep(Duration::from_millis(10));
        }
    }

    /// Where `task`'s output lands once it's done.
    fn landing<T: 'static>(task: Task<T>, cx: &mut VisualTestContext) -> Rc<RefCell<Option<T>>> {
        let out = Rc::new(RefCell::new(None));
        let slot = out.clone();
        cx.update(|_, cx| {
            cx.spawn(async move |_| *slot.borrow_mut() = Some(task.await))
                .detach()
        });
        out
    }

    fn wait<T: 'static>(task: Task<T>, cx: &mut VisualTestContext) -> T {
        let out = landing(task, cx);
        until(cx, |_| out.borrow().is_some());
        out.take().unwrap()
    }

    /// Opens `chat`, waiting for its session.
    fn start(host: &Entity<AcpHost>, chat: ChatId, cx: &mut VisualTestContext) -> SessionId {
        let started = host.update(cx, |host, cx| host.start_chat(chat, cx));
        wait(started, cx).expect("a session")
    }

    fn prompt(
        host: &Entity<AcpHost>,
        chat: ChatId,
        cx: &mut VisualTestContext,
    ) -> Rc<RefCell<Option<Result<StopReason, AgentState>>>> {
        let turn = host.update(cx, |host, cx| {
            host.prompt(chat, vec![ContentBlock::from("Go")], cx)
        });
        landing(turn, cx)
    }

    /// What the fake recorded under `method`, every process of it. A line
    /// still being written isn't read.
    fn recorded(record: &Path, method: &str) -> Vec<Value> {
        let text = std::fs::read_to_string(record).unwrap_or_default();
        (text.lines())
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|line| line["method"] == method)
            .map(|line| line["params"].clone())
            .collect()
    }

    /// The options the fake's requests about `tool` were answered with.
    fn answers(record: &Path, tool: &str) -> Vec<String> {
        (recorded(record, &format!("answer:{tool}")).iter())
            .map(|outcome| match outcome.get("optionId") {
                Some(id) => id.as_str().unwrap().to_owned(),
                None => outcome["outcome"].as_str().unwrap_or("?").to_owned(),
            })
            .collect()
    }

    /// The pid of the fake's `n`th process.
    fn pid(record: &Path, n: usize) -> libc::pid_t {
        let pid = recorded(record, "started")[n]["pid"].as_i64().unwrap();
        libc::pid_t::try_from(pid).unwrap()
    }

    fn alive(pid: libc::pid_t) -> bool {
        // SAFETY: signal 0 only checks that the process exists.
        unsafe { libc::kill(pid, 0) == 0 }
    }

    fn asking(host: &Entity<AcpHost>, chat: ChatId, cx: &mut VisualTestContext) -> Vec<String> {
        host.read_with(cx, |host, _| host.asking(chat))
    }

    fn answer(
        host: &Entity<AcpHost>,
        chat: ChatId,
        tool: &str,
        answer: PermissionAnswer,
        cx: &mut VisualTestContext,
    ) {
        host.update(cx, |host, cx| host.answer(chat, tool, answer, cx));
    }

    /// What the host emits, as it emits it.
    fn events(
        host: &Entity<AcpHost>,
        cx: &mut VisualTestContext,
    ) -> Rc<RefCell<Vec<AcpHostEvent>>> {
        let events = Rc::new(RefCell::new(Vec::new()));
        let seen = events.clone();
        cx.update(|_, cx| {
            cx.subscribe(host, move |_, event: &AcpHostEvent, _| {
                seen.borrow_mut().push(event.clone())
            })
            .detach()
        });
        events
    }

    /// The states `chat` was told of.
    /// The running adapter.
    fn agent(host: &Entity<AcpHost>, cx: &mut VisualTestContext) -> ClaudeAgent {
        host.read_with(cx, |host, _| match &host.slot {
            Slot::Running { running, .. } => running.agent.clone(),
            _ => panic!("no adapter running"),
        })
    }

    fn states(events: &RefCell<Vec<AcpHostEvent>>, chat: ChatId) -> Vec<Option<AgentState>> {
        (events.borrow().iter())
            .filter_map(|event| match event {
                AcpHostEvent::State { chat: of, state } if *of == chat => Some(state.clone()),
                _ => None,
            })
            .collect()
    }

    fn lane_state(
        workbench: &Entity<Workbench>,
        lane: LaneId,
        cx: &mut VisualTestContext,
    ) -> LaneState {
        workbench.read_with(cx, |workbench, cx| {
            let summaries = workbench.lanes.read(cx).summaries();
            summaries
                .into_iter()
                .find(|lane_of| lane_of.id == lane)
                .unwrap()
                .state
        })
    }

    fn lanes(workbench: &Entity<Workbench>, cx: &mut VisualTestContext) -> usize {
        workbench.read_with(cx, |workbench, cx| {
            workbench.lanes.read(cx).summaries().len()
        })
    }

    /// The text of `file` in `lane`'s newest revision.
    fn frozen(
        root: &Path,
        workbench: &Entity<Workbench>,
        lane: LaneId,
        file: &str,
        cx: &mut VisualTestContext,
    ) -> String {
        let frozen = workbench.read_with(cx, |workbench, cx| {
            let worktree = workbench.lanes.read(cx).worktree(lane).unwrap();
            worktree
                .refs
                .revisions
                .last()
                .map(|revision| revision.commit.clone())
        });
        let frozen = frozen.expect("the turn's revision");
        git(root, &["show", &format!("{frozen}:{file}")])
    }

    fn worktree(
        workbench: &Entity<Workbench>,
        lane: LaneId,
        cx: &mut VisualTestContext,
    ) -> PathBuf {
        workbench.read_with(cx, |workbench, cx| {
            workbench
                .lanes
                .read(cx)
                .worktree(lane)
                .unwrap()
                .refs
                .path
                .clone()
        })
    }

    /// Carried F10: a Bash call asking `run_in_background` runs in the
    /// foreground, since the adapter's process has
    /// `CLAUDE_CODE_DISABLE_BACKGROUND_TASKS=1`, and ends before the turn's
    /// revision is frozen: the revision holds what it wrote last.
    #[gpui::test]
    fn a_background_bash_call_runs_in_the_foreground_and_ends_before_the_freeze(
        cx: &mut TestAppContext,
    ) {
        let dirs = dirs();
        let bash = json!({
            "command": "sleep 0.5 && echo done > bg.txt",
            "run_in_background": true,
        });
        let (launcher, record) = launcher(dirs.fake.path(), json!({ "turns": [{ "bash": bash }] }));
        let (workbench, host, cx) = workbench(&dirs, launcher, cx);
        let chat = ChatId::new();

        start(&host, chat, cx);
        let started = recorded(&record, "started");
        assert_eq!(
            started[0]["env"]["CLAUDE_CODE_DISABLE_BACKGROUND_TASKS"],
            json!("1")
        );
        let lane = host.read_with(cx, |host, _| host.lane(chat)).unwrap();
        let worktree = worktree(&workbench, lane, cx);

        let turn = prompt(&host, chat, cx);
        until(cx, |cx| asking(&host, chat, cx) == ["bash"]);
        answer(&host, chat, "bash", PermissionAnswer::AllowOnce, cx);
        until(cx, |_| turn.borrow().is_some());
        assert_eq!(turn.take().unwrap(), Ok(StopReason::EndTurn));

        let ran = recorded(&record, "bash");
        assert_eq!(ran.len(), 1);
        assert_eq!(ran[0]["background"], json!(false), "{ran:?}");
        assert_eq!(
            Path::new(ran[0]["cwd"].as_str().unwrap()),
            worktree.as_path()
        );
        // Frozen after the command ended: the revision has its last write.
        assert_eq!(
            frozen(dirs.root.path(), &workbench, lane, "bg.txt", cx),
            "done"
        );
    }

    /// Carried F7, end to end: with an `other` answer remembered for the
    /// chat, the adapter's `SandboxNetworkAccess` request still prompts,
    /// with no "Allow for this chat"; a `localhost` one is refused without
    /// a prompt; and neither leaves a remembered answer, so the first host
    /// asks again.
    #[gpui::test]
    fn sandbox_network_access_prompts_and_loopback_is_refused_end_to_end(cx: &mut TestAppContext) {
        let dirs = dirs();
        let turns = json!([
            { "network": "example.com" },
            { "network": "localhost:8080" },
            { "network": "example.com" },
        ]);
        let (launcher, record) = launcher(dirs.fake.path(), json!({ "turns": turns }));
        let (_workbench, host, cx) = workbench(&dirs, launcher, cx);
        let events = events(&host, cx);
        let chat = ChatId::new();
        start(&host, chat, cx);
        host.update(cx, |host, _| {
            let mcp = Request::plain(chat, Class::Other, "mcp__docs__search");
            assert!(host.policy.remember(&mcp), "an `other` answer remembered");
        });
        let asks = |events: &RefCell<Vec<AcpHostEvent>>| {
            (events.borrow().iter())
                .filter_map(|event| match event {
                    AcpHostEvent::Ask { tool, prompt, .. } => {
                        Some((tool.clone(), prompt.target.clone(), prompt.choices.clone()))
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
        };

        // Prompts, despite the remembered `other` answer, offering once.
        let turn = prompt(&host, chat, cx);
        until(cx, |cx| asking(&host, chat, cx) == ["network"]);
        let once = (
            "network".to_owned(),
            "example.com".to_owned(),
            PermissionChoices::Once,
        );
        assert_eq!(asks(&events), std::slice::from_ref(&once));
        answer(&host, chat, "network", PermissionAnswer::AllowOnce, cx);
        until(cx, |_| turn.borrow().is_some());

        // Refused at once, never asked.
        let turn = prompt(&host, chat, cx);
        until(cx, |_| turn.borrow().is_some());
        assert_eq!(asks(&events).len(), 1);

        // Asked again: the allow wasn't remembered.
        let turn = prompt(&host, chat, cx);
        until(cx, |cx| asking(&host, chat, cx) == ["network"]);
        assert_eq!(asks(&events), [once.clone(), once]);
        answer(&host, chat, "network", PermissionAnswer::Deny, cx);
        until(cx, |_| turn.borrow().is_some());

        assert_eq!(
            answers(&record, "network"),
            ["allow-once", "reject-once", "reject-once"]
        );
    }

    /// Review F7: two opens of a chat before the first is done share one
    /// lane and one session.
    #[gpui::test]
    fn opens_of_a_chat_while_it_opens_share_one_lane_and_session(cx: &mut TestAppContext) {
        let dirs = dirs();
        let (launcher, record) = launcher(dirs.fake.path(), json!({}));
        let (workbench, host, cx) = workbench(&dirs, launcher, cx);
        let before = lanes(&workbench, cx);
        let chat = ChatId::new();
        let first = host.update(cx, |host, cx| host.start_chat(chat, cx));
        let second = host.update(cx, |host, cx| host.start_chat(chat, cx));
        let (first, second) = (wait(first, cx), wait(second, cx));
        assert_eq!(first, second);
        assert_eq!(recorded(&record, "session/new").len(), 1);
        assert_eq!(lanes(&workbench, cx), before + 1);
    }

    /// Review F6: a turn whose task was dropped as it was asked for still
    /// runs, ends, and has its revision frozen.
    #[gpui::test]
    fn a_turn_whose_task_is_dropped_still_ends_and_is_frozen(cx: &mut TestAppContext) {
        let dirs = dirs();
        let bash = json!({ "command": "echo kept > kept.txt" });
        let (launcher, _) = launcher(dirs.fake.path(), json!({ "turns": [{ "bash": bash }] }));
        let (workbench, host, cx) = workbench(&dirs, launcher, cx);
        let chat = ChatId::new();
        start(&host, chat, cx);
        let lane = host.read_with(cx, |host, _| host.lane(chat)).unwrap();

        drop(host.update(cx, |host, cx| {
            host.prompt(chat, vec![ContentBlock::from("Go")], cx)
        }));
        until(cx, |cx| asking(&host, chat, cx) == ["bash"]);
        answer(&host, chat, "bash", PermissionAnswer::AllowOnce, cx);
        until(cx, |cx| {
            !host.read_with(cx, |host, _| host.turn_running(chat))
        });
        assert_eq!(
            frozen(dirs.root.path(), &workbench, lane, "kept.txt", cx),
            "kept"
        );
        assert_eq!(lane_state(&workbench, lane, cx), LaneState::PendingReview);
    }

    /// Review F8: closing a chat before its first prompt closes its session
    /// and ends its lane.
    #[gpui::test]
    fn closing_an_idle_chat_closes_its_session_and_ends_its_lane(cx: &mut TestAppContext) {
        let dirs = dirs();
        let (launcher, record) = launcher(dirs.fake.path(), json!({}));
        let (workbench, host, cx) = workbench(&dirs, launcher, cx);
        let chat = ChatId::new();
        start(&host, chat, cx);
        let lane = host.read_with(cx, |host, _| host.lane(chat)).unwrap();
        assert_eq!(lane_state(&workbench, lane, cx), LaneState::Working);
        let agent = agent(&host, cx);
        let settings = worktree(&workbench, lane, cx).join(".claude/settings.json");
        assert!(agent.watched().contains(&settings));

        host.update(cx, |host, cx| host.close_chat(chat, cx));
        // Round 2 F8: it leaves the adapter's sessions, and its settings
        // files the watch, at once.
        assert_eq!(agent.sessions(), []);
        assert!(!agent.watched().contains(&settings));
        until(cx, |_| recorded(&record, "session/close").len() == 1);
        assert!(!host.read_with(cx, |host, _| host.has_chat(chat)));
        assert_eq!(lane_state(&workbench, lane, cx), LaneState::Rejected);
    }

    /// Review F8 and F9: a chat closed during its turn has the turn stopped
    /// and frozen, then its lane ended, left for review (Abandoned, as its
    /// hunks are pending), and its session closed.
    #[gpui::test]
    fn closing_a_chat_mid_turn_freezes_it_then_ends_its_lane(cx: &mut TestAppContext) {
        let dirs = dirs();
        let turn = json!({
            "bash": { "command": "echo mid > mid.txt" },
            "permission": "later",
            "wait_for_cancel": true,
        });
        let (launcher, record) = launcher(dirs.fake.path(), json!({ "turns": [turn] }));
        let (workbench, host, cx) = workbench(&dirs, launcher, cx);
        let chat = ChatId::new();
        start(&host, chat, cx);
        let lane = host.read_with(cx, |host, _| host.lane(chat)).unwrap();
        let turn = prompt(&host, chat, cx);
        until(cx, |cx| asking(&host, chat, cx) == ["bash"]);
        answer(&host, chat, "bash", PermissionAnswer::AllowOnce, cx);
        until(cx, |cx| asking(&host, chat, cx) == ["later"]);

        host.update(cx, |host, cx| host.close_chat(chat, cx));
        until(cx, |_| turn.borrow().is_some());
        assert_eq!(turn.take().unwrap(), Ok(StopReason::Cancelled));
        until(cx, |_| recorded(&record, "session/close").len() == 1);
        assert_eq!(
            frozen(dirs.root.path(), &workbench, lane, "mid.txt", cx),
            "mid"
        );
        assert_eq!(lane_state(&workbench, lane, cx), LaneState::Abandoned);
        assert!(!host.read_with(cx, |host, _| host.has_chat(chat)));
    }

    /// Review F9 and F12: an adapter that exits mid-turn, after writing,
    /// has the turn's writes frozen before the lane is abandoned, and the
    /// chat told, with the adapter's last stderr lines.
    #[gpui::test]
    fn a_crash_mid_turn_freezes_its_writes_then_abandons_the_lane(cx: &mut TestAppContext) {
        let dirs = dirs();
        let turn = json!({ "bash": { "command": "echo crashed > c.txt" }, "exit": 3 });
        let (launcher, _) = launcher(dirs.fake.path(), json!({ "turns": [turn] }));
        let (workbench, host, cx) = workbench(&dirs, launcher, cx);
        let events = events(&host, cx);
        let chat = ChatId::new();
        start(&host, chat, cx);
        let lane = host.read_with(cx, |host, _| host.lane(chat)).unwrap();
        let turn = prompt(&host, chat, cx);
        until(cx, |cx| asking(&host, chat, cx) == ["bash"]);
        answer(&host, chat, "bash", PermissionAnswer::AllowOnce, cx);
        until(cx, |cx| {
            turn.borrow().is_some() && !host.read_with(cx, |host, _| host.turn_running(chat))
        });
        assert!(
            matches!(turn.take(), Some(Err(AgentState::Disconnected { .. }))),
            "a disconnection"
        );
        assert_eq!(
            frozen(dirs.root.path(), &workbench, lane, "c.txt", cx),
            "crashed"
        );
        assert_eq!(lane_state(&workbench, lane, cx), LaneState::Abandoned);
        until(cx, |_| !states(&events, chat).is_empty());
        let Some(AgentState::Disconnected { stderr }) = states(&events, chat).remove(0) else {
            panic!("a disconnection: {:?}", states(&events, chat));
        };
        assert!(
            stderr
                .iter()
                .any(|line| line.contains("exiting mid-turn with 3")),
            "{stderr:?}"
        );
    }

    /// Review F12: an adapter that exits while idle tells its chats, with
    /// its last stderr lines, and ends their lanes.
    #[gpui::test]
    fn an_adapter_exiting_while_idle_tells_its_chats_with_its_stderr(cx: &mut TestAppContext) {
        let dirs = dirs();
        let script = json!({ "stderr": ["claude-agent-acp: out of luck"] });
        let (launcher, record) = launcher(dirs.fake.path(), script);
        let (workbench, host, cx) = workbench(&dirs, launcher, cx);
        let events = events(&host, cx);
        let chat = ChatId::new();
        start(&host, chat, cx);
        let lane = host.read_with(cx, |host, _| host.lane(chat)).unwrap();

        // SAFETY: the fake's own process.
        unsafe { libc::kill(pid(&record, 0), libc::SIGKILL) };
        until(cx, |_| !states(&events, chat).is_empty());
        // Its stderr is the test runner's too, ahead of the fake's line.
        let Some(AgentState::Disconnected { stderr }) = states(&events, chat).remove(0) else {
            panic!("a disconnection: {:?}", states(&events, chat));
        };
        assert!(
            (stderr.last()).is_some_and(|line| line.ends_with("claude-agent-acp: out of luck")),
            "{stderr:?}"
        );
        assert_eq!(lane_state(&workbench, lane, cx), LaneState::Rejected);
    }

    /// Review F5: Stop while the respawned adapter loads the session again
    /// stops the turn there: its prompt is never sent.
    #[gpui::test]
    fn stop_while_the_session_loads_again_never_sends_the_prompt(cx: &mut TestAppContext) {
        let dirs = dirs();
        let gate = dirs.fake.path().join("loaded");
        let (launcher, record) = launcher(dirs.fake.path(), json!({ "load_gate": gate }));
        let (_workbench, host, cx) = workbench(&dirs, launcher, cx);
        let events = events(&host, cx);
        let chat = ChatId::new();
        start(&host, chat, cx);
        // SAFETY: the fake's own process.
        unsafe { libc::kill(pid(&record, 0), libc::SIGKILL) };
        until(cx, |_| !states(&events, chat).is_empty());

        let turn = prompt(&host, chat, cx);
        until(cx, |_| recorded(&record, "session/load").len() == 1);
        host.update(cx, |host, cx| host.cancel(chat, cx));
        std::fs::write(&gate, "").unwrap();
        until(cx, |_| turn.borrow().is_some());
        assert_eq!(turn.take().unwrap(), Ok(StopReason::Cancelled));
        assert_eq!(recorded(&record, "session/prompt"), Vec::<Value>::new());
        // Loaded all the same: the next prompt is sent.
        let turn = prompt(&host, chat, cx);
        until(cx, |_| turn.borrow().is_some());
        assert_eq!(turn.take().unwrap(), Ok(StopReason::EndTurn));
        assert_eq!(recorded(&record, "session/prompt").len(), 1);
    }

    /// Review F1: trust withdrawn while the adapter initializes shuts it
    /// down, though `initialize` never answers; the chat isn't opened.
    #[gpui::test]
    fn trust_withdrawn_while_the_adapter_initializes_shuts_it_down(cx: &mut TestAppContext) {
        let dirs = dirs();
        let gate = dirs.fake.path().join("never");
        let (launcher, record) = launcher(dirs.fake.path(), json!({ "initialize_gate": gate }));
        let (workbench, host, cx) = workbench(&dirs, launcher, cx);
        let before = lanes(&workbench, cx);
        let chat = ChatId::new();
        let started = host.update(cx, |host, cx| host.start_chat(chat, cx));
        let started = landing(started, cx);
        until(cx, |_| recorded(&record, "initialize").len() == 1);

        workbench.update(cx, |workbench, cx| workbench.set_root_trust(false, cx));
        until(cx, |_| started.borrow().is_some());
        assert!(started.take().unwrap().is_err());
        let pid = pid(&record, 0);
        until(cx, |_| !alive(pid));
        assert!(recorded(&record, "session/new").is_empty());
        assert_eq!(lanes(&workbench, cx), before);
        assert!(host.read_with(cx, |host, _| matches!(host.slot, Slot::Idle)));
    }

    /// Review F1: a chat closed while its session opens has that session
    /// closed and its lane ended once it's open; it never becomes a chat.
    #[gpui::test]
    fn a_chat_closed_while_its_session_opens_is_undone(cx: &mut TestAppContext) {
        let dirs = dirs();
        let gate = dirs.fake.path().join("opened");
        let (launcher, record) = launcher(dirs.fake.path(), json!({ "new_gate": gate }));
        let (workbench, host, cx) = workbench(&dirs, launcher, cx);
        let before = lanes(&workbench, cx);
        let chat = ChatId::new();
        let started = host.update(cx, |host, cx| host.start_chat(chat, cx));
        let started = landing(started, cx);
        until(cx, |_| recorded(&record, "session/new").len() == 1);

        host.update(cx, |host, cx| host.close_chat(chat, cx));
        std::fs::write(&gate, "").unwrap();
        until(cx, |_| started.borrow().is_some());
        assert!(started.take().unwrap().is_err());
        until(cx, |_| recorded(&record, "session/close").len() == 1);
        // Round 2 F8: the undone session left the adapter's sessions.
        assert_eq!(agent(&host, cx).sessions(), []);
        assert!(!host.read_with(cx, |host, _| host.has_chat(chat)));
        assert_eq!(lanes(&workbench, cx), before + 1);
        let lane = workbench.read_with(cx, |workbench, cx| {
            workbench.lanes.read(cx).summaries().last().unwrap().id
        });
        assert_eq!(lane_state(&workbench, lane, cx), LaneState::Rejected);
    }

    /// Review F1: the root changed during a turn shuts the adapter down,
    /// and the turn's task touches nothing in the new root's lanes, whose
    /// lane of that number is another.
    #[gpui::test]
    fn a_turn_ended_by_a_root_change_leaves_the_new_roots_lanes_alone(cx: &mut TestAppContext) {
        let dirs = dirs();
        let turn = json!({ "permission": "later", "wait_for_cancel": true });
        let (launcher, _) = launcher(dirs.fake.path(), json!({ "turns": [turn] }));
        let (workbench, host, cx) = workbench(&dirs, launcher, cx);
        let chat = ChatId::new();
        start(&host, chat, cx);
        let turn = prompt(&host, chat, cx);
        until(cx, |cx| asking(&host, chat, cx) == ["later"]);

        let next = committed_repo(&[("b.txt", "two\n")]);
        cx.update(|_, cx| kiln_shell::trust::decide(next.path(), true, cx));
        set_root(&workbench, next.path(), cx);
        draw(cx);
        let states_before = workbench.read_with(cx, |workbench, cx| {
            (workbench.lanes.read(cx).summaries().iter())
                .map(|lane| (lane.id, lane.state))
                .collect::<Vec<_>>()
        });
        until(cx, |_| turn.borrow().is_some());
        draw(cx);
        let states_after = workbench.read_with(cx, |workbench, cx| {
            (workbench.lanes.read(cx).summaries().iter())
                .map(|lane| (lane.id, lane.state))
                .collect::<Vec<_>>()
        });
        assert_eq!(states_before, states_after);
        assert!(!host.read_with(cx, |host, _| host.has_chat(chat)));
    }

    /// Review F11: an answer to a request already answered `Cancelled` by
    /// its turn's cancel isn't sent, and "Allow for this chat" isn't
    /// remembered.
    #[gpui::test]
    fn an_answer_after_its_request_was_cancelled_is_not_remembered(cx: &mut TestAppContext) {
        let dirs = dirs();
        // After the cancel, the turn waits for a next prompt: its ask stays.
        let turn = json!({
            "permission": "make",
            "wait_for_cancel": true,
            "late_permission": "later",
        });
        let (launcher, record) = launcher(dirs.fake.path(), json!({ "turns": [turn] }));
        let (_workbench, host, cx) = workbench(&dirs, launcher, cx);
        let chat = ChatId::new();
        let session = start(&host, chat, cx);
        let _turn = prompt(&host, chat, cx);
        until(cx, |cx| asking(&host, chat, cx) == ["make"]);

        // The protocol's cancel, which the host hasn't seen yet.
        let agent = host.read_with(cx, |host, _| match &host.slot {
            Slot::Running { running, .. } => running.agent.clone(),
            _ => panic!("running"),
        });
        cx.background_executor
            .spawn(async move { agent.cancel(session).await.unwrap() })
            .detach();
        until(cx, |cx| {
            host.read_with(cx, |host, _| {
                !host.chats[&chat].asks[0].request.is_pending()
            })
        });
        answer(&host, chat, "make", PermissionAnswer::AllowForChat, cx);
        until(cx, |_| !answers(&record, "make").is_empty());
        let remembered = host.read_with(cx, |host, _| {
            host.policy.decide(&Request::shell(chat, "make"))
        });
        assert_eq!(remembered, Level::Ask);
        assert_eq!(answers(&record, "make"), ["cancelled"]);
    }

    /// Review F3: editing the target of a linked settings file mid-turn so
    /// it fails the check cancels the turn and refuses the session.
    #[gpui::test]
    fn editing_a_linked_settings_files_target_mid_turn_cancels_the_turn(cx: &mut TestAppContext) {
        let dirs = dirs();
        let turn = json!({ "permission": "later", "wait_for_cancel": true });
        let (launcher, _) = launcher(dirs.fake.path(), json!({ "turns": [turn] }));
        let target = dirs.fake.path().join("real-settings.json");
        std::fs::write(&target, "{}").unwrap();
        let link = dirs.fake.path().join("claude/settings.json");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let (_workbench, host, cx) = workbench(&dirs, launcher, cx);
        let events = events(&host, cx);
        let chat = ChatId::new();
        start(&host, chat, cx);
        let turn = prompt(&host, chat, cx);
        until(cx, |cx| asking(&host, chat, cx) == ["later"]);

        std::fs::write(&target, "not json").unwrap();
        // The turn may end before the host tells the chat why.
        until(cx, |_| {
            turn.borrow().is_some() && !states(&events, chat).is_empty()
        });
        assert_eq!(turn.take().unwrap(), Ok(StopReason::Cancelled));
        // Told once for each check that refuses, and one write can be seen
        // twice: truncated, then with its text.
        let told = states(&events, chat);
        assert!(
            told.iter()
                .all(|state| matches!(state, Some(AgentState::SandboxLoosened(_)))),
            "{told:?}"
        );
    }

    /// Review F3: a managed drop-in added mid-turn that fails the check is
    /// seen, at the watcher's reconcile, and cancels the turn.
    #[gpui::test]
    fn a_managed_drop_in_added_mid_turn_cancels_the_turn(cx: &mut TestAppContext) {
        let dirs = dirs();
        let turn = json!({ "permission": "later", "wait_for_cancel": true });
        let (mut launcher, _) = launcher(dirs.fake.path(), json!({ "turns": [turn] }));
        let managed = dirs.fake.path().join("managed");
        let drop_ins = managed.join("managed-settings.d");
        std::fs::create_dir_all(&drop_ins).unwrap();
        launcher.environment.managed_dirs = vec![managed];
        let (_workbench, host, cx) = workbench(&dirs, launcher, cx);
        let chat = ChatId::new();
        start(&host, chat, cx);
        let turn = prompt(&host, chat, cx);
        until(cx, |cx| asking(&host, chat, cx) == ["later"]);

        std::fs::write(drop_ins.join("50-team.json"), "not json").unwrap();
        until(cx, |_| turn.borrow().is_some());
        assert_eq!(turn.take().unwrap(), Ok(StopReason::Cancelled));
    }

    /// `[agents.permissions]` with `run_command` and `propose_edit` at these
    /// levels.
    fn permissions(run_command: &str, propose_edit: &str) -> String {
        format!(
            "[agents.permissions]\nrun_command = \"{run_command}\"\npropose_edit = \"{propose_edit}\"\n"
        )
    }

    /// Rewrites the settings file at `path` with `text`, and reloads it.
    fn rewrite(
        path: &Path,
        sender: &kiln::platform::config::BatchSender,
        text: &str,
        cx: &mut VisualTestContext,
    ) {
        std::fs::write(path, text).unwrap();
        sender.send(vec![path.to_owned()]);
        draw(cx);
    }

    /// Review F4: `run_command` tightened to deny while a command's ask is
    /// shown: allowing it then sends `reject_once`.
    #[gpui::test]
    fn an_allow_after_the_policy_tightened_is_refused(cx: &mut TestAppContext) {
        let dirs = dirs();
        let config = tempfile::tempdir().unwrap();
        let (path, sender) = settings_file(config.path(), &permissions("ask", "allow"), cx);
        let (launcher, record) = launcher(
            dirs.fake.path(),
            json!({ "turns": [{ "permission": "make" }] }),
        );
        let (_workbench, host, cx) = workbench(&dirs, launcher, cx);
        let chat = ChatId::new();
        start(&host, chat, cx);
        let turn = prompt(&host, chat, cx);
        until(cx, |cx| asking(&host, chat, cx) == ["make"]);

        rewrite(&path, &sender, &permissions("deny", "allow"), cx);
        answer(&host, chat, "make", PermissionAnswer::AllowForChat, cx);
        until(cx, |_| turn.borrow().is_some());
        assert_eq!(answers(&record, "make"), ["reject-once"]);
        let remembered = host.read_with(cx, |host, _| {
            host.policy.decide(&Request::shell(chat, "make"))
        });
        assert_eq!(remembered, Level::Deny);
    }

    /// Review F4: an edit's target turned into a link out of the worktree
    /// while its ask is shown: allowing it then sends `reject_once`.
    #[gpui::test]
    fn an_allow_after_the_edits_target_left_the_worktree_is_refused(cx: &mut TestAppContext) {
        let dirs = dirs();
        let config = tempfile::tempdir().unwrap();
        let _settings = settings_file(config.path(), &permissions("ask", "ask"), cx);
        let (launcher, record) =
            launcher(dirs.fake.path(), json!({ "turns": [{ "edit": "a.txt" }] }));
        let (workbench, host, cx) = workbench(&dirs, launcher, cx);
        let chat = ChatId::new();
        start(&host, chat, cx);
        let lane = host.read_with(cx, |host, _| host.lane(chat)).unwrap();
        let worktree = worktree(&workbench, lane, cx);
        let turn = prompt(&host, chat, cx);
        until(cx, |cx| asking(&host, chat, cx) == ["edit"]);

        let outside = dirs.fake.path().join("outside.txt");
        std::fs::write(&outside, "theirs\n").unwrap();
        std::fs::remove_file(worktree.join("a.txt")).unwrap();
        std::os::unix::fs::symlink(&outside, worktree.join("a.txt")).unwrap();
        answer(&host, chat, "edit", PermissionAnswer::AllowOnce, cx);
        until(cx, |_| turn.borrow().is_some());
        assert_eq!(answers(&record, "edit"), ["reject-once"]);
    }

    /// Review F10: settings tightened while the adapter initializes are the
    /// first session's profile: `run_command` at deny leaves Bash out of
    /// its tools.
    #[gpui::test]
    fn settings_changed_while_the_adapter_starts_are_the_first_sessions_profile(
        cx: &mut TestAppContext,
    ) {
        let dirs = dirs();
        let config = tempfile::tempdir().unwrap();
        let (path, sender) = settings_file(config.path(), &permissions("ask", "allow"), cx);
        let gate = dirs.fake.path().join("initialized");
        let (launcher, record) = launcher(dirs.fake.path(), json!({ "initialize_gate": gate }));
        let (_workbench, host, cx) = workbench(&dirs, launcher, cx);
        let chat = ChatId::new();
        let started = host.update(cx, |host, cx| host.start_chat(chat, cx));
        let started = landing(started, cx);
        until(cx, |_| recorded(&record, "initialize").len() == 1);

        rewrite(&path, &sender, &permissions("deny", "allow"), cx);
        std::fs::write(&gate, "").unwrap();
        until(cx, |_| started.borrow().is_some());
        assert!(started.take().unwrap().is_ok());
        let opened = recorded(&record, "session/new");
        let tools = &opened[0]["_meta"]["claudeCode"]["options"]["tools"];
        let tools: Vec<&str> = (tools.as_array().unwrap().iter())
            .map(|tool| tool.as_str().unwrap())
            .collect();
        assert!(tools.contains(&"Read"), "{tools:?}");
        assert!(!tools.contains(&"Bash"), "{tools:?}");
    }

    /// The serial of `chat`'s opening.
    fn serial(host: &Entity<AcpHost>, chat: ChatId, cx: &mut VisualTestContext) -> u64 {
        host.read_with(cx, |host, _| host.chats[&chat].serial)
    }

    /// Review F1: a disconnection told after the adapter respawned or was
    /// shut down, or after its chat closed, is dropped.
    #[gpui::test]
    fn a_disconnection_told_late_is_dropped_once_obsolete(cx: &mut TestAppContext) {
        let dirs = dirs();
        let (launcher, _) = launcher(dirs.fake.path(), json!({}));
        let (_workbench, host, cx) = workbench(&dirs, launcher, cx);
        let events = events(&host, cx);
        let (chat, other) = (ChatId::new(), ChatId::new());
        start(&host, chat, cx);
        start(&host, other, cx);
        let (serial, other_serial) = (serial(&host, chat, cx), serial(&host, other, cx));
        let told = vec![(chat, serial), (other, other_serial)];
        let stderr = || vec!["gone".to_owned()];

        // The adapter respawned or was shut down since.
        let epoch = host.read_with(cx, |host, _| host.generation) - 1;
        host.update(cx, |host, cx| {
            host.disconnected(epoch, told.clone(), stderr(), cx)
        });
        // The chat closed since.
        host.update(cx, |host, cx| host.close_chat(other, cx));
        let epoch = host.read_with(cx, |host, _| host.generation);
        host.update(cx, |host, cx| host.disconnected(epoch, told, stderr(), cx));
        assert_eq!(
            states(&events, chat),
            [Some(AgentState::Disconnected { stderr: stderr() })]
        );
        assert_eq!(states(&events, other), Vec::new());
    }

    /// Review F1 and F5: a chat closed while its session loads again after
    /// a respawn never sends its prompt nor reopens its lane, and its
    /// session is closed.
    #[gpui::test]
    fn closing_a_chat_while_its_session_loads_again_never_sends_the_prompt(
        cx: &mut TestAppContext,
    ) {
        let dirs = dirs();
        let gate = dirs.fake.path().join("loaded");
        let (launcher, record) = launcher(dirs.fake.path(), json!({ "load_gate": gate }));
        let (workbench, host, cx) = workbench(&dirs, launcher, cx);
        let events = events(&host, cx);
        let chat = ChatId::new();
        start(&host, chat, cx);
        let lane = host.read_with(cx, |host, _| host.lane(chat)).unwrap();
        // SAFETY: the fake's own process.
        unsafe { libc::kill(pid(&record, 0), libc::SIGKILL) };
        until(cx, |_| !states(&events, chat).is_empty());
        let ended = lane_state(&workbench, lane, cx);

        let turn = prompt(&host, chat, cx);
        until(cx, |_| recorded(&record, "session/load").len() == 1);
        host.update(cx, |host, cx| host.close_chat(chat, cx));
        std::fs::write(&gate, "").unwrap();
        until(cx, |_| turn.borrow().is_some());
        assert_eq!(turn.take().unwrap(), Ok(StopReason::Cancelled));
        until(cx, |_| recorded(&record, "session/close").len() == 1);
        assert_eq!(recorded(&record, "session/prompt"), Vec::<Value>::new());
        assert!(!host.read_with(cx, |host, _| host.has_chat(chat)));
        assert_eq!(lane_state(&workbench, lane, cx), ended);
    }

    /// Review F5: Stop while the session loads again because the settings
    /// changed never sends the prompt: the turn loads it itself.
    #[gpui::test]
    fn stop_while_changed_settings_load_the_session_again_never_sends_the_prompt(
        cx: &mut TestAppContext,
    ) {
        let dirs = dirs();
        let config = tempfile::tempdir().unwrap();
        let (path, sender) = settings_file(config.path(), &permissions("ask", "allow"), cx);
        let gate = dirs.fake.path().join("loaded");
        let (launcher, record) = launcher(dirs.fake.path(), json!({ "load_gate": gate }));
        let (_workbench, host, cx) = workbench(&dirs, launcher, cx);
        let chat = ChatId::new();
        start(&host, chat, cx);

        rewrite(&path, &sender, &permissions("deny", "allow"), cx);
        let turn = prompt(&host, chat, cx);
        until(cx, |_| recorded(&record, "session/load").len() == 1);
        host.update(cx, |host, cx| host.cancel(chat, cx));
        std::fs::write(&gate, "").unwrap();
        until(cx, |_| turn.borrow().is_some());
        assert_eq!(turn.take().unwrap(), Ok(StopReason::Cancelled));
        assert_eq!(recorded(&record, "session/prompt"), Vec::<Value>::new());
        // Loaded under the new settings: the next prompt goes at once.
        let turn = prompt(&host, chat, cx);
        until(cx, |_| turn.borrow().is_some());
        assert_eq!(recorded(&record, "session/load").len(), 1);
        assert_eq!(recorded(&record, "session/prompt").len(), 1);
    }

    /// Review F13: a request the agent sends once its chat was stopped, but
    /// before the cancel went out, is answered `Cancelled`, even with its
    /// class at allow.
    #[gpui::test]
    fn a_request_after_stop_is_cancelled_before_the_cancel_goes_out(cx: &mut TestAppContext) {
        let dirs = dirs();
        let config = tempfile::tempdir().unwrap();
        let _settings = settings_file(config.path(), &permissions("allow", "allow"), cx);
        let turn = json!({ "bash": { "command": "sleep 1" }, "permission": "make" });
        let (launcher, record) = launcher(dirs.fake.path(), json!({ "turns": [turn] }));
        let (_workbench, host, cx) = workbench(&dirs, launcher, cx);
        let chat = ChatId::new();
        start(&host, chat, cx);
        let turn = prompt(&host, chat, cx);
        until(cx, |_| !recorded(&record, "bash").is_empty());

        // Stop, as its cancel waits to go out.
        host.update(cx, |host, _| {
            let open = host.chats.get_mut(&chat).unwrap();
            open.turn.as_mut().unwrap().stopped = true;
        });
        until(cx, |_| turn.borrow().is_some());
        assert_eq!(answers(&record, "bash"), ["allow-once"]);
        assert_eq!(answers(&record, "make"), ["cancelled"]);
    }

    /// Review F14: an adapter not logged in tells the chat as it opens.
    #[gpui::test]
    fn a_chat_opened_while_not_logged_in_is_told(cx: &mut TestAppContext) {
        let dirs = dirs();
        let (launcher, _) = launcher(dirs.fake.path(), json!({ "auth_status": "none" }));
        let (_workbench, host, cx) = workbench(&dirs, launcher, cx);
        let events = events(&host, cx);
        let chat = ChatId::new();
        start(&host, chat, cx);
        assert_eq!(states(&events, chat), [Some(AgentState::NotLoggedIn)]);
    }

    /// Review round 2 F14: Claude Code logging out after a chat opened is
    /// told as the adapter reports it, mid-turn.
    #[gpui::test]
    fn a_log_out_after_a_chat_opened_is_told_as_it_comes(cx: &mut TestAppContext) {
        let dirs = dirs();
        let turn = json!({
            "auth_status": "none",
            "permission": "later",
            "wait_for_cancel": true,
        });
        let script = json!({ "auth_status": "account", "turns": [turn] });
        let (launcher, _) = launcher(dirs.fake.path(), script);
        let (_workbench, host, cx) = workbench(&dirs, launcher, cx);
        let events = events(&host, cx);
        let chat = ChatId::new();
        start(&host, chat, cx);
        assert_eq!(states(&events, chat), []);
        let turn = prompt(&host, chat, cx);
        until(cx, |_| !states(&events, chat).is_empty());
        assert_eq!(states(&events, chat), [Some(AgentState::NotLoggedIn)]);
        assert!(turn.borrow().is_none());
        assert!(host.read_with(cx, |host, _| host.turn_running(chat)));
    }
}
