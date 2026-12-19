//! What [`kiln::init`] sets up for fastedit: [`shipped`] is everything the
//! app owns, [`config`] adds the user's files.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use fe_config::settings::LspServerSettings;
use fe_config::{Settings, SettingsStore};
use fe_gpui::fe_keymap;
use gpui::{App, AppContext as _, Global, Task};
use kiln::platform::keys::current_keymap;
use kiln::{Config, GlobalSettings, core::ApiVersion};
use schemars::JsonSchema;
use serde::Deserialize;

use crate::theme;

/// The editor's, vim's and the workbench's commands, with vim as the key
/// owner ([`fe_gpui::init_with_keymap`]).
pub(crate) fn register_commands(cx: &mut App) {
    // The keymap comes after, once every command is registered.
    fe_gpui::init_with_keymap(cx, fe_keymap::Keymap::default());
    fe_workbench::init(cx);
}

/// What the app owns of its [`Config`], without the user's files:
///
/// - whether this run offers the AI features, `settings`'
///   `experimental.ai` ([`fe_workbench::set_ai_features`]), then
///   [`register_commands`];
/// - the built-in keymap and menus, checked against those commands
///   ([`fe_workbench::shared_command_catalog`]), the menus' shortcuts resolved
///   with an editor focused in the workbench;
/// - `settings`, and the keymap's issues logged after a reload;
/// - kiln's dark and light themes in the settings' `theme.mode`, with
///   fastedit's tables ([`fe_config::theme::EXTENSIONS`]) in the user's
///   `theme.toml`.
///
/// Diagnostics and reloads are logged as fastedit's own.
pub(crate) fn shipped(settings: SettingsStore) -> Config {
    let app = fe_config::paths::app_id();
    let mode = theme::mode(settings.settings().theme.mode);
    let locale = Locale::new(settings.user_path().map(Path::to_owned));
    // Kiln registers the commands before it installs the settings: the
    // launch value is read here, and a change applies at the next launch.
    let ai = settings.settings().experimental.ai_enabled();
    // The AI state is fixed for the run: without it the tables leave out
    // the keys and menu items that lead to it.
    let (keymap, menus) = if ai {
        (fe_keymap::DEFAULT.to_owned(), fe_keymap::MENUS.to_owned())
    } else {
        (
            fe_keymap::ai::without_ai_bindings(fe_keymap::DEFAULT),
            fe_keymap::ai::without_ai_items(fe_keymap::MENUS),
        )
    };
    Config::new(app.reverse_dns, app.display)
        .log_target("fastedit")
        .commands(move |cx| {
            fe_workbench::set_ai_features(cx, ai);
            register_commands(cx);
        })
        .catalog(fe_workbench::shared_command_catalog())
        .keymap(fe_keymap::DEFAULT_KEYMAP_PATH, keymap)
        .on_keymap_reload(log_keymap_report)
        .menus(fe_keymap::menu::DEFAULT_MENUS_PATH, menus)
        .menu_shortcut_context(fe_keymap::MENU_SHORTCUT_CONTEXT)
        .settings_store(settings.into_inner())
        .theme_mode(mode)
        .theme_extensions(fe_config::theme::EXTENSIONS)
        .source(locale)
}

/// Applies the settings' `workbench.locale` before the system's preferred
/// languages ([`kiln::platform::locale::set_locale`]), from the config
/// service's start and whenever a reload changes it: menus and windows
/// follow at once. A tag no translation ships is skipped, with a warning
/// in the config problems naming the language used instead
/// ([`fe_config::LocaleSetting::choose`]).
struct Locale {
    /// The user's settings file, which the warning points into.
    user: Option<PathBuf>,
    /// The setting last applied, and the user file's text it was read
    /// from, which places the warning.
    applied: Option<(fe_config::LocaleSetting, String)>,
    diagnostic: Option<fe_config::Diagnostic>,
}

impl Locale {
    fn new(user: Option<PathBuf>) -> Self {
        Self {
            user,
            applied: None,
            diagnostic: None,
        }
    }

    fn apply(&mut self, cx: &mut App) {
        let setting = kiln::platform::config::settings::<Settings>(cx)
            .workbench
            .locale
            .clone();
        // A project can't set it, so a tag comes from the user's file, the
        // first accepted.
        let text = (self.user.is_some())
            .then(|| kiln::platform::config::accepted_sources::<Settings>(cx))
            .and_then(|sources| sources.into_iter().next())
            .unwrap_or_default();
        let changed = self
            .applied
            .as_ref()
            .is_none_or(|(applied, _)| *applied != setting);
        if !changed
            && self
                .applied
                .as_ref()
                .is_some_and(|(_, before)| *before == text)
        {
            return;
        }
        let system = kiln::platform::locale::preferred();
        let choice = setting.choose(&system, &kiln_l10n::shipped_locales());
        if changed {
            kiln::platform::locale::set_locale(cx, &choice.requested);
        }
        self.diagnostic = (self.user.as_deref())
            .and_then(|user| fe_config::LocaleSetting::diagnostic(&choice, user, &text));
        self.applied = Some((setting, text));
    }
}

