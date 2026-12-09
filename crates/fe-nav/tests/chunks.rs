//! `extract_chunks`: one file cut into searchable chunks, with offsets into
//! the loaded text.

use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

use fe_buffer::Buffer;
use fe_nav::{Chunk, ChunkKind, MAX_FILE_CHUNKS, OutlineKind, Skipped, extract, extract_chunks};

const RUST: &str = "\
//! Talking to the server.

use std::time::Duration;

/// Retries a request the server cancelled.
/// Gives up after three tries.
pub fn retry_request(tries: u32) -> bool {
    tries < 3
}

impl Client {
    /// Sends one request.
    fn send(&self) {}

    // Closes the connection.
    #[inline]
    fn close(&self) {}
}

/// A client of the server.
#[derive(Debug)]
pub struct Client {
    timeout: Duration,
}
";

/// The file as the editor's loader reads it.
fn loaded(path: &Path) -> Buffer {
    Buffer::from_reader(fs::File::open(path).unwrap()).unwrap()
}

/// `root/rel`'s chunks, after checking each one's rows and doc against the
/// loaded text.
fn checked(root: &Path, rel: &str) -> Vec<Chunk> {
    let file = extract_chunks(root, Path::new(rel)).unwrap();
    let buffer = loaded(&root.join(rel));
    let text = buffer.text();
    let metadata = fs::metadata(root.join(rel)).unwrap();
    assert_eq!(file.rel, PathBuf::from(rel));
    assert_eq!(file.len, metadata.len());
    assert_eq!(file.modified, Some(metadata.modified().unwrap()));
    assert!(!file.truncated);
    for chunk in &file.chunks {
        assert!(chunk.range.start < chunk.range.end, "{chunk:?}");
        assert!(chunk.range.end <= text.len(), "{chunk:?}");
        let start = text.offset_to_point(chunk.range.start);
        let end = text.offset_to_point(chunk.range.end);
        let last = if end.column == 0 {
            end.row
        } else {
            end.row + 1
        };
        assert_eq!(chunk.rows, start.row..last, "{rel}: {chunk:?}'s rows");
        if let Some(doc) = &chunk.doc {
            assert!(doc.end <= text.len());
        }
    }
    file.chunks
}

/// The loaded text of `range` in `root/rel`.
fn text_at(root: &Path, rel: &str, range: std::ops::Range<usize>) -> String {
    loaded(&root.join(rel)).text().slice_to_string(range)
}

fn named<'a>(chunks: &'a [Chunk], name: &str) -> &'a Chunk {
    (chunks.iter())
        .find(|chunk| chunk.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("no chunk named {name} in {chunks:#?}"))
}

#[test]
fn rust_definitions_with_doc_comments() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("lf.rs"), RUST).unwrap();
    fs::write(root.join("crlf.rs"), RUST.replace('\n', "\r\n")).unwrap();
    for rel in ["lf.rs", "crlf.rs"] {
        let chunks = checked(root, rel);
        let kinds: Vec<_> = (chunks.iter())
            .map(|chunk| {
                (
                    chunk.kind,
                    chunk.name.as_deref(),
                    chunk.container.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            kinds,
            [
                (ChunkKind::Header, None, None),
                (
                    ChunkKind::Definition(OutlineKind::Function),
                    Some("retry_request"),
                    None
                ),
                (
                    ChunkKind::Definition(OutlineKind::Method),
                    Some("send"),
                    Some("impl Client")
                ),
                (
                    ChunkKind::Definition(OutlineKind::Method),
                    Some("close"),
                    Some("impl Client")
                ),
                (
                    ChunkKind::Definition(OutlineKind::Struct),
                    Some("Client"),
                    None
                ),
            ],
            "{rel}"
        );
        let doc_of = |name: &str| {
            let chunk = named(&chunks, name);
            let doc = chunk.doc.clone().expect("a doc");
            assert_eq!(chunk.range.start, doc.start, "{name} starts at its doc");
            text_at(root, rel, doc)
        };
        // Line endings as loaded.
        assert_eq!(
            doc_of("retry_request"),
            "/// Retries a request the server cancelled.\n/// Gives up after three tries."
        );
        assert_eq!(doc_of("send"), "/// Sends one request.");
        // Past the attribute.
        assert_eq!(doc_of("close"), "// Closes the connection.");
        assert_eq!(doc_of("Client"), "/// A client of the server.");
        let client = named(&chunks, "Client");
        assert!(
            text_at(root, rel, client.range.clone()).ends_with("timeout: Duration,\n}"),
            "{rel}: the struct runs to its end"
        );
        assert_eq!(client.rows, 19..24);
        assert_eq!(named(&chunks, "retry_request").rows, 4..9);
    }
}

#[test]
fn python_docstring_is_the_doc() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let python = "\
import os


@cache
def retry_request(tries: int,
                  delay: float) -> bool:
    \"\"\"Retries a request the server cancelled.

    Gives up after three tries.
    \"\"\"
    return tries < 3


def plain():
    return 1


# Sends one request.
def send():
    'One line.'
";
    fs::write(root.join("client.py"), python).unwrap();
    let chunks = checked(root, "client.py");
    let names: Vec<_> = (chunks.iter()).map(|chunk| chunk.name.as_deref()).collect();
    assert_eq!(
        names,
        [None, Some("retry_request"), Some("plain"), Some("send")]
    );

    let retry = named(&chunks, "retry_request");
    assert_eq!(
        text_at(root, "client.py", retry.doc.clone().unwrap()),
        "\"\"\"Retries a request the server cancelled.\n\n    Gives up after three tries.\n    \"\"\""
    );
    assert!(retry.words.doc.contains(&"server".to_owned()));
    assert!(!retry.words.body.contains(&"server".to_owned()));
    assert!(retry.words.body.contains(&"delay".to_owned()));
    // The decorator isn't a doc.
    assert_eq!(retry.rows, 4..11);

    assert_eq!(named(&chunks, "plain").doc, None);

    // A docstring wins over a comment above, which the chunk still takes.
    let send = named(&chunks, "send");
    assert_eq!(
        text_at(root, "client.py", send.doc.clone().unwrap()),
        "'One line.'"
    );
    assert_eq!(send.rows, 17..20);
}

