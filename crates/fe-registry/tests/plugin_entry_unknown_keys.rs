//! A plugin entry carrying a key this app doesn't know is read, not refused,
//! so a field added to plugin entries never costs the reader its grammars
//! (Mac T2239). Everything else in the index stays strict.

use std::{collections::BTreeMap, fs};

use fe_registry::{
    grammars::{Engine, FileEntry, Index, Language, Pack, SCHEMA, digest, tag},
    plugins::{PluginEntry, Refused, verified_entry},
    signing::{self, generate_key, sig_path, sign_index},
};
use sha2::{Digest, Sha256};

const ARCHIVE: &[u8] = b"pretend this is a plugin archive";

/// A key no release of the app has, as a later one might add.
const UNKNOWN: &str = "homepage";

fn hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn entry() -> PluginEntry {
    PluginEntry {
        id: "acme.cargo".into(),
        name: "Cargo".into(),
        version: "1.2.0".into(),
        api_minor: 1,
        license: "MIT".into(),
        file: "acme.cargo-1.2.0.zip".into(),
        sha256: hex(ARCHIVE),
        size: ARCHIVE.len() as u64,
        entries: 3,
        capabilities: vec!["fs.read:workspace".into(), "process.spawn:cargo".into()],
        description: None,
    }
}

fn language(name: &str, pack: &str) -> Language {
    let files = vec![FileEntry::of("grammar.wasm", name.as_bytes())];
    let digest = digest(&files);
    Language {
        name: name.to_owned(),
        version: "1.0.0".into(),
        tag: tag(name, &digest),
        digest,
        extensions: vec![format!(".{name}")],
        file_names: Vec::new(),
        shebangs: Vec::new(),
        packs: vec![pack.to_owned()],
        license: "MIT".into(),
        engine: Engine {
            tenmoku: "1.0".into(),
            abi: 14,
            captures: fe_registry::grammars::CAPTURES,
        },
        files,
    }
}

/// An index with grammars *and* a plugin, which is the case that matters:
/// the two share one signed file, so refusing the plugin entry costs the
/// reader the grammars as well.
fn index() -> Index {
    let (kotlin, scala) = (language("kotlin", "jvm"), language("scala", "jvm"));
    Index {
        schema: SCHEMA,
        serial: 5,
        url_template: "https://example.com/{tag}/{file}".into(),
        packs: BTreeMap::from([(
            "jvm".to_owned(),
            Pack {
                name: "JVM".into(),
                description: "JVM languages".into(),
                languages: vec!["kotlin".into(), "scala".into()],
                tarball: None,
            },
        )]),
        languages: BTreeMap::from([("kotlin".to_owned(), kotlin), ("scala".to_owned(), scala)]),
        plugins: BTreeMap::from([(entry().id, entry())]),
    }
}

/// `index` as JSON, with `key` added at `path` - the point of these tests,
/// since a key the types don't have can't be written by serializing them.
fn with_key(index: &Index, path: &[&str], key: &str) -> String {
    let mut value: serde_json::Value = serde_json::from_str(&index.to_json()).unwrap();
    let mut at = &mut value;
    for step in path {
        at = at.get_mut(step).expect("the path is in the index");
    }
    at.as_object_mut()
        .expect("the path names an object")
        .insert(key.to_owned(), "https://example.com/cargo".into());
    let mut json = serde_json::to_string_pretty(&value).unwrap();
    json.push('\n');
    json
}

/// `text` signed as the registry signs an index: its bytes, the signature
/// and the public key. It takes the text, not an [`Index`], because these
/// tests sign bytes the types can't produce.
///
/// The signer parses the index before it signs it, so text the reader won't
/// take never becomes a signed index at all - which is why the strict cases
/// below ask for the error rather than for bytes.
fn sign(text: &str) -> Result<(Vec<u8>, String, String), signing::Error> {
    let dir = tempfile::tempdir().unwrap();
    let (public, private) = generate_key();
    let registry = dir.path().join("registry.toml");
    fs::write(
        &registry,
        format!(
            "schema = 1\nurl_template = \"u\"\nindex_url = \"u\"\npublic_key = \"{public}\"\n[packs]\n"
        ),
    )
    .unwrap();
    let path = dir.path().join("index.json");
    fs::write(&path, text).unwrap();
    sign_index(&path, &registry, &private)?;
    let signature = fs::read_to_string(sig_path(&path)).unwrap();
    Ok((fs::read(&path).unwrap(), signature, public))
}