/// How long the config service's start took to apply `workbench.locale`
/// ([`Locale`]'s install), waiting on the catalogue's warm-up included: for
/// `--perf`.
static LOCALE_FIRST_APPLIED: std::sync::OnceLock<std::time::Duration> = std::sync::OnceLock::new();

/// See [`LOCALE_FIRST_APPLIED`]: `None` before the config service starts.
pub(crate) fn locale_first_applied() -> Option<std::time::Duration> {
    LOCALE_FIRST_APPLIED.get().copied()
}

impl kiln::platform::config::ConfigSource for Locale {
    fn paths(&self) -> Vec<PathBuf> {
        Vec::new()
    }

    fn install(&mut self, cx: &mut App) {
        let started = std::time::Instant::now();
        self.apply(cx);
        LOCALE_FIRST_APPLIED.get_or_init(|| started.elapsed());
    }

    /// After the settings' own source, as kiln's sources come before the
    /// app's, so the settings are this batch's.
    fn reload(&mut self, _: &[PathBuf], cx: &mut App) {
        self.apply(cx);
    }

    fn diagnostics(&self) -> Vec<fe_config::Diagnostic> {
        self.diagnostic.iter().cloned().collect()
    }
}

/// The extension API version the app implements, which [`with_extensions`]
/// gives kiln, and which a grammar in the registry's index must need no more
/// than ([`crate::grammar_registry::EngineSupport`]). 1.1 added snippets.
pub(crate) const EXTENSION_API: ApiVersion = ApiVersion { major: 1, minor: 1 };

/// [`shipped`] with the user's `theme.toml` and `keymap.toml` (in the XDG
/// layout, as they've always been), each watched and reloaded when it
/// changes, `settings` from the user's file and the project's (which may
/// only turn language servers off), and the user's extensions
/// ([`with_extensions`]).
pub(crate) fn config(settings: SettingsStore) -> Config {
    let config = shipped(settings);
    let config = match fe_config::paths::app_paths().extensions_dir() {
        Some(dir) => with_extensions(config, dir),
        None => config,
    };
    let config = match fe_config::paths::user_theme_path() {
        Some(path) => config.user_theme(path),
        None => config,
    };
    match fe_keymap::user_keymap_path() {
        Some(path) => config.user_keymap(path),
        None => config,
    }
}

/// `config` with the user's extensions, a directory each under `dir`,
/// loaded and reloaded by kiln: their manifests name
/// `[engine] tenmoku = "1.0"`, or `"1.1"` for snippets. Their themes are chosen by the settings'
/// `theme.dark` and `theme.light` ([`theme::init`]). Their language
/// servers, `[contributes.lsp.<name>]` tables of the keys
/// `[lsp.servers.<name>]` takes, go to every workbench
/// ([`fe_workbench::set_extension_servers`]) once the user consents to
/// each, under the user's `[lsp]` settings; a change to a file one's
/// arguments name loads them again, so the change is asked about. Their
/// tree-sitter grammars, `[[contributes.grammars]]`
/// ([`ExtensionGrammar`]), are registered with fe-syntax on a background
/// thread, for files opened after; plain tabs open before one registers, and
/// tabs whose file a newly registered grammar now claims, are detected again
/// once it does, unless their language was chosen by hand. Their snippets,
/// `[[contributes.snippets]]` ([`ExtensionSnippet`]), are offered as
/// completions in every workbench ([`fe_workbench::set_extension_snippets`]).
/// Their debug adapters, `[contributes.debug_adapters.<name>]`
/// ([`fe_workbench::debug_adapters_kind`]), go to every debug session's
/// adapters ([`fe_workbench::set_extension_adapters`]) once the user
/// consents to each, as language servers do; a change to a file one names
/// loads them again, so the change is asked about.
/// A trusted launch root's own extensions come after the user's, with
/// [`WORKSPACE_KINDS`] only: their servers' consent is keyed by their own
/// directories, so a grant to a user's server doesn't cover them. Those
/// the settings' `extensions.disabled` names contribute none of these
/// ([`DisabledExtensions`]). Their code plugins, `[contributes.plugin]`
/// ([`fe_workbench::plugin_kind`]), go to the plugin host
/// ([`fe_workbench::set_plugin_extensions`]), which runs them only while
/// the settings' `extensions.plugins_preview` is on; the kind is checked
/// whatever the setting, so a plugin's manifest loads quietly while it's
/// off. It's the user's only: a workspace's plugin is dropped with a
/// warning. A change to a plugin's component reloads it.
pub(crate) fn with_extensions(config: Config, dir: PathBuf) -> Config {
    let api = EXTENSION_API;
    let lsp = schemars::schema_for!(BTreeMap<String, LspServerSettings>).to_value();
    let grammars = schemars::schema_for!(Vec<ExtensionGrammar>).to_value();
    let snippets = schemars::schema_for!(Vec<ExtensionSnippet>).to_value();
    let plugin = fe_workbench::plugin_kind();
    let debug_adapters = fe_workbench::debug_adapters_kind();
    let mut last_good = LastGoodServers::new();
    config
        .extensions(dir, &fe_config::paths::app_id().short, api)
        .extension_kind("lsp", lsp)
        .extension_kind("grammars", grammars)
        .extension_kind("snippets", snippets)
        .extension_kind(plugin.name, plugin.schema)
        .extension_kind(debug_adapters.name, debug_adapters.schema)
        .workspace_extensions(WORKSPACE_KINDS)
        .extension_files(|manifest| {
            let mut files = grammar_files(manifest);
            files.extend(server_files(manifest));
            files.extend(fe_workbench::adapter_files(manifest));
            // Consent to a debug adapter binds the whole package too.
            if manifest.app.contains_key(fe_workbench::DEBUG_ADAPTERS_KIND) {
                let (package, dirs) = package_entries(&manifest.dir);
                files.extend(package);
                files.extend(dirs);
            }
            files.extend(plugin_files(manifest));
            files
        })
        .on_extensions(move |set, cx| {
            let servers = extension_servers(set.extensions(), &mut last_good);
            fe_workbench::set_extension_servers(cx, servers);
            let adapters = fe_workbench::extension_adapters(set);
            fe_workbench::set_extension_adapters(cx, adapters);
            fe_workbench::set_extension_snippets(cx, extension_snippets(set.extensions()));
            fe_workbench::set_plugin_extensions(cx, set);
            let grammars = extension_grammars(set.extensions());
            // Newer than any batch still registering, which then stops. An
            // empty one still withdraws what extensions registered before.
            let batch = GRAMMAR_BATCH.fetch_add(1, Ordering::SeqCst) + 1;
            let registering =
                cx.background_spawn(async move { register_grammars(batch, grammars) });
            cx.spawn(async move |cx| {
                if let Some(registered) = registering.await {
                    cx.update(|cx| detect_tabs_again(&registered, cx));
                }
            })
            .detach();
        })
        .source(DisabledExtensions)
}

