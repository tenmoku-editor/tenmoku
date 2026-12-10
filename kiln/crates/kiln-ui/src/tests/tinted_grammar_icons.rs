// SPDX-License-Identifier: Apache-2.0

//! [`TintedIcons`] draws every language Tenmoku highlights, built in or a
//! first-party grammar, with a glyph of its own or its family's, never the
//! blank file, in a tint that isn't `file_icon.default`.

use std::collections::BTreeMap;

use crate::{Icon, IconRef, IconSet, TintedIcons, file_icons_tinted::*};

/// A language, its glyph and tint, and every extension and file name it
/// claims.
type Language = (
    &'static str,
    Icon,
    &'static str,
    &'static [&'static str],
    &'static [&'static str],
);

/// Each language, built in or a first-party grammar (and two whose cards are
/// still open: Pascal and pip's requirements files).
const LANGUAGES: &[Language] = &[
    ("ada", Icon::LetterA, CODE, &["adb", "ads", "ada"], &[]),
    ("angular", Icon::BrandAngular, WEB, &["component.html"], &[]),
    (
        "asm",
        Icon::Binary,
        CODE,
        &["asm", "s", "nasm", "masm"],
        &[],
    ),
    ("astro", Icon::BrandAstro, WEB, &["astro"], &[]),
    ("awk", Icon::FileTerminal, SCRIPT, &["awk", "gawk"], &[]),
    (
        "bash",
        Icon::FileTerminal,
        SCRIPT,
        &["sh", "bash", "zsh", "ksh"],
        &[
            "gradlew",
            "mvnw",
            ".bashrc",
            ".bash_profile",
            ".zshrc",
            ".zshenv",
            ".profile",
            ".zprofile",
            ".zlogin",
            ".zlogout",
            ".bash_login",
            ".bash_logout",
            ".bash_aliases",
            ".envrc",
            "PKGBUILD",
            "APKBUILD",
        ],
    ),
    ("batch", Icon::FileTerminal, SCRIPT, &["bat", "cmd"], &[]),
    ("bibtex", Icon::Sigma, MARKDOWN, &["bib", "bibtex"], &[]),
    (
        "bicep",
        Icon::BrandAzure,
        CONFIG,
        &["bicep", "bicepparam"],
        &[],
    ),
    ("blade", Icon::Braces, WEB, &["blade.php"], &[]),
    ("c", Icon::LetterC, CODE, &["c", "h"], &[]),
    (
        "clojure",
        Icon::Parentheses,
        CODE,
        &["clj", "cljs", "cljc", "edn", "bb"],
        &[],
    ),
    (
        "cmake",
        Icon::Triangle,
        CONFIG,
        &["cmake"],
        &["CMakeLists.txt"],
    ),
    (
        "cobol",
        Icon::Landmark,
        CODE,
        &["cob", "cbl", "cobol", "cpy", "ccp"],
        &[],
    ),
    (
        "commonlisp",
        Icon::Parentheses,
        CODE,
        &["lisp", "lsp", "cl", "asd", "asdf", "ros"],
        &[],
    ),
    (
        "cpp",
        Icon::BrandCpp,
        CODE,
        &["cc", "cpp", "cxx", "c++", "hh", "hpp", "hxx", "h++"],
        &[],
    ),
    ("csharp", Icon::BrandCSharp, CODE, &["cs"], &[]),
    ("css", Icon::BrandCss3, WEB, &["css"], &[]),
    ("csv", Icon::FileSpreadsheet, DATA, &["csv"], &[]),
    ("cuda", Icon::Gpu, CODE, &["cu", "cuh"], &[]),
    ("cue", Icon::SlidersHorizontal, CONFIG, &["cue"], &[]),
    (
        "cython",
        Icon::BrandPython,
        SCRIPT,
        &["pyx", "pxd", "pxi"],
        &[],
    ),
    ("d", Icon::LetterD, CODE, &["d", "di"], &[]),
    ("dart", Icon::Target, CODE, &["dart"], &[]),
    (
        "devicetree",
        Icon::Microchip,
        CODE,
        &["dts", "dtsi", "dtso"],
        &[],
    ),
    ("diff", Icon::FileDiff, DATA, &["diff", "patch"], &[]),
    (
        "dockerfile",
        Icon::BrandDocker,
        CONFIG,
        &["dockerfile"],
        &["Dockerfile", "Containerfile"],
    ),
    ("dot", Icon::Workflow, MARKDOWN, &["dot", "gv"], &[]),
    ("dotenv", Icon::FileKey, CONFIG, &["env"], &[".env"]),
    ("ejs", Icon::Braces, WEB, &["ejs"], &[]),
    ("elisp", Icon::Parentheses, CODE, &["el"], &[]),
    ("elixir", Icon::Droplet, CODE, &["ex", "exs"], &["mix.lock"]),
    ("elm", Icon::TreeDeciduous, CODE, &["elm"], &[]),
    ("erb", Icon::Braces, WEB, &["erb"], &[]),
    (
        "erlang",
        Icon::LetterE,
        CODE,
        &["erl", "hrl", "escript"],
        &["rebar.config"],
    ),
    ("fish", Icon::FileTerminal, SCRIPT, &["fish"], &[]),
    ("fluent", Icon::Languages, DATA, &["ftl"], &[]),
    (
        "fortran",
        Icon::Radical,
        CODE,
        &["f90", "f95", "f03", "f08"],
        &[],
    ),
    ("fsharp", Icon::LetterF, CODE, &["fs", "fsx"], &[]),
    ("gdscript", Icon::Gamepad2, SCRIPT, &["gd"], &[]),
    (
        "gitattributes",
        Icon::BrandGit,
        CONFIG,
        &[],
        &[".gitattributes"],
    ),
    (
        "gitcommit",
        Icon::BrandGit,
        CONFIG,
        &[],
        &[
            "COMMIT_EDITMSG",
            "MERGE_MSG",
            "TAG_EDITMSG",
            "SQUASH_MSG",
            "NOTES_EDITMSG",
            "EDIT_DESCRIPTION",
        ],
    ),
    (
        "gitconfig",
        Icon::BrandGit,
        CONFIG,
        &[],
        &[".gitconfig", ".gitmodules"],
    ),
    (
        "gitignore",
        Icon::BrandGit,
        CONFIG,
        &["gitignore"],
        &[
            ".gitignore",
            ".dockerignore",
            ".npmignore",
            ".prettierignore",
            ".eslintignore",
            ".stylelintignore",
            ".vscodeignore",
            ".helmignore",
            ".gcloudignore",
            ".ignore",
            ".rgignore",
            ".fdignore",
            "CODEOWNERS",
        ],
    ),
    (
        "gitrebase",
        Icon::BrandGit,
        CONFIG,
        &[],
        &["git-rebase-todo"],
    ),
    ("gleam", Icon::Sparkle, CODE, &["gleam"], &[]),
    (
        "glsl",
        Icon::Gpu,
        CODE,
        &["glsl", "vert", "frag", "geom", "comp", "tesc", "tese"],
        &[],
    ),
    ("go", Icon::BrandGolang, CODE, &["go"], &[]),
    (
        "gohtml",
        Icon::Braces,
        WEB,
        &["gohtml", "html.tmpl", "go.html"],
        &[],
    ),
    ("gomod", Icon::Package, CODE, &[], &["go.mod"]),
    (
        "gosum",
        Icon::FileLock,
        DATA,
        &[],
        &["go.sum", "go.work.sum"],
    ),
    ("gotmpl", Icon::Braces, WEB, &["gotmpl", "tmpl"], &[]),
    ("gowork", Icon::Package, CODE, &[], &["go.work"]),
    (
        "graphql",
        Icon::BrandGraphql,
        DATA,
        &["graphql", "gql", "graphqls"],
        &[],
    ),
    (
        "groovy",
        Icon::LetterG,
        CODE,
        &["groovy", "gradle", "gvy", "gy", "gsh"],
        &["Jenkinsfile"],
    ),
    (
        "handlebars",
        Icon::Braces,
        WEB,
        &["hbs", "handlebars", "mustache"],
        &[],
    ),
    ("haskell", Icon::Lambda, CODE, &["hs"], &[]),
    ("hcl", Icon::BrandTerraform, CONFIG, &["hcl"], &[]),
    ("heex", Icon::Braces, WEB, &["heex"], &[]),
    (
        "hlsl",
        Icon::Gpu,
        CODE,
        &["hlsl", "hlsli", "fx", "fxh"],
        &[],
    ),
    ("html", Icon::BrandHtml5, WEB, &["html", "htm"], &[]),
    ("http", Icon::Globe, WEB, &["http", "rest"], &[]),
    (
        "ini",
        Icon::SlidersHorizontal,
        CONFIG,
        &[
            "ini", "cfg", "service", "timer", "socket", "mount", "path", "target",
        ],
        &[
            ".editorconfig",
            ".npmrc",
            ".pypirc",
            ".flake8",
            ".coveragerc",
            ".pylintrc",
            "pylintrc",
        ],
    ),
    ("java", Icon::Coffee, CODE, &["java"], &[]),
    (
        "javascript",
        Icon::BrandJavascript,
        WEB,
        &["js", "mjs", "cjs", "jsx"],
        &[],
    ),
    (
        "jinja",
        Icon::Braces,
        WEB,
        &["jinja", "jinja2", "j2", "njk"],
        &[],
    ),
    (
        "json",
        Icon::FileBraces,
        DATA,
        &[
            "json",
            "jsonc",
            "webmanifest",
            "har",
            "jsonld",
            "geojson",
            "ipynb",
            "bowerrc",
            "jscsrc",
            "jslintrc",
            "vuerc",
            "eslintrc",
            "jsfmtrc",
            "jshintrc",
            "swcrc",
            "hintrc",
            "babelrc",
            "code-workspace",
            "code-snippets",
            "avsc",
        ],
        &[
            ".bowerrc",
            ".jscsrc",
            ".jslintrc",
            ".vuerc",
            ".eslintrc",
            ".jsfmtrc",
            ".jshintrc",
            ".swcrc",
            ".hintrc",
            ".babelrc",
            "composer.lock",
            "bun.lock",
            ".watchmanconfig",
            ".ember-cli",
            "Pipfile.lock",
            ".prettierrc",
            ".lintstagedrc",
            ".stylelintrc",
        ],
    ),
    ("json5", Icon::FileBraces, DATA, &["json5"], &[]),
    ("julia", Icon::LetterJ, SCRIPT, &["jl"], &[]),
    (
        "just",
        Icon::ListChecks,
        CONFIG,
        &["just"],
        &["justfile", ".justfile"],
    ),
    ("kdl", Icon::LetterK, CONFIG, &["kdl"], &[]),
    ("kotlin", Icon::BrandKotlin, CODE, &["kt", "kts"], &[]),
    (
        "latex",
        Icon::Sigma,
        MARKDOWN,
        &["tex", "sty", "cls", "ltx"],
        &[],
    ),
    ("lean", Icon::LetterL, CODE, &["lean"], &[]),
    ("less", Icon::BrandCss3, WEB, &["less"], &[]),
    ("liquid", Icon::Braces, WEB, &["liquid"], &[]),
    ("lua", Icon::Moon, SCRIPT, &["lua"], &[]),
    ("luau", Icon::Moon, SCRIPT, &["luau"], &[]),
    (
        "make",
        Icon::Hammer,
        CONFIG,
        &["mk", "mak"],
        &["Makefile", "GNUmakefile"],
    ),
    (
        "markdown",
        Icon::Markdown,
        MARKDOWN,
        &["md", "markdown", "mdx"],
        &[],
    ),
    ("matlab", Icon::Apple, CODE, &["m"], &[]),
    (
        "mermaid",
        Icon::Workflow,
        MARKDOWN,
        &["mmd", "mermaid"],
        &[],
    ),
    (
        "meson",
        Icon::Hammer,
        CONFIG,
        &[],
        &["meson.build", "meson.options", "meson_options.txt"],
    ),
    (
        "nginx",
        Icon::Server,
        CONFIG,
        &["nginx", "nginxconf"],
        &["nginx.conf"],
    ),
    ("nim", Icon::Crown, CODE, &["nim", "nims", "nimble"], &[]),
    ("nix", Icon::Snowflake, CONFIG, &["nix"], &[]),
    ("nu", Icon::FileTerminal, SCRIPT, &["nu"], &[]),
    ("objc", Icon::Apple, CODE, &["m"], &[]),
    ("ocaml", Icon::LetterO, CODE, &["ml"], &[]),
    (
        "pascal",
        Icon::Calculator,
        CODE,
        &["pas", "dpr", "dpk", "lpr"],
        &[],
    ),
    (
        "perl",
        Icon::LetterP,
        SCRIPT,
        &["pl", "pm", "t", "psgi"],
        &[],
    ),
    ("php", Icon::BrandPhp, SCRIPT, &["php"], &[]),
    (
        "pip-requirements",
        Icon::Package,
        SCRIPT,
        &[],
        &[
            "requirements-dev.txt",
            "requirements_dev.txt",
            "requirements-test.txt",
            "requirements_test.txt",
            "dev-requirements.txt",
            "test-requirements.txt",
            "requirements.in",
            "requirements-dev.in",
            "constraints.txt",
        ],
    ),
    (
        "powershell",
        Icon::BrandPowershell,
        SCRIPT,
        &["ps1", "psm1", "psd1"],
        &[],
    ),
    ("prisma", Icon::BrandPrisma, DATA, &["prisma"], &[]),
    (
        "properties",
        Icon::SlidersHorizontal,
        CONFIG,
        &["properties"],
        &["gradle.properties"],
    ),
    ("proto", Icon::FileBox, DATA, &["proto"], &[]),
    (
        "python",
        Icon::BrandPython,
        SCRIPT,
        &["py", "pyi", "pyw"],
        &[],
    ),
    ("r", Icon::LetterR, SCRIPT, &["r"], &[".Rprofile"]),
    (
        "racket",
        Icon::Parentheses,
        CODE,
        &["rkt", "rktl", "rktd"],
        &[],
    ),
    ("razor", Icon::Braces, WEB, &["cshtml", "razor"], &[]),
    ("rego", Icon::ShieldCheck, CONFIG, &["rego"], &[]),
    ("ron", Icon::FileBraces, DATA, &["ron"], &[]),
    ("rst", Icon::FileText, MARKDOWN, &["rst"], &[]),
    (
        "ruby",
        Icon::Gem,
        SCRIPT,
        &["rb", "gemspec", "rake", "ru", "podspec", "jbuilder"],
        &[
            "Gemfile",
            "Rakefile",
            "Podfile",
            "Vagrantfile",
            "Brewfile",
            "Guardfile",
            "Capfile",
            "Fastfile",
            "Dangerfile",
            "Appfile",
            "Matchfile",
            "Pluginfile",
            "Berksfile",
            "Thorfile",
            "Steepfile",
            ".irbrc",
            ".pryrc",
        ],
    ),
    ("rust", Icon::BrandRust, RUST, &["rs"], &[]),
    ("scala", Icon::Layers, CODE, &["scala", "sc"], &[]),
    (
        "scheme",
        Icon::Parentheses,
        CODE,
        &["scm", "ss", "sld"],
        &[],
    ),
    ("scss", Icon::BrandSass, WEB, &["scss"], &[]),
    ("solidity", Icon::Diamond, CODE, &["sol"], &[]),
    ("sql", Icon::Database, DATA, &["sql"], &[]),
    (
        "starlark",
        Icon::Star,
        CONFIG,
        &["bzl", "star", "bazel", "sky"],
        &[
            "BUILD",
            "BUILD.bazel",
            "WORKSPACE",
            "WORKSPACE.bazel",
            "MODULE.bazel",
            "Tiltfile",
        ],
    ),
    ("svelte", Icon::BrandSvelte, WEB, &["svelte"], &[]),
    ("swift", Icon::BrandSwift, CODE, &["swift"], &[]),
    (
        "terraform",
        Icon::BrandTerraform,
        CONFIG,
        &["tf", "tfvars"],
        &[],
    ),
    (
        "toml",
        Icon::FileCog,
        TOML,
        &["toml"],
        &[
            "Cargo.lock",
            "poetry.lock",
            "uv.lock",
            "Pipfile",
            "pdm.lock",
        ],
    ),
    ("tsv", Icon::FileSpreadsheet, DATA, &["tsv", "tab"], &[]),
    ("tsx", Icon::BrandReact, WEB, &["tsx"], &[]),
    ("twig", Icon::Sprout, WEB, &["twig"], &[]),
    (
        "typescript",
        Icon::BrandTypescript,
        WEB,
        &["ts", "mts", "cts"],
        &[],
    ),
    ("typst", Icon::LetterT, MARKDOWN, &["typ"], &[]),
    ("vba", Icon::LetterB, CODE, &["bas", "frm"], &[]),
    ("vbnet", Icon::LetterB, CODE, &["vb"], &[]),
    ("vbscript", Icon::LetterB, CODE, &["vbs", "vbe"], &[]),
    (
        "verilog",
        Icon::Microchip,
        CODE,
        &["v", "vh", "sv", "svh"],
        &[],
    ),
    ("verse", Icon::BrandFortnite, CODE, &["verse"], &[]),
    ("vhdl", Icon::Microchip, CODE, &["vhd", "vhdl"], &[]),
    (
        "vim",
        Icon::LetterV,
        SCRIPT,
        &["vim", "vimrc"],
        &["vimrc", ".vimrc", "_vimrc", ".gvimrc", ".exrc"],
    ),
    ("vue", Icon::BrandVue, WEB, &["vue"], &[]),
    ("wat", Icon::Binary, CODE, &["wat", "wast"], &[]),
    ("wgsl", Icon::Gpu, CODE, &["wgsl"], &[]),
    ("wit", Icon::FileBox, DATA, &["wit"], &[]),
    (
        "wolfram",
        Icon::LetterW,
        SCRIPT,
        &["wl", "wls", "wlt", "mt"],
        &[],
    ),
    (
        "xml",
        Icon::CodeXml,
        DATA,
        &[
            "xml",
            "svg",
            "plist",
            "csproj",
            "vbproj",
            "fsproj",
            "vcxproj",
            "jsproj",
            "proj",
            "props",
            "targets",
            "nuspec",
            "resx",
            "xaml",
            "axaml",
            "xsd",
            "xsl",
            "xslt",
            "wsdl",
            "xliff",
            "xlf",
            "rss",
            "atom",
            "kml",
            "gpx",
            "storyboard",
            "xib",
            "appxmanifest",
            "vsixmanifest",
            "pubxml",
            "ruleset",
            "csl",
        ],
        &[
            "web.config",
            "app.config",
            "nuget.config",
            "packages.config",
        ],
    ),
    (
        "yaml",
        Icon::FileSliders,
        CONFIG,
        &["yaml", "yml"],
        &[
            ".clang-format",
            ".clangd",
            ".clang-tidy",
            "CITATION.cff",
            ".gemrc",
            ".yamllint",
            "Procfile",
        ],
    ),
    ("zig", Icon::Zap, CODE, &["zig", "zon"], &[]),
];

