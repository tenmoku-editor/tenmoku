//! The workspace files a language server's launch runs, which consent to a
//! project's server covers ([`super`]): the program, as the launcher finds
//! it, a Python server's environment's interpreter, which its program and
//! the server run, and each script its arguments name. Only files under a
//! workspace root count: a plugin granted `fs.write:workspace` reaches no
//! others.
//!
//! A script is a file with a script's or a loadable module's extension, a
//! `#!` line or an execute bit, and an interpreter's first file operand,
//! whatever it looks like. For an interpreter, `node server` also counts as
//! Node resolves it, and `python -m pkg` the module or the whole package
//! `pkg` at the root or on the spec's `PYTHONPATH`. What those import from
//! elsewhere isn't followed, but for the symlinks in a directory that lead
//! under a root.
//!
//! A file decided on before (`tracked`) that the arguments still name is
//! reported whatever it holds now, or that it's missing: losing what made it
//! a script, or going away, is a change.

use std::{
    collections::BTreeSet,
    fs,
    io::Read as _,
    path::{Path, PathBuf},
};

use fe_lsp::{LoginPath, PythonEnv, ServerSpec};

use crate::lsp_consent::{
    PACKAGE_INCOMPLETE, PACKAGE_MAX_FILE_BYTES, ProjectInvocation, RunFiles, hash_file,
    workspace_tree_hash,
};

/// What a file's content is recorded as when it can't be read.
const UNREADABLE: &str = "unreadable";

/// What a file decided on is recorded as once it's gone.
const MISSING: &str = "missing";

/// Where Python keeps what it compiles as it runs: not part of a package's
/// content, or each run would change it.
const PYTHON_CACHE: &str = "__pycache__";

/// Extensions of scripts, and of the modules and programs runtimes load.
const SCRIPTS: &[&str] = &[
    "awk", "bash", "bat", "cjs", "class", "clj", "cmd", "cts", "dart", "dll", "dylib", "ex", "exe",
    "exs", "fish", "groovy", "jar", "jl", "js", "jsx", "ksh", "kts", "lua", "mjs", "mts", "node",
    "php", "pl", "pm", "ps1", "psm1", "py", "pyc", "pyd", "pyw", "pyz", "r", "rb", "scala", "sh",
    "so", "swift", "tcl", "ts", "tsx", "wasm", "zsh",
];

/// What Node tries after a script's name that isn't a file.
const NODE_SUFFIXES: [&str; 5] = [".js", ".cjs", ".mjs", ".json", ".node"];

/// What Node runs in a directory it's given.
const NODE_ENTRIES: [&str; 4] = ["package.json", "index.js", "index.json", "index.node"];

/// Flags, less their first `-`, whose value an interpreter loads, whatever
/// it looks like.
const LOAD_FLAGS: [&str; 5] = [
    "r",
    "-require",
    "-import",
    "-loader",
    "-experimental-loader",
];

/// What makes Python run a directory it's given.
const PYTHON_ENTRIES: [&str; 2] = ["__main__.py", "__main__.pyc"];

/// Whether `content`, a file's as recorded, is one that couldn't be read
/// whole: never taken for unchanged.
pub(super) fn incomplete(content: &str) -> bool {
    content
        .split_once(' ')
        .is_some_and(|(hash, _)| hash == UNREADABLE || hash == PACKAGE_INCOMPLETE)
}

/// Whether a launch of `spec` at `root` runs a program of an environment
/// found in the workspace: one under the `.venv` or `venv` of `root` or of
/// one of `roots`. Blocking: may run the login shell.
pub(super) fn runs_from_project_env(spec: &ServerSpec, root: &Path, roots: &[PathBuf]) -> bool {
    login().program(spec, root).is_some_and(|program| {
        std::iter::once(root)
            .chain(roots.iter().map(PathBuf::as_path))
            .any(|root| PythonEnv::project_holds(root, &program))
    })
}

