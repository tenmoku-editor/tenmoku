//! Which server a document gets (docs/decisions/lsp-client.md §3.2,
//! §3.3): the built-in specs, the specs extensions contribute, the user's
//! `[lsp]` settings over both, and specs the host registers.
//!
//! The settings reaching here are the effective ones, whose project layer
//! fe-config has already narrowed to turning servers off.

use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use fe_config::settings::{
    LspReadiness, LspServerSettings, LspSettings, PythonServer, TypescriptServer,
};
use serde_json::Value;

use crate::launcher::{PullDiagnostics, ReadinessMode, ServerSpec, UnversionedDiagnostics};
use crate::python_env::serves_python;
use crate::rust_analyzer_defaults::{self, RUST_ANALYZER};

/// The built-in servers, in the order a language's server is chosen.
/// Root markers for the JVM servers; kotlin-lsp skips the leading pom.xml.
const GRADLE_MAVEN_MARKERS: [&str; 6] = [
    "pom.xml",
    "build.gradle",
    "build.gradle.kts",
    "settings.gradle",
    "settings.gradle.kts",
    ".git",
];

pub(crate) fn builtin_specs() -> Vec<ServerSpec> {
    let ts_markers = ["tsconfig.json", "jsconfig.json", "package.json"];
    let typescript = ["javascript", "typescript", "tsx"];
    let markers = |markers: &[&str]| markers.iter().map(|&m| m.into()).collect::<Vec<String>>();
    let spec = |name: &str, command: &str, args: &[&str], languages: &[&str]| ServerSpec {
        args: args.iter().map(|&arg| arg.into()).collect(),
        languages: languages.iter().map(|&language| language.into()).collect(),
        settings: Value::Object(serde_json::Map::new()),
        ..ServerSpec::new(name, command)
    };
    vec![
        ServerSpec {
            readiness: ReadinessMode::ServerStatus,
            ready_ignores_progress: vec!["rust-analyzer/flycheck/".into()],
            root_markers: markers(&["Cargo.lock", "Cargo.toml"]),
            ..spec(RUST_ANALYZER, "rust-analyzer", &[], &["rust"])
        },
        // Python's: the one `lsp.python_server` picks ([`python_server`]),
        // installed into the project's environment or anywhere on the
        // PATH. Each reads the interpreter it resolves imports with from
        // its own key (python_env.rs).
        ServerSpec {
            root_markers: markers(&PYTHON_MARKERS),
            interpreter_setting: Some("python.pythonPath".into()),
            install: Some("pip install pyrefly".into()),
            ..spec(PYREFLY, "pyrefly", &["lsp"], &["python"])
        },
        ServerSpec {
            root_markers: markers(&PYTHON_MARKERS),
            interpreter_setting: Some("ty.configuration.environment.python".into()),
            install: Some("uv tool install ty".into()),
            ..spec(TY, "ty", &["server"], &["python"])
        },
        ServerSpec {
            root_markers: markers(&PYTHON_MARKERS),
            interpreter_setting: Some("python.pythonPath".into()),
            install: Some("npm install -g pyright".into()),
            ..spec(PYRIGHT, "pyright-langserver", &["--stdio"], &["python"])
        },
        // Lints, formats and fixes beside Python's server, whichever it is;
        // it has no completions, and runs only if it's installed, saying
        // nothing if it isn't.
        ServerSpec {
            root_markers: markers(&PYTHON_MARKERS),
            add_on: true,
            only_if_found: true,
            completion: false,
            install: Some("pip install ruff".into()),
            ..spec("ruff", "ruff", &["server"], &["python"])
        },
        // Its pushes carry no version, so they're dropped (§4.1); its
        // diagnostics are pulled through tsserver instead.
        ServerSpec {
            unversioned_diagnostics: UnversionedDiagnostics::Drop,
            pull_diagnostics: PullDiagnostics::TsserverRequest,
            root_markers: markers(&ts_markers),
            ..spec(
                "typescript-language-server",
                "typescript-language-server",
                &["--stdio"],
                &typescript,
            )
        },
        ServerSpec {
            root_markers: markers(&ts_markers),
            ..spec("typescript-go", "tsc", &["--lsp", "--stdio"], &typescript)
        },
        // Speaks LSP on stdio by default. A go.work workspace beats a
        // member module's go.mod.
        ServerSpec {
            root_markers: markers(&["go.work", "go.mod"]),
            ..spec("gopls", "gopls", &[], &["go"])
        },
        // "less" has no grammar yet; listing it gives one the server. The
        // server offers formatting only when provideFormatter is true, and
        // asks workspace/configuration per languageId (css, scss, less): the
        // empty settings answer null, so its defaults apply. package.json
        // roots a stylesheet where node_modules `~` imports resolve.
        ServerSpec {
            root_markers: markers(&["package.json"]),
            initialization_options: Some(serde_json::json!({ "provideFormatter": true })),
            ..spec(
                "vscode-css-language-server",
                "vscode-css-language-server",
                &["--stdio"],
                &["css", "scss", "less"],
            )
        },
        // Completes, hovers, defines and colours the custom properties the
        // stylesheets under its root declare, beside the language's own
        // server (docs/decisions/q5j03ax2af-lsp-add-on-servers.md §2). It
        // watches no files itself, so the watch follows its scan settings,
        // and says nothing when its index changes, so it's asked again.
        ServerSpec {
            root_markers: markers(&["package.json"]),
            add_on: true,
            package: Some(CSS_VARIABLES.into()),
            settings: css_variables_settings(),
            watch_files_from: Some("/cssVariables/lookupFiles".into()),
            watch_excludes_from: Some("/cssVariables/blacklistFolders".into()),
            repoll: Some(Duration::from_millis(3000)),
            ..spec(
                CSS_VARIABLES,
                CSS_VARIABLES,
                &["--stdio"],
                &CSS_VARIABLES_LANGUAGES,
            )
        },
        // Eclipse LemMinX, Red Hat's GraalVM native build (no Java needed),
        // on stdio with no args. fe-syntax's `xml` covers .xsd, .wsdl, .svg
        // and the rest; `xslt` opens as `xsl` (document.rs). It needs no
        // root, so it keeps ServerSpec's default markers, and it reads its
        // settings only from `initializationOptions.settings` and
        // didChangeConfiguration, never asking workspace/configuration, so
        // each session's initialize carries them
        // (docs/decisions/k8wtx096gg-lemminx-server.md).
        ServerSpec {
            install: Some(lemminx_install(
                std::env::consts::OS,
                std::env::consts::ARCH,
            )),
            settings_in_initialization_options: true,
            ..spec(LEMMINX, "lemminx", &[], &["xml", "xslt"])
        },
        // The Homebrew/Mason wrapper script; it speaks LSP on stdio with no
        // args (a non-default `-data <dir>` only moves the workspace cache).
        // The first marker with a match anywhere above the file wins, nearest
        // folder first, so a multi-module repo roots at the module's build
        // file, not the parent's: no outermost-ancestor mechanism exists.
        ServerSpec {
            root_markers: markers(&GRADLE_MAVEN_MARKERS),
            ..spec(JDTLS, "jdtls", &[], &["java"])
        },
        // JetBrains' kotlin-lsp, the maintained server; fwcd's
        // kotlin-language-server is a manual `[lsp.servers.<name>]` override
        // (docs/decisions/cydayg0n57-java-kotlin-servers.md).
        ServerSpec {
            root_markers: markers(&GRADLE_MAVEN_MARKERS[1..]),
            ..spec("kotlin-lsp", "kotlin-lsp", &["--stdio"], &["kotlin"])
        },
        // razzmatazz/csharp-ls (`dotnet tool install --global csharp-ls`,
        // needs the .NET 10 SDK); LSP on stdio with no args. It walks its
        // root for `*.sln`/`*.slnx`, else every `*.csproj` below it, so the
        // root is the folder holding the solution: a solution above beats a
        // nearer project (docs/decisions/2pj9dv7s78-csharp-server.md).
        ServerSpec {
            root_markers: markers(&["*.sln", "*.slnx", "*.csproj", ".git"]),
            ..spec("csharp-ls", "csharp-ls", &[], &["csharp"])
        },
        // `lake serve` loads the Lake workspace in its folder and execs
        // `lean --server`; with no loadable workspace it falls back to plain
        // `lean --server`, so one command serves a package and a loose file.
        // elan's proxies pick the toolchain from the nearest `lean-toolchain`,
        // which every package has at its root, so it comes before the
        // lakefiles and server and toolchain root at the same folder
        // (docs/decisions/0gv784tycy-lean-server.md).
        ServerSpec {
            root_markers: markers(&["lean-toolchain", "lakefile.lean", "lakefile.toml"]),
            install: Some("curl https://elan.lean-lang.org/elan-init.sh -sSf | sh".into()),
            ..spec("lean", "lake", &["serve"], &["lean"])
        },
    ]
}