/// Files a language claims that are drawn as a project file, a lock file or
/// an image instead of in the language's glyph.
const OTHER_GLYPHS: &[(&str, Icon, &str)] = &[
    ("x.jsx", Icon::BrandReact, WEB),
    ("gradlew", Icon::Package, CODE),
    ("mvnw", Icon::Package, CODE),
    ("Gemfile", Icon::Package, SCRIPT),
    ("Pipfile", Icon::Package, SCRIPT),
    ("gradle.properties", Icon::Package, CODE),
    ("x.csproj", Icon::Package, CODE),
    ("x.vbproj", Icon::Package, CODE),
    ("x.fsproj", Icon::Package, CODE),
    ("x.vcxproj", Icon::Package, CODE),
    ("x.jsproj", Icon::Package, CODE),
    ("x.proj", Icon::Package, CODE),
    ("x.nuspec", Icon::Package, CODE),
    ("composer.lock", Icon::FileLock, DATA),
    ("bun.lock", Icon::FileLock, DATA),
    ("Pipfile.lock", Icon::FileLock, DATA),
    ("Cargo.lock", Icon::FileLock, DATA),
    ("poetry.lock", Icon::FileLock, DATA),
    ("uv.lock", Icon::FileLock, DATA),
    ("pdm.lock", Icon::FileLock, DATA),
    ("mix.lock", Icon::FileLock, DATA),
    ("x.svg", Icon::FileImage, IMAGE),
    ("web.config", Icon::SlidersHorizontal, CONFIG),
    ("app.config", Icon::SlidersHorizontal, CONFIG),
    ("nuget.config", Icon::SlidersHorizontal, CONFIG),
    ("packages.config", Icon::SlidersHorizontal, CONFIG),
    ("rebar.config", Icon::SlidersHorizontal, CONFIG),
    (".dockerignore", Icon::BrandDocker, CONFIG),
    (".npmignore", Icon::BrandNpm, CONFIG),
    (".npmrc", Icon::BrandNpm, CONFIG),
    ("CODEOWNERS", Icon::BrandGithub, CONFIG),
];

