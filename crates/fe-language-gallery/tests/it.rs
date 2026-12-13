//! The gallery generated with a stub renderer: the page, its images and its
//! manifest, the problem badges and the `--check` allowlist. Rendering for
//! real needs a window, which fe-gpui's `language_gallery` example opens;
//! nextest never renders.

use std::{
    cell::RefCell,
    fs,
    path::{Path, PathBuf},
};

use fe_language_gallery::{
    KnownProblems, Manifest, Options, ProblemKind, Renderer, Sample, Size, Sources, Theme, collect,
    generate,
};

/// A 1×1 transparent PNG.
const PNG: [u8; 67] = [
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0a, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae,
    0x42, 0x60, 0x82,
];

/// Draws nothing: every render is [`PNG`]. Records what it was asked for.
#[derive(Default)]
struct Stub {
    rendered: RefCell<Vec<(String, Theme)>>,
}

impl Renderer for Stub {
    fn render(&self, sample: &Sample, theme: Theme, _: Size) -> Result<Vec<u8>, String> {
        assert!(!sample.text.is_empty(), "{} has its text", sample.id);
        (self.rendered.borrow_mut()).push((sample.id.clone(), theme));
        Ok(PNG.to_vec())
    }
}

fn repository() -> PathBuf {
    // Read at run time: a path compiled in can name a deleted snapshot.
    let manifest = std::env::var_os("CARGO_MANIFEST_DIR").expect("run by cargo");
    Path::new(&manifest).join("../..")
}

/// The repository's languages, `languages` only, into `out`, with no
/// WebAssembly modules (the gate builds none): those are drawn plain, with a
/// `no-module` problem.
fn options(out: &Path, languages: &[&str]) -> Options {
    let mut options = Options::new(&repository(), out.join("page"));
    options.sources.modules = out.join("no-modules");
    options.languages = languages.iter().map(|id| (*id).to_owned()).collect();
    options.known = KnownProblems::default();
    options
}

fn read(file: &Path) -> String {
    fs::read_to_string(file).unwrap_or_else(|error| panic!("{}: {error}", file.display()))
}

#[test]
fn three_languages_make_a_page_of_cards_in_both_themes() {
    // Built in; WebAssembly; built in with injections (Markdown's fences).
    let languages = ["rust", "zig", "markdown"];
    let dir = tempfile::tempdir().unwrap();
    let options = options(dir.path(), &languages);
    let stub = Stub::default();
    let manifest = generate(&stub, &options).unwrap();

    let ids: Vec<&str> = manifest.languages.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, ["markdown", "rust", "zig"]);
    assert_eq!(
        stub.rendered.borrow().len(),
        6,
        "each language in each theme"
    );
    let page = &options.out;
    let html = read(&page.join("index.html"));
    for entry in &manifest.languages {
        assert!(
            html.contains(&format!(">{}</h3>", entry.name)),
            "{}",
            entry.id
        );
        for extension in &entry.extensions {
            assert!(html.contains(&format!(".{extension}")), "{extension}");
        }
        for theme in Theme::ALL {
            let image = format!("img/{}.{}.png", entry.id, theme.name());
            assert_eq!(entry.images.get(&theme), Some(&image));
            assert!(html.contains(&format!("\"{image}\"")), "{image}");
            assert_eq!(fs::read(page.join(&image)).unwrap(), PNG, "{image}");
        }
    }
    let by_id = |id: &str| manifest.languages.iter().find(|e| e.id == id).unwrap();
    assert_eq!(by_id("rust").kind, fe_language_gallery::Kind::Native);
    assert_eq!(by_id("zig").kind, fe_language_gallery::Kind::Wasm);
    assert_eq!(by_id("zig").name, "Zig");
    assert!(
        by_id("zig")
            .source
            .as_deref()
            .unwrap()
            .starts_with("https://github.com/")
    );
    assert_eq!(by_id("zig").license.as_deref(), Some("MIT"));
    // Native samples parse cleanly and highlight, their injections too.
    assert_eq!(by_id("rust").problems, []);
    // Markdown's Mermaid fence needs a WebAssembly grammar, not built here.
    let markdown = &by_id("markdown").problems;
    assert_eq!(markdown.len(), 1, "{markdown:?}");
    assert_eq!(markdown[0].kind, ProblemKind::NoModule);
    assert!(markdown[0].detail.starts_with("mermaid: "), "{markdown:?}");
    let zig: Vec<ProblemKind> = by_id("zig").problems.iter().map(|p| p.kind).collect();
    assert_eq!(zig, [ProblemKind::NoModule]);

    let json = read(&page.join("manifest.json"));
    assert_eq!(Manifest::parse(&json).unwrap(), manifest);
    assert_eq!(Manifest::parse(&manifest.to_json()).unwrap(), manifest);

    // Self-contained: no script or stylesheet from anywhere else.
    assert!(!html.contains("<link"), "no stylesheet links");
    assert!(!html.contains("<script src"), "no script files");
    assert!(!html.contains("src=\"http"), "nothing loaded from the web");
    assert!(html.contains("loading=\"lazy\""));
}