/// Has kiln disable the extensions the settings' `extensions.disabled`
/// names ([`kiln::extensions::set_disabled`]), from the config service's
/// start and whenever a reload changes it, as [`theme::init`] follows
/// `theme.dark`. Disabled, an extension's language servers stop, their
/// consent kept, its grammars aren't offered for files opened after and
/// its snippets aren't offered; enabled again, they're back.
struct DisabledExtensions;

impl kiln::platform::config::ConfigSource for DisabledExtensions {
    fn paths(&self) -> Vec<PathBuf> {
        Vec::new()
    }

    /// Before the extensions' own, as kiln installs the app's sources
    /// first: those disabled never contribute, nor reach the app.
    fn install(&mut self, cx: &mut App) {
        if let Some(global) = cx.try_global::<GlobalSettings<Settings>>() {
            let disabled = global.settings().extensions.disabled.clone();
            kiln::extensions::set_disabled(cx, disabled);
        }
        cx.observe_global::<GlobalSettings<Settings>>(|cx| {
            let global = cx.global::<GlobalSettings<Settings>>();
            let (now, before) = (&global.settings().extensions, &global.previous().extensions);
            if now.disabled != before.disabled {
                let disabled = now.disabled.clone();
                kiln::extensions::set_disabled(cx, disabled);
            }
        })
        .detach();
    }

    fn reload(&mut self, _: &[PathBuf], _: &mut App) {}
}

/// The contribution kinds a trusted folder's own extensions may have
/// (extensions record §3): never themes, keymaps or menus.
pub(crate) const WORKSPACE_KINDS: [&str; 4] = ["debug_adapters", "grammars", "lsp", "snippets"];

