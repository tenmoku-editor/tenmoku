// SPDX-License-Identifier: Apache-2.0

//! Restricted mode: a host's root is restricted only while it's resolved,
//! a trust file is set and it isn't `Trusted`, and the host is told each
//! time that flips, wherever the decision behind it was made.

use std::{
    fs,
    path::{Path, PathBuf},
};

use gpui::{
    Context, Entity, EventEmitter, IntoElement, Render, TestAppContext, VisualTestContext, Window,
    div,
};
use kiln_core::{layout::LocationKey, trust::canonical};
use kiln_shell::trust::{self, RootTrust, TrustChanged, TrustHost, TrustPrompt, set_trust_file};

use crate::trust::scratch;

/// A view with a root folder, and each flip it was told of.
struct Host {
    trust: RootTrust,
    flips: Vec<bool>,
    /// The root it moves to as it's next told it's unrestricted.
    reroot: Option<PathBuf>,
}

impl EventEmitter<TrustChanged> for Host {}

impl TrustHost for Host {
    fn root_trust(&mut self) -> &mut RootTrust {
        &mut self.trust
    }

    fn restricted_changed(
        &mut self,
        restricted: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.flips.push(restricted);
        if !restricted && let Some(root) = self.reroot.take() {
            RootTrust::resolve(self, Some(root), false, window, cx);
        }
    }
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

struct Opened {
    host: Entity<Host>,
    cx: VisualTestContext,
}

impl Opened {
    /// A host in a window of its own whose root is `root`, opened as a
    /// folder if `as_folder` (and so asked about if undecided).
    fn new(root: Option<&Path>, as_folder: bool, cx: &mut TestAppContext) -> Self {
        let root = root.map(Path::to_owned);
        let window = cx.add_window(move |window, cx| {
            let prompt = TrustPrompt::new(kiln_l10n::Text::verbatim("Trust it?"), |_| {
                String::new()
            });
            let mut host = Host {
                trust: RootTrust::new(prompt),
                flips: Vec::new(),
                reroot: None,
            };
            RootTrust::follow(&mut host, window, cx);
            RootTrust::resolve(&mut host, root, as_folder, window, cx);
            host
        });
        let host = window.root(cx).unwrap();
        let cx = VisualTestContext::from_window(*window, cx);
        Self { host, cx }
    }

    fn restricted(&mut self) -> bool {
        self.host
            .read_with(&self.cx, |host, cx| host.trust.restricted(cx))
    }

    fn flips(&mut self) -> Vec<bool> {
        self.host.read_with(&self.cx, |host, _| host.flips.clone())
    }

    fn folder(&mut self) -> Option<LocationKey> {
        self.host
            .read_with(&self.cx, |host, _| host.trust.folder().cloned())
    }

    fn asking(&mut self) -> bool {
        self.host.read_with(&self.cx, |host, _| host.trust.asking())
    }

    fn set_trusted(&mut self, trusted: bool) {
        self.host.update(&mut self.cx, |host, cx| {
            RootTrust::set_trusted(host, trusted, cx)
        });
    }

    fn resolve(&mut self, root: &Path) {
        let root = root.to_owned();
        let host = self.host.clone();
        self.cx.update(|window, cx| {
            host.update(cx, |host, cx| {
                RootTrust::resolve(host, Some(root), false, window, cx)
            })
        });
    }
}

#[gpui::test]
fn restricted_only_while_a_resolved_root_is_untrusted_under_a_trust_file(
    cx: &mut TestAppContext,
) {
    cx.update(trust::init);
    let (state, projects) = (scratch("state"), scratch("projects"));
    let (a, trusted, untrusted) = (
        projects.join("a"),
        projects.join("trusted"),
        projects.join("untrusted"),
    );
    for folder in [&a, &trusted.join("sub"), &untrusted] {
        fs::create_dir_all(folder).unwrap();
    }

    // Without a trust file, an undecided root isn't restricted. (Opened
    // as a file's parent, so it isn't asked about once trust is on.)
    let mut unfiled = Opened::new(Some(&a), false, cx);
    cx.run_until_parked();
    assert_eq!(unfiled.folder(), Some(LocationKey::Local(canonical(&a))));
    assert!(!unfiled.restricted());

    // Turning trust on restricts it at once.
    cx.update(|cx| set_trust_file(cx, state.join("trust.toml")));
    cx.run_until_parked();
    assert!(unfiled.restricted());
    assert_eq!(unfiled.flips(), [true]);

    // No root: nothing to restrict.
    let mut rootless = Opened::new(None, true, cx);
    cx.run_until_parked();
    assert!(!rootless.restricted());
    assert_eq!(rootless.folder(), None);

    // Undecided, and opened as a folder: restricted while it's asked about,
    // but not before it resolves.
    let mut asked = Opened::new(Some(&a), true, cx);
    assert!(!asked.restricted(), "not before the root resolves");
    assert_eq!(asked.folder(), None);
    cx.run_until_parked();
    assert!(cx.has_pending_prompt());
    assert!(asked.asking());
    assert!(asked.restricted());
    cx.simulate_prompt_answer("Don't Trust");
    cx.run_until_parked();
    assert!(!asked.asking());
    // Untrusted by its own decision.
    assert!(asked.restricted());

    // Untrusted by its nearest decided ancestor's.
    cx.update(|cx| trust::decide(&canonical(&untrusted), false, cx));
    let mut sub = Opened::new(Some(&untrusted), false, cx);
    cx.run_until_parked();
    assert!(sub.restricted());

    // Trusted by an ancestor: not restricted, nor ever told it was.
    cx.update(|cx| trust::decide(&canonical(&trusted), true, cx));
    let mut under = Opened::new(Some(&trusted.join("sub")), true, cx);
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt());
    assert!(!under.restricted());
    assert!(under.flips().is_empty());
}

