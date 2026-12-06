//! Install from File or Folder over an installed plugin: a different build
//! forgets its grants, so it asks as a new plugin, an identical one keeps
//! them; the prompt says so, and a registry-verified plugin replaced by one
//! that isn't loses its secrets, identical component or not, never its data. And a registry listing
//! overtaken by a modal opens no picker.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use fe_command::{
    ContextFrame, ContextStack, Invocation,
    capability::{Capability, Grants},
};
use fe_gpui::commands::RunCommand;
use fe_registry::plugins::PluginEntry;
use futures::{FutureExt as _, channel::oneshot};
use gpui::{App, AppContext as _, Entity, TestAppContext, VisualTestContext};
use kiln::core::{ExtensionSet, secrets::MemoryStore, secrets::SecretStore};
use kiln_plugin::{
    grants::{Decision, GrantStore, Prompt, evaluate},
    secrets::PluginSecrets,
};
use tempfile::TempDir;

use super::toasts;
use crate::{
    GRANTS_FILE, PluginAsk, PluginState, SECRETS_INDEX_FILE, Workbench,
    extension_install::{REGISTRY_MARKER, check_api, install_extension},
    pending_plugin_grants,
    plugin_host::{PluginHost, set_preview},
    plugin_manage::set_stores,
    plugin_states, set_plugin_dirs, set_plugin_extensions,
    test_support_window::registry_window,
};

/// Registers commands; asks for `commands`.
const COMMANDS: &str =
    include_str!("../../../../kiln/crates/kiln-plugin/tests/fixtures/commands.wat");

const ID: &str = "acme.tool";

fn asked() -> Grants {
    std::iter::once(Capability::parse("commands").unwrap()).collect()
}

/// The plugin's folder at `dir`, at `version`, its component `wasm`.
fn source(dir: &Path, version: &str, wasm: &str) -> PathBuf {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join("plugin.wasm"), wasm).unwrap();
    fs::write(
        dir.join("extension.toml"),
        format!(
            "id = \"{ID}\"\nname = \"Tool\"\nversion = \"{version}\"\nlicense = \"MIT\"\n\n\
             [engine]\ntenmoku = \"1.1\"\n\n\
             [contributes.plugin]\nwasm = \"plugin.wasm\"\ncapabilities = [\"commands\"]\n"
        ),
    )
    .unwrap();
    dir.to_owned()
}

/// A plugin installed and granted, with a secret and a data file.
struct Fixture {
    dir: TempDir,
    extensions: PathBuf,
    keychain: Arc<MemoryStore>,
}

impl Fixture {
    fn new() -> Self {
        let dir = TempDir::new().unwrap();
        let extensions = dir.path().canonicalize().unwrap().join("extensions");
        let first = source(&dir.path().join("first"), "1.0.0", COMMANDS);
        install_extension(&first, &extensions).unwrap();
        let fixture = Self {
            dir,
            extensions,
            keychain: Arc::default(),
        };
        (fixture.grants())
            .grant(ID, (1, 0, 0), &asked(), &[], false)
            .unwrap();
        fixture.secrets().set("token", "s3cret").unwrap();
        fs::create_dir_all(fixture.data().parent().unwrap()).unwrap();
        fs::write(fixture.data(), "kept").unwrap();
        fixture
    }

    fn state(&self) -> PathBuf {
        self.dir.path().join("state")
    }

    fn grants(&self) -> GrantStore {
        GrantStore::new(self.state().join(GRANTS_FILE))
    }

    fn secrets(&self) -> PluginSecrets {
        let keychain: Arc<dyn SecretStore> = self.keychain.clone();
        let service = fe_config::paths::app_id().reverse_dns;
        PluginSecrets::new(keychain, service, ID, self.state().join(SECRETS_INDEX_FILE))
    }

    fn data(&self) -> PathBuf {
        self.state().join("plugin-data").join(ID).join("file")
    }

    fn installed(&self) -> PathBuf {
        self.extensions.join(ID)
    }

    fn mark_verified(&self) {
        fs::write(self.installed().join(REGISTRY_MARKER), "0\n").unwrap();
    }

    /// A window installing into the fixture's directories.
    fn window<'a>(
        &self,
        cx: &'a mut TestAppContext,
    ) -> (Entity<Workbench>, &'a mut VisualTestContext) {
        let (state, keychain) = (self.state(), self.keychain.clone());
        let (workbench, vcx) = registry_window(cx, &self.extensions);
        vcx.update(|_, cx| set_stores(cx, state, keychain));
        (workbench, vcx)
    }
}

/// Installs the folder `source` through the command, up to the replace
/// prompt, and gives its detail.
fn replace(workbench: &Entity<Workbench>, vcx: &mut VisualTestContext, source: &Path) -> String {
    workbench.update_in(vcx, |workbench, window, cx| {
        workbench.install_extension(window, cx)
    });
    vcx.run_until_parked();
    let source = source.to_owned();
    vcx.simulate_path_prompt_response(move |_| Some(vec![source]));
    vcx.run_until_parked();
    vcx.pending_prompt().expect("the replace prompt").1
}