/// One of an extension's `[[contributes.grammars]]`: a tree-sitter grammar
/// compiled to WebAssembly (`tree-sitter build --wasm`) and its queries,
/// each path relative to the extension's directory. See
/// [`fe_syntax::GrammarSpec`] for what each key means.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct ExtensionGrammar {
    /// The language's name; a built-in language's is refused.
    #[schemars(length(min = 1))]
    language: String,
    /// The module, named `tree-sitter-<grammar>.wasm` as the tree-sitter CLI
    /// names it.
    wasm: String,
    /// File extensions, without the dot, it's chosen for. One may be
    /// compound, such as `blade.php` for `x.blade.php`, and wins over
    /// another language's plain `php`.
    #[serde(default)]
    extensions: Vec<String>,
    /// Whole file names it's chosen for.
    #[serde(default)]
    file_names: Vec<String>,
    highlights: Option<String>,
    injections: Option<String>,
    /// The indent query, as `indents.scm`: one that doesn't load leaves the
    /// language without indents, with a warning.
    indents: Option<String>,
    /// Whether the first of several patterns capturing a node wins, as in
    /// tree-sitter's own highlighter, rather than the last.
    #[serde(default)]
    earlier_patterns_win: bool,
    /// The token starting a line comment, as `//`.
    #[schemars(length(min = 1))]
    line_comment: Option<String>,
    /// The tokens opening and closing a block comment, as `["/*", "*/"]`.
    #[schemars(length(min = 2, max = 2), inner(length(min = 1)))]
    block_comment: Option<Vec<String>>,
    /// Interpreters whose `#!` line, read through `env`, picks it for a
    /// file no path decides, as `["elixir"]`; a version suffix is allowed
    /// (`elixir1.17`). One a built-in language's would match is refused.
    #[serde(default)]
    #[schemars(inner(length(min = 1), regex(pattern = r"^[^\s/]+$")))]
    shebangs: Vec<String>,
    /// The grammar registry's packs it's offered in, the first its main
    /// one, as `["jvm", "mobile"]` (`extensions/grammars/registry.toml`
    /// defines them). Only the registry's generator, crates/fe-registry,
    /// reads them.
    #[serde(default)]
    #[schemars(inner(length(min = 1)))]
    #[allow(dead_code, reason = "only the registry's generator reads them")]
    packs: Vec<String>,
    /// The grammar's SPDX licence, when it isn't the extension's.
    license: Option<String>,
}

impl ExtensionGrammar {
    /// Its block comment tokens, which must be two non-empty ones.
    fn block_comment(&self) -> Result<Option<(String, String)>, String> {
        match self.block_comment.as_deref() {
            None => Ok(None),
            Some([open, close]) if !open.is_empty() && !close.is_empty() => {
                Ok(Some((open.clone(), close.clone())))
            }
            Some(tokens) => Err(format!(
                "block_comment {tokens:?} must be two non-empty tokens"
            )),
        }
    }

    /// Its line comment token and shebang interpreters, checked to the
    /// shapes its schema gives: kiln's manifest check doesn't look inside
    /// the array of tables.
    fn line_comment_and_shebangs(&self) -> Result<(Option<String>, Vec<String>), String> {
        if self.line_comment.as_deref() == Some("") {
            return Err("line_comment must not be empty".to_owned());
        }
        let malformed = (self.shebangs.iter()).find(|interpreter| {
            interpreter.is_empty() || interpreter.contains(|c: char| c == '/' || c.is_whitespace())
        });
        if let Some(interpreter) = malformed {
            return Err(format!(
                "shebang {interpreter:?} must be an interpreter's name, without a path"
            ));
        }
        Ok((self.line_comment.clone(), self.shebangs.clone()))
    }
}

/// One of an extension's `[[contributes.snippets]]`, in the LSP snippet
/// grammar, as VS Code's snippet files have them.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ExtensionSnippet {
    /// What's typed to offer it; an empty one drops it.
    prefix: String,
    /// What it inserts; an empty one drops it.
    body: SnippetBody,
    /// Shown beside its prefix.
    description: Option<String>,
    /// fastedit's names of the languages it's offered in: every one if
    /// none.
    #[serde(default)]
    languages: Vec<String>,
}

/// A snippet's body: its text, or its lines.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(untagged)]
enum SnippetBody {
    Text(String),
    Lines(Vec<String>),
}

/// The snippets `extensions` contribute, with their extension's ID and
/// name: one with an empty prefix or body, or a body that doesn't parse
/// ([`fe_workbench::snippet_body_error`]), is logged and skipped.
fn extension_snippets(extensions: &[kiln::core::Manifest]) -> Vec<fe_workbench::ExtensionSnippet> {
    let mut snippets = Vec::new();
    for manifest in extensions {
        let Some(table) = manifest.app.get("snippets") else {
            continue;
        };
        // The schema has checked it.
        let table: Vec<ExtensionSnippet> = match table.clone().try_into() {
            Ok(table) => table,
            Err(error) => {
                log::warn!("extension {}'s snippets: {error}", manifest.id);
                continue;
            }
        };
        for snippet in table {
            let body = match snippet.body {
                SnippetBody::Text(text) => text,
                SnippetBody::Lines(lines) => lines.join("\n"),
            };
            if snippet.prefix.is_empty() || body.is_empty() {
                log::warn!(
                    "extension {}'s snippet {:?} has an empty {}, so it's skipped",
                    manifest.id,
                    snippet.prefix,
                    if body.is_empty() { "body" } else { "prefix" }
                );
                continue;
            }
            if let Some(error) = fe_workbench::snippet_body_error(&body) {
                log::warn!(
                    "extension {}'s snippet {:?} is skipped: {error}",
                    manifest.id,
                    snippet.prefix
                );
                continue;
            }
            snippets.push(fe_workbench::ExtensionSnippet {
                extension_id: manifest.id.clone(),
                extension_name: manifest.name.clone(),
                prefix: snippet.prefix,
                body,
                description: snippet.description,
                languages: snippet.languages,
            });
        }
    }
    snippets
}

