//! Workspace trust (docs/decisions/lsp-client.md Q7): whether the
//! workbench's root may have language servers, which can run the project's
//! code.
//!
//! The decisions, their file and the root's trust are kiln-shell's
//! ([`kiln_shell::trust`]): each window's [`Workbench`] holds a
//! [`RootTrust`] for its root and emits [`TrustChanged`] when its trust
//! changes. The first time a folder is opened as one (a folder launch, or
//! Open Folder…), the workbench asks whether to trust it, in Tenmoku's
//! words ([`prompt`]). `workbench.trust_folder` and
//! `workbench.untrust_folder` change the root's decision: they're typed,
//! `#[kiln::command]` methods of the workbench (`workbench_commands.rs`)
//! that record it ([`Workbench::set_root_trust`]).
//!
//! The decisions are keyed by a folder's location's text form
//! ([`location_key`]): a local folder's canonical path, as ever, and a
//! remote one's `ssh://` URI, canonical on its host
//! (docs/decisions/j8wvgszah0-remote-development.md § 9). Trust is per
//! folder per host: a remote folder inherits only from its ancestors on
//! its own host, never from a local folder or another host's. Inside a
//! window paths are its host's, so every check of a folder's trust asks
//! with the window's location ([`TrustKeys`], [`Workbench::trust_keys`]):
//! the root's ([`Workbench::root_trusted`]), and a file's folder's, as a
//! notebook kernel's or a language server's marker root's. Connecting to
//! a host trusts none of its folders: a remote root is asked about when
//! first opened, with the host in the question ("Trust the folder app on
//! neon?"). A remote project's own plugins never load, trusted or not
//! (its root is never a plugin's workspace root, and its project
//! extensions aren't read), which the remote prompt says.

use std::path::{Path, PathBuf};

use fe_host::{HostId, ProjectLocation, RemotePath};
use gpui::{App, Context, PromptButton, PromptLevel, SharedString, Window};
use kiln::core::layout::LocationKey;
use kiln_l10n::{text, tr, verbatim};
#[cfg(test)]
pub(crate) use kiln_shell::trust::decide;
use kiln_shell::trust::{RootTrust, TrustHost, TrustPrompt};
pub use kiln_shell::trust::{TrustChanged, set_trust_file};

use crate::{Workbench, workbench::toast::Toast};

/// The key the folder at `location` is kept under, in the trust file and
/// the layouts (and so its backups): a local folder's path, which should
/// be canonical, or a remote one's URI.
pub(crate) fn location_key(location: &ProjectLocation) -> LocationKey {
    match location {
        ProjectLocation::Local(path) => LocationKey::Local(path.clone()),
        remote => LocationKey::Remote(remote.to_string()),
    }
}

/// How a window's folders are keyed for trust: a path in it is a folder on
/// its location's machine, this one's or a host's.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct TrustKeys {
    /// The host the window's paths are on; `None` for this machine.
    host: Option<HostId>,
}

impl TrustKeys {
    /// This machine's folders.
    pub(crate) fn local() -> Self {
        Self::default()
    }

    /// The folders of the machine `location` is on.
    pub(crate) fn of(location: Option<&ProjectLocation>) -> Self {
        match location {
            Some(ProjectLocation::Remote { host, .. }) => Self {
                host: Some(host.clone()),
            },
            _ => Self::local(),
        }
    }

    /// Whether the folders are a remote host's.
    pub(crate) fn is_remote(&self) -> bool {
        self.host.is_some()
    }

    /// The key of `folder`, a path on the window's machine: a local one
    /// as it is, and a host's as its URI. `None` for a host's path that
    /// isn't absolute or holds a NUL, which no host folder's is.
    pub(crate) fn key(&self, folder: &Path) -> Option<LocationKey> {
        let Some(host) = &self.host else {
            return Some(LocationKey::Local(folder.to_owned()));
        };
        let path = RemotePath::new(host_bytes(folder))?;
        Some(location_key(&ProjectLocation::Remote {
            host: host.clone(),
            path,
        }))
    }