/// The built-in XML server.
pub(crate) const LEMMINX: &str = "lemminx";

/// Where vscode-xml publishes LemMinX's native binaries.
const LEMMINX_RELEASES: &str = "https://github.com/redhat-developer/vscode-xml/releases";

/// How to install LemMinX on a machine of `os` and `arch`
/// (`std::env::consts`): the release zip built for it, whose one binary goes
/// on the `PATH` as `lemminx`. One line, after "install it with".
pub(crate) fn lemminx_install(os: &str, arch: &str) -> String {
    let arch = match arch {
        "aarch64" => Some("aarch_64"),
        "x86_64" => Some("x86_64"),
        _ => None,
    };
    let zip = match (os, arch) {
        ("macos", Some(arch)) => Some(format!("lemminx-osx-{arch}.zip")),
        ("linux", Some(arch)) => Some(format!("lemminx-linux-{arch}.zip")),
        // x64 only; Windows on Arm runs it under emulation.
        ("windows", Some(_)) => Some("lemminx-win32.zip".to_owned()),
        _ => None,
    };
    let binary = if os == "windows" {
        "lemminx.exe"
    } else {
        "lemminx"
    };
    match zip {
        Some(zip) => {
            format!("{zip} from {LEMMINX_RELEASES}, its binary unzipped onto your PATH as {binary}")
        }
        // No native build: the uber jar, through the command override.
        None => "org.eclipse.lemminx-uber.jar (Java 11+) from \
                 https://github.com/eclipse-lemminx/lemminx, run by [lsp.servers.lemminx] \
                 command = \"java\", args = [\"-jar\", \"<the jar>\"]"
            .to_owned(),
    }
}