/// A grammar an extension contributes: its extension's ID and directory,
/// and the grammar, its paths resolved.
struct Grammar {
    id: String,
    dir: PathBuf,
    spec: fe_syntax::GrammarSpec,
}

/// The grammars `extensions` contribute: a grammar naming a file outside
/// its extension is logged and skipped.
fn extension_grammars(extensions: &[kiln::core::Manifest]) -> Vec<Grammar> {
    let mut specs = Vec::new();
    for manifest in extensions {
        let Some(grammars) = manifest.app.get("grammars") else {
            continue;
        };
        // The schema has checked it.
        let grammars: Vec<ExtensionGrammar> = match grammars.clone().try_into() {
            Ok(grammars) => grammars,
            Err(error) => {
                log::warn!("extension {}'s grammars: {error}", manifest.id);
                continue;
            }
        };
        for grammar in grammars {
            let file = |entry: &str| extension_file(&manifest.dir, entry);
            let spec = (|| {
                let (line_comment, shebangs) = grammar.line_comment_and_shebangs()?;
                Ok::<_, String>(fe_syntax::GrammarSpec {
                    wasm: file(&grammar.wasm)?,
                    highlights: grammar.highlights.as_deref().map(file).transpose()?,
                    injections: grammar.injections.as_deref().map(file).transpose()?,
                    indents: grammar.indents.as_deref().map(file).transpose()?,
                    language: grammar.language.clone(),
                    extensions: grammar.extensions.clone(),
                    file_names: grammar.file_names.clone(),
                    earlier_patterns_win: grammar.earlier_patterns_win,
                    line_comment,
                    block_comment: grammar.block_comment()?,
                    shebangs,
                })
            })();
            match spec {
                Ok(spec) => {
                    let license = grammar.license.as_ref().unwrap_or(&manifest.license.expr);
                    log::info!(
                        "extension {}'s grammar {} ({license})",
                        manifest.id,
                        grammar.language
                    );
                    specs.push(Grammar {
                        id: manifest.id.clone(),
                        dir: manifest.dir.clone(),
                        spec,
                    });
                }
                Err(error) => log::warn!(
                    "extension {}'s grammar {}: {error}",
                    manifest.id,
                    grammar.language
                ),
            }
        }
    }
    specs
}

/// The files `manifest`'s grammars name, so that a change to one alone
/// registers them again.
fn grammar_files(manifest: &kiln::core::Manifest) -> Vec<PathBuf> {
    let Some(grammars) = manifest.app.get("grammars") else {
        return Vec::new();
    };
    let Ok(grammars) = grammars.clone().try_into::<Vec<ExtensionGrammar>>() else {
        return Vec::new();
    };
    grammars
        .into_iter()
        .flat_map(|grammar| {
            [
                Some(grammar.wasm),
                grammar.highlights,
                grammar.injections,
                grammar.indents,
            ]
        })
        .flatten()
        .map(PathBuf::from)
        .collect()
}

/// The component `manifest`'s plugin names, so that a rebuilt one alone
/// reloads it.
fn plugin_files(manifest: &kiln::core::Manifest) -> Vec<PathBuf> {
    (manifest.app.get("plugin"))
        .and_then(|plugin| plugin.get("wasm"))
        .and_then(|wasm| wasm.as_str())
        .map(PathBuf::from)
        .into_iter()
        .collect()
}

