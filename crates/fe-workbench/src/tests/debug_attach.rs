//! Attach (debugger card D20) in a headless workbench against fe-dap's
//! fake adapter, on the harness of D8's tests: an attach by pid, the
//! process picker that `pid = "pick"` and launch.json's
//! `${command:pickProcess}` show, and the ptrace toast for an attach Linux
//! refuses. Also the attach arguments each adapter is given.

use std::{fs, path::Path, sync::Arc};

use fe_dap::{
    AdapterSpec, HostOs, SessionState,
    fake::{Fault, FaultKind, Script},
};
#[cfg(unix)]
use gpui::Entity;
use kiln_l10n::tr;
#[cfg(unix)]
use std::process::Child;

use super::debug_commands::{Debug, requests, script, spinning, trusted};
#[cfg(unix)]
use crate::{
    Picker,
    process_picker::{Process, ProcessPicker, ShownProcess},
};
use crate::{
    debug_session::{DebugHost, set_debug_host},
    workbench::toast::Level,
};

/// The launch file: an attach by pid, and one that picks its process.
const ATTACH: &str = r#"
[[launch]]
name = "by pid"
adapter = "fake"
request = "attach"
pid = 4242
program = "${workspaceFolder}/target/debug/main"

[[launch]]
name = "picked"
adapter = "fake"
request = "attach"
pid = "pick"
"#;

/// launch.json's attach, which picks its process as VS Code's does.
const LAUNCH_JSON: &str = r#"{
    "configurations": [
        {
            "name": "picked from launch.json",
            "type": "fake",
            "request": "attach",
            "processId": "${command:pickProcess}"
        }
    ]
}"#;

/// The workbench on a trusted project whose launch files have the
/// attaches, the fake following `script`.
fn attaching<'a>(
    cx: &'a mut gpui::TestAppContext,
    script: impl FnOnce(&Path) -> Script,
) -> Debug<'a> {
    let debug = trusted(cx, script);
    fs::write(debug.root.join(".tenmoku/launch.toml"), ATTACH).unwrap();
    fs::create_dir_all(debug.root.join(".vscode")).unwrap();
    fs::write(debug.root.join(".vscode/launch.json"), LAUNCH_JSON).unwrap();
    // The folder's consent record was read before these files were written:
    // read it again, as it is when the folder is next opened.
    debug.cx.update(|_, cx| crate::run_consent::reset(cx));
    debug
}

/// A process of the user's to attach to, killed when dropped.
#[cfg(unix)]
struct Sleeper(Child);

#[cfg(unix)]
impl Sleeper {
    fn spawn() -> Self {
        Self(
            std::process::Command::new("sleep")
                .arg("300")
                .spawn()
                .unwrap(),
        )
    }

    fn pid(&self) -> u32 {
        self.0.id()
    }
}

#[cfg(unix)]
impl Drop for Sleeper {
    fn drop(&mut self) {
        self.0.kill().ok();
        self.0.wait().ok();
    }
}

#[cfg(unix)]
impl Debug<'_> {
    /// The process picker, if it's the modal showing.
    fn process_picker(&mut self) -> Option<Entity<Picker<ProcessPicker>>> {
        let workbench = self.workbench.clone();
        self.cx
            .update(|_, cx| workbench.read(cx).process_picker(cx))
    }

    /// The process picker once it shows its list.
    fn loaded_process_picker(&mut self) -> Entity<Picker<ProcessPicker>> {
        self.until("the process picker's list", |debug| {
            (debug.process_picker()).is_some_and(|picker| {
                picker.read_with(debug.cx, |picker, _| picker.delegate.loaded())
            })
        });
        self.process_picker().unwrap()
    }

    /// The processes the picker shows.
    fn shown_processes(&mut self, picker: &Entity<Picker<ProcessPicker>>) -> Vec<Process> {
        picker.read_with(self.cx, |picker, _| {
            (picker.delegate.shown().into_iter())
                .map(|row| match row {
                    ShownProcess::Process(process) => process,
                    ShownProcess::Empty(text) => panic!("no processes: {text}"),
                })
                .collect()
        })
    }

    /// Picks process `pid` from the picker.
    fn pick(&mut self, picker: &Entity<Picker<ProcessPicker>>, pid: u32) {
        let ix = picker
            .read_with(self.cx, |picker, _| picker.delegate.index_of(pid))
            .unwrap_or_else(|| panic!("process {pid} isn't listed"));
        self.cx.update(|window, cx| {
            picker.update(cx, |picker, cx| picker.confirm(ix, window, cx));
        });
        self.draw();
    }
}
impl Debug<'_> {
    /// The host's ptrace scope reads `scope` from now on.
    fn set_ptrace_scope(&mut self, scope: &'static str) {
        self.cx.update(|_, cx| {
            let mut host = cx.global::<DebugHost>().clone();
            host.ptrace_scope = Arc::new(move || Some(scope.to_owned()));
            set_debug_host(cx, host);
        });
    }
}