/// Runs until `done`: plugins load and stop on their own threads.
fn until(vcx: &mut VisualTestContext, what: &str, done: impl Fn(&App) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        vcx.run_until_parked();
        if vcx.update(|_, cx| done(cx)) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The plugins as a rescan of `extensions` finds them.
fn rescan(vcx: &mut VisualTestContext, extensions: &Path) {
    let set = ExtensionSet::discover(extensions, &check_api(Vec::new()));
    vcx.update(|_, cx| set_plugin_extensions(cx, &set));
    vcx.run_until_parked();
}

fn running(cx: &App) -> bool {
    (plugin_states(cx).iter()).any(|info| info.state == PluginState::Running)
}

#[gpui::test]
fn a_different_build_forgets_the_grants_and_asks_as_a_new_plugin(cx: &mut TestAppContext) {
    let fixture = Fixture::new();
    let (workbench, vcx) = fixture.window(cx);
    let (state, cache) = (fixture.state(), fixture.dir.path().join("cache"));
    vcx.update(|_, cx| {
        // The test platform answers prompts, not kiln-ui's in-window one.
        cx.reset_prompt_builder();
        set_plugin_dirs(cx, state, cache);
        set_preview(cx, true);
        cx.global_mut::<PluginHost>().limits.call_deadline = Duration::from_secs(30);
    });
    rescan(vcx, &fixture.extensions);
    until(vcx, "the plugin to run", running);
    let build = format!("{COMMANDS}\n;; another build\n");
    let second = source(&fixture.dir.path().join("second"), "1.0.0", &build);

    let detail = replace(&workbench, vcx, &second);
    assert!(
        detail.contains("The plugin will ask for its permissions again."),
        "{detail}"
    );
    assert!(!detail.contains("verified by the registry"), "{detail}");
    vcx.simulate_prompt_answer("Replace");
    let installed = fixture.installed();
    until(vcx, "the replacement", |_| {
        fs::read_to_string(installed.join("plugin.wasm")).is_ok_and(|wasm| wasm == build)
    });
    let record = fixture.grants().get(ID).unwrap();
    assert_eq!(record, None);
    assert_eq!(
        evaluate(record.as_ref(), &asked()),
        Decision::Prompt(Prompt::NewPlugin)
    );
    rescan(vcx, &fixture.extensions);
    until(vcx, "the new plugin to ask", |cx| {
        !running(cx)
            && (pending_plugin_grants(cx).iter())
                .any(|pending| pending.id == ID && pending.ask == PluginAsk::Install)
    });
    // Not verified before, so its secrets stay, and its data.
    assert_eq!(fixture.secrets().names().unwrap(), ["token"]);
    assert_eq!(fs::read_to_string(fixture.data()).unwrap(), "kept");
}

#[gpui::test]
fn an_identical_package_keeps_the_grants(cx: &mut TestAppContext) {
    let fixture = Fixture::new();
    let before = fixture.grants().get(ID).unwrap();
    assert!(before.is_some());
    let (workbench, vcx) = fixture.window(cx);
    let same = source(&fixture.dir.path().join("same"), "1.0.0", COMMANDS);

    let detail = replace(&workbench, vcx, &same);
    assert!(!detail.contains("permissions again"), "{detail}");
    assert!(!detail.contains("secrets"), "{detail}");
    vcx.simulate_prompt_answer("Replace");
    vcx.run_until_parked();
    assert_eq!(fixture.grants().get(ID).unwrap(), before);
    assert_eq!(fixture.secrets().names().unwrap(), ["token"]);
    assert_eq!(toasts(&workbench, vcx), ["Installed Tool 1.0.0"]);
}

#[gpui::test]
fn a_verified_plugin_replaced_by_an_unverified_one_loses_its_secrets(cx: &mut TestAppContext) {
    let fixture = Fixture::new();
    fixture.mark_verified();
    let (workbench, vcx) = fixture.window(cx);
    let build = format!("{COMMANDS}\n;; another publisher\n");
    let second = source(&fixture.dir.path().join("second"), "2.0.0", &build);

    let detail = replace(&workbench, vcx, &second);
    assert!(
        detail.contains(
            "The installed Tool was verified by the registry and this one isn't. \
             Its stored secrets are deleted."
        ),
        "{detail}"
    );
    assert!(detail.contains("permissions again"), "{detail}");

    // Cancelled, nothing is touched.
    vcx.simulate_prompt_answer("Cancel");
    vcx.run_until_parked();
    assert!(fixture.grants().get(ID).unwrap().is_some());
    assert_eq!(
        fixture.secrets().get("token").unwrap().as_deref(),
        Some("s3cret")
    );

    replace(&workbench, vcx, &second);
    vcx.simulate_prompt_answer("Replace");
    vcx.run_until_parked();
    assert_eq!(
        fs::read_to_string(fixture.installed().join("plugin.wasm")).unwrap(),
        build
    );
    assert_eq!(fixture.grants().get(ID).unwrap(), None);
    assert_eq!(fixture.secrets().get("token").unwrap(), None);
    assert_eq!(fixture.secrets().names().unwrap(), Vec::<String>::new());
    assert_eq!(fs::read_to_string(fixture.data()).unwrap(), "kept");
}

#[gpui::test]
fn an_identical_unverified_package_loses_the_secrets_but_keeps_the_grants(cx: &mut TestAppContext) {
    let fixture = Fixture::new();
    fixture.mark_verified();
    let before = fixture.grants().get(ID).unwrap();
    let (workbench, vcx) = fixture.window(cx);
    let same = source(&fixture.dir.path().join("same"), "1.0.0", COMMANDS);

    let detail = replace(&workbench, vcx, &same);
    assert!(
        detail.contains("Its stored secrets are deleted."),
        "{detail}"
    );
    assert!(!detail.contains("permissions again"), "{detail}");
    vcx.simulate_prompt_answer("Replace");
    vcx.run_until_parked();
    // Placed: the old one's marker went with its folder.
    assert!(!fixture.installed().join(REGISTRY_MARKER).exists());
    assert_eq!(fixture.grants().get(ID).unwrap(), before);
    assert_eq!(fixture.secrets().names().unwrap(), Vec::<String>::new());
    assert_eq!(fixture.secrets().get("token").unwrap(), None);
    assert_eq!(fs::read_to_string(fixture.data()).unwrap(), "kept");
    assert_eq!(toasts(&workbench, vcx), ["Installed Tool 1.0.0"]);
}

fn dispatch(id: &str, vcx: &mut VisualTestContext) {
    let run = RunCommand(
        Invocation::of(id)
            .unwrap()
            .context(ContextStack::new().with(ContextFrame::new("workbench"))),
    );
    vcx.update(|window, cx| window.dispatch_action(Box::new(run), cx));
    vcx.run_until_parked();
}

#[gpui::test]
fn a_registry_listing_overtaken_by_a_modal_opens_no_picker(cx: &mut TestAppContext) {
    let extensions = TempDir::new().unwrap();
    let (workbench, vcx) = registry_window(cx, extensions.path());
    let entry = PluginEntry {
        id: ID.into(),
        name: "Tool".into(),
        version: "1.0.0".into(),
        api_minor: 1,
        license: "MIT".into(),
        file: "tool.zip".into(),
        sha256: "0".repeat(64),
        size: 1,
        entries: 1,
        capabilities: Vec::new(),
        description: None,
    };
    // Each listing asked for waits until the test sends it.
    let (asked, listings) = std::sync::mpsc::channel::<oneshot::Sender<()>>();
    vcx.update(|_, cx| {
        let listing = |_: &str, _: &mut App| panic!("nothing is picked");
        let all = move |cx: &mut App| {
            let (send, sent) = oneshot::channel();
            asked.send(send).unwrap();
            let entry = entry.clone();
            let listed = sent.map(move |_| Ok(vec![entry]));
            cx.background_spawn(listed)
        };
        let install =
            |_: &PluginEntry, _: PathBuf, _: Vec<String>, _: &mut App| panic!("nothing installs");
        Workbench::set_plugin_registry(cx, listing, all, install);
    });
    let command = "workbench.install_plugin_from_registry";
    let picker_shown = |vcx: &mut VisualTestContext| {
        workbench.read_with(vcx, |workbench, cx| workbench.registry_picker(cx).is_some())
    };
    let modal = |vcx: &mut VisualTestContext| {
        workbench.read_with(vcx, |workbench, cx| workbench.shell().read(cx).modal(cx))
    };

    // A palette opened meanwhile stays.
    dispatch(command, vcx);
    let first = listings.try_recv().expect("listing");
    dispatch("workbench.show_extensions", vcx);
    let palette = modal(vcx);
    assert!(palette.is_some());
    first.send(()).ok();
    vcx.run_until_parked();
    assert_eq!(modal(vcx), palette);

    // One open when asked, dismissed meanwhile: nothing opens.
    dispatch(command, vcx);
    let second = listings.try_recv().expect("listing");
    vcx.simulate_keystrokes("escape");
    vcx.run_until_parked();
    assert_eq!(modal(vcx), None);
    second.send(()).ok();
    vcx.run_until_parked();
    assert!(!picker_shown(vcx));

    // Asked again, only the later one's answer counts.
    dispatch(command, vcx);
    let stale = listings.try_recv().expect("listing");
    dispatch(command, vcx);
    let current = listings.try_recv().expect("listing");
    stale.send(()).ok();
    vcx.run_until_parked();
    assert!(!picker_shown(vcx));
    current.send(()).ok();
    vcx.run_until_parked();
    assert!(picker_shown(vcx));
}