#[test]
fn a_parse_error_is_badged_and_fails_the_check_unless_known() {
    let dir = tempfile::tempdir().unwrap();
    let samples = dir.path().join("samples");
    fs::create_dir(&samples).unwrap();
    fs::write(samples.join("rust.rs"), "fn main( {\n    let x = ;\n}\n").unwrap();
    let mut options = options(dir.path(), &["rust"]);
    options.sources.native = vec![samples];

    let manifest = generate(&Stub::default(), &options).unwrap();
    let problems = &manifest.languages[0].problems;
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert_eq!(problems[0].kind, ProblemKind::ParseError);
    let html = read(&options.out.join("index.html"));
    assert!(
        html.contains("<span class=\"badge\""),
        "the card has a badge"
    );
    assert!(
        html.contains("<section id=\"problems\">"),
        "and the page lists it"
    );
    let unlisted = manifest.unlisted_problems();
    assert_eq!(unlisted.len(), 1);
    assert!(unlisted[0].starts_with("rust: parse-error"), "{unlisted:?}");

    let known = "[rust]\nparse-error = \"the sample is broken on purpose\"\n";
    options.known = KnownProblems::parse(known).unwrap();
    let manifest = generate(&Stub::default(), &options).unwrap();
    assert_eq!(manifest.unlisted_problems(), Vec::<String>::new());
    assert!(options.known.stale(&manifest).is_empty());
    let html = read(&options.out.join("index.html"));
    assert!(html.contains("<span class=\"badge known\""));
    assert!(html.contains("the sample is broken on purpose"));

    assert!(KnownProblems::parse("[rust]\nbroken = \"why\"\n").is_err());
    KnownProblems::checked_in();
}