    /// The decision recorded for `folder` or its nearest decided ancestor
    /// on its machine, as [`kiln_shell::trust::decided_location`] has it.
    pub(crate) fn decided(&self, folder: &Path, cx: &App) -> Option<bool> {
        kiln_shell::trust::decided_location(&self.key(folder)?, cx)
    }

    /// The decisions as they are now, as [`decided`](Self::decided) gives
    /// them, for a check off the main thread.
    pub(crate) fn decisions(
        &self,
        cx: &App,
    ) -> impl Fn(&Path) -> Option<bool> + Send + Sync + 'static + use<> {
        let decisions = kiln_shell::trust::location_decisions(cx);
        let keys = self.clone();
        move |folder| decisions(&keys.key(folder)?)
    }
}

/// A host path's bytes, as [`crate::root_path`] made the path of them.
fn host_bytes(path: &Path) -> Vec<u8> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt as _;
        path.as_os_str().as_bytes().to_vec()
    }
    // Tests back simulated SSH hosts with local temporary directories.
    // Use the same POSIX spelling as the fixture's SSH URI for drive paths.
    #[cfg(all(test, windows))]
    if path.is_absolute() {
        return crate::tests::ssh_path(dunce::simplified(path)).into_bytes();
    }
    #[cfg(not(unix))]
    path.to_string_lossy().into_owned().into_bytes()
}

/// What the workbench asks the first time a folder is opened as one: a
/// local folder whether its authors are trusted, and a remote one whether
/// to trust that folder on its host, saying what that allows there and
/// that the project's plugins aren't loaded.
pub(crate) fn prompt() -> TrustPrompt {
    TrustPrompt::new(text!("workbench-extensions-trust-question"), |folder| {
        tr!(
            "workbench-extensions-trust-detail",
            folder = folder.display().to_string()
        )
        .into()
    })
    .remote(remote_prompt)
}

/// The question and the detail for the remote folder at `uri`.
fn remote_prompt(uri: &str) -> (String, String) {
    let (host, path) = match ProjectLocation::parse(uri) {
        Ok(ProjectLocation::Remote { host, path }) => (host.to_string(), path),
        // Only a location's text form is asked about.
        _ => return (uri.to_owned(), uri.to_owned()),
    };
    let name = (path.file_name()).map_or_else(
        || path.to_string(),
        |name| String::from_utf8_lossy(name).into_owned(),
    );
    let question = tr!(
        "workbench-extensions-trust-remote-question",
        folder = name,
        host = host.clone()
    );
    let detail = tr!(
        "workbench-extensions-trust-remote-detail",
        folder = path.to_string(),
        host = host,
        plugins = remote_plugins_notice()
    );
    (question.into(), detail.into())
}

/// What a remote window's restricted mode says of its project's plugins,
/// which never load there, trusted or not.
pub(crate) fn remote_plugins_notice() -> String {
    tr!("workbench-extensions-trust-remote-plugins").into()
}

/// Registers the session's decisions unless [`set_trust_file`] came
/// first. Quitting waits for a write under way.
pub(crate) fn init(cx: &mut App) {
    kiln_shell::trust::init(cx);
}

impl TrustHost for Workbench {
    fn root_trust(&mut self) -> &mut RootTrust {
        &mut self.trust
    }

    /// The root's decision settled: Restricted Mode is shown as it is now
    /// ([`Workbench::show_restricted`]). A remote root settled untrusted
    /// (Don't Trust, or remembered so): the restricted-mode notice says
    /// what's off, and that the project's plugins never load in a remote
    /// window, with a Trust Folder button.
    fn root_decided(&mut self, decided: Option<bool>, _: &mut Window, cx: &mut Context<Self>) {
        self.show_restricted(cx);
        let Some(location) = self.location.as_ref().filter(|l| l.is_remote()) else {
            return;
        };
        if decided != Some(false) || !self.trust_keys().is_remote() {
            return;
        }
        let message = restricted_notice(&location.to_string());
        let trust = fe_command::CommandId::parse("workbench.trust_folder")
            .expect("the command's id is valid");
        let toast = Toast::warning(message).action(tr!("workbench-lsp-tasks-trust-folder"), trust);
        self.toasts.update(cx, |layer, cx| layer.push(toast, cx));
    }

