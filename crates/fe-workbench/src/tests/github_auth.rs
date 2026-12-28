//! GitHub sign-in (`github_auth.rs`): where the token comes from, with a
//! `MemoryStore` for the keychain and a fake `gh` on a `PATH` of the test's
//! own; the window's cached token; and `github.set_token` and
//! `github.clear_token` in a headless window.

use std::sync::Arc;
#[cfg(unix)]
use std::{
    ffi::OsString,
    path::Path,
    time::{Duration, Instant},
};

use futures::FutureExt as _;
use gpui::{Entity, Focusable as _, TestAppContext, VisualTestContext};
#[cfg(unix)]
use kiln::core::secrets::MemoryStore;
use kiln::core::secrets::{Secret, SecretStore};

use super::{CountingStore, draw, run_command, toasts};
use crate::{
    Launch, Workbench,
    github_auth::{
        GhCli, SET_TOKEN, TOKEN_ACCOUNT, TokenOrigin, TokenPrompt, TokenSource, WindowToken,
        invalidate, token,
    },
};

#[cfg(unix)]
use crate::github_auth::{GH_DEADLINE, Token, forget_all, resolve};

/// The keychain service, the app id, as the spec names it.
fn service() -> String {
    fe_config::paths::app_id().reverse_dns
}

/// The token `store` keeps, under the app id and [`TOKEN_ACCOUNT`].
fn stored(store: &CountingStore) -> Option<String> {
    (store.inner.get(&service(), TOKEN_ACCOUNT).unwrap()).map(Secret::into_string)
}

/// Has `store` keep `token`, as if set earlier.
fn keep(store: &CountingStore, token: &str) {
    store.inner.set(&service(), TOKEN_ACCOUNT, token).unwrap();
}

/// A `PATH` holding a fake `gh` that runs `script` (a `sh` script), unless
/// it's `None`: then an empty one, with no `gh`.
#[cfg(unix)]
fn gh_on_path(dir: &Path, script: Option<&str>) -> OsString {
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    if let Some(script) = script {
        let shell = super::posix_sh();
        let shell = shell.display();
        super::executable(&bin.join("gh"), &format!("#!{shell}\n{script}\n"));
    }
    bin.into_os_string()
}

/// A fake `gh` that prints `token`, padded, when asked as Tenmoku asks.
#[cfg(unix)]
fn printing(token: &str) -> String {
    format!(
        "[ \"$*\" = 'auth token --hostname github.com' ] || exit 2\n\
         printf '  %s\\n\\n' '{token}'"
    )
}

/// gh on `path`, on this machine, within `deadline`.
#[cfg(unix)]
fn gh(path: OsString, deadline: Duration) -> GhCli {
    GhCli {
        host: crate::local_hosts().process,
        path: Some(path),
        deadline,
    }
}

fn source(env: &[(&str, &str)], store: Arc<dyn SecretStore>, gh: Option<GhCli>) -> TokenSource {
    TokenSource {
        env: (env.iter())
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect(),
        store,
        gh,
    }
}

#[cfg(unix)]
fn shown(token: Option<Token>) -> Option<(TokenOrigin, String)> {
    token.map(|(origin, secret)| (origin, secret.into_string()))
}

