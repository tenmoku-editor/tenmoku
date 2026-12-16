//! A remote connect's ssh prompts in the sign-in modal (remote-development
//! design § 2.5): titled with the host, ssh's text verbatim, Connect
//! answering `yes` to a host it doesn't know. The "ssh" here asks through
//! the connect's own askpass; its helper is a script that writes down the
//! socket it's given, which the transport then asks on as the helper would.

#![cfg(unix)]

use std::{
    ffi::OsStr,
    io,
    net::Shutdown,
    os::{fd::OwnedFd, unix::net::UnixStream},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, mpsc},
};

use fe_git::{Askpass, askpass::Session};
use fe_remote_client::{ConnectError, Connector, Link, RemoteTransport, ServerSource};
use fe_ui::Role;
use gpui::{Entity, KeyUpEvent, Keystroke, Modifiers, TestAppContext, VisualTestContext};

use super::remote_window::{HOST_ROOT, app, choose, draw, neon, open_window};
use crate::{
    Dial, PillAction, PillState, Workbench,
    git_askpass::{CredentialPrompt, GIT_ASKPASS, prompts},
    notebook_tests::until,
    remote_window::{RemoteLink, dial_on_a_thread, link_of},
};

const PASSPHRASE: &str = "Enter passphrase for key '/Users/me/.ssh/id_ed25519': ";

/// As OpenSSH words it.
const UNKNOWN_HOST: &str = "The authenticity of host 'neon (100.64.0.7)' can't be established.
ED25519 key fingerprint is SHA256:p2QAMXNIC1TJYWeIOttrVc98/R1BUFWu3/LiyKgUfQM.
This key is not known by any other names.
Are you sure you want to continue connecting (yes/no/[fingerprint])? ";

/// An "ssh" that asks `prompt`, tells what it's answered, and fails: an
/// unknown host declined, as ssh words it, else a lost connection.
struct Asking {
    prompt: &'static str,
    /// Where the askpass's helper writes its socket's path.
    asked: PathBuf,
    answered: mpsc::Sender<Option<String>>,
}

impl RemoteTransport for Asking {
    fn spawn(&self, _: &[&OsStr], askpass: &Askpass) -> io::Result<Link> {
        let session = Session::start(askpass, "neon")?;
        Command::new(session.script()).arg(self.prompt).status()?;
        let socket = PathBuf::from(std::fs::read_to_string(&self.asked)?);
        let answer = fe_git::askpass::ask(&socket, self.prompt);
        let said = match answer {
            Some(_) => "Connection closed",
            None => "Host key verification failed.",
        };
        let _ = self.answered.send(answer);
        let (ours, theirs) = UnixStream::pair()?;
        let child = Command::new("sh")
            .args(["-c", &format!("echo '{said}' >&2; exit 255")])
            .stdin(OwnedFd::from(theirs.try_clone()?))
            .stdout(OwnedFd::from(theirs))
            .stderr(Stdio::piped())
            .spawn()?;
        let cut = ours.try_clone()?;
        Ok(Link {
            reader: Box::new(ours.try_clone()?),
            writer: Box::new(ours),
            child,
            keep: Some(Box::new(session)),
            cut: Some(Box::new(move || {
                let _ = cut.shutdown(Shutdown::Both);
            })),
        })
    }

    fn describe(&self) -> String {
        "ssh neon".into()
    }
}

/// A window on neon whose connects go through an ssh asking `prompt`.
struct Window {
    workbench: Entity<Workbench>,
    link: Entity<RemoteLink>,
    answered: mpsc::Receiver<Option<String>>,
    _dir: tempfile::TempDir,
}

/// Opens the window, which connects, and waits for the prompt.
fn window(prompt: &'static str, cx: &mut TestAppContext) -> (Window, VisualTestContext) {
    app(cx);
    let dir = tempfile::tempdir().unwrap();
    let asked = dir.path().join("asked");
    let helper = dir.path().join("helper");
    let script = format!("printf '%s' \"$1\" > '{}'\nexit 1", asked.display());
    fe_test_support::executable_script(&helper, &script);
    let (answered, answers) = mpsc::channel();
    let transport = Arc::new(Asking {
        prompt,
        asked,
        answered,
    });
    cx.update(|cx| {
        let helper = vec![helper.into()];
        crate::git_askpass::set_git_askpass(cx, helper, dir.path().join("askpass"));
        dial_on_a_thread(cx);
        crate::set_dialer(
            cx,
            Arc::new(move |dial: Dial| {
                let connector = Connector {
                    transport: transport.clone(),
                    host: "neon".into(),
                    location: fe_remote_proto::Location {
                        destination: "neon".into(),
                        path: fe_remote_proto::PathBytes(HOST_ROOT.as_bytes().to_vec()),
                    },
                    source: ServerSource::NoRelease,
                    mux: fe_remote_proto::Config::default(),
                    sign_in: dial.sign_in.expect("the window's sign-in"),
                };
                connector.connect_until(&dial.cancel, |_| {})
            }),
        );
    });
    let handle = cx.update(|cx| open_window(neon(Path::new(HOST_ROOT)), cx));
    let workbench = handle.root(cx).unwrap();
    let mut vcx = VisualTestContext::from_window(handle.into(), cx);
    let host = fe_host::HostId::ssh("neon").unwrap();
    let link = vcx.update(|_, cx| link_of(&host, cx)).unwrap();
    let window = Window {
        workbench,
        link,
        answered: answers,
        _dir: dir,
    };
    window.asking(&mut vcx);
    (window, vcx)
}

impl Window {
    /// Waits for the connect's prompt.
    fn asking(&self, cx: &mut VisualTestContext) {
        until(cx, "the prompt", |cx| {
            self.shows(cx) && self.state(cx) == PillState::NeedsSignIn
        });
        draw(cx);
    }