/// C1: an attach configuration starts against the fake by its pid: an
/// `attach` request with the pid and the program, none of launch's fields,
/// and the session runs.
#[gpui::test]
fn an_attach_configuration_starts_against_the_fake(cx: &mut gpui::TestAppContext) {
    let mut debug = attaching(cx, |root| spinning(script(root)));
    debug.start("by pid");
    let fake = debug.fake(0);
    debug.wait_state("the attached session running", |state| {
        *state == SessionState::Running
    });
    assert_eq!(fake.commands().iter().filter(|c| *c == "launch").count(), 0);
    let attach = requests(&fake, "attach");
    assert_eq!(attach.len(), 1, "{attach:?}");
    let arguments = &attach[0];
    assert_eq!(arguments["pid"], 4242);
    assert_eq!(arguments["name"], "by pid");
    let program = debug.root.join("target/debug/main");
    assert_eq!(Path::new(arguments["program"].as_str().unwrap()), program);
    for key in ["args", "env", "cwd", "stopOnEntry"] {
        assert!(arguments.get(key).is_none(), "{key} in {arguments}");
    }
    let debugger = debug.debugger();
    let name = debugger.read_with(debug.cx, |debugger, _| {
        debugger.configuration().map(str::to_owned)
    });
    assert_eq!(name.as_deref(), Some("by pid"));
    assert!(debug.toasts().is_empty(), "{:?}", debug.toasts());
}

/// C2: an attach whose pid is a pick, from the launch file and from
/// launch.json's `${command:pickProcess}`, shows the user's processes, this
/// one and other users' left out; picking one attaches to it, and
/// dismissing the picker gives the start up.
#[cfg(unix)]
#[gpui::test]
fn the_picker_lists_the_users_processes(cx: &mut gpui::TestAppContext) {
    let sleeper = Sleeper::spawn();
    let mut debug = attaching(cx, |root| spinning(script(root)));
    debug.start("picked");
    let picker = debug.loaded_process_picker();
    let shown = debug.shown_processes(&picker);
    let listed = shown.iter().find(|process| process.pid == sleeper.pid());
    assert_eq!(
        listed.map(|process| (process.name.as_str(), process.command.as_str())),
        Some(("sleep", "sleep 300")),
        "{shown:#?}"
    );
    assert!(
        !shown
            .iter()
            .any(|process| process.pid == std::process::id())
    );
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::MetadataExt as _;
        let uid = |pid: u32| fs::metadata(format!("/proc/{pid}")).map(|meta| meta.uid());
        let own = fs::metadata("/proc/self").unwrap().uid();
        // A process that ended since is gone from /proc.
        for process in &shown {
            if let Ok(owner) = uid(process.pid) {
                assert_eq!(owner, own, "{process:?} isn't the user's");
            }
        }
        if uid(1).is_ok_and(|owner| owner != own) {
            assert!(!shown.iter().any(|process| process.pid == 1));
        }
    }
    // Nothing starts until a process is picked.
    assert_eq!(debug.state(), None);
    debug.pick(&picker, sleeper.pid());
    assert!(debug.process_picker().is_none());
    let fake = debug.fake(0);
    debug.wait_state("the attached session running", |state| {
        *state == SessionState::Running
    });
    assert_eq!(requests(&fake, "attach")[0]["pid"], sleeper.pid());

    // launch.json's pickProcess picks as well, and attaches by the pid.
    debug.start("picked from launch.json");
    let picker = debug.loaded_process_picker();
    debug.pick(&picker, sleeper.pid());
    let fake = debug.fake(1);
    debug.until("the second attach", |_| {
        !requests(&fake, "attach").is_empty()
    });
    let attach = &requests(&fake, "attach")[0];
    assert_eq!(attach["pid"], sleeper.pid());
    assert!(attach.get("processId").is_none(), "{attach}");

    // Dismissed, the picker gives its start up.
    debug.start("picked");
    let picker = debug.loaded_process_picker();
    debug.cx.update(|window, cx| {
        picker.update(cx, |picker, cx| picker.dismiss(window, cx));
    });
    debug.draw();
    let debugger = debug.debugger();
    let starting = debugger.read_with(debug.cx, |debugger, _| debugger.starting().is_some());
    assert!(!starting);
    assert!(debug.process_picker().is_none());
}

