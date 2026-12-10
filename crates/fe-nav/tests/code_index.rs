//! `CodeIndex::search`: questions find the chunks that answer them, with
//! the per-file cap, filter, limit, stats and the size limit.

mod common;

use std::{collections::HashSet, fmt::Write as _, path::Path};

use common::{build_into, built, found, hit, project, write};
use fe_nav::{CodeIndex, SearchOptions, extract_chunks, terms};

/// About a dozen small Rust, Python and markdown files.
fn fixture(root: &Path) {
    write(
        root,
        "lsp/client.rs",
        "//! The language server client.\n\
         \n\
         use std::time::Duration;\n\
         \n\
         /// Sends a request to the server and waits for its answer.\n\
         pub fn send_request(method: &str, params: &str) -> Result<String, Error> {\n\
         \x20   let id = next_id();\n\
         \x20   write_message(id, method, params)?;\n\
         \x20   read_answer(id)\n\
         }\n\
         \n\
         /// Retries a request the server cancelled, up to three times.\n\
         pub fn retry_request(method: &str, params: &str) -> Result<String, Error> {\n\
         \x20   for _ in 0..3 {\n\
         \x20       match send_request(method, params) {\n\
         \x20           Err(Error::Cancelled) => continue,\n\
         \x20           other => return other,\n\
         \x20       }\n\
         \x20   }\n\
         \x20   Err(Error::Cancelled)\n\
         }\n\
         \n\
         /// Writes one message with its content-length header.\n\
         fn write_message(id: u64, method: &str, params: &str) -> Result<(), Error> {\n\
         \x20   let body = format!(\"{id} {method} {params}\");\n\
         \x20   stdout().write_all(body.as_bytes()).map_err(Error::Io)\n\
         }\n",
    );
    write(
        root,
        "lsp/server.rs",
        "/// Starts the language server for a workspace folder.\n\
         pub fn start_server(folder: &Path) -> Server {\n\
         \x20   Server::spawn(folder)\n\
         }\n\
         \n\
         /// Asks the server to shut down, and waits for it to exit.\n\
         pub fn shutdown(server: &mut Server) {\n\
         \x20   server.notify(\"exit\");\n\
         \x20   server.wait();\n\
         }\n",
    );
    write(
        root,
        "config/settings.py",
        "\"\"\"Reading and writing the user's settings.\"\"\"\n\
         \n\
         import json\n\
         \n\
         \n\
         def load_settings(path):\n\
         \x20   \"\"\"Parses the config file at path into a dict.\"\"\"\n\
         \x20   with open(path) as f:\n\
         \x20       return json.load(f)\n\
         \n\
         \n\
         def save_settings(path, settings):\n\
         \x20   \"\"\"Writes the settings back to disk.\"\"\"\n\
         \x20   with open(path, \"w\") as f:\n\
         \x20       json.dump(settings, f)\n",
    );
    write(
        root,
        "ui/tabs.rs",
        "//! The tab bar.\n\
         \n\
         pub struct Tab {\n\
         \x20   pub title: String,\n\
         }\n\
         \n\
         pub struct TabBar {\n\
         \x20   items: Vec<Tab>,\n\
         \x20   active: usize,\n\
         }\n\
         \n\
         impl TabBar {\n\
         \x20   /// Opens a new tab after the active one.\n\
         \x20   pub fn open_tab(&mut self, title: &str) {\n\
         \x20       self.items.insert(self.active + 1, Tab { title: title.into() });\n\
         \x20   }\n\
         \n\
         \x20   /// Closes the tab at `ix`, activating its neighbour.\n\
         \x20   pub fn close_tab(&mut self, ix: usize) {\n\
         \x20       self.items.remove(ix);\n\
         \x20       self.active = self.active.min(self.items.len().saturating_sub(1));\n\
         \x20   }\n\
         }\n",
    );
    write(
        root,
        "ui/editor.rs",
        "/// Moves the cursor one word to the right.\n\
         pub fn next_word(text: &str, at: usize) -> usize {\n\
         \x20   text[at..].find(' ').map_or(text.len(), |n| at + n + 1)\n\
         }\n\
         \n\
         /// Inserts text at the cursor.\n\
         pub fn insert(buffer: &mut String, at: usize, text: &str) {\n\
         \x20   buffer.insert_str(at, text);\n\
         }\n",
    );
    // A long function, cut into windows, with the call on row 150.
    let mut queue = String::from(
        "//! The outgoing queue.\n\
         \n\
         pub fn drain_queue(queue: &mut Queue) {\n\
         \x20   let mut attempt = 0;\n",
    );
    for row in 4..200 {
        if row == 150 {
            queue.push_str("    let wait = backoff_delay(attempt);\n");
        } else {
            writeln!(queue, "    queue.push_item({row});").unwrap();
        }
    }
    queue.push_str("}\n");
    write(root, "net/queue.rs", queue);
    write(
        root,
        "README.md",
        "# Fastedit\n\
         \n\
         A small editor.\n\
         \n\
         ## Installation\n\
         \n\
         Run `cargo install --path .` from the root.\n\
         \n\
         ## Usage\n\
         \n\
         Open a file and start typing.\n",
    );
    // Ten matching functions in one file, and two in others.
    let mut many = String::new();
    for color in [
        "red", "green", "blue", "cyan", "pink", "gold", "gray", "teal", "lime", "plum",
    ] {
        writeln!(
            many,
            "/// Builds the {color} widget.\n\
             pub fn {color}_widget() -> Widget {{\n\
             \x20   Widget::new()\n\
             }}\n"
        )
        .unwrap();
    }
    write(root, "widgets/many.rs", many);
    write(
        root,
        "widgets/frame.rs",
        "/// A widget's frame.\npub fn widget_frame() -> Widget {\n    Widget::framed()\n}\n",
    );
    write(
        root,
        "widgets/list.py",
        "def widget_list():\n    \"\"\"Lists every widget.\"\"\"\n    return []\n",
    );
}