#[test]
fn long_function_is_windowed() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut rust = String::from("/// Counts the steps.\nfn long() {\n");
    for row in 2..199 {
        rust.push_str(&format!("    let step_{row} = {row};\n"));
    }
    rust.push_str("}\n");
    fs::write(root.join("long.rs"), &rust).unwrap();
    let chunks = checked(root, "long.rs");
    assert_eq!(rust.lines().count(), 200);
    let rows: Vec<_> = chunks.iter().map(|chunk| chunk.rows.clone()).collect();
    assert_eq!(rows, [0..60, 50..110, 100..160, 150..200]);
    for chunk in &chunks {
        assert_eq!(chunk.kind, ChunkKind::Definition(OutlineKind::Function));
        assert_eq!(chunk.name.as_deref(), Some("long"));
        assert_eq!(chunk.words.name, ["long"]);
        assert_eq!(
            text_at(root, "long.rs", chunk.doc.clone().unwrap()),
            "/// Counts the steps."
        );
        assert_eq!(chunk.words.doc, ["count", "the", "step"]);
        assert!(!chunk.words.body.contains(&"count".to_owned()));
    }
    // A word near the end is in the last window only.
    let has = |chunk: &Chunk, word: &str| chunk.words.body.contains(&word.to_owned());
    assert!(has(&chunks[3], "step_190"));
    assert!(!chunks[..3].iter().any(|chunk| has(chunk, "step_190")));
    // The overlap is in both.
    assert!(has(&chunks[0], "step_55") && has(&chunks[1], "step_55"));
    assert_eq!(chunks[0].range.start, 0);
    assert_eq!(chunks[3].range.end, rust.len() - "\n".len());
}

#[test]
fn header_and_markdown_sections() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let chunks = {
        fs::write(root.join("lib.rs"), RUST).unwrap();
        checked(root, "lib.rs")
    };
    let header = &chunks[0];
    assert_eq!(header.kind, ChunkKind::Header);
    assert_eq!((&header.name, &header.doc), (&None, &None));
    assert_eq!(header.rows, 0..4);
    assert_eq!(header.range, 0..RUST.find("/// Retries").unwrap());
    assert!(header.words.body.contains(&"duration".to_owned()));

    let markdown = "\
# Ask the codebase

Type a question.

## Chunks

A definition with its doc.

## Words

Split and folded.
";
    fs::write(root.join("README.md"), markdown).unwrap();
    let chunks = checked(root, "README.md");
    let sections: Vec<_> = (chunks.iter())
        .map(|chunk| {
            (
                chunk.kind,
                chunk.name.as_deref(),
                chunk.container.as_deref(),
                chunk.rows.clone(),
            )
        })
        .collect();
    assert_eq!(
        sections,
        [
            (ChunkKind::Section, Some("Ask the codebase"), None, 0..11),
            (
                ChunkKind::Section,
                Some("Chunks"),
                Some("Ask the codebase"),
                4..8
            ),
            (
                ChunkKind::Section,
                Some("Words"),
                Some("Ask the codebase"),
                8..11
            ),
        ]
    );
    assert_eq!(chunks[2].words.body, ["word", "split", "and", "fold"]);
    // Text before the first heading is a header.
    fs::write(
        root.join("intro.md"),
        format!("Front matter.\n\n{markdown}"),
    )
    .unwrap();
    let chunks = checked(root, "intro.md");
    assert_eq!(chunks[0].kind, ChunkKind::Header);
    assert_eq!(chunks[0].rows, 0..2);
    assert_eq!(chunks.len(), 4);
}