/// Glyphs several languages share: the families, a language's dialects, and
/// `.m`, which Objective-C and MATLAB both claim (a file's icon comes from
/// its name, so MATLAB's draws as Objective-C's).
const SHARED: &[(&str, Icon, &[&str])] = &[
    (
        "Template",
        Icon::Braces,
        &[
            "ejs",
            "handlebars",
            "liquid",
            "jinja",
            "gotmpl",
            "gohtml",
            "razor",
            "erb",
            "blade",
            "heex",
        ],
    ),
    (
        "Lisp",
        Icon::Parentheses,
        &["racket", "scheme", "commonlisp", "elisp", "clojure"],
    ),
    ("Shader/GPU", Icon::Gpu, &["glsl", "hlsl", "wgsl", "cuda"]),
    (
        "Hardware",
        Icon::Microchip,
        &["verilog", "vhdl", "devicetree"],
    ),
    ("Low-level", Icon::Binary, &["asm", "wat"]),
    ("BASIC", Icon::LetterB, &["vba", "vbnet", "vbscript"]),
    ("Diagram", Icon::Workflow, &["mermaid", "dot"]),
    (
        "Shell",
        Icon::FileTerminal,
        &["bash", "fish", "nu", "awk", "batch"],
    ),
    ("Build", Icon::Hammer, &["make", "meson"]),
    (
        "Config",
        Icon::SlidersHorizontal,
        &["ini", "properties", "cue"],
    ),
    ("IDL", Icon::FileBox, &["proto", "wit"]),
    (
        "Git",
        Icon::BrandGit,
        &[
            "gitignore",
            "gitcommit",
            "gitrebase",
            "gitconfig",
            "gitattributes",
        ],
    ),
    (
        "Manifest",
        Icon::Package,
        &["gomod", "gowork", "pip-requirements"],
    ),
    ("JSON", Icon::FileBraces, &["json", "json5", "ron"]),
    ("Tables", Icon::FileSpreadsheet, &["csv", "tsv"]),
    ("Python", Icon::BrandPython, &["python", "cython"]),
    ("Lua", Icon::Moon, &["lua", "luau"]),
    ("LaTeX", Icon::Sigma, &["latex", "bibtex"]),
    ("CSS", Icon::BrandCss3, &["css", "less"]),
    ("Terraform", Icon::BrandTerraform, &["terraform", "hcl"]),
    ("`.m`", Icon::Apple, &["objc", "matlab"]),
];