/// The built-in add-on's name, which is its command and npm package too.
const CSS_VARIABLES: &str = "css-variables-language-server";

/// Its languages: stylesheets, and those that embed CSS.
const CSS_VARIABLES_LANGUAGES: [&str; 10] = [
    "css",
    "scss",
    "less",
    "html",
    "javascript",
    "typescript",
    "tsx",
    "vue",
    "svelte",
    "astro",
];

/// Its settings, written out in full so it never reads a null section: its
/// own defaults, plus build and worktree folders in `blacklistFolders`
/// (§2.3, §2.4).
fn css_variables_settings() -> Value {
    serde_json::json!({
        "cssVariables": {
            "lookupFiles": ["**/*.less", "**/*.scss", "**/*.sass", "**/*.css"],
            "blacklistFolders": [
                "**/.cache",
                "**/.DS_Store",
                "**/.git",
                "**/.hg",
                "**/.next",
                "**/.svn",
                "**/bower_components",
                "**/CVS",
                "**/dist",
                "**/node_modules",
                "**/tests",
                "**/tmp",
                "**/target",
                "**/build",
                "**/out",
                "**/vendor",
                "**/.worktrees",
            ],
        },
    })
}

/// The root markers of Python's servers, in the order they're tried.
const PYTHON_MARKERS: [&str; 6] = [
    "pyproject.toml",
    "pyrefly.toml",
    "ty.toml",
    "setup.py",
    "requirements.txt",
    "pyrightconfig.json",
];

const PYREFLY: &str = "pyrefly";
const TY: &str = "ty";
const PYRIGHT: &str = "pyright";

/// The built-in Python servers `lsp.python_server` doesn't pick
/// ([`LspSettings::chosen_python_server`]), which never run: every one
/// but the chosen.
fn not_chosen_python_servers(settings: &LspSettings) -> Vec<&'static str> {
    let chosen = settings.chosen_python_server();
    PythonServer::ALL
        .into_iter()
        .filter(|server| *server != chosen)
        .map(python_server)
        .collect()
}