#[cfg(unix)]
#[test]
fn the_environment_beats_the_keychain_which_beats_gh() {
    let dir = tempfile::tempdir().unwrap();
    let path = gh_on_path(dir.path(), Some(&printing("from-gh")));
    let store = Arc::new(CountingStore::default());
    keep(&store, "from-keychain");
    let gh = || Some(gh(path.clone(), GH_DEADLINE));
    let both = [
        ("GITHUB_TOKEN", "from-github-token"),
        ("GH_TOKEN", "from-gh-token"),
    ];
    let cases: [(&[(&str, &str)], _); 3] = [
        (&both, (TokenOrigin::Env("GH_TOKEN"), "from-gh-token")),
        (
            // A blank GH_TOKEN is as good as none.
            &[("GH_TOKEN", "  "), ("GITHUB_TOKEN", " from-github-token\n")],
            (TokenOrigin::Env("GITHUB_TOKEN"), "from-github-token"),
        ),
        (&[], (TokenOrigin::Keychain, "from-keychain")),
    ];
    for (env, (origin, value)) in cases {
        let got = shown(resolve(&source(env, store.clone(), gh())));
        assert_eq!(got, Some((origin, value.to_owned())), "with {env:?}");
    }
    // Only the keychain was read, and only once the environment had none.
    assert_eq!(store.reads(), 1);
    store.inner.delete(&service(), TOKEN_ACCOUNT).unwrap();
    let got = shown(resolve(&source(&[], store.clone(), gh())));
    assert_eq!(got, Some((TokenOrigin::GhCli, "from-gh".to_owned())));
}

/// Without a source set, a test reads nothing: no environment, keychain
/// or gh.
#[gpui::test]
fn under_test_nothing_real_is_read(cx: &mut TestAppContext) {
    let source = cx.update(|cx| TokenSource::of(cx));
    assert!(source.env.is_empty());
    assert!(source.gh.is_none());
    let got = source.store.get(&service(), TOKEN_ACCOUNT).unwrap();
    assert!(got.is_none());
}

/// A headless workbench with `source` as its token source.
fn window(
    cx: &mut TestAppContext,
    source: TokenSource,
) -> (Entity<Workbench>, &mut VisualTestContext) {
    let launch = Launch {
        root: None,
        file: None,
    };
    let (workbench, cx, _) = super::open(cx, launch);
    // An action reaches the app's listeners only from focus within.
    cx.update(|window, cx| {
        cx.set_global(source);
        window.focus(&workbench.focus_handle(cx), cx);
    });
    draw(cx);
    (workbench, cx)
}

/// The window's token, as resolved once the background work has landed.
fn resolved(cx: &mut VisualTestContext) -> Option<WindowToken> {
    let resolving = cx.update(|window, cx| token(window.window_handle().window_id(), cx));
    draw(cx);
    resolving.now_or_never().expect("resolved")
}

/// [`resolved`], where from and its text.
fn window_token(cx: &mut VisualTestContext) -> Option<(TokenOrigin, String)> {
    resolved(cx).map(|token| (token.origin, token.secret.into_string()))
}

#[cfg(unix)]
#[gpui::test]
fn gh_missing_failing_or_slow_gives_no_token_and_no_toast(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let missing = gh_on_path(&dir.path().join("missing"), None);
    let failing = gh_on_path(
        &dir.path().join("failing"),
        Some("echo not-a-token; echo 'not logged in' >&2; exit 1"),
    );
    let slow = gh_on_path(
        &dir.path().join("slow"),
        Some("/bin/sleep 30; echo too-late"),
    );
    let deadline = Duration::from_millis(300);
    let store: Arc<dyn SecretStore> = Arc::new(MemoryStore::new());
    let (workbench, cx) = window(cx, source(&[], store.clone(), None));
    for (name, path) in [("missing", missing), ("failing", failing), ("slow", slow)] {
        let started = Instant::now();
        let gh = Some(gh(path, deadline));
        cx.update(|_, cx| {
            cx.set_global(source(&[], store.clone(), gh));
            forget_all(cx);
        });
        assert_eq!(window_token(cx), None, "assertion: no token with gh {name}");
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "assertion: gh {name} is given up on at its deadline"
        );
        assert_eq!(toasts(&workbench, cx), Vec::<String>::new(), "gh {name}");
    }
}