/// `entry` in extension `dir`'s manifest as the file it names, which must be
/// inside `dir` with symlinks followed, as kiln checks its own contributed
/// files.
fn extension_file(dir: &Path, entry: &str) -> Result<PathBuf, String> {
    let relative = Path::new(entry);
    if relative.has_root() || relative.is_absolute() {
        return Err(format!(
            "{entry:?} must be relative to the extension's directory"
        ));
    }
    let root = dunce::canonicalize(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    let file =
        dunce::canonicalize(root.join(relative)).map_err(|error| format!("{entry:?}: {error}"))?;
    if !file.starts_with(&root) {
        return Err(format!("{entry:?} is outside the extension's directory"));
    }
    Ok(file)
}

/// The last batch of grammars [`with_extensions`] started registering.
static GRAMMAR_BATCH: AtomicU64 = AtomicU64::new(0);

/// Withdraws each language an extension's grammar registered unless that
/// extension, by its directory, still has a grammar of that name in `batch`
/// ([`fe_syntax::unregister_language`]): one of a workspace folder no
/// longer trusted goes, even if another extension names the same language.
/// Then registers each grammar of `batch` ([`fe_syntax::register_language`]),
/// logging those refused with their extension's ID: one refused keeps the
/// language its own extension registered before, if it did, and no other's.
/// Batches run one at a time, and one stops once a newer one starts, which
/// then withdraws what the stopped one registered and shouldn't have: the
/// extensions' latest grammars are the ones kept.
/// The names of the languages extensions have registered once it ran to the
/// end, `None` if a newer batch stopped it.
fn register_grammars(batch: u64, grammars: Vec<Grammar>) -> Option<BTreeSet<String>> {
    /// Each language extensions' grammars registered, by name, with the
    /// directory of the extension it's from.
    static REGISTERED: Mutex<BTreeMap<String, PathBuf>> = Mutex::new(BTreeMap::new());
    static REGISTERING: Mutex<()> = Mutex::new(());
    let _registering = REGISTERING.lock().unwrap_or_else(PoisonError::into_inner);
    let stale = || GRAMMAR_BATCH.load(Ordering::SeqCst) != batch;
    if stale() {
        return None;
    }
    let mut registered = REGISTERED.lock().unwrap_or_else(PoisonError::into_inner);
    let listed: BTreeSet<(&str, &Path)> = (grammars.iter())
        .map(|grammar| (grammar.spec.language.as_str(), grammar.dir.as_path()))
        .collect();
    registered.retain(|name, dir| {
        if listed.contains(&(name.as_str(), dir.as_path())) {
            return true;
        }
        log::info!("extension grammar {name} from {} withdrawn", dir.display());
        fe_syntax::unregister_language(name);
        false
    });
    for grammar in grammars {
        if stale() {
            return None;
        }
        if register_grammar(&grammar, |warning| log::warn!("{warning}")) {
            registered.insert(grammar.spec.language, grammar.dir);
        }
    }
    (!stale()).then(|| registered.keys().cloned().collect())
}

/// Registers `grammar`, giving `warn` what went wrong with its extension's
/// ID: why it's refused, or why it's registered without part of it, as an
/// indents query that doesn't load. Whether it's registered.
fn register_grammar(grammar: &Grammar, mut warn: impl FnMut(String)) -> bool {
    let Grammar { id, spec, .. } = grammar;
    let language = &spec.language;
    let left_out = |error| {
        warn(format!(
            "extension {id}'s grammar {language} has no indents: {error}"
        ))
    };
    match fe_syntax::register_language_reporting(spec, left_out) {
        Ok(_) => true,
        Err(error) => {
            warn(format!("extension {id}'s grammar {language}: {error}"));
            false
        }
    }
}

/// Detects again the language of each tab editor in every window, and of
/// each side of a diff that has a file: a grammar may have registered since
/// it opened. One loading a language or with one chosen by hand is left, as
/// is a diff side with no file. Otherwise it is detected again if it is
/// plain text, or if its file now names a language in `registered` that
/// isn't its current one.
fn detect_tabs_again(registered: &BTreeSet<String>, cx: &mut App) {
    let workbenches = (cx.windows().into_iter())
        .filter_map(|window| window.downcast::<fe_workbench::Workbench>());
    for window in workbenches.collect::<Vec<_>>() {
        let found = window.read_with(cx, |workbench, cx| {
            let mut editors = Vec::new();
            for pane in workbench.pane_group(cx).panes() {
                for tab in pane.read(cx).tabs() {
                    editors.extend(tab.editor().cloned());
                    if let Some(diff) = tab.item().downcast_ref::<fe_gpui::DiffView>() {
                        let diff = diff.read(cx);
                        let sides = [diff.left().clone(), diff.right().clone()];
                        editors.extend(
                            (sides.into_iter())
                                .filter(|side| side.read(cx).language_path().is_some()),
                        );
                    }
                }
            }
            editors
        });
        for editor in found.unwrap_or_default() {
            let again = editor.read_with(cx, |view, _| {
                if view.is_loading_language() || view.is_language_chosen() {
                    return false;
                }
                let current = view.syntax().map(|syntax| syntax.language().name());
                current.is_none()
                    || (view.language_path())
                        .and_then(fe_syntax::language_name_for_path)
                        .is_some_and(|name| registered.contains(name) && current != Some(name))
            });
            if again {
                editor.update(cx, |view, cx| view.detect_language(cx));
            }
        }
    }
}

/// Each extension's language servers' settings, by extension ID then
/// server name, as last read well.
type LastGoodServers = HashMap<String, BTreeMap<String, LspServerSettings>>;

/// The language servers `extensions` contribute, in their order: each
/// enabled table with a `command`, as written ([`fe_lsp::extension_spec`]),
/// with its extension. A table that doesn't read as settings keeps its
/// settings from `last_good`, if it had any, so a bad edit doesn't stop a
/// server that worked; `last_good` becomes what was read.
fn extension_servers(
    extensions: &[kiln::core::Manifest],
    last_good: &mut LastGoodServers,
) -> Vec<fe_workbench::ExtensionServer> {
    let mut servers = Vec::new();
    let mut read = LastGoodServers::new();
    for manifest in extensions {
        let Some(lsp) = manifest.app.get("lsp") else {
            continue;
        };
        let settings = server_settings(manifest, lsp, last_good.get(&manifest.id));
        for (name, settings) in settings.iter().filter(|(_, settings)| settings.enabled) {
            match fe_lsp::extension_spec(name, settings) {
                Some(spec) => servers.push(fe_workbench::ExtensionServer {
                    extension_id: manifest.id.clone(),
                    extension_name: manifest.name.clone(),
                    extension_version: {
                        let (major, minor, patch) = manifest.version;
                        format!("{major}.{minor}.{patch}")
                    },
                    extension_license: manifest.license.expr.clone(),
                    extension_dir: manifest.dir.clone(),
                    spec,
                }),
                None => log::warn!(
                    "extension {}'s language server {name} has no command, so it never starts",
                    manifest.id
                ),
            }
        }
        read.insert(manifest.id.clone(), settings);
    }
    *last_good = read;
    servers
}

/// `manifest`'s language servers' settings from its `lsp` table, each
/// server's read on its own: one that doesn't read is logged, and keeps
/// its settings in `previous` if it has some there.
fn server_settings(
    manifest: &kiln::core::Manifest,
    lsp: &toml::Value,
    previous: Option<&BTreeMap<String, LspServerSettings>>,
) -> BTreeMap<String, LspServerSettings> {
    let kept = |name: &str| previous.and_then(|previous| previous.get(name)).cloned();
    // The schema has checked it's a table.
    let Some(table) = lsp.as_table() else {
        log::warn!(
            "extension {}'s language servers aren't a table",
            manifest.id
        );
        return previous.cloned().unwrap_or_default();
    };
    table
        .iter()
        .filter_map(
            |(name, value)| match value.clone().try_into::<LspServerSettings>() {
                Ok(settings) => Some((name.clone(), settings)),
                Err(error) => {
                    let kept = kept(name);
                    log::warn!(
                        "extension {}'s language server {name}: {error}{}",
                        manifest.id,
                        if kept.is_some() {
                            "; it keeps its last good settings"
                        } else {
                            ""
                        }
                    );
                    kept.map(|settings| (name.clone(), settings))
                }
            },
        )
        .collect()
}

/// The files kiln watches for `manifest`'s language servers: every file
/// under the extension's directory, whatever the arguments name, as a
/// server's consent binds the whole installed package
/// ([`fe_workbench::Invocation::package_hash`]), so a module a script
/// imports, a file added or one removed loads the servers again and asks
/// for consent again. Symlinks are listed, not followed into directories;
/// kiln keeps those that are files inside the directory. Only for an
/// extension that contributes a server. The commands and arguments that
/// name paths are among them.
fn server_files(manifest: &kiln::core::Manifest) -> Vec<PathBuf> {
    let Some(table) = manifest.app.get("lsp").and_then(toml::Value::as_table) else {
        return Vec::new();
    };
    let (mut files, dirs) = package_entries(&manifest.dir);
    files.extend(dirs);
    for value in table.values() {
        let Ok(settings) = value.clone().try_into::<LspServerSettings>() else {
            continue;
        };
        files.extend(settings.command.iter().map(PathBuf::from));
        for arg in settings.args.iter().flatten() {
            if let Some((_, value)) = arg.strip_prefix('-').and_then(|flag| flag.split_once('=')) {
                files.push(PathBuf::from(value));
            }
            files.push(PathBuf::from(arg));
        }
    }
    files.retain(|file| !file.as_os_str().is_empty());
    files
}

/// Every file and symlink under `dir`, by path, not following a symlink
/// into a directory, stopping after `max` entries. A file of any size is
/// listed, so adding or removing a big one is seen; kiln hashes one over
/// [`fe_workbench::PACKAGE_MAX_FILE_BYTES`] by size and time, unread.
#[allow(dead_code)]
pub(crate) fn package_files_limited(dir: &Path, max: usize) -> Vec<PathBuf> {
    package_entries_limited(dir, max).0
}

/// The files ([`package_files_limited`]) and every directory under `dir`, empty ones
/// included, within the same [`fe_workbench::PACKAGE_MAX_FILES`] entries.
fn package_entries(dir: &Path) -> (Vec<PathBuf>, Vec<PathBuf>) {
    package_entries_limited(dir, fe_workbench::PACKAGE_MAX_FILES)
}

/// The files and the directories under `dir`, stopping after `max`
/// entries of either.
fn package_entries_limited(dir: &Path, max: usize) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut files = Vec::new();
    let mut dirs = Vec::new();
    let mut seen = 0usize;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(read) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in read.filter_map(Result::ok) {
            seen += 1;
            if seen > max {
                return (files, dirs);
            }
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => {
                    dirs.push(entry.path());
                    stack.push(entry.path());
                }
                Ok(_) => files.push(entry.path()),
                Err(_) => {}
            }
        }
    }
    (files, dirs)
}