/// The built-in spec's name of `server`.
fn python_server(server: PythonServer) -> &'static str {
    match server {
        PythonServer::Pyrefly => PYREFLY,
        PythonServer::Ty => TY,
        PythonServer::Pyright => PYRIGHT,
    }
}

/// The built-in Java server, the one that takes the host's bundles
/// ([`Registry::set_jdtls_bundles`]).
pub(crate) const JDTLS: &str = "jdtls";

/// The built-in TypeScript server `lsp.typescript_server` picks; the other
/// never runs.
fn typescript_server(choice: TypescriptServer) -> (&'static str, &'static str) {
    const TSLS: &str = "typescript-language-server";
    const TSGO: &str = "typescript-go";
    match choice {
        TypescriptServer::TypescriptLanguageServer => (TSLS, TSGO),
        TypescriptServer::TypescriptGo => (TSGO, TSLS),
    }
}

/// The specs servers start from.
#[derive(Default)]
pub(crate) struct Registry {
    settings: LspSettings,
    /// Contributed by extensions, in order, each name once; one named like
    /// a built-in or a host spec is ignored.
    extension: Vec<ServerSpec>,
    /// Registered by the host, in order, each name once.
    host: Vec<ServerSpec>,
    /// The bundles the host gives jdtls, in order, each once: merged into
    /// its `initializationOptions.bundles` as it launches ([`launched`](Self::launched)).
    jdtls_bundles: Vec<String>,
}

impl Registry {
    pub(crate) fn set_settings(&mut self, settings: LspSettings) {
        for (name, server) in &settings.servers {
            let known = builtin_specs().iter().any(|spec| spec.name == *name)
                || self.extension.iter().any(|spec| spec.name == *name)
                || self.host.iter().any(|spec| spec.name == *name);
            if server.enabled && server.command.is_none() && !known {
                log::warn!("language server {name} has no command, so it never starts");
            }
        }
        self.settings = settings;
    }

    pub(crate) fn settings(&self) -> &LspSettings {
        &self.settings
    }

    /// Replaces the extensions' specs with `specs`, a tier between the
    /// built-ins and the settings: the settings apply over each as over a
    /// built-in. One named like a built-in, a host spec or an earlier one
    /// is ignored, with a warning. Whether they changed.
    pub(crate) fn set_extension_specs(&mut self, specs: Vec<ServerSpec>) -> bool {
        if self.extension == specs {
            return false;
        }
        let builtins = builtin_specs();
        for (i, spec) in specs.iter().enumerate() {
            let name = &spec.name;
            if builtins.iter().any(|builtin| builtin.name == *name) {
                log::warn!("an extension's language server {name} is ignored: it's built in");
            } else if self.host.iter().any(|host| host.name == *name) {
                log::warn!("an extension's language server {name} is ignored: the host has one");
            } else if specs[..i].iter().any(|earlier| earlier.name == *name) {
                log::warn!("an extension's language server {name} is ignored: another has it");
            }
        }
        self.extension = specs;
        true
    }

    /// Adds `spec`, replacing a host spec of the same name. It wins over
    /// a built-in, extension or settings spec of that name, but settings
    /// can still turn it off.
    pub(crate) fn register(&mut self, spec: ServerSpec) {
        if self.extension.iter().any(|ext| ext.name == spec.name) {
            let name = &spec.name;
            log::warn!("an extension's language server {name} is ignored: the host has one");
        }
        match self.host.iter_mut().find(|host| host.name == spec.name) {
            Some(host) => *host = spec,
            None => self.host.push(spec),
        }
    }

    /// Sets the bundles (jar paths) the host gives jdtls, dropping repeats.
    /// Whether they changed.
    pub(crate) fn set_jdtls_bundles(&mut self, bundles: Vec<String>) -> bool {
        let mut kept: Vec<String> = Vec::with_capacity(bundles.len());
        for bundle in bundles {
            if !kept.contains(&bundle) {
                kept.push(bundle);
            }
        }
        if self.jdtls_bundles == kept {
            return false;
        }
        self.jdtls_bundles = kept;
        true
    }