/// A language's file names: `x.<ext>` for each extension, then its names.
fn files(extensions: &[&str], names: &[&str]) -> Vec<String> {
    (extensions.iter().map(|extension| format!("x.{extension}")))
        .chain(names.iter().map(|name| name.to_string()))
        .collect()
}

#[test]
fn every_supported_language_has_a_tinted_icon() {
    for &(language, glyph, tint, extensions, names) in LANGUAGES {
        assert!(
            !matches!(glyph, Icon::File | Icon::FileCode),
            "{language}: {glyph:?}"
        );
        assert_ne!(tint, DEFAULT, "{language}");
        for file in files(extensions, names) {
            let (glyph, tint) = OTHER_GLYPHS
                .iter()
                .find(|(name, ..)| *name == file)
                .map_or((glyph, tint), |&(_, glyph, tint)| (glyph, tint));
            assert_eq!(
                TintedIcons.file(&file),
                IconRef::Tinted(glyph, tint),
                "{language}: {file}"
            );
        }
    }
}

#[test]
fn family_members_share_their_family_glyph() {
    for &(family, glyph, members) in SHARED {
        for member in members {
            let Some(&(_, icon, _, extensions, names)) =
                LANGUAGES.iter().find(|(language, ..)| language == member)
            else {
                panic!("{family}: no language {member}");
            };
            assert_eq!(icon, glyph, "{family}: {member}");
            let file = &files(extensions, names)[0];
            assert_eq!(TintedIcons.file(file), glyph, "{family}: {file}");
        }
    }
}

#[test]
fn specific_marks_are_unique() {
    let shared = |language: &str| {
        SHARED
            .iter()
            .any(|(_, _, members)| members.contains(&language))
    };
    let mut owner: BTreeMap<String, &str> = BTreeMap::new();
    for &(family, glyph, _) in SHARED {
        owner.insert(format!("{glyph:?}"), family);
    }
    for &(language, glyph, ..) in LANGUAGES {
        if shared(language) {
            continue;
        }
        if let Some(other) = owner.insert(format!("{glyph:?}"), language) {
            panic!("{language} and {other} share {glyph:?}");
        }
    }
}