/// The fixture's files.
const FILES: [&str; 10] = [
    "README.md",
    "config/settings.py",
    "lsp/client.rs",
    "lsp/server.rs",
    "net/queue.rs",
    "ui/editor.rs",
    "ui/tabs.rs",
    "widgets/frame.rs",
    "widgets/list.py",
    "widgets/many.rs",
];

fn top(index: &CodeIndex, question: &str, limit: usize) -> Vec<(String, Option<String>)> {
    let options = SearchOptions {
        limit,
        ..SearchOptions::default()
    };
    found(index, question, &options)
}

#[test]
fn questions_find_their_definitions() {
    let (_dir, root) = project();
    fixture(&root);
    let index = built(&root);

    for (question, expected) in [
        (
            "where do we retry LSP requests?",
            hit("lsp/client.rs", "retry_request"),
        ),
        (
            "parse config file",
            hit("config/settings.py", "load_settings"),
        ),
        ("how are tabs closed", hit("ui/tabs.rs", "close_tab")),
        ("installation", hit("README.md", "Installation")),
    ] {
        let top = top(&index, question, 3);
        assert!(top.contains(&expected), "{question:?}: {top:?}");
    }

    // The long function's window holding row 150.
    let hits = index.search(
        "backoff delay",
        &SearchOptions {
            limit: 3,
            ..SearchOptions::default()
        },
    );
    assert!(
        hits.iter().any(|hit| hit.rel == Path::new("net/queue.rs")
            && hit.name == Some("drain_queue")
            && hit.rows.contains(&150)
            && !hit.rows.contains(&3)),
        "{hits:#?}"
    );
    let window = hits.iter().find(|hit| hit.rows.contains(&150)).unwrap();
    assert_eq!(window.matched, ["backoff", "delay"]);

    // An identifier as typed finds its definition first.
    let top = top(&index, "retryRequest", 3);
    assert_eq!(top[0], hit("lsp/client.rs", "retry_request"), "{top:?}");
}

#[test]
fn one_file_gives_at_most_three() {
    let (_dir, root) = project();
    fixture(&root);
    let index = built(&root);

    let from = |hits: &[(String, Option<String>)], rel: &str| {
        hits.iter().filter(|(path, _)| path == rel).count()
    };
    let hits = top(&index, "widget", 10);
    assert_eq!(from(&hits, "widgets/many.rs"), 3, "{hits:?}");
    assert!(hits.contains(&hit("widgets/frame.rs", "widget_frame")));
    assert!(hits.contains(&hit("widgets/list.py", "widget_list")));
    assert_eq!(hits.len(), 5, "{hits:?}");

    // Without the cap, the file would fill the list.
    let options = SearchOptions {
        limit: 10,
        per_file: 10,
        ..SearchOptions::default()
    };
    assert!(from(&found(&index, "widget", &options), "widgets/many.rs") > 3);
}