#[test]
fn every_wasm_grammar_with_a_sample_is_listed_and_one_without_is_a_problem() {
    let root = repository();
    let sources = Sources::repository(&root);
    let manifest = collect(&sources, &[], &Theme::ALL, str::to_owned).unwrap();
    let mut with_samples = 0;
    for dir in fs::read_dir(&sources.grammars).unwrap() {
        let dir = dir.unwrap().path();
        let has_sample = (fs::read_dir(dir.join("test")).into_iter().flatten())
            .flatten()
            .any(|file| file.file_name().to_string_lossy().starts_with("sample."));
        if !dir.join("extension.toml").is_file() || !has_sample {
            continue;
        }
        with_samples += 1;
        let id = dir.file_name().unwrap().to_string_lossy().into_owned();
        let entry = (manifest.languages.iter())
            .find(|entry| entry.id == id)
            .unwrap_or_else(|| panic!("{id} is in the manifest"));
        assert!(entry.sample.is_some(), "{id} has its sample");
    }
    assert!(with_samples > 50, "{with_samples} grammars with samples");
    // Each built-in language has its golden sample.
    for id in fe_syntax::language_names() {
        let entry = manifest.languages.iter().find(|e| e.id == id).unwrap();
        assert!(entry.sample.is_some(), "{id} has a sample");
    }

    let dir = tempfile::tempdir().unwrap();
    let extension = dir.path().join("grammars/nosample");
    fs::create_dir_all(&extension).unwrap();
    fs::write(
        extension.join("extension.toml"),
        "name = \"No sample syntax\"\nlicense = \"MIT\"\n\n[[contributes.grammars]]\n\
         language = \"nosample\"\nwasm = \"tree-sitter-nosample.wasm\"\nextensions = [\"nos\"]\n",
    )
    .unwrap();
    let mut options = options(dir.path(), &["nosample"]);
    options.sources.grammars = dir.path().join("grammars");
    let manifest = generate(&Stub::default(), &options).unwrap();
    let entry = &manifest.languages[0];
    assert_eq!(entry.name, "No sample");
    assert_eq!(entry.sample, None);
    assert!(entry.images.is_empty());
    let kinds: Vec<ProblemKind> = entry.problems.iter().map(|p| p.kind).collect();
    assert_eq!(kinds, [ProblemKind::NoSample]);
    assert!(read(&options.out.join("index.html")).contains(">no sample</div>"));
}

/// A grammar directory under `grammars` for `id`, whose module is `wasm`,
/// for `.{id}` files, injecting `needs`.
fn grammar(grammars: &Path, id: &str, wasm: &str, needs: &[&str]) {
    let dir = grammars.join(id);
    fs::create_dir_all(dir.join("test")).unwrap();
    fs::write(
        dir.join("extension.toml"),
        format!(
            "name = \"{id} syntax\"\nlicense = \"MIT\"\n\n[[contributes.grammars]]\n\
             language = \"{id}\"\nwasm = \"{wasm}\"\nextensions = [\"{id}\"]\n\
             highlights = \"highlights.scm\"\n"
        ),
    )
    .unwrap();
    fs::write(
        dir.join("grammar-source.toml"),
        format!("parity_needs = {needs:?}\n"),
    )
    .unwrap();
    fs::write(dir.join("highlights.scm"), "(string) @string\n").unwrap();
    fs::write(dir.join(format!("test/sample.{id}")), "{\"a\": \"b\"}\n").unwrap();
}

/// Options over `dir/grammars`, with fe-syntax's JSON fixture as the one
/// built module.
fn with_json_module(dir: &Path, languages: &[&str]) -> Options {
    let mut options = options(dir, languages);
    options.sources.grammars = dir.join("grammars");
    options.sources.modules = dir.join("modules");
    fs::create_dir_all(&options.sources.grammars).unwrap();
    fs::create_dir_all(&options.sources.modules).unwrap();
    fs::copy(
        repository().join("crates/fe-syntax/tests/fixtures/tree-sitter-json.wasm"),
        options.sources.modules.join("tree-sitter-json.wasm"),
    )
    .unwrap();
    options
}

/// The details of `id`'s problems, each a `no-module` one.
fn unbuilt<'a>(manifest: &'a Manifest, id: &str) -> Vec<&'a str> {
    let entry = manifest.languages.iter().find(|e| e.id == id).unwrap();
    (entry.problems.iter())
        .map(|problem| {
            assert_eq!(problem.kind, ProblemKind::NoModule, "{problem:?}");
            problem.detail.split(": ").next().unwrap()
        })
        .collect()
}