#[test]
fn chunk_words_by_field() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("client.rs"), RUST).unwrap();
    let chunks = checked(root, "client.rs");
    let retry = named(&chunks, "retry_request");
    assert_eq!(retry.words.name, ["retry_request", "retry", "request"]);
    assert!(retry.words.container.is_empty());
    assert_eq!(
        retry.words.doc,
        [
            "retry", "request", "the", "server", "cancell", "give", "up", "after", "three", "try"
        ]
    );
    for word in ["server", "three"] {
        assert!(!retry.words.body.contains(&word.to_owned()), "{word}");
    }
    assert_eq!(
        retry.words.body,
        [
            "pub",
            "fn",
            "retry_request",
            "retry",
            "request",
            "try",
            "u32",
            "32",
            "bool",
            "try"
        ]
    );
    let send = named(&chunks, "send");
    assert_eq!(send.words.container, ["impl", "client"]);
}

#[test]
fn comments_that_are_not_docs() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let python = "\
def first():
    return 1
    # A note at the end of first.
def second():
    return 2
";
    fs::write(root.join("notes.py"), python).unwrap();
    let chunks = checked(root, "notes.py");
    assert_eq!(named(&chunks, "second").doc, None);
    assert_eq!(named(&chunks, "second").rows, 3..5);

    let java = "\
class Client {
    /**
     * Sends one request.
     */
    @Override
    void send() {}

    int x = 1; /* not a doc */
    void close() {}
}
";
    fs::write(root.join("Client.java"), java).unwrap();
    let chunks = checked(root, "Client.java");
    let send = named(&chunks, "send");
    assert_eq!(
        text_at(root, "Client.java", send.doc.clone().unwrap()),
        "/**\n     * Sends one request.\n     */"
    );
    assert_eq!(send.rows, 1..6);
    assert_eq!(named(&chunks, "close").doc, None);
}

#[test]
fn python_docstring_edges() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let python = r#"def commented():
    # A comment first.

    """After a comment."""
    return 1

def inline(): "On the header's row."

def escaped():
    "Has \" a quote" 'and' r"raw \" too"
    return 2

def tripled():
    """Holds \""" and ends here."""

def formatted():
    f"Not {a} docstring."

def bigger():
    "Not a docstring" + suffix

def method_call():
    "Not {} either".format(1)

def lookalike(x: "str" = "a:b", y={1: 2}) -> "dict[str, int]":
    'Found past the annotations.'
