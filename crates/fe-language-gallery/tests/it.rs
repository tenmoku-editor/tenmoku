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
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x00, 0x01, 0x00, 0x00,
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
    assert_eq!(by_id("markdown").problems, []);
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