    pub(crate) fn jdtls_bundles(&self) -> &[String] {
        &self.jdtls_bundles
    }

    /// `spec`, a spec from [`specs`](Self::specs), as a routed instance
    /// launches it, with the host bundles that reached it: jdtls's with
    /// them merged into its `initializationOptions` ([`with_bundles`]),
    /// none if they can't be; any other spec unchanged, with none. Kept
    /// out of `specs` so that new bundles don't restart a running jdtls:
    /// they apply on its next start.
    pub(crate) fn launched(&self, spec: ServerSpec) -> (ServerSpec, Vec<String>) {
        if spec.name != JDTLS || self.jdtls_bundles.is_empty() {
            return (spec, Vec::new());
        }
        match with_bundles(spec, &self.jdtls_bundles) {
            (spec, Ok(())) => (spec, self.jdtls_bundles.clone()),
            (spec, Err(_)) => (spec, Vec::new()),
        }
    }

    /// As [`launched`](Self::launched), for an instance at `root`: the
    /// built-in rust-analyzer's `initializationOptions` are its
    /// memory-conscious defaults for `root` with the user's options
    /// deep-merged on top (rust_analyzer_defaults.rs). A host's spec of
    /// that name is the host's alone. Worked out at each start, so a
    /// worktree made since counts from the next.
    pub(crate) fn launched_at(&self, spec: ServerSpec, root: &Path) -> (ServerSpec, Vec<String>) {
        let (spec, bundles) = self.launched(spec);
        (self.with_root_defaults(spec, root), bundles)
    }

    /// `spec` with what [`launched_at`](Self::launched_at) adds for `root`
    /// beside the bundles: the built-in rust-analyzer's defaults under the
    /// user's options; any other spec unchanged.
    pub(crate) fn with_root_defaults(&self, mut spec: ServerSpec, root: &Path) -> ServerSpec {
        if spec.name == RUST_ANALYZER && !self.host.iter().any(|host| host.name == spec.name) {
            let defaults = rust_analyzer_defaults::defaults(root);
            let user = spec.initialization_options.take();
            spec.initialization_options =
                Some(rust_analyzer_defaults::merged_under(defaults, user));
        }
        spec
    }

    /// Why the host's bundles can't reach jdtls's next launch, if they
    /// can't: see [`with_bundles`]. `None` with no bundles, or no jdtls.
    pub(crate) fn bundles_refused(&self) -> Option<BundlesRefused> {
        if self.jdtls_bundles.is_empty() {
            return None;
        }
        let jdtls = self.specs().into_iter().find(|spec| spec.name == JDTLS)?;
        with_bundles(jdtls, &self.jdtls_bundles).1.err()
    }

    /// Every server that may run now, in the order a language's server is
    /// chosen: the built-ins, then servers only the settings define (by
    /// name), then those extensions contribute (in the order given), then
    /// servers only the host does (in the order registered).
    /// None while `lsp.enabled` is false; none that its settings turn off,
    /// only the TypeScript server `lsp.typescript_server` picks, and only
    /// the Python server `lsp.python_server` does
    /// ([`LspSettings::chosen_python_server`]), even if the others have
    /// settings of their own. An add-on that runs only if it's found is
    /// left out while none of its languages has a main server
    /// ([`beside_a_main`]).
    pub(crate) fn specs(&self) -> Vec<ServerSpec> {
        if !self.settings.enabled {
            return Vec::new();
        }
        let builtins = builtin_specs();
        let builtin = |name: &str| builtins.iter().any(|spec| spec.name == name);
        let extension = self.extensions(&builtins);
        let contributed = |name: &str| extension.iter().any(|spec| spec.name == name);
        let names = builtins
            .iter()
            .map(|spec| spec.name.clone())
            .chain(
                self.settings
                    .servers
                    .keys()
                    .filter(|name| !builtin(name) && !contributed(name))
                    .cloned(),
            )
            .chain(extension.iter().map(|spec| spec.name.clone()))
            .chain(
                self.host
                    .iter()
                    .map(|spec| spec.name.clone())
                    .filter(|name| !builtin(name) && !self.settings.servers.contains_key(name)),
            );
        let (_, not_chosen) = typescript_server(self.settings.typescript_server);
        let not_chosen_python = not_chosen_python_servers(&self.settings);
        let python_environment = self.settings.python_environment.as_deref();
        let specs: Vec<ServerSpec> = names
            .filter(|name| name != not_chosen)
            .filter(|name| !not_chosen_python.contains(&name.as_str()))
            .filter_map(|name| self.spec(&name, &builtins, &extension))
            .map(|mut spec| {
                // A Python server runs in the environment the setting names
                // (python_env.rs); a change to it restarts the server.
                if serves_python(&spec) && spec.python_environment.is_none() {
                    spec.python_environment = python_environment.map(PathBuf::from);
                }
                spec
            })
            .collect();
        let beside: Vec<bool> = specs
            .iter()
            .map(|spec| beside_a_main(spec, &specs))
            .collect();
        specs
            .into_iter()
            .zip(beside)
            .filter_map(|(spec, kept)| kept.then_some(spec))
            .collect()
    }