"#;
    fs::write(root.join("edges.py"), python).unwrap();
    let chunks = checked(root, "edges.py");
    let doc =
        |name: &str| (named(&chunks, name).doc.clone()).map(|doc| text_at(root, "edges.py", doc));
    assert_eq!(
        doc("commented").as_deref(),
        Some(r#""""After a comment.""""#)
    );
    assert_eq!(doc("inline").as_deref(), Some(r#""On the header's row.""#));
    assert_eq!(
        doc("escaped").as_deref(),
        Some(r#""Has \" a quote" 'and' r"raw \" too""#)
    );
    assert_eq!(
        doc("tripled").as_deref(),
        Some(r#""""Holds \""" and ends here.""""#)
    );
    assert_eq!(doc("formatted"), None);
    assert_eq!(doc("bigger"), None);
    assert_eq!(doc("method_call"), None);
    assert_eq!(
        doc("lookalike").as_deref(),
        Some("'Found past the annotations.'")
    );
}

#[test]
fn attributes_between_docs_and_items() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let rust = "\
/// Configured by hand.
#[cfg_attr(
    feature = \"serde\",
    derive(serde::Serialize)
)]
pub struct Settings;

/// First half of the doc.
#[cfg(feature = \"fast\")]
/// Second half of the doc.
#[inline] // Hot.
fn interleaved() {}

const END: u32 = 1;
#[test]
fn no_doc() {}
";
    fs::write(root.join("attrs.rs"), rust).unwrap();
    let chunks = checked(root, "attrs.rs");
    let settings = named(&chunks, "Settings");
    assert_eq!(
        text_at(root, "attrs.rs", settings.doc.clone().unwrap()),
        "/// Configured by hand."
    );
    assert_eq!(settings.rows, 0..6);
    assert!(settings.words.body.contains(&"serde".to_owned()));

    // The doc runs over the attribute between its comments, whose words
    // are code, not doc.
    let interleaved = named(&chunks, "interleaved");
    assert_eq!(
        text_at(root, "attrs.rs", interleaved.doc.clone().unwrap()),
        "/// First half of the doc.\n#[cfg(feature = \"fast\")]\n/// Second half of the doc."
    );
    assert_eq!(
        interleaved.words.doc,
        [
            "first", "half", "of", "the", "doc", "second", "half", "of", "the", "doc"
        ]
    );
    for word in ["cfg", "fast", "inline", "hot", "fn"] {
        assert!(interleaved.words.body.contains(&word.to_owned()), "{word}");
    }
    assert_eq!(named(&chunks, "no_doc").doc, None);

    let python = "\
# Routes a request.
@app.route(
    \"/retry/<id>\",
    methods=[\"POST\"],
)
@login_required
def retry(id):
    pass
";
    fs::write(root.join("routes.py"), python).unwrap();
    let chunks = checked(root, "routes.py");
    let retry = named(&chunks, "retry");
    assert_eq!(
        text_at(root, "routes.py", retry.doc.clone().unwrap()),
        "# Routes a request."
    );
    assert_eq!(retry.rows, 0..8);
}

#[test]
fn long_windows_stop_at_the_limit() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    // One function long enough for more windows than a file may have.
    let rows = 50 * MAX_FILE_CHUNKS + 200;
    let mut rust = String::from("fn huge() {\n");
    rust.push_str(&"    x;\n".repeat(rows));
    rust.push_str("}\n");
    fs::write(root.join("huge.rs"), rust).unwrap();
    let file = extract_chunks(root, Path::new("huge.rs")).unwrap();
    assert!(file.truncated);
    assert_eq!(file.chunks.len(), MAX_FILE_CHUNKS);
    let last = file.chunks.last().unwrap();
    let start = 50 * (MAX_FILE_CHUNKS as u32 - 1);
    assert_eq!(last.rows, start..start + 60);
}

#[test]
fn many_chunks_are_truncated() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let rust: String = (0..MAX_FILE_CHUNKS + 5)
        .map(|n| format!("fn f{n}() {{}}\n"))
        .collect();
    fs::write(root.join("many.rs"), rust).unwrap();
    let file = extract_chunks(root, Path::new("many.rs")).unwrap();
    assert!(file.truncated);
    assert_eq!(file.chunks.len(), MAX_FILE_CHUNKS);
    let last = file.chunks.last().unwrap();
    assert_eq!(
        last.name.as_deref(),
        Some(&*format!("f{}", MAX_FILE_CHUNKS - 1))
    );
}

#[test]
fn unsupported_and_binary_are_skipped() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let skipped = |rel: &str| extract_chunks(root, Path::new(rel)).unwrap_err();

    fs::write(root.join("notes.txt"), "fn not_code() {}\n").unwrap();
    fs::write(root.join("Noextension"), "fn not_code() {}\n").unwrap();
    assert_eq!(skipped("notes.txt"), Skipped::Unsupported);
    assert_eq!(skipped("Noextension"), Skipped::Unsupported);

    let mut binary = b"fn before() {}\n".to_vec();
    binary.push(0);
    binary.extend_from_slice(b"\nfn after() {}\n");
    fs::write(root.join("binary.rs"), &binary).unwrap();
    fs::write(root.join("binary.md"), &binary).unwrap();
    assert_eq!(skipped("binary.rs"), Skipped::Binary);
    assert_eq!(skipped("binary.md"), Skipped::Binary);

    let limit = fe_syntax::language_by_name("rust").unwrap().parse_limit();
    let large = fs::File::create(root.join("large.rs")).unwrap();
    large.set_len(limit as u64 + 1).unwrap();
    assert_eq!(skipped("large.rs"), Skipped::TooLarge);

    assert_eq!(
        skipped("missing.rs"),
        Skipped::Unreadable(ErrorKind::NotFound)
    );
    assert_eq!(
        skipped("../outside.rs"),
        Skipped::Unreadable(ErrorKind::NotFound)
    );
    // Each as extract skips it.
    for rel in ["notes.txt", "binary.rs", "large.rs", "missing.rs"] {
        assert_eq!(extract(root, Path::new(rel)).unwrap_err(), skipped(rel));
    }
    // An empty file has nothing to search.
    fs::write(root.join("empty.rs"), "").unwrap();
    assert_eq!(
        extract_chunks(root, Path::new("empty.rs")).unwrap().chunks,
        []
    );
}