/// The files under one of `roots` that a launch of `spec` at `root` runs,
/// `tracked` those decided on before. Blocking: reads them, and may run the
/// login shell.
pub(super) fn run_files(
    spec: &ServerSpec,
    root: &Path,
    roots: &[PathBuf],
    tracked: &BTreeSet<String>,
) -> RunFiles {
    let mut found = Found {
        tracked,
        roots: roots
            .iter()
            .flat_map(|root| [Some(root.clone()), dunce::canonicalize(root).ok()])
            .flatten()
            .collect(),
        files: RunFiles::new(),
    };
    let program = login().program(spec, root);
    if let Some(program) = &program {
        found.add(program);
        // Windows runs `tools/ls` as `tools/ls.exe`.
        if cfg!(windows) && program.extension().is_none() {
            found.add(&program.with_extension("exe"));
        }
    }
    if let Some(env) = fe_lsp::python_env(spec, root) {
        found.add(&env.python());
    }
    let run = program.as_deref().unwrap_or(&spec.command);
    let interpreter = ProjectInvocation {
        command: Some(run.to_string_lossy().into_owned()),
        ..ProjectInvocation::default()
    };
    let interprets = interpreter.runs_arbitrary_code();
    let mut python = is_python(run);
    // Whether the interpreter has what it runs, and whether any argument
    // so far may have been it.
    let mut operand = false;
    let mut maybe = false;
    let mut after_flag = false;
    let mut after_load_flag = false;
    let mut args = spec.args.iter();
    while let Some(arg) = args.next() {
        if python && let Some(module) = module_of(arg) {
            let module = match module {
                "" => args.next().map(String::as_str),
                attached => Some(attached),
            };
            if let Some(module) = module {
                found.module(spec, root, module);
            }
            operand = true;
            continue;
        }
        if let Some(flag) = arg.strip_prefix('-') {
            if let Some((name, value)) = flag.split_once('=') {
                let loads = interprets && LOAD_FLAGS.contains(&name);
                found.script(&root.join(value), interprets, loads);
            }
            // Code given on the line: what follows is its arguments.
            operand |= interprets && matches!(flag, "c" | "e");
            // `--` ends the flags.
            after_flag = !flag.contains('=') && flag != "-";
            after_load_flag = LOAD_FLAGS.contains(&flag);
            continue;
        }
        let flags_value = std::mem::take(&mut after_flag);
        let loaded = std::mem::take(&mut after_load_flag);
        if arg.is_empty() {
            continue;
        }
        let path = root.join(arg);
        if interprets && loaded {
            found.script(&path, interprets, true);
            continue;
        }
        // Also one a wrapper such as `env` runs.
        python |= is_python(Path::new(arg));
        // After a flag it may be the flag's value, as in `-r ./hook.js
        // server`: the first such counts, and the one after it still does.
        let first = interprets && !operand && path.exists() && !(flags_value && maybe);
        maybe |= first;
        operand |= first && !flags_value;
        found.script(&path, interprets, first);
    }
    found.files
}

/// Whether `program` is a Python interpreter, by its name.
fn is_python(program: &Path) -> bool {
    program
        .file_stem()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name == "py" || name.starts_with("python") || name.starts_with("pypy"))
}

/// The module `arg`, a Python flag, runs: what's after its `m` (empty if
/// the next argument names it).
fn module_of(arg: &str) -> Option<&str> {
    let flags = arg.strip_prefix('-')?;
    // Flags that take no value may come before it, as in `-Im`.
    let at = flags.find(|flag| !"bBdEhiIOPqsSuvx".contains(flag))?;
    flags[at..].strip_prefix('m')
}

/// The login shell's `PATH`, which bare commands are looked up on. The
/// tests don't run the user's.
fn login() -> &'static LoginPath {
    #[cfg(test)]
    {
        static NONE: std::sync::LazyLock<LoginPath> =
            std::sync::LazyLock::new(|| LoginPath::new("/nonexistent-shell"));
        &NONE
    }
    #[cfg(not(test))]
    LoginPath::system()
}

/// The files found so far.
struct Found<'a> {
    /// Those decided on before.
    tracked: &'a BTreeSet<String>,
    /// The workspace's roots, as given and resolved.
    roots: Vec<PathBuf>,
    files: RunFiles,
}

/// `path` as the files are keyed: without its `.` components.
fn named(path: &Path) -> PathBuf {
    path.components().collect()
}