    /// The remote root's resolution failed: tried again after a backoff
    /// ([`retry_delay`]) if the host is reachable then. Its link
    /// connecting since the attempt began (when a retry did nothing) or
    /// a failure while connected are both covered so; while it isn't
    /// connected, its connecting retries ([`Self::retry_trust_on_connect`]).
    fn root_unresolved(&mut self, failures: u32, window: &mut Window, cx: &mut Context<Self>) {
        let delay = retry_delay(failures);
        cx.spawn_in(window, async move |workbench, cx| {
            cx.background_executor().timer(delay).await;
            workbench
                .update_in(cx, |workbench, window, cx| {
                    if workbench.host_reachable(cx) {
                        let canonical = workbench.host_canonical(workbench.root.clone());
                        RootTrust::retry(workbench, canonical, window, cx);
                    }
                })
                .ok();
        })
        .detach();
    }

    /// Restricted Mode turned on (`restricted`) or off: shown on the next
    /// frame, and said to a screen reader if the root was already shown
    /// as it was, not as it first resolves ([`Workbench::show_restricted`]).
    fn restricted_changed(&mut self, restricted: bool, _: &mut Window, cx: &mut Context<Self>) {
        let bar = self.status_bar().clone();
        let known =
            bar.read(cx).trust_root().is_some() && bar.read(cx).trust_root() == self.trust.folder();
        self.show_restricted(cx);
        if !known {
            return;
        }
        let said = match restricted {
            true => tr!("workbench-chrome-restricted-on"),
            false => tr!("workbench-chrome-restricted-off"),
        };
        #[cfg(test)]
        bar.update(cx, |bar, _| bar.said_restricted(said.clone()));
        fe_ui::announce(cx, said, fe_ui::Politeness::Polite);
    }
}

/// The command that reviews the root's trust ([`Workbench::manage_trust`]):
/// what the Restricted Mode pill, the tree's shield and the title bar's
/// chip run.
pub(crate) const MANAGE_TRUST: &str = verbatim!("workbench.manage_trust");

/// A root in Restricted Mode, as the status bar's pill, the project tree's
/// shield and the title bar's chip show it: what they say of it is
/// resolved as they draw, so it follows the locale.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Restricted(pub(crate) LocationKey);

impl Restricted {
    /// Its name, to a screen reader, and the pill's text.
    pub(crate) fn label() -> SharedString {
        tr!("workbench-chrome-restricted-label")
    }

    /// What it means, the tooltip and the description: the root's full
    /// path (a remote one's with its host), that its code won't run, and
    /// that activating it reviews its trust.
    pub(crate) fn detail(&self) -> SharedString {
        let uri = match &self.0 {
            LocationKey::Local(path) => {
                let folder = path.display().to_string();
                return tr!("workbench-chrome-restricted-detail", folder = folder);
            }
            LocationKey::Remote(uri) => uri,
        };
        match ProjectLocation::parse(uri) {
            Ok(ProjectLocation::Remote { host, path }) => tr!(
                "workbench-chrome-restricted-detail-remote",
                folder = path.to_string(),
                host = host.to_string()
            ),
            _ => tr!("workbench-chrome-restricted-detail", folder = uri.clone()),
        }
    }
}

/// What Manage Folder Trust… asks of a trusted folder at `folder`: whether
/// to stop trusting it, a remote one's on its host.
fn untrust_prompt(folder: &LocationKey) -> (String, String) {
    let uri = match folder {
        LocationKey::Local(path) => {
            let folder = path.display().to_string();
            let detail = tr!("workbench-extensions-trust-untrust-detail", folder = folder);
            return (
                tr!("workbench-extensions-trust-untrust-question").into(),
                detail.into(),
            );
        }
        LocationKey::Remote(uri) => uri,
    };
    let Ok(ProjectLocation::Remote { host, path }) = ProjectLocation::parse(uri) else {
        let detail = tr!(
            "workbench-extensions-trust-untrust-detail",
            folder = uri.clone()
        );
        return (
            tr!("workbench-extensions-trust-untrust-question").into(),
            detail.into(),
        );
    };
    let name = (path.file_name()).map_or_else(
        || path.to_string(),
        |name| String::from_utf8_lossy(name).into_owned(),
    );
    let question = tr!(
        "workbench-extensions-trust-untrust-remote-question",
        folder = name,
        host = host.to_string()
    );
    let detail = tr!(
        "workbench-extensions-trust-untrust-remote-detail",
        folder = path.to_string(),
        host = host.to_string()
    );
    (question.into(), detail.into())
}