    fn prompt(&self, cx: &mut VisualTestContext) -> Entity<CredentialPrompt> {
        cx.update(|_, cx| prompts(cx).0).expect("a prompt")
    }

    fn shows(&self, cx: &mut VisualTestContext) -> bool {
        self.workbench.read_with(cx, |workbench, cx| {
            workbench.shell().read(cx).modals().read(cx).modal() == Some(GIT_ASKPASS)
        })
    }

    fn state(&self, cx: &mut VisualTestContext) -> PillState {
        self.link.read_with(cx, |link, _| link.pill_state())
    }

    /// What ssh was answered, once the connect it fails has ended.
    fn end(&self, cx: &mut VisualTestContext) -> Option<String> {
        until(cx, "the connect to end", |cx| {
            self.state(cx) == PillState::Disconnected
        });
        self.answered.try_recv().expect("ssh was answered")
    }
}

/// The role and name of each node drawn.
fn nodes(cx: &mut VisualTestContext) -> Vec<(Role, String)> {
    cx.update(|_, cx| cx.refresh_windows());
    draw(cx);
    cx.update(|window, cx| fe_ui::nodes(window, cx))
        .into_iter()
        .map(|node| (node.role, node.label.to_string()))
        .collect()
}

fn has(nodes: &[(Role, String)], role: Role, name: &str) -> bool {
    nodes.iter().any(|(r, n)| *r == role && n == name)
}

fn click(selector: &'static str, cx: &mut VisualTestContext) {
    let bounds = cx.debug_bounds(selector).expect(selector);
    cx.simulate_click(bounds.center(), Modifiers::none());
}

#[gpui::test]
fn a_passphrase_prompt_names_the_host(cx: &mut TestAppContext) {
    let (window, mut vcx) = window(PASSPHRASE, cx);
    let cx = &mut vcx;

    let drawn = nodes(cx);
    assert!(has(&drawn, Role::Dialog, "Sign in to neon"), "{drawn:?}");
    assert!(has(&drawn, Role::Heading, "Sign in to neon"), "{drawn:?}");
    assert!(cx.debug_bounds("ssh-sign-in-title").is_some());
    assert!(has(&drawn, Role::Label, PASSPHRASE.trim()), "{drawn:?}");
    assert!(has(&drawn, Role::Button, "OK"), "{drawn:?}");
    assert!(has(&drawn, Role::Button, "Cancel"), "{drawn:?}");
    window.prompt(cx).read_with(cx, |prompt, cx| {
        assert!(prompt.is_masked(cx));
        assert_eq!(prompt.host_text(cx), None);
    });

    cx.simulate_input("s3cret");
    click("ssh-sign-in-confirm", cx);
    assert_eq!(window.end(cx).as_deref(), Some("s3cret"));
    assert!(!window.shows(cx));
}

#[gpui::test]
fn an_unknown_host_asks_to_connect(cx: &mut TestAppContext) {
    let (window, mut vcx) = window(UNKNOWN_HOST, cx);
    let cx = &mut vcx;

    let drawn = nodes(cx);
    assert!(has(&drawn, Role::Dialog, "Unknown host: neon"), "{drawn:?}");
    assert!(
        has(&drawn, Role::Heading, "Unknown host: neon"),
        "{drawn:?}"
    );
    assert!(cx.debug_bounds("ssh-sign-in-title").is_some());
    assert!(has(&drawn, Role::Label, "ssh's message"), "{drawn:?}");
    assert!(has(&drawn, Role::Button, "Connect"), "{drawn:?}");
    assert!(has(&drawn, Role::Button, "Cancel"), "{drawn:?}");
    assert!(!drawn.iter().any(|(role, _)| *role == Role::PasswordInput));
    let prompt = window.prompt(cx);
    let text = prompt.read_with(cx, |prompt, cx| prompt.host_text(cx));
    assert_eq!(text.as_deref(), Some(UNKNOWN_HOST.trim()));

    // Enter alone accepts nothing.
    cx.simulate_keystrokes("enter");
    draw(cx);
    assert!(window.shows(cx));
    assert!(window.answered.try_recv().is_err());

    click("ssh-sign-in-confirm", cx);
    assert_eq!(window.end(cx).as_deref(), Some("yes"));

    choose(&window.workbench, PillAction::Reconnect, cx);
    window.asking(cx);
    click("ssh-sign-in-cancel", cx);
    assert_eq!(window.end(cx), None);
    assert!(!window.shows(cx));
    let refused = ConnectError::SignIn {
        host: "neon".into(),
    };
    let log = window.link.read_with(cx, |link, _| link.log());
    assert!(log.contains(&refused.to_string()), "{log}");
}

#[gpui::test]
fn tab_reaches_the_buttons(cx: &mut TestAppContext) {
    let (window, mut vcx) = window(UNKNOWN_HOST, cx);
    let cx = &mut vcx;

    // Cancel, then Connect.
    cx.simulate_keystrokes("tab tab");
    draw(cx);
    assert!(window.shows(cx));
    cx.simulate_keystrokes("enter");
    // A button's click from the keyboard is on the key's release.
    cx.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse("enter").unwrap(),
    });
    assert_eq!(window.end(cx).as_deref(), Some("yes"));
}

#[gpui::test]
fn escape_in_the_selected_text_cancels(cx: &mut TestAppContext) {
    let (window, mut vcx) = window(UNKNOWN_HOST, cx);
    let cx = &mut vcx;

    // A press in the text, to select from it, keeps the prompt.
    click("ssh-sign-in-message", cx);
    draw(cx);
    assert!(window.shows(cx));
    cx.simulate_keystrokes("escape");
    assert_eq!(window.end(cx), None);
}