/// Logs what [`fe_gpui::keymap_report`] finds in the keymap in use, once
/// it's worked out on the background executor
/// ([`fe_gpui::keymap::keymap_report_task`]): not before this returns. A
/// report still running is dropped, so only the newest keymap's is
/// logged. A keymap swapped without the reload hook (by an extension or a
/// host's bindings) while a report runs is reported instead of the old one.
pub(crate) fn log_keymap_report(cx: &mut App) {
    let mut keymap = current_keymap(cx);
    let mut report = fe_gpui::keymap::keymap_report_task(cx);
    let task = cx.spawn(async move |cx| {
        loop {
            let issues = report.await;
            let newer = cx.update(|cx| {
                let current = current_keymap(cx);
                (!Arc::ptr_eq(&keymap, &current))
                    .then(|| (current, fe_gpui::keymap::keymap_report_task(cx)))
            });
            match newer {
                Some(newer) => (keymap, report) = newer,
                None => break log_issues(&issues),
            }
        }
    });
    cx.set_global(KeymapReport(task));
}

fn log_issues(issues: &[fe_keymap::KeymapIssue]) {
    for issue in issues {
        log::info!("keymap: {issue}");
        #[cfg(test)]
        tests::LOGGED.with_borrow_mut(|logged| logged.push(issue.clone()));
    }
}