/// C3 (§10): an attach Linux refuses under `ptrace_scope = 1`, which
/// forbids attaching to a process the debugger didn't launch, names
/// `kernel.yama.ptrace_scope`, its value and the process.
#[gpui::test]
fn an_attach_refused_by_ptrace_names_ptrace_scope(cx: &mut gpui::TestAppContext) {
    let mut debug = attaching(cx, |root| Script {
        faults: vec![Fault::new(
            "attach",
            FaultKind::Fail("ptrace(PTRACE_ATTACH, 4242): Operation not permitted".to_owned()),
        )],
        ..script(root)
    });
    debug.set_ptrace_scope("1\n");
    debug.start("by pid");
    debug.fake(0);
    debug.wait_state("the failure", SessionState::is_ended);
    let message = tr!(
        "workbench-debug-attach-ptrace-refused",
        pid = "4242",
        scope = "1"
    )
    .to_string();
    assert!(
        message.contains("process 4242: kernel.yama.ptrace_scope is 1. At 1 a debugger"),
        "{message}"
    );
    debug.until("the toast", |debug| {
        (debug.toasts().iter()).any(|(level, said)| *level == Level::Error && *said == message)
    });
}

/// What an attach refusal is, by the adapter's message and the OS: on
/// Linux any adapter's permission error, as attaching is tracing.
#[test]
fn attach_refusals_are_told_by_their_messages() {
    use crate::debug_session::launch::{Refusal, attach_refusal};
    let python = AdapterSpec::new("debugpy", "python3");
    let native = AdapterSpec::new("lldb-dap", "lldb-dap");
    let scope = || Some("1\n".to_owned());
    assert_eq!(
        attach_refusal("Operation not permitted", &python, HostOs::Linux, 7, scope),
        Some(Refusal::AttachPtrace {
            pid: 7,
            scope: Some("1".to_owned())
        })
    );
    assert_eq!(
        attach_refusal("ptrace failed", &native, HostOs::Linux, 7, || None),
        Some(Refusal::AttachPtrace {
            pid: 7,
            scope: None
        })
    );
    assert_eq!(
        attach_refusal("no such process", &native, HostOs::Linux, 7, scope),
        None
    );
    assert_eq!(
        attach_refusal("missing get-task-allow", &native, HostOs::MacOs, 7, scope),
        Some(Refusal::Signing)
    );
    let unknown = Refusal::AttachPtrace {
        pid: 7,
        scope: None,
    };
    assert_eq!(
        unknown.message(),
        tr!("workbench-debug-attach-ptrace-refused-unknown", pid = "7").to_string()
    );
}

/// Each adapter's attach arguments: its own key for the pid (debugpy's and
/// delve's `processId`, lldb-dap's `pid`), delve's `local` mode, and none
/// of launch's fields; an unpicked pick doesn't resolve.
#[cfg(unix)]
#[test]
fn attach_arguments_name_the_process_by_the_adapters_key() {
    use crate::{
        debug_session::launch,
        launch_defs::{AdapterRef, Cwd, LaunchConfig, Pid, Request, Source, variables::Values},
    };
    use fe_dap::{AdapterTransport, StartRequest};
    use serde_json::Value;
    let root = Path::new("/project");
    let options = |adapter: &str, pid: Option<Pid>| {
        let mut spec = AdapterSpec::new(adapter, "/bin/sh");
        spec.transport = AdapterTransport::Port(1);
        let config = LaunchConfig {
            name: "attach".into(),
            source: Source::File,
            adapter: AdapterRef::Named {
                written: adapter.into(),
                name: Some(adapter.into()),
            },
            request: Request::Attach(pid),
            program: None,
            args: vec!["--ignored".into()],
            cwd: Cwd::At(root.to_owned()),
            env: [("MODE".to_owned(), "fast".to_owned())].into(),
            stop_on_entry: true,
            pre_launch: None,
            console: None,
            adapter_args: Default::default(),
            blockers: Vec::new(),
            ports: Vec::new(),
        };
        launch::session_options(launch::Resolve {
            config,
            root: root.to_owned(),
            values: Values {
                workspace_folder: root.to_owned(),
                ..Values::default()
            },
            program: None,
            specs: vec![spec],
            login: None,
            settings: Default::default(),
            breakpoints: Default::default(),
        })
    };
    let arguments = |adapter: &str| {
        let options = options(adapter, Some(Pid::Id(4242))).unwrap();
        assert_eq!(options.request, StartRequest::Attach);
        Value::Object(options.arguments)
    };
    let debugpy = arguments("debugpy");
    assert_eq!(debugpy["processId"], 4242);
    for key in ["pid", "args", "env", "cwd", "stopOnEntry"] {
        assert!(debugpy.get(key).is_none(), "{key} in {debugpy}");
    }
    let lldb = arguments("lldb-dap");
    assert_eq!(lldb["pid"], 4242);
    assert!(lldb.get("processId").is_none());
    let delve = arguments("delve");
    assert_eq!(delve["processId"], 4242);
    assert_eq!(delve["mode"], "local");
    let unpicked = tr!("workbench-debug-attach-no-process").to_string();
    assert_eq!(options("lldb-dap", Some(Pid::Pick)).unwrap_err(), unpicked);
    assert_eq!(options("lldb-dap", None).unwrap_err(), unpicked);
}