#[gpui::test]
fn the_hook_fires_once_per_flip_including_another_windows_decision(cx: &mut TestAppContext) {
    cx.update(trust::init);
    let (state, projects) = (scratch("state"), scratch("projects"));
    cx.update(|cx| set_trust_file(cx, state.join("trust.toml")));
    let (a, b, trusted) = (
        projects.join("a"),
        projects.join("b"),
        projects.join("trusted"),
    );
    for folder in [&a, &b, &trusted] {
        fs::create_dir_all(folder).unwrap();
    }
    cx.update(|cx| trust::decide(&canonical(&trusted), true, cx));

    // Two windows on one undecided folder: each told it's restricted once.
    let mut here = Opened::new(Some(&a), false, cx);
    let mut there = Opened::new(Some(&a), false, cx);
    cx.run_until_parked();
    assert_eq!(here.flips(), [true]);
    assert_eq!(there.flips(), [true]);

    // Trusted in the other window: both lift it, once.
    there.set_trusted(true);
    cx.run_until_parked();
    assert!(!here.restricted());
    assert_eq!(here.flips(), [true, false]);
    assert_eq!(there.flips(), [true, false]);

    // The same decision again flips nothing; the opposite one, from here,
    // restricts both again.
    there.set_trusted(true);
    cx.run_until_parked();
    here.set_trusted(false);
    cx.run_until_parked();
    assert_eq!(here.flips(), [true, false, true]);
    assert_eq!(there.flips(), [true, false, true]);

    // Trusted and untrusted again within one update: each flip is told,
    // in order, to both, though the decisions' observers run once.
    let folder = canonical(&a);
    cx.update(|cx| {
        trust::decide(&folder, true, cx);
        trust::decide(&folder, false, cx);
    });
    cx.run_until_parked();
    assert!(here.restricted());
    assert_eq!(here.flips(), [true, false, true, false, true]);
    assert_eq!(there.flips(), [true, false, true, false, true]);

    // A new root: unrestricted until it resolves, and a trusted one stays
    // so.
    here.resolve(&trusted);
    cx.run_until_parked();
    assert!(!here.restricted());
    assert_eq!(here.flips(), [true, false, true, false, true, false]);
    // Then an undecided one restricts it again.
    here.resolve(&b);
    cx.run_until_parked();
    assert!(here.restricted());
    assert_eq!(here.flips(), [true, false, true, false, true, false, true]);
    assert_eq!(there.flips(), [true, false, true, false, true]);

    // A trusted root resolving in a fresh window is never told.
    let mut fresh = Opened::new(Some(&trusted), false, cx);
    cx.run_until_parked();
    assert!(!fresh.restricted());
    assert!(fresh.flips().is_empty());
}

#[gpui::test]
fn a_flip_the_hook_causes_is_told_after_those_queued(cx: &mut TestAppContext) {
    cx.update(trust::init);
    let (state, projects) = (scratch("state"), scratch("projects"));
    cx.update(|cx| set_trust_file(cx, state.join("trust.toml")));
    let (a, b) = (projects.join("a"), projects.join("b"));
    for folder in [&a, &b] {
        fs::create_dir_all(folder).unwrap();
    }
    let mut opened = Opened::new(Some(&a), false, cx);
    cx.run_until_parked();
    assert_eq!(opened.flips(), [true]);

    // Told it's unrestricted, the host moves to an undecided root, which
    // unrestricts it until it resolves: that flip comes after the queued
    // one back to restricted, so the last told is what's so.
    opened
        .host
        .update(&mut opened.cx, |host, _| host.reroot = Some(b.clone()));
    let folder = canonical(&a);
    cx.update(|cx| {
        trust::decide(&folder, true, cx);
        trust::decide(&folder, false, cx);
    });
    cx.run_until_parked();
    assert_eq!(opened.folder(), Some(LocationKey::Local(canonical(&b))));
    assert!(opened.restricted());
    assert_eq!(opened.flips(), [true, false, true, false, true]);
}