fn signed(text: &str) -> (Vec<u8>, String, String) {
    sign(text).expect("the index signs")
}

/// Asserts the reader and the signer both refuse `text`, each naming what it
/// didn't accept: an index like this reaches no app, because the registry
/// can't sign it either.
fn refused_by_reader_and_signer(text: &str, naming: &str, what: &str) {
    let read = Index::parse(text).unwrap_err().to_string();
    assert!(read.contains(naming), "{what}: the reader said {read}");
    let signed = sign(text).unwrap_err().to_string();
    assert!(signed.contains(naming), "{what}: the signer said {signed}");
}

#[test]
fn a_plugin_entry_with_an_unknown_key_is_read_and_its_grammars_load() {
    let text = with_key(&index(), &["plugins", "acme.cargo"], UNKNOWN);
    assert!(text.contains(UNKNOWN), "{text}");
    let (bytes, signature, public) = signed(&text);

    let (found, serial) =
        verified_entry(&bytes, &signature, &public, None, "acme.cargo").expect("the entry");
    // The known fields are the ones written, and the unknown key is not kept
    // anywhere: serializing the entry again writes exactly what it always did.
    assert_eq!((&found, serial), (&entry(), 5));
    let written = serde_json::to_string(&found).unwrap();
    assert!(!written.contains(UNKNOWN), "{written}");

    // The whole index still loads, grammars and all, which is what refusing
    // the entry used to cost.
    let parsed = Index::parse(std::str::from_utf8(&bytes).unwrap()).expect("the index");
    assert_eq!(
        parsed.languages.keys().collect::<Vec<_>>(),
        ["kotlin", "scala"]
    );
    assert_eq!(parsed.packs["jvm"].languages, ["kotlin", "scala"]);
    assert_eq!(parsed.plugins["acme.cargo"], entry());
}

#[test]
fn an_unknown_key_at_the_index_level_is_still_refused() {
    refused_by_reader_and_signer(
        &with_key(&index(), &[], UNKNOWN),
        UNKNOWN,
        "a key at the index's top level",
    );
}

#[test]
fn an_unknown_key_in_a_grammar_entry_is_still_refused() {
    for path in [
        vec!["languages", "kotlin"],
        vec!["languages", "kotlin", "engine"],
        vec!["packs", "jvm"],
    ] {
        refused_by_reader_and_signer(
            &with_key(&index(), &path, UNKNOWN),
            UNKNOWN,
            &format!("a key in {path:?}"),
        );
    }
}

#[test]
fn an_entry_with_an_unknown_key_is_checked_as_any_other_is() {
    let at = ["plugins", "acme.cargo"];

    // `check` reads the entry's own fields whatever else the entry carries:
    // a sha256 that isn't SHA-256 hex is refused before anything is signed.
    let mut malformed = index();
    malformed.plugins.get_mut("acme.cargo").unwrap().sha256 = "not hex".into();
    refused_by_reader_and_signer(
        &with_key(&malformed, &at, UNKNOWN),
        "sha256",
        "an entry whose sha256 is malformed",
    );

    // What the install refuses after the index is read: another archive's
    // hash, a size that isn't the archive's, a capability the entry doesn't
    // list, and an entry filed under the wrong key.
    let mut wrong_hash = index();
    wrong_hash.plugins.get_mut("acme.cargo").unwrap().sha256 = hex(b"another archive");
    let (bytes, signature, public) = signed(&with_key(&wrong_hash, &at, UNKNOWN));
    let (found, _) =
        verified_entry(&bytes, &signature, &public, None, "acme.cargo").expect("the entry");
    assert!(
        matches!(found.verify_archive(ARCHIVE), Err(Refused::Hash { .. })),
        "a wrong hash is still refused"
    );

    let mut wrong_size = index();
    wrong_size.plugins.get_mut("acme.cargo").unwrap().size = ARCHIVE.len() as u64 + 1;
    let (bytes, signature, public) = signed(&with_key(&wrong_size, &at, UNKNOWN));
    let (found, _) =
        verified_entry(&bytes, &signature, &public, None, "acme.cargo").expect("the entry");
    assert!(
        matches!(found.verify_archive(ARCHIVE), Err(Refused::Size { .. })),
        "a wrong size is still refused"
    );
    assert_eq!(
        found.verify_capabilities(&["net:*"]),
        Err(Refused::UnlistedCapability("net:*".into())),
        "an unlisted capability is still refused"
    );
    assert!(
        found.check("acme.other").is_err(),
        "its id is still its key"
    );
}