/// How long after its `failures`th failure a remote root's resolution is
/// tried again: half a second, doubling, to at most half a minute.
pub(crate) fn retry_delay(failures: u32) -> std::time::Duration {
    let millis = 500u64.saturating_mul(1 << failures.saturating_sub(1).min(6));
    std::time::Duration::from_millis(millis.min(30_000))
}

/// What a remote window's restricted mode says, for the folder at `uri`:
/// what doesn't start there, and that the project's plugins aren't loaded.
pub(crate) fn restricted_notice(uri: &str) -> String {
    let (folder, host) = match ProjectLocation::parse(uri) {
        Ok(ProjectLocation::Remote { host, path }) => (path.to_string(), host.to_string()),
        _ => (uri.to_owned(), String::new()),
    };
    tr!(
        "workbench-extensions-trust-remote-restricted",
        folder = folder,
        host = host,
        plugins = remote_plugins_notice()
    )
    .into()
}

impl Workbench {
    /// Follows the trust decisions; call once, from `new`.
    pub(crate) fn follow_trust(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        RootTrust::follow(self, window, cx);
    }

    /// How this window's folders are keyed for trust: by its location's
    /// machine. Under test, a remote window switched to this machine's
    /// trust ([`crate::tests::trust_remote_roots_for_test`]) keys them as
    /// local folders.
    pub(crate) fn trust_keys(&self) -> TrustKeys {
        #[cfg(test)]
        if crate::tests::remote_roots_trusted_for_test() {
            return TrustKeys::local();
        }
        TrustKeys::of(self.location.as_ref())
    }

    /// Resolves the trust of a new root, `root`, opened as a folder if
    /// `as_folder` (else as a file's parent), off the main thread; it's
    /// untrusted until then. Then asks about it, if that's due. A remote
    /// root is resolved on its host, so not before the window connects,
    /// and keyed by its URI there.
    pub(crate) fn resolve_trust(
        &mut self,
        root: Option<PathBuf>,
        as_folder: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keys = self.trust_keys();
        if !keys.is_remote() {
            return RootTrust::resolve(self, root, as_folder, window, cx);
        }
        let key = root.as_deref().and_then(|root| keys.key(root));
        let canonical = self.host_canonical(root);
        RootTrust::resolve_location(self, key, as_folder, canonical, window, cx);
        self.retry_trust_on_connect(window, cx);
    }