#[gpui::test]
fn invalidate_after_a_401_resolves_again_once(cx: &mut TestAppContext) {
    let store = Arc::new(CountingStore::default());
    keep(&store, "first");
    let (_workbench, cx) = window(cx, source(&[], store.clone(), None));
    let first = resolved(cx).expect("a token");
    assert_eq!(first.secret.expose(), "first");
    assert_eq!(store.reads(), 1);
    // Kept: the keychain changing under it isn't read again.
    keep(&store, "second");
    assert_eq!(resolved(cx).unwrap().generation, first.generation);
    assert_eq!(store.reads(), 1);

    let refuse = |generation, cx: &mut VisualTestContext| {
        cx.update(|window, cx| invalidate(window.window_handle().window_id(), generation, cx));
    };
    // Two requests refused the first: one resolve.
    refuse(first.generation, cx);
    refuse(first.generation, cx);
    let second = resolved(cx).expect("a token");
    assert_eq!(second.secret.expose(), "second");
    assert_ne!(second.generation, first.generation);
    assert_eq!(store.reads(), 2);
    // A late refusal of the first, once replaced, changes nothing.
    refuse(first.generation, cx);
    assert_eq!(resolved(cx).unwrap().generation, second.generation);
    assert_eq!(store.reads(), 2);
    // The second refused: resolved again.
    refuse(second.generation, cx);
    assert_ne!(resolved(cx).unwrap().generation, second.generation);
    assert_eq!(store.reads(), 3);
}

/// The modal layer's token prompt, if it shows.
fn prompt(
    workbench: &Entity<Workbench>,
    cx: &mut VisualTestContext,
) -> Option<Entity<TokenPrompt>> {
    workbench.read_with(cx, |workbench, cx| {
        let layer = workbench.shell().read(cx).modals().read(cx);
        (layer.modal() == Some(SET_TOKEN)).then(|| {
            let view = layer.modal_view().unwrap().clone();
            view.downcast::<TokenPrompt>().unwrap()
        })
    })
}

#[gpui::test]
fn set_token_keeps_the_trimmed_text_in_the_keychain(cx: &mut TestAppContext) {
    let store = Arc::new(CountingStore::default());
    let (workbench, cx) = window(cx, source(&[], store.clone(), None));
    assert_eq!(window_token(cx), None);

    run_command("github.set_token", cx);
    let shown = prompt(&workbench, cx).expect("assertion: the token prompt shows");
    assert!(
        cx.read(|cx| shown.read(cx).is_masked(cx)),
        "assertion: masked"
    );
    cx.simulate_input("  ghp_typed \t");
    draw(cx);
    assert_eq!(cx.read(|cx| shown.read(cx).typed(cx)), "  ghp_typed \t");
    cx.simulate_keystrokes("enter");
    draw(cx);

    assert_eq!(stored(&store).as_deref(), Some("ghp_typed"));
    assert_eq!(
        cx.read(|cx| shown.read(cx).typed(cx)),
        "",
        "assertion: cleared"
    );
    assert!(prompt(&workbench, cx).is_none(), "assertion: it closed");
    // The window's token is resolved again, from the keychain.
    let kept = Some((TokenOrigin::Keychain, "ghp_typed".to_owned()));
    assert_eq!(window_token(cx), kept);
    assert_eq!(
        toasts(&workbench, cx),
        ["GitHub token saved in the system keychain."]
    );

    // Escape keeps nothing, and empties the field too.
    run_command("github.set_token", cx);
    let shown = prompt(&workbench, cx).expect("assertion: the token prompt shows again");
    cx.simulate_input("ghp_other");
    draw(cx);
    cx.simulate_keystrokes("escape");
    draw(cx);
    assert!(
        prompt(&workbench, cx).is_none(),
        "assertion: Escape closed it"
    );
    assert_eq!(
        cx.read(|cx| shown.read(cx).typed(cx)),
        "",
        "assertion: cleared"
    );
    assert_eq!(stored(&store).as_deref(), Some("ghp_typed"));
}