#[test]
fn filter_and_limit() {
    let (_dir, root) = project();
    fixture(&root);
    let index = built(&root);

    let unfiltered = top(&index, "widget", 50);
    assert!(unfiltered[0].0.ends_with(".rs"), "{unfiltered:?}");

    let python = |path: &Path| path.extension().is_some_and(|ext| ext == "py");
    let options = SearchOptions {
        filter: Some(&python),
        ..SearchOptions::default()
    };
    let hits = found(&index, "widget", &options);
    assert_eq!(hits, [hit("widgets/list.py", "widget_list")]);
    // Applied before the limit: a limit of 1 still finds it.
    let options = SearchOptions {
        limit: 1,
        filter: Some(&python),
        ..SearchOptions::default()
    };
    assert_eq!(found(&index, "widget", &options).len(), 1);

    assert_eq!(top(&index, "widget", 2).len(), 2);
    assert_eq!(top(&index, "widget", 2), unfiltered[..2]);
    assert!(top(&index, "widget", 0).is_empty());
}

#[test]
fn cancelled_search_returns_nothing() {
    let (_dir, root) = project();
    fixture(&root);
    let index = built(&root);
    let cancel = std::sync::atomic::AtomicBool::new(true);
    let options = SearchOptions {
        cancel: Some(&cancel),
        ..SearchOptions::default()
    };
    assert!(index.search("widget", &options).is_empty());
    assert!(!index.search("widget", &SearchOptions::default()).is_empty());
}

#[test]
fn stats_count_files_chunks_and_bytes() {
    let (_dir, root) = project();
    fixture(&root);
    let index = built(&root);

    // Each chunk's distinct words, its file's path words among them.
    let (mut chunks, mut postings, mut words) = (0, 0, HashSet::new());
    for rel in FILES {
        let file = extract_chunks(&root, Path::new(rel)).unwrap();
        let mut path_words = Vec::new();
        for part in rel.split('/') {
            terms::words(part, &mut path_words);
        }
        chunks += file.chunks.len();
        for chunk in &file.chunks {
            let distinct: HashSet<&String> = (chunk.words.name.iter())
                .chain(&chunk.words.container)
                .chain(&chunk.words.doc)
                .chain(&chunk.words.body)
                .chain(&path_words)
                .collect();
            postings += distinct.len();
            words.extend(distinct.into_iter().cloned());
        }
    }
    let stats = index.stats();
    assert_eq!(stats.files, FILES.len());
    assert_eq!(stats.chunks, chunks);
    assert_eq!(stats.postings, postings);
    assert_eq!(stats.terms, words.len());
    assert!(!stats.capped);
    // At least the postings and chunk records.
    assert!(stats.approx_bytes > postings * 8 + chunks * 28, "{stats:?}");
    assert!(stats.approx_bytes < 4 << 20, "{stats:?}");

    // Fewer files, fewer bytes.
    let mut smaller = CodeIndex::new(&root);
    smaller.extend(vec![
        extract_chunks(&root, Path::new("ui/tabs.rs")).unwrap(),
    ]);
    assert!(smaller.stats().approx_bytes < stats.approx_bytes);
    assert_eq!(smaller.stats().files, 1);
}

#[test]
fn capped_index_stops_adding() {
    let (_dir, root) = project();
    for n in 0..40 {
        write(
            &root,
            &format!("f{n:02}.rs"),
            format!("/// Holds the marker.\npub fn marker_{n:02}() {{}}\n"),
        );
    }
    let whole = built(&root).stats();
    assert_eq!(whole.files, 40);
    assert!(!whole.capped);

    let mut index = build_into(CodeIndex::with_max_bytes(&root, whole.approx_bytes / 2));
    let stats = index.stats();
    assert!(stats.capped, "{stats:?}");
    assert!(0 < stats.files && stats.files < 40, "{stats:?}");
    assert!(stats.approx_bytes < whole.approx_bytes, "{stats:?}");

    // Searches find what was added, one chunk a file.
    let options = SearchOptions {
        limit: 100,
        ..SearchOptions::default()
    };
    assert_eq!(index.search("marker", &options).len(), stats.files);

    // Nothing more goes in.
    write(
        &root,
        "late.rs",
        "/// Holds the marker.\npub fn late() {}\n",
    );
    index.extend(vec![extract_chunks(&root, Path::new("late.rs")).unwrap()]);
    assert_eq!(index.stats().files, stats.files);
    assert!(found(&index, "late", &options).is_empty());
}