/// The keymap report [`log_keymap_report`] last started, until it's
/// logged.
struct KeymapReport(#[allow(dead_code, reason = "held, not read")] Task<()>);

impl Global for KeymapReport {}

#[cfg(test)]
#[path = "keymap_report_tests.rs"]
mod keymap_report_tests;

#[cfg(test)]
mod tests {
    use super::*;

    std::thread_local! {
        /// The issues [`log_issues`] has logged on this thread.
        pub(super) static LOGGED: std::cell::RefCell<Vec<fe_keymap::KeymapIssue>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }

    /// An extension's or a host's bindings swap the keymap without the
    /// reload hook: a report still running logs the new keymap's issues,
    /// not the old one's.
    #[gpui::test]
    fn a_swap_mid_report_without_a_reload_reports_the_new_keymap(cx: &mut gpui::TestAppContext) {
        let keymap = |keys: &str| {
            let source = format!(
                "[[bindings]]\nkeys = \"{keys}\"\ncommand = \"editor.cut\"\n\n\
                 [[bindings]]\nkeys = \"{keys} {keys}\"\ncommand = \"editor.undo\"\n"
            );
            fe_keymap::load_keymap(&source, None).0
        };
        cx.update(|cx| fe_gpui::init_with_keymap(cx, keymap("ctrl-k")));
        let older = cx.update(|cx| fe_gpui::keymap_report(cx));
        cx.update(log_keymap_report);
        cx.update(|cx| fe_gpui::set_user_keymap(cx, keymap("ctrl-j")));
        let newer = cx.update(|cx| fe_gpui::keymap_report(cx));
        assert!(!newer.is_empty() && newer != older, "{older:?} {newer:?}");
        cx.run_until_parked();
        assert_eq!(LOGGED.take(), newer);
    }

    /// An extension's `indents` key reaches the grammar's spec, and an
    /// indents query that doesn't compile, or has a capture or predicate
    /// `indent.rs` doesn't know, registers the language without indents,
    /// with a warning naming the extension.
    #[test]
    fn a_bad_indents_query_is_reported_with_its_extension() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../fe-syntax/tests/fixtures");
        let bad = [
            ("indents-bad-syntax.scm", "Invalid syntax"),
            ("indents-bad-capture.scm", "indent.align"),
            ("indents-bad-predicate.scm", "is-shallow?"),
            ("indents-bad-is.scm", "is?"),
            ("indents-bad-is-not.scm", "is-not?"),
        ];
        for (file, says) in bad {
            let grammars: toml::Value = toml::from_str(&format!(
                r#"
                    [[grammars]]
                    language = "cfg_bad_indents"
                    wasm = "tree-sitter-json.wasm"
                    indents = "{file}"
                "#
            ))
            .unwrap();
            let manifest = kiln::core::Manifest {
                dir: dir.clone(),
                id: "example.bad_indents".into(),
                name: "Bad indents".into(),
                version: (1, 0, 0),
                description: None,
                license: kiln::core::License::parse("MIT").unwrap(),
                engine: kiln::core::ApiVersion { major: 1, minor: 0 },
                themes: Vec::new(),
                keymaps: Vec::new(),
                menus: Vec::new(),
                app: BTreeMap::from([("grammars".into(), grammars["grammars"].clone())]),
            };
            let [grammar] = &extension_grammars(&[manifest])[..] else {
                panic!("{file}: one grammar");
            };
            let indents = dunce::canonicalize(dir.join(file)).unwrap();
            assert_eq!(grammar.spec.indents, Some(indents));

            let mut warnings = Vec::new();
            assert!(register_grammar(grammar, |warning| warnings.push(warning)));
            let [warning] = &warnings[..] else {
                panic!("{file}: one warning, not {warnings:?}");
            };
            let head = "extension example.bad_indents's grammar cfg_bad_indents has no indents: ";
            assert!(warning.starts_with(head), "{warning}");
            assert!(
                warning.contains(file) && warning.contains(says),
                "{warning}"
            );
            assert!(fe_syntax::language_by_name("cfg_bad_indents").is_some());
        }
        assert!(fe_syntax::unregister_language("cfg_bad_indents"));
    }
}