    /// The extensions' specs that aren't ignored: none named like a
    /// built-in, a host spec or an earlier one.
    fn extensions(&self, builtins: &[ServerSpec]) -> Vec<&ServerSpec> {
        let mut kept: Vec<&ServerSpec> = Vec::new();
        for spec in &self.extension {
            let taken = builtins.iter().any(|builtin| builtin.name == spec.name)
                || self.host.iter().any(|host| host.name == spec.name)
                || kept.iter().any(|earlier| earlier.name == spec.name);
            if !taken {
                kept.push(spec);
            }
        }
        kept
    }

    /// The effective spec named `name`, if it's enabled and has a command.
    fn spec(
        &self,
        name: &str,
        builtins: &[ServerSpec],
        extension: &[&ServerSpec],
    ) -> Option<ServerSpec> {
        let settings = self.settings.servers.get(name);
        if settings.is_some_and(|server| !server.enabled) {
            return None;
        }
        if let Some(host) = self.host.iter().find(|spec| spec.name == name) {
            return Some(host.clone());
        }
        composed(name, settings, builtins, extension)
    }
}

/// The spec `name` runs with `settings`: the built-in's or extension's of
/// that name, from `builtins` then `extension`, with them laid over it, or
/// one they define on their own ([`extension_spec`]). `None` with neither,
/// or no command.
fn composed(
    name: &str,
    settings: Option<&LspServerSettings>,
    builtins: &[ServerSpec],
    extension: &[&ServerSpec],
) -> Option<ServerSpec> {
    let base = builtins
        .iter()
        .chain(extension.iter().copied())
        .find(|spec| spec.name == name)
        .cloned();
    match (base, settings) {
        (Some(base), Some(settings)) => Some(apply(base, settings)),
        (Some(base), None) => Some(base),
        (None, Some(settings)) => extension_spec(name, settings),
        (None, None) => None,
    }
}

/// What the server `name` runs with `settings`, as a manager composes it:
/// the built-in of that name, else the first of `extension` (the
/// extensions' specs), with `settings` laid over it, or the server they
/// define on their own. `None` with neither, or no command. For showing
/// what a server runs: whether it's turned off or chosen doesn't count,
/// and a spec the host registers, which wins over all of them, isn't here.
pub fn effective_spec(
    name: &str,
    settings: Option<&LspServerSettings>,
    extension: &[ServerSpec],
) -> Option<ServerSpec> {
    let extension: Vec<&ServerSpec> = extension.iter().collect();
    composed(name, settings, &builtin_specs(), &extension)
}

/// Whether `spec` may run among `specs`: unless it's an add-on that runs
/// only if it's found (ruff), which runs only beside a main server of one
/// of its languages. With none it's left out, so it never leads a
/// document in their place, and a missing one never shows as its status.
fn beside_a_main(spec: &ServerSpec, specs: &[ServerSpec]) -> bool {
    if !(spec.add_on && spec.only_if_found) {
        return true;
    }
    spec.languages.iter().any(|language| {
        specs
            .iter()
            .any(|main| !main.add_on && main.languages.contains(language))
    })
}