    /// Resolves a remote root, `root`, on its host: to its canonical path
    /// there, as a URI, or to nothing while the host can't say (the link
    /// is down, say), which leaves it unresolved and so untrusted.
    fn host_canonical(
        &self,
        root: Option<PathBuf>,
    ) -> impl FnOnce(LocationKey) -> Option<LocationKey> + Send + 'static + use<> {
        let (keys, fs) = (self.trust_keys(), self.hosts.fs.clone());
        move |_| keys.key(&fs.canonicalize(&root?).ok()?)
    }

    /// Whether the window's host can answer now: its link is connected, or
    /// it has none (its hosts are this machine's).
    fn host_reachable(&self, cx: &App) -> bool {
        #[cfg(unix)]
        if let Some(ProjectLocation::Remote { host, .. }) = &self.location
            && let Some(link) = crate::remote_window::link_of(host, cx)
        {
            use crate::remote_pill::PillState;
            return matches!(link.read(cx).pill_state(), PillState::Connected { .. });
        }
        let _ = cx;
        true
    }

    /// Has a remote root whose resolution failed resolved again each time
    /// its host's link connects, for as long as it's the root.
    fn retry_trust_on_connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(unix)]
        {
            use crate::remote_pill::PillState;
            let Some(ProjectLocation::Remote { host, .. }) = &self.location else {
                return;
            };
            let Some(link) = crate::remote_window::link_of(host, cx) else {
                return;
            };
            let retrying = cx.observe_in(&link, window, |workbench, link, window, cx| {
                if !matches!(link.read(cx).pill_state(), PillState::Connected { .. }) {
                    return;
                }
                let canonical = workbench.host_canonical(workbench.root.clone());
                RootTrust::retry(workbench, canonical, window, cx);
            });
            self.trust.retry_with(retrying);
        }
        #[cfg(not(unix))]
        let _ = (window, cx);
    }

    /// Whether the root is trusted to start language servers in: true only
    /// once its location is resolved and is `Trusted`, its own decision or
    /// its nearest decided ancestor's (on its own host, for a remote root).
    pub fn root_trusted(&self) -> bool {
        self.trust.trusted()
    }

    /// Shows Restricted Mode as it is now: the status bar's pill and the
    /// project tree's shield while the root is restricted
    /// ([`RootTrust::restricted`]), neither otherwise. The bar keeps the
    /// resolved root it was last told of, so a flip can tell a change from
    /// the root's first resolve.
    pub(crate) fn show_restricted(&mut self, cx: &mut Context<Self>) {
        let folder = self.trust.folder().cloned();
        let shown = self.restricted_root(cx);
        let bar = self.status_bar().clone();
        bar.update(cx, |bar, cx| bar.set_restricted(folder, shown.clone(), cx));
        let panel = self.panel().clone();
        panel.update(cx, |panel, cx| panel.set_restricted(shown, cx));
        // Whether the project file's `lsp` keys are config problems.
        self.sync_config_problems_soon(cx);
        // The title bar's band and chip read it as the bar draws.
        cx.notify();
    }

    /// The resolved root while it's in Restricted Mode
    /// ([`RootTrust::restricted`]), none otherwise: what the status bar's
    /// pill, the tree's shield and the title bar's chip and band show.
    pub(crate) fn restricted_root(&self, cx: &App) -> Option<Restricted> {
        (self.trust.folder().cloned())
            .filter(|_| self.trust.restricted(cx))
            .map(Restricted)
    }

    /// Manage Folder Trust…: asks about the resolved root's trust. In
    /// Restricted Mode, as its first open did, with Trust and Stay
    /// Restricted (and Escape) buttons; trusted, whether to stop, with
    /// Untrust and Keep Trusted (and Escape). The answer is the folder's
    /// own decision, for every window; Stay Restricted, Keep Trusted and
    /// Escape decide nothing. With no root, one not resolved, or the
    /// first-open prompt showing, nothing.
    pub(crate) fn manage_trust(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.trust.asking() {
            return;
        }
        let Some(folder) = self.trust.folder().cloned() else {
            return;
        };
        let trusted = self.trust.trusted();
        if !trusted && !self.trust.restricted(cx) {
            return;
        }
        let ((question, detail), buttons) = match trusted {
            true => (
                untrust_prompt(&folder),
                [
                    PromptButton::ok(tr!("workbench-extensions-trust-manage-untrust")),
                    PromptButton::cancel(tr!("workbench-extensions-trust-manage-keep")),
                ],
            ),
            false => (
                prompt().text(&folder),
                [
                    PromptButton::ok(tr!("workbench-extensions-trust-manage-trust")),
                    PromptButton::cancel(tr!("workbench-extensions-trust-manage-stay")),
                ],
            ),
        };
        let answer = window.prompt(PromptLevel::Warning, &question, Some(&detail), &buttons, cx);
        cx.spawn(async move |_, cx| {
            // Gone without an answer, or the second button: as it was.
            if let Ok(0) = answer.await {
                cx.update(|cx| kiln_shell::trust::decide_location(&folder, !trusted, cx));
            }
        })
        .detach();
    }

    /// Records whether the root's folder is trusted, as Trust This Folder
    /// and Untrust This Folder do, for every window: a remote root's on
    /// its host only. One before the root is resolved applies once it is;
    /// with no root it does nothing.
    pub fn set_root_trust(&mut self, trusted: bool, cx: &mut Context<Self>) {
        RootTrust::set_trusted(self, trusted, cx);
    }
}

#[cfg(test)]
#[path = "trust_tests.rs"]
mod tests;