#[cfg(unix)]
#[gpui::test]
fn clear_token_deletes_the_entry_and_gh_gives_the_token(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = gh_on_path(dir.path(), Some(&printing("from-gh")));
    let store = Arc::new(CountingStore::default());
    keep(&store, "from-keychain");
    let gh = Some(gh(path, GH_DEADLINE));
    let (workbench, cx) = window(cx, source(&[], store.clone(), gh));
    let kept = Some((TokenOrigin::Keychain, "from-keychain".to_owned()));
    assert_eq!(window_token(cx), kept);

    run_command("github.clear_token", cx);
    assert_eq!(stored(&store), None);
    let from_gh = Some((TokenOrigin::GhCli, "from-gh".to_owned()));
    assert_eq!(window_token(cx), from_gh);
    assert_eq!(
        toasts(&workbench, cx),
        ["GitHub token removed from the system keychain."]
    );
}

/// Another headless workbench, beside the first, focused.
fn another_window(cx: &mut VisualTestContext) -> (Entity<Workbench>, VisualTestContext) {
    let window = cx.add_window(|window, cx| {
        let launch = Launch {
            root: None,
            file: None,
        };
        let theme = fe_gpui::EditorTheme::default_dark(cx);
        let settings = fe_gpui::EditorSettings::default();
        Workbench::new(launch, theme, settings, window, cx)
    });
    let workbench = window.root(cx).unwrap();
    let mut vcx = VisualTestContext::from_window(window.into(), cx);
    vcx.update(|window, cx| window.focus(&workbench.focus_handle(cx), cx));
    draw(&mut vcx);
    (workbench, vcx)
}

/// Opens `workbench`'s token prompt and types `text` in it.
fn type_token(workbench: &Entity<Workbench>, text: &str, cx: &mut VisualTestContext) {
    run_command("github.set_token", cx);
    assert!(
        prompt(workbench, cx).is_some(),
        "assertion: the prompt shows"
    );
    cx.simulate_input(text);
    draw(cx);
}

/// Enter in the prompt, with nothing run after: its write waits.
fn press_enter(cx: &mut VisualTestContext) {
    let enter = gpui::Keystroke::parse("enter").unwrap();
    cx.update(|window, cx| window.dispatch_keystroke(enter, cx));
}

/// `github.clear_token`, with nothing run after: its write waits.
fn clear_now(cx: &mut VisualTestContext) {
    let context = fe_command::ContextStack::new().with(fe_command::ContextFrame::new("workbench"));
    let invocation = fe_command::Invocation::of("github.clear_token").unwrap();
    let run = fe_gpui::commands::RunCommand(invocation.context(context));
    cx.update(|window, cx| window.dispatch_action(Box::new(run), cx));
}

/// Set and Clear write the one entry in the order asked, from either
/// window, however their background work is scheduled.
#[gpui::test]
fn writes_from_two_windows_are_made_in_the_order_asked(cx: &mut TestAppContext) {
    let store = Arc::new(CountingStore::default());
    let (first, cx) = window(cx, source(&[], store.clone(), None));
    let (second, mut other) = another_window(cx);

    // Set, then Clear from the other window: cleared.
    type_token(&first, "ghp_a", cx);
    press_enter(cx);
    clear_now(&mut other);
    draw(cx);
    assert_eq!(stored(&store), None);

    // Clear, then Set: set.
    type_token(&first, "ghp_b", cx);
    clear_now(&mut other);
    press_enter(cx);
    draw(cx);
    assert_eq!(stored(&store).as_deref(), Some("ghp_b"));

    // Two saves, one in each window: the later kept.
    type_token(&first, "ghp_c", cx);
    type_token(&second, "ghp_d", &mut other);
    press_enter(cx);
    press_enter(&mut other);
    draw(cx);
    assert_eq!(stored(&store).as_deref(), Some("ghp_d"));
    let writes = [
        "set ghp_a",
        "delete",
        "delete",
        "set ghp_b",
        "set ghp_c",
        "set ghp_d",
    ];
    assert_eq!(store.writes(), writes);
}