/// The spec of a server `settings` define on their own, as an extension's
/// `[contributes.lsp.<name>]` does: `None` without a `command`, or turned
/// off.
pub fn extension_spec(name: &str, settings: &LspServerSettings) -> Option<ServerSpec> {
    if !settings.enabled {
        return None;
    }
    let command = settings.command.as_deref()?;
    let base = ServerSpec {
        settings: Value::Object(serde_json::Map::new()),
        ..ServerSpec::new(name, command)
    };
    Some(apply(base, settings))
}

/// The servers a document in fe-syntax's `language` gets from `specs`
/// ([`Registry::specs`]): its primary, the first spec listing it that isn't
/// an add-on, and every add-on listing it, in order.
pub(crate) struct Servers<'a> {
    pub(crate) primary: Option<&'a ServerSpec>,
    pub(crate) add_ons: Vec<&'a ServerSpec>,
}

impl<'a> Servers<'a> {
    /// The primary, else the first add-on, whatever is running.
    pub(crate) fn lead(&self) -> Option<&'a ServerSpec> {
        self.primary.or_else(|| self.add_ons.first().copied())
    }
}

pub(crate) fn servers_for<'a>(specs: &'a [ServerSpec], language: &str) -> Servers<'a> {
    let mut servers = Servers {
        primary: None,
        add_ons: Vec::new(),
    };
    for spec in specs
        .iter()
        .filter(|s| s.languages.iter().any(|l| l == language))
    {
        if spec.add_on {
            servers.add_ons.push(spec);
        } else if servers.primary.is_none() {
            servers.primary = Some(spec);
        }
    }
    servers
}

/// The spec of the server a document in fe-syntax's `language` gets: the
/// lead of [`servers_for`].
pub(crate) fn server_for<'a>(specs: &'a [ServerSpec], language: &str) -> Option<&'a ServerSpec> {
    servers_for(specs, language).lead()
}

/// The folder a server runs in for `path`: `window_root` when the file is
/// under it (one server per window folder); otherwise the nearest ancestor
/// holding the first of `markers` found anywhere up the tree, so
/// `Cargo.lock`'s workspace beats a member's `Cargo.toml`; with none, the
/// file's own folder. Only checks that entries exist; a marker `*.ext`
/// matches any entry named `<something>.ext` (`holds_marker`).
pub fn server_root(path: &Path, window_root: Option<&Path>, markers: &[String]) -> PathBuf {
    let path = lexically_normal(path);
    if let Some(root) = window_root
        && root.is_absolute()
        && path.starts_with(root)
    {
        return root.to_path_buf();
    }
    let folder = path.parent().unwrap_or(&path);
    for marker in markers {
        if let Some(found) = folder.ancestors().find(|dir| holds_marker(dir, marker)) {
            return found.to_path_buf();
        }
    }
    folder.to_path_buf()
}

/// Whether `dir` holds `marker`: an entry of that name, or for a marker
/// `*.ext`, any entry whose name ends in `.ext` after a non-empty stem
/// (case-sensitive; no other glob syntax, so `*.sln` doesn't match `sln`,
/// `.sln` or `a.slnx.bak`). Files and folders alike count.
fn holds_marker(dir: &Path, marker: &str) -> bool {
    let Some(ext) = marker.strip_prefix("*.") else {
        return dir.join(marker).exists();
    };
    let suffix = format!(".{ext}");
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let name = entry.file_name();
        let name = name.as_encoded_bytes();
        name.len() > suffix.len() && name.ends_with(suffix.as_bytes())
    })
}

/// `path` with its `.` and `..` components resolved by name, so a path
/// through `..` isn't taken for one under the window root.
fn lexically_normal(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            // Only a normal component can be popped; a `..` with nothing
            // to cancel (or after another) stays, and one at the root is
            // dropped.
            Component::ParentDir => match out.components().next_back() {
                Some(Component::Normal(_)) => {
                    out.pop();
                }
                Some(Component::RootDir | Component::Prefix(_)) => {}
                _ => out.push(".."),
            },
            other => out.push(other),
        }
    }
    out
}