#[test]
fn a_missing_injected_grammar_is_a_problem_of_the_cards_that_need_it() {
    let dir = tempfile::tempdir().unwrap();
    // Built itself, and highlighted, but what it injects isn't.
    let mut options = with_json_module(dir.path(), &["zzhost"]);
    let grammars = options.sources.grammars.clone();
    grammar(&grammars, "zzhost", "tree-sitter-json.wasm", &["zzdep"]);
    grammar(&grammars, "zzdep", "tree-sitter-zzdep.wasm", &[]);
    let manifest = generate(&Stub::default(), &options).unwrap();
    assert_eq!(unbuilt(&manifest, "zzhost"), ["zzdep"]);
    assert_eq!(manifest.unlisted_problems().len(), 1);

    // A built-in's fence, by extension or name, and what that one needs.
    grammar(&grammars, "zzmid", "tree-sitter-json.wasm", &["zzleaf"]);
    grammar(&grammars, "zzleaf", "tree-sitter-zzleaf.wasm", &["zzmid"]);
    let samples = dir.path().join("samples");
    fs::create_dir(&samples).unwrap();
    fs::write(
        samples.join("markdown.md"),
        "# T\n\n```zzhost\n{}\n```\n\n> ```zzmid,x\n> {}\n> ```\n\n```rust\n```\n",
    )
    .unwrap();
    options.sources.native = vec![samples];
    options.languages = vec!["markdown".to_owned()];
    let manifest = generate(&Stub::default(), &options).unwrap();
    assert_eq!(unbuilt(&manifest, "markdown"), ["zzdep", "zzleaf"]);
}

#[test]
fn a_registered_wasm_grammar_stays_wasm_in_the_next_page() {
    let dir = tempfile::tempdir().unwrap();
    let options = with_json_module(dir.path(), &["zzjson"]);
    grammar(
        &options.sources.grammars,
        "zzjson",
        "tree-sitter-json.wasm",
        &[],
    );
    let first = generate(&Stub::default(), &options).unwrap();
    assert!(fe_syntax::language_names().any(|name| name == "zzjson"));
    assert_eq!(first.languages[0].kind, fe_language_gallery::Kind::Wasm);
    assert_eq!(first.languages[0].problems, []);
    assert_eq!(generate(&Stub::default(), &options).unwrap(), first);
}

#[test]
fn every_built_in_language_has_its_files_licence_and_source() {
    let sources = Sources::repository(&repository());
    let manifest = collect(&sources, &[], &Theme::ALL, str::to_owned).unwrap();
    let native =
        (manifest.languages.iter()).filter(|entry| entry.kind == fe_language_gallery::Kind::Native);
    for entry in native {
        assert!(entry.license.is_some(), "{} has a licence", entry.id);
        // CSV and TSV are our own grammar, with no upstream.
        let source = entry.source.as_deref().unwrap_or_default();
        let ours = matches!(entry.id.as_str(), "csv" | "tsv");
        assert!(
            ours != source.starts_with("https://"),
            "{}: {source:?}",
            entry.id
        );
    }
    let by_id = |id: &str| manifest.languages.iter().find(|e| e.id == id).unwrap();
    let source = |id: &str| by_id(id).source.clone().unwrap();
    assert!(source("python").starts_with("https://crates.io/crates/tree-sitter-python/"));
    assert!(source("tsx").starts_with("https://crates.io/crates/tree-sitter-typescript/"));
    assert!(source("gitignore").contains("/tree-sitter-gitignore/tree/"));
    assert_eq!(by_id("ini").license.as_deref(), Some("Apache-2.0"));
    // Every extension and file name the build chooses them by, those with
    // an extension directory included.
    assert!(by_id("python").extensions.contains(&"pyi".to_owned()));
    assert!(by_id("javascript").extensions.contains(&"jsx".to_owned()));
    assert!(by_id("toml").file_names.contains(&"Cargo.lock".to_owned()));
    assert!(by_id("json").file_names.contains(&".babelrc".to_owned()));
}

#[test]
fn the_stubs_png_decodes() {
    let image = image::load_from_memory_with_format(&PNG, image::ImageFormat::Png).unwrap();
    assert_eq!((image.width(), image.height()), (1, 1));
}