impl Found<'_> {
    fn is_tracked(&self, path: &Path) -> bool {
        self.tracked.contains(&*named(path).to_string_lossy())
    }

    /// Records the file, or the directory's whole content, at `path`, if
    /// it's there and it, or what it links to, is under a root; or that it's
    /// missing, if it was decided on.
    fn add(&mut self, path: &Path) {
        let named = named(path);
        let key = named.to_string_lossy().into_owned();
        let Ok(file) = dunce::canonicalize(&named) else {
            if self.tracked.contains(&key) {
                self.files.insert(key, MISSING.to_owned());
            }
            return;
        };
        let roots = &self.roots;
        let inside = |path: &Path| roots.iter().any(|root| path.starts_with(root));
        // One decided on counts wherever it leads now.
        if !inside(&named) && !inside(&file) && !self.tracked.contains(&key) {
            return;
        }
        let content = if file.is_dir() {
            workspace_tree_hash(&file, PYTHON_CACHE, &inside)
        } else if file.is_file() {
            match fs::metadata(&file) {
                Ok(meta) if meta.len() > PACKAGE_MAX_FILE_BYTES => PACKAGE_INCOMPLETE.to_owned(),
                _ => hash_file(&file).unwrap_or_else(|| UNREADABLE.to_owned()),
            }
        } else {
            UNREADABLE.to_owned()
        };
        self.files
            .insert(key, [content, file.display().to_string()].join(" "));
    }

    /// Records what an argument naming `path` runs, if it's a script:
    /// `operand` if it's what an interpreter runs.
    fn script(&mut self, path: &Path, interprets: bool, operand: bool) {
        if self.is_tracked(path) {
            self.add(path);
        }
        if path.is_file() {
            if operand || is_script(path) {
                self.add(path);
            }
            return;
        }
        if !interprets {
            return;
        }
        self.suffixed(path);
        if path.is_dir() {
            self.directory(path);
        }
    }

    /// Records what Node tries for `path`, the name with each suffix.
    fn suffixed(&mut self, path: &Path) {
        for suffix in NODE_SUFFIXES {
            let mut with = path.as_os_str().to_owned();
            with.push(suffix);
            self.add(Path::new(&with));
        }
    }

    /// Records what an interpreter runs given the directory `path`: all of
    /// one of Python's, else what Node loads from it.
    fn directory(&mut self, path: &Path) {
        if PYTHON_ENTRIES
            .iter()
            .any(|entry| path.join(entry).is_file())
        {
            return self.add(path);
        }
        for entry in NODE_ENTRIES {
            self.add(&path.join(entry));
        }
        let package = path.join("package.json");
        let main = fs::metadata(&package)
            .ok()
            .filter(|meta| meta.is_file() && meta.len() <= PACKAGE_MAX_FILE_BYTES)
            .and_then(|_| fs::read(&package).ok())
            .and_then(|text| serde_json::from_slice::<serde_json::Value>(&text).ok());
        let Some(main) = main.as_ref().and_then(|json| json.get("main")?.as_str()) else {
            return;
        };
        // As Node resolves `main`: a file, with a suffix, or a folder's
        // index, never by another `package.json`, so nothing here recurses.
        let main = path.join(main);
        if !main.is_dir() {
            self.add(&main);
        }
        self.suffixed(&main);
        for index in &NODE_ENTRIES[1..] {
            self.add(&main.join(index));
        }
    }

    /// Records what `python -m module` runs from `root`, or the spec's
    /// `PYTHONPATH`: the package, whole, or the module's files, of its
    /// first name.
    fn module(&mut self, spec: &ServerSpec, root: &Path, module: &str) {
        let Some(name) = module.split('.').next().filter(|name| !name.is_empty()) else {
            return;
        };
        let path = spec
            .env
            .iter()
            .rev()
            .find(|(variable, _)| variable == "PYTHONPATH")
            .map(|(_, value)| value.as_str());
        let listed = path.into_iter().flat_map(std::env::split_paths);
        for base in std::iter::once(root.to_owned()).chain(listed.map(|dir| root.join(dir))) {
            let package = base.join(name);
            if package.is_dir() || self.is_tracked(&package) {
                self.add(&package);
            }
            // A module's file decided on and gone is a change: what's
            // imported then is some other.
            let base = named(&base);
            let gone: Vec<PathBuf> = self
                .tracked
                .iter()
                .map(PathBuf::from)
                .filter(|file| file.parent() == Some(&base) && is_module(file, name))
                .collect();
            for file in gone {
                self.add(&file);
            }
            let Ok(entries) = fs::read_dir(&base) else {
                continue;
            };
            for entry in entries.flatten() {
                let file = PathBuf::from(entry.file_name());
                if is_module(&file, name) {
                    self.add(&base.join(file));
                }
            }
        }
    }
}

/// Whether `file`'s name is one Python imports as the module `name`:
/// `name.py`, or an extension module such as `name.cpython-312-darwin.so`.
fn is_module(file: &Path, name: &str) -> bool {
    let ours = file
        .file_name()
        .and_then(|file| file.to_str())
        .and_then(|file| file.strip_prefix(name))
        .is_some_and(|rest| rest.starts_with('.'));
    ours && file
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| matches!(extension, "py" | "pyw" | "pyc" | "pyd" | "so"))
}

/// Whether the file at `path` is a script, or a module or program a runtime
/// loads: by its extension, a `#!` line or an execute bit.
fn is_script(path: &Path) -> bool {
    let extension = path.extension().and_then(|extension| extension.to_str());
    if extension.is_some_and(|extension| {
        SCRIPTS
            .iter()
            .any(|script| script.eq_ignore_ascii_case(extension))
    }) {
        return true;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        if fs::metadata(path).is_ok_and(|meta| meta.permissions().mode() & 0o111 != 0) {
            return true;
        }
    }
    let mut start = [0; 2];
    fs::File::open(path).is_ok_and(|mut file| file.read_exact(&mut start).is_ok())
        && start == *b"#!"
}