/// `spec` with what `settings` sets.
pub(crate) fn apply(mut spec: ServerSpec, settings: &LspServerSettings) -> ServerSpec {
    if let Some(command) = &settings.command {
        spec.command = command.into();
    }
    if let Some(args) = &settings.args {
        spec.args.clone_from(args);
    }
    if let Some(env) = &settings.env {
        spec.env = env.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    }
    if let Some(languages) = &settings.languages {
        spec.languages.clone_from(languages);
    }
    if let Some(readiness) = settings.readiness {
        spec.readiness = match readiness {
            LspReadiness::ServerStatus => ReadinessMode::ServerStatus,
            LspReadiness::Progress => ReadinessMode::Progress,
        };
    }
    if let Some(prefixes) = &settings.ready_ignores_progress {
        spec.ready_ignores_progress.clone_from(prefixes);
    }
    if let Some(markers) = &settings.root_markers {
        spec.root_markers.clone_from(markers);
    }
    if let Some(add_on) = settings.add_on {
        spec.add_on = add_on;
    }
    // A list set here is what's meant, over a built-in pointer, unless a
    // pointer is set here too.
    if let Some(globs) = &settings.watch_files {
        spec.watch_files.clone_from(globs);
        spec.watch_files_from = None;
    }
    if let Some(globs) = &settings.watch_excludes {
        spec.watch_excludes.clone_from(globs);
        spec.watch_excludes_from = None;
    }
    if let Some(pointer) = &settings.watch_files_from {
        spec.watch_files_from = Some(pointer.clone());
    }
    if let Some(pointer) = &settings.watch_excludes_from {
        spec.watch_excludes_from = Some(pointer.clone());
    }
    if let Some(ms) = settings.repoll_ms {
        spec.repoll = (ms > 0).then(|| Duration::from_millis(ms));
    }
    if let Some(options) = &settings.initialization_options {
        spec.initialization_options = Some(options.clone());
    }
    if let Some(settings) = &settings.settings {
        spec.settings = Value::Object(settings.clone());
    }
    spec
}

/// Why the host's jdtls bundles can't be merged into jdtls's
/// `initializationOptions` without replacing what the user wrote in
/// `[lsp.servers.jdtls] initialization_options`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BundlesRefused {
    /// The options aren't a table.
    OptionsNotATable,
    /// Their `bundles` isn't a list.
    BundlesNotAList,
}

/// `spec` with `bundles` appended to its `initializationOptions.bundles`,
/// after the ones already listed there (the user's
/// `[lsp.servers.jdtls] initialization_options`), skipping any listed
/// already. No options, or null ones, become `{ "bundles": [...] }`, and a
/// missing or null `bundles` a new list. Options that aren't an object, or
/// a `bundles` that isn't a list, are left as they are, with a warning,
/// and why: merging would replace what the user wrote.
pub(crate) fn with_bundles(
    mut spec: ServerSpec,
    bundles: &[String],
) -> (ServerSpec, Result<(), BundlesRefused>) {
    if bundles.is_empty() {
        return (spec, Ok(()));
    }
    let name = spec.name.clone();
    let options =
        (spec.initialization_options).get_or_insert_with(|| Value::Object(serde_json::Map::new()));
    if options.is_null() {
        *options = Value::Object(serde_json::Map::new());
    }
    let Value::Object(options) = options else {
        log::warn!(
            "{name}'s initialization_options aren't a table: the host's bundles aren't added"
        );
        return (spec, Err(BundlesRefused::OptionsNotATable));
    };
    let listed = (options.entry("bundles")).or_insert_with(|| Value::Array(Vec::new()));
    if listed.is_null() {
        *listed = Value::Array(Vec::new());
    }
    let Value::Array(listed) = listed else {
        log::warn!(
            "{name}'s initialization_options.bundles isn't a list: the host's bundles aren't added"
        );
        return (spec, Err(BundlesRefused::BundlesNotAList));
    };
    for bundle in bundles {
        if !listed.iter().any(|given| given.as_str() == Some(bundle)) {
            listed.push(Value::String(bundle.clone()));
        }
    }
    (spec, Ok(()))
}

/// Whether a running server's spec changing from `old` to `new` takes a
/// restart: anything but its `settings`, which `didChangeConfiguration`
/// carries.
pub(crate) fn needs_restart(old: &ServerSpec, new: &ServerSpec) -> bool {
    ServerSpec {
        settings: Value::Null,
        ..old.clone()
    } != ServerSpec {
        settings: Value::Null,
        ..new.clone()
    }
}
