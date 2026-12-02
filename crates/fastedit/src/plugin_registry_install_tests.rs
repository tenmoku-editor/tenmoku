//! [`crate::plugin_registry_install`] against a fake registry on loopback:
//! an HTTP server serving a signed index, its signature and plugin archives
//! the test made, fetched through [`fe_net::grammar_fetch::fetch_bounded`] as
//! the app fetches them. One test runs the workbench's command through the
//! app's hooks. Keys are made for each test; nothing leaves the machine.

use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::Path,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant, SystemTime},
};

use fe_command::{ContextFrame, ContextStack, Invocation};
use fe_gpui::commands::RunCommand;
use fe_net::sha256_hex;
use fe_net::{Client, GrammarFetchError};
use fe_registry::{
    grammars::{Index, SCHEMA},
    plugins::PluginEntry,
};
use fe_workbench::{InstallError, Installed};
use futures::executor::block_on;
use gpui::TestAppContext;
use kiln::command::{Capability, Grants};

use crate::{
    grammar_registry::Cache,
    plugin_registry_install::{Registry, install, listing, listing_all, set_with},
    update_signature::{self, PrivateKey, PublicKey},
};

const ID: &str = "acme.tool";

/// The marker a registry install leaves (fe-workbench's `REGISTRY_MARKER`).
const MARKER: &str = ".registry-verified";

/// What the fake registry answers a path with.
#[derive(Clone)]
struct Served {
    body: Vec<u8>,
    /// Whether the answer says its `Content-Length`; without, the body runs
    /// to the connection's close.
    length: bool,
}

/// A loopback HTTP server: the files it serves by path, and every path asked
/// for, on a thread that lasts as long as the test.
struct FakeRegistry {
    addr: SocketAddr,
    files: Arc<Mutex<HashMap<String, Served>>>,
    asked: Arc<Mutex<Vec<String>>>,
}

impl FakeRegistry {
    fn start() -> FakeRegistry {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let files: Arc<Mutex<HashMap<String, Served>>> = Arc::default();
        let asked: Arc<Mutex<Vec<String>>> = Arc::default();
        let (serving, asking) = (files.clone(), asked.clone());
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let path = request_path(&mut stream);
                asking.lock().unwrap().push(path.clone());
                let served = serving.lock().unwrap().get(&path).cloned();
                let _ = stream.write_all(&answer(served));
            }
        });
        FakeRegistry { addr, files, asked }
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }

    fn serve(&self, path: &str, body: Vec<u8>) {
        self.serve_as(path, body, true);
    }

    fn serve_as(&self, path: &str, body: Vec<u8>, length: bool) {
        let served = Served { body, length };
        self.files.lock().unwrap().insert(path.to_owned(), served);
    }

    fn unserve(&self, path: &str) {
        self.files.lock().unwrap().remove(path);
    }

    /// Serves `index`, signed with `key`, and its signature.
    fn serve_index(&self, index: &Index, key: &PrivateKey) {
        let (bytes, sig) = signed(index, key);
        self.serve("/index.json", bytes);
        self.serve("/index.json.sig", sig);
    }

    /// The paths asked for under `/releases/`: archive downloads.
    fn downloads(&self) -> Vec<String> {
        (self.asked.lock().unwrap().iter())
            .filter(|path| path.starts_with("/releases/"))
            .cloned()
            .collect()
    }

    /// The registry the app would have, if this were it, with its cache under
    /// `state`.
    fn registry(&self, state: &Path, public: &str) -> Registry {
        Registry {
            cache: Cache::new(state),
            index_url: self.url("/index.json"),
            url_template: self.url("/releases/{tag}/{file}"),
            key: PublicKey::from_base64(public).unwrap(),
            key_base64: public.to_owned(),
        }
    }
}

/// The request line's path; the rest of the head is read and dropped.
fn request_path(stream: &mut TcpStream) -> String {
    let mut head = Vec::new();
    let mut byte = [0];
    while !head.ends_with(b"\r\n\r\n") {
        if stream.read(&mut byte).unwrap_or(0) == 0 {
            break;
        }
        head.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&head);
    let line = head.lines().next().unwrap_or_default();
    line.split(' ').nth(1).unwrap_or_default().to_owned()
}

fn answer(served: Option<Served>) -> Vec<u8> {
    let Some(Served { body, length }) = served else {
        return b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            .to_vec();
    };
    let length = match length {
        true => format!("Content-Length: {}\r\n", body.len()),
        false => String::new(),
    };
    let mut response = format!("HTTP/1.1 200 OK\r\n{length}Connection: close\r\n\r\n").into_bytes();
    response.extend_from_slice(&body);
    response
}

/// A client that reaches the fake registry and nothing else.
fn loopback() -> Client {
    let grants: Grants = [Capability::parse("net:127.0.0.1").unwrap()]
        .into_iter()
        .collect();
    Client::new(&grants).with_idle_timeout(Duration::from_secs(20))
}

/// What a fetch returns.
type Fetching<'a> =
    std::pin::Pin<Box<dyn Future<Output = Result<Vec<u8>, GrammarFetchError>> + 'a>>;

/// A fetch as the app's, through `client`.
fn fetcher<'a>(client: &'a Client) -> impl Fn(String, u64) -> Fetching<'a> {
    move |url, max_bytes| {
        Box::pin(async move { fe_net::grammar_fetch::fetch_bounded(client, &url, max_bytes).await })
    }
}

/// A throwaway key pair: the public key's base64 and the private key.
fn keys() -> (String, PrivateKey) {
    let (public, private) = update_signature::generate();
    (public, PrivateKey::from_base64(&private).unwrap())
}

/// `index`'s bytes, and its signature file's.
fn signed(index: &Index, key: &PrivateKey) -> (Vec<u8>, Vec<u8>) {
    let bytes = index.to_json().into_bytes();
    let sig = format!("{}\n", update_signature::sign(key, &bytes)).into_bytes();
    (bytes, sig)
}

/// A zip of the plugin [`ID`] asking for `capabilities`: its bytes, and how
/// many entries it has.
fn plugin_zip(capabilities: &[&str]) -> (Vec<u8>, u32) {
    let capabilities: Vec<String> = capabilities.iter().map(|c| format!("{c:?}")).collect();
    let manifest = format!(
        "id = \"{ID}\"\nname = \"Tool\"\nversion = \"1.0.0\"\nlicense = \"MIT\"\n\n\
         [engine]\ntenmoku = \"1.1\"\n\n\
         [contributes.plugin]\nwasm = \"plugin.wasm\"\ncapabilities = [{}]\n",
        capabilities.join(", ")
    );
    let mut bytes = std::io::Cursor::new(Vec::new());
    let mut zip = zip::ZipWriter::new(&mut bytes);
    let options = zip::write::SimpleFileOptions::default();
    let files: [(&str, &[u8]); 2] = [
        ("extension.toml", manifest.as_bytes()),
        ("plugin.wasm", b"(module)"),
    ];
    for (name, contents) in files {
        zip.start_file(name, options).unwrap();
        zip.write_all(contents).unwrap();
    }
    zip.finish().unwrap();
    (bytes.into_inner(), files.len() as u32)
}

/// The index's entry for `archive`, of `entries` entries, listing
/// `capabilities`.
fn entry(archive: &[u8], entries: u32, capabilities: &[&str]) -> PluginEntry {
    PluginEntry {
        id: ID.into(),
        name: "Tool".into(),
        version: "1.0.0".into(),
        api_minor: 1,
        license: "MIT".into(),
        file: format!("{ID}-1.0.0.zip"),
        sha256: sha256_hex(archive),
        size: archive.len() as u64,
        entries,
        capabilities: capabilities.iter().map(|c| (*c).to_owned()).collect(),
        description: None,
    }
}

/// An index with `serial` listing `entry`.
fn index(serial: u64, entry: &PluginEntry) -> Index {
    Index {
        schema: SCHEMA,
        serial,
        url_template: "https://example.invalid/{tag}/{file}".into(),
        packs: BTreeMap::new(),
        languages: BTreeMap::new(),
        plugins: BTreeMap::from([(entry.id.clone(), entry.clone())]),
    }
}

/// Where `entry`'s archive is on the fake registry.
fn archive_path(entry: &PluginEntry) -> String {
    format!("/releases/{}/{}", entry.tag(), entry.file)
}

/// A fake registry serving `entry` for `archive` in an index of `serial`.
fn serving(serial: u64, entry: &PluginEntry, archive: &[u8], key: &PrivateKey) -> FakeRegistry {
    let server = FakeRegistry::start();
    server.serve_index(&index(serial, entry), key);
    server.serve(&archive_path(entry), archive.to_vec());
    server
}

/// [`listing`] as the app runs it, at the time now.
fn listed(registry: &Registry, client: &Client) -> Result<PluginEntry, InstallError> {
    let pause = |_| std::future::ready(());
    block_on(listing(
        registry,
        ID,
        fetcher(client),
        pause,
        SystemTime::now(),
    ))
}

/// [`install`] as the app runs it.
fn installed(
    registry: &Registry,
    shown: &PluginEntry,
    extensions: &Path,
    client: &Client,
) -> Result<Installed, InstallError> {
    block_on(install(
        registry,
        shown,
        extensions,
        Vec::new(),
        fetcher(client),
    ))
}

/// [`listing_all`] as the app runs it, at the time now.
fn listed_all(registry: &Registry, client: &Client) -> Result<Vec<PluginEntry>, InstallError> {
    let pause = |_| std::future::ready(());
    block_on(listing_all(
        registry,
        fetcher(client),
        pause,
        SystemTime::now(),
    ))
}

#[test]
fn the_picker_lists_every_plugin_of_the_verified_index() {
    let (public, private) = keys();
    let (archive, entries) = plugin_zip(&["buffer.read"]);
    let listed_entry = entry(&archive, entries, &["buffer.read"]);
    let server = serving(5, &listed_entry, &archive, &private);
    let state = tempfile::tempdir().unwrap();
    let registry = server.registry(state.path(), &public);
    let client = loopback();
    assert_eq!(listed_all(&registry, &client).unwrap(), vec![listed_entry]);
    assert!(
        server.downloads().is_empty(),
        "listing downloads no archive"
    );
}

#[test]
fn the_picker_lists_a_plugin_that_needs_a_newer_api_and_choosing_it_says_so() {
    let (public, private) = keys();
    let (archive, entries) = plugin_zip(&["buffer.read"]);
    let mut newer = entry(&archive, entries, &["buffer.read"]);
    newer.api_minor = 99;
    let server = serving(5, &newer, &archive, &private);
    let state = tempfile::tempdir().unwrap();
    let registry = server.registry(state.path(), &public);
    let client = loopback();
    assert_eq!(listed_all(&registry, &client).unwrap(), vec![newer]);
    let refused = listed(&registry, &client).unwrap_err();
    assert!(refused.to_string().contains("99"), "{refused}");
}

/// Whether `extensions` holds nothing: no plugin, no staging directory.
fn is_empty(extensions: &Path) -> bool {
    match fs::read_dir(extensions) {
        Ok(mut read) => read.next().is_none(),
        Err(_) => true,
    }
}

/// The cached index's and signature's paths under `state`.
fn cached_pair(state: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
    let cache = Cache::new(state);
    (cache.index_path(), cache.sig_path())
}

#[test]
fn a_listed_plugin_installs_from_the_fake_registry() {
    let (public, private) = keys();
    let (archive, entries) = plugin_zip(&["buffer.read"]);
    let listed_entry = entry(&archive, entries, &["buffer.read", "net:example.com"]);
    let server = serving(5, &listed_entry, &archive, &private);
    let state = tempfile::tempdir().unwrap();
    let registry = server.registry(state.path(), &public);
    let client = loopback();

    // No cache yet: the listing refreshes it, and keeps its serial.
    let shown = listed(&registry, &client).unwrap();
    assert_eq!(shown, listed_entry);
    assert_eq!(registry.cache.persisted_serial().unwrap(), Some(5));
    assert!(
        server.downloads().is_empty(),
        "nothing downloaded before Install"
    );

    let extensions = state.path().join("extensions");
    let done = installed(&registry, &shown, &extensions, &client).unwrap();
    assert_eq!((done.id.as_str(), done.version), (ID, (1, 0, 0)));
    assert!(done.plugin);
    assert_eq!(done.dir, fs::canonicalize(&extensions).unwrap().join(ID));
    let marker = fs::read_to_string(done.dir.join(MARKER)).unwrap();
    assert_eq!(marker.trim(), listed_entry.sha256);
    assert_eq!(server.downloads(), vec![archive_path(&listed_entry)]);

    // A fresh cache is read as it is: no second fetch of the index.
    let asked = server.asked.lock().unwrap().len();
    listed(&registry, &client).unwrap();
    assert_eq!(server.asked.lock().unwrap().len(), asked);
}

#[test]
fn a_tampered_or_unsigned_index_installs_nothing() {
    let (public, private) = keys();
    let (archive, entries) = plugin_zip(&["buffer.read"]);
    let listed_entry = entry(&archive, entries, &["buffer.read"]);
    let client = loopback();

    // Served tampered: the entry's capabilities widened after signing.
    let server = serving(5, &listed_entry, &archive, &private);
    let (bytes, _) = signed(&index(5, &listed_entry), &private);
    let tampered = String::from_utf8(bytes)
        .unwrap()
        .replace("\"buffer.read\"", "\"net:*\"");
    server.serve("/index.json", tampered.into_bytes());
    let state = tempfile::tempdir().unwrap();
    let registry = server.registry(state.path(), &public);
    let refused = listed(&registry, &client).unwrap_err();
    assert_eq!(refused, InstallError::registry_no_index());
    assert!(!registry.cache.index_path().exists(), "nothing was cached");

    // Served unsigned.
    let server = serving(5, &listed_entry, &archive, &private);
    server.unserve("/index.json.sig");
    let state = tempfile::tempdir().unwrap();
    let registry = server.registry(state.path(), &public);
    assert_eq!(
        listed(&registry, &client).unwrap_err(),
        InstallError::registry_no_index()
    );

    // Signed by another key.
    let (_, other) = keys();
    let server = serving(5, &listed_entry, &archive, &other);
    let state = tempfile::tempdir().unwrap();
    let registry = server.registry(state.path(), &public);
    assert_eq!(
        listed(&registry, &client).unwrap_err(),
        InstallError::registry_no_index()
    );

    // Cached good, then changed on disk after the prompt showed it: the
    // install reads the cache again and downloads nothing.
    let server = serving(5, &listed_entry, &archive, &private);
    let state = tempfile::tempdir().unwrap();
    let registry = server.registry(state.path(), &public);
    let shown = listed(&registry, &client).unwrap();
    let (index_path, _) = cached_pair(state.path());
    let text = fs::read_to_string(&index_path).unwrap();
    fs::write(&index_path, text.replace("\"MIT\"", "\"MIT \"")).unwrap();
    let extensions = state.path().join("extensions");
    let refused = installed(&registry, &shown, &extensions, &client).unwrap_err();
    assert_eq!(refused, InstallError::registry_no_index());
    assert!(server.downloads().is_empty());
    assert!(is_empty(&extensions));
}

#[test]
fn a_rolled_back_index_installs_nothing() {
    let (public, private) = keys();
    let (archive, entries) = plugin_zip(&["buffer.read"]);
    let listed_entry = entry(&archive, entries, &["buffer.read"]);
    let client = loopback();
    let server = serving(7, &listed_entry, &archive, &private);
    let state = tempfile::tempdir().unwrap();
    let registry = server.registry(state.path(), &public);
    let shown = listed(&registry, &client).unwrap();
    assert_eq!(registry.cache.persisted_serial().unwrap(), Some(7));

    // The registry serves an older signed index: the refresh refuses it and
    // the cache keeps 7.
    server.serve_index(&index(6, &listed_entry), &private);
    let (index_path, sig_path) = cached_pair(state.path());
    let old = SystemTime::now() - Duration::from_secs(2 * 24 * 60 * 60);
    fs::File::options()
        .write(true)
        .open(&index_path)
        .unwrap()
        .set_modified(old)
        .unwrap();
    assert_eq!(listed(&registry, &client).unwrap(), shown);
    assert_eq!(registry.cache.load(&registry.key).unwrap().serial, 7);

    // An older signed pair put back on disk, fresh, verifies: only the
    // persisted serial knows it's a rollback. Nothing is listed, and an
    // install of what was shown downloads nothing.
    let (older, older_sig) = signed(&index(4, &listed_entry), &private);
    fs::write(&index_path, older).unwrap();
    fs::write(&sig_path, older_sig).unwrap();
    assert_eq!(registry.cache.load(&registry.key).unwrap().serial, 4);
    let refused = listed(&registry, &client).unwrap_err();
    assert!(refused.to_string().contains("lower than"), "{refused}");
    let extensions = state.path().join("extensions");
    let refused = installed(&registry, &shown, &extensions, &client).unwrap_err();
    assert!(refused.to_string().contains("lower than"), "{refused}");
    assert!(server.downloads().is_empty());
    assert!(is_empty(&extensions));
}

#[test]
fn an_oversized_archive_is_cut_off_and_installs_nothing() {
    let (public, private) = keys();
    let (archive, entries) = plugin_zip(&["buffer.read"]);
    let listed_entry = entry(&archive, entries, &["buffer.read"]);
    let client = loopback();
    let server = serving(5, &listed_entry, &archive, &private);
    let state = tempfile::tempdir().unwrap();
    let registry = server.registry(state.path(), &public);
    let shown = listed(&registry, &client).unwrap();
    let extensions = state.path().join("extensions");
    let mut bigger = archive.clone();
    bigger.extend(std::iter::repeat_n(0, 64 * 1024));

    // Past the signed size, by its Content-Length and by the bytes read.
    for length in [true, false] {
        server.serve_as(&archive_path(&listed_entry), bigger.clone(), length);
        let refused = installed(&registry, &shown, &extensions, &client).unwrap_err();
        let too_large = GrammarFetchError::TooLarge {
            max_bytes: listed_entry.size,
        };
        let expected = InstallError::registry_download(&too_large.to_string());
        assert_eq!(refused, expected, "with Content-Length: {length}");
        assert!(is_empty(&extensions));
    }

    // The right size with other bytes: the hash refuses it.
    let mut other = archive.clone();
    *other.last_mut().unwrap() ^= 1;
    server.serve(&archive_path(&listed_entry), other);
    let refused = installed(&registry, &shown, &extensions, &client).unwrap_err();
    assert!(refused.to_string().contains("SHA-256"), "{refused}");
    assert!(is_empty(&extensions));

    // More entries than the signed count: refused as it unpacks, and nothing
    // is left.
    let fewer = entry(&archive, entries - 1, &["buffer.read"]);
    let server = serving(6, &fewer, &archive, &private);
    let state = tempfile::tempdir().unwrap();
    let registry = server.registry(state.path(), &public);
    let shown = listed(&registry, &client).unwrap();
    let extensions = state.path().join("extensions");
    let refused = installed(&registry, &shown, &extensions, &client).unwrap_err();
    assert!(refused.to_string().contains("entries"), "{refused}");
    assert!(is_empty(&extensions));
}

#[test]
fn a_capability_the_entry_does_not_list_installs_nothing() {
    let (public, private) = keys();
    let (archive, entries) = plugin_zip(&["buffer.read", "net:example.com"]);
    // Signed over these very bytes, but listing less than the manifest asks.
    let listed_entry = entry(&archive, entries, &["buffer.read"]);
    let client = loopback();
    let server = serving(5, &listed_entry, &archive, &private);
    let state = tempfile::tempdir().unwrap();
    let registry = server.registry(state.path(), &public);
    let shown = listed(&registry, &client).unwrap();
    let extensions = state.path().join("extensions");
    let refused = installed(&registry, &shown, &extensions, &client).unwrap_err();
    assert!(refused.to_string().contains("net:example.com"), "{refused}");
    assert!(is_empty(&extensions));
}

#[test]
fn an_entry_that_changed_since_the_prompt_downloads_nothing() {
    let (public, private) = keys();
    let (archive, entries) = plugin_zip(&["buffer.read"]);
    let listed_entry = entry(&archive, entries, &["buffer.read"]);
    let client = loopback();
    let server = serving(5, &listed_entry, &archive, &private);
    let state = tempfile::tempdir().unwrap();
    let registry = server.registry(state.path(), &public);
    let shown = listed(&registry, &client).unwrap();

    // A newer index, committed by another launch, lists more.
    let wider = entry(&archive, entries, &["buffer.read", "net:*"]);
    let (bytes, sig) = signed(&index(6, &wider), &private);
    registry
        .cache
        .commit(&registry.key, 6, &bytes, &sig)
        .unwrap();
    let extensions = state.path().join("extensions");
    let refused = installed(&registry, &shown, &extensions, &client).unwrap_err();
    assert_eq!(refused, InstallError::registry_changed());
    assert!(server.downloads().is_empty());

    // An entry needing a newer extension API isn't offered.
    let newer = PluginEntry {
        api_minor: crate::config::EXTENSION_API.minor + 1,
        ..listed_entry
    };
    let (bytes, sig) = signed(&index(7, &newer), &private);
    registry
        .cache
        .commit(&registry.key, 7, &bytes, &sig)
        .unwrap();
    let refused = listed(&registry, &client).unwrap_err();
    assert!(refused.to_string().contains("extension API"), "{refused}");
}

/// Makes `cache` as one written before the floor was kept: no serial file,
/// and an empty lock file.
fn from_before_the_floor(cache: &Cache) {
    fs::remove_file(cache.serial_path()).unwrap();
    fs::write(cache.index_path().with_file_name("index.json.lock"), "").unwrap();
}

#[test]
fn a_kept_floor_gone_missing_installs_nothing() {
    let (public, private) = keys();
    let (archive, entries) = plugin_zip(&["buffer.read"]);
    let listed_entry = entry(&archive, entries, &["buffer.read"]);
    let client = loopback();
    let server = serving(7, &listed_entry, &archive, &private);
    let state = tempfile::tempdir().unwrap();
    let registry = server.registry(state.path(), &public);
    let shown = listed(&registry, &client).unwrap();
    let extensions = state.path().join("extensions");

    // The serial file is removed and an older signed pair put back: it
    // isn't taken for a cache from before the floor.
    fs::remove_file(registry.cache.serial_path()).unwrap();
    let (older, older_sig) = signed(&index(4, &listed_entry), &private);
    let (index_path, sig_path) = cached_pair(state.path());
    fs::write(&index_path, older).unwrap();
    fs::write(&sig_path, older_sig).unwrap();
    let refused = listed(&registry, &client).unwrap_err();
    assert!(
        refused.to_string().contains("can't be read or kept"),
        "{refused}"
    );
    let refused = installed(&registry, &shown, &extensions, &client).unwrap_err();
    assert!(
        refused.to_string().contains("can't be read or kept"),
        "{refused}"
    );

    // Nor is an older index fetched once the cached pair no longer verifies:
    // the refresh can't commit it, and nothing is listed.
    fs::write(&sig_path, "not a signature\n").unwrap();
    server.serve_index(&index(4, &listed_entry), &private);
    assert!(listed(&registry, &client).is_err());
    assert_eq!(registry.cache.load(&registry.key), None);
    assert!(!registry.cache.serial_path().exists());
    assert!(server.downloads().is_empty());
    assert!(is_empty(&extensions));
}

#[test]
fn a_cache_from_before_the_kept_serial_is_held_to_its_own() {
    let (public, private) = keys();
    let (archive, entries) = plugin_zip(&["buffer.read"]);
    let listed_entry = entry(&archive, entries, &["buffer.read"]);
    let client = loopback();
    let server = serving(7, &listed_entry, &archive, &private);
    let state = tempfile::tempdir().unwrap();
    let registry = server.registry(state.path(), &public);
    let shown = listed(&registry, &client).unwrap();

    // As a cache written before the serial was kept: no copy of it.
    from_before_the_floor(&registry.cache);
    assert_eq!(listed(&registry, &client).unwrap(), shown);
    assert_eq!(registry.cache.persisted_serial().unwrap(), Some(7));

    // So an older signed pair put back on disk is a rollback.
    let (older, older_sig) = signed(&index(4, &listed_entry), &private);
    let (index_path, sig_path) = cached_pair(state.path());
    fs::write(&index_path, older).unwrap();
    fs::write(&sig_path, older_sig).unwrap();
    let extensions = state.path().join("extensions");
    let refused = installed(&registry, &shown, &extensions, &client).unwrap_err();
    assert!(refused.to_string().contains("lower than"), "{refused}");
    assert!(server.downloads().is_empty());
    assert!(is_empty(&extensions));
}

#[test]
fn an_unusable_kept_serial_installs_nothing() {
    let (public, private) = keys();
    let (archive, entries) = plugin_zip(&["buffer.read"]);
    let listed_entry = entry(&archive, entries, &["buffer.read"]);
    let client = loopback();
    let server = serving(5, &listed_entry, &archive, &private);
    let state = tempfile::tempdir().unwrap();
    let registry = server.registry(state.path(), &public);
    let shown = listed(&registry, &client).unwrap();
    let extensions = state.path().join("extensions");

    // Damaged, it's no floor, and nothing is listed or downloaded.
    fs::write(registry.cache.serial_path(), "seven\n").unwrap();
    let refused = listed(&registry, &client).unwrap_err();
    assert!(
        refused.to_string().contains("can't be read or kept"),
        "{refused}"
    );
    let refused = installed(&registry, &shown, &extensions, &client).unwrap_err();
    assert!(
        refused.to_string().contains("can't be read or kept"),
        "{refused}"
    );
    assert!(server.downloads().is_empty());
    assert!(is_empty(&extensions));

    // Missing and impossible to keep: refused too.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::write(registry.cache.serial_path(), "5\n").unwrap();
        from_before_the_floor(&registry.cache);
        let permissions = fs::metadata(state.path()).unwrap().permissions();
        fs::set_permissions(state.path(), fs::Permissions::from_mode(0o555)).unwrap();
        let refused = installed(&registry, &shown, &extensions, &client);
        fs::set_permissions(state.path(), permissions).unwrap();
        let refused = refused.unwrap_err();
        assert!(
            refused.to_string().contains("can't be read or kept"),
            "{refused}"
        );
        assert!(server.downloads().is_empty());
    }
}

#[test]
fn an_interrupted_commit_holds_installs_until_the_next_lands() {
    let (public, private) = keys();
    let (archive, entries) = plugin_zip(&["buffer.read"]);
    let listed_entry = entry(&archive, entries, &["buffer.read"]);
    let client = loopback();
    let server = serving(5, &listed_entry, &archive, &private);
    let state = tempfile::tempdir().unwrap();
    let registry = server.registry(state.path(), &public);
    let shown = listed(&registry, &client).unwrap();

    // A commit of 7 keeps its serial, then fails between its renames.
    let (newer, newer_sig) = signed(&index(7, &listed_entry), &private);
    let failed = registry
        .cache
        .commit_with(&registry.key, 7, &newer, &newer_sig, || {
            Err(std::io::Error::other("interrupted"))
        });
    assert!(failed.is_err());
    let extensions = state.path().join("extensions");
    let refused = installed(&registry, &shown, &extensions, &client).unwrap_err();
    assert!(refused.to_string().contains("lower than"), "{refused}");
    assert!(server.downloads().is_empty());

    // The listing sees the cache behind its floor and refreshes it.
    server.serve_index(&index(7, &listed_entry), &private);
    assert_eq!(listed(&registry, &client).unwrap(), shown);
    assert_eq!(registry.cache.load(&registry.key).unwrap().serial, 7);
    installed(&registry, &shown, &extensions, &client).unwrap();
}

#[test]
fn an_index_committed_during_the_download_is_checked_before_placing() {
    let (public, private) = keys();
    let (archive, entries) = plugin_zip(&["buffer.read"]);
    let listed_entry = entry(&archive, entries, &["buffer.read"]);
    let client = loopback();
    let server = serving(5, &listed_entry, &archive, &private);
    let state = tempfile::tempdir().unwrap();
    let registry = server.registry(state.path(), &public);
    let shown = listed(&registry, &client).unwrap();
    let extensions = state.path().join("extensions");

    // While the archive downloads, another launch commits an index that
    // drops the plugin, then one that changes it.
    let dropped = Index {
        plugins: BTreeMap::new(),
        ..index(6, &listed_entry)
    };
    let changed = entry(&archive, entries, &["buffer.read", "net:*"]);
    for (serial, newer) in [(6, dropped), (8, index(8, &changed))] {
        // Each starts from a cache that lists what was shown.
        let (bytes, sig) = signed(&index(serial - 1, &listed_entry), &private);
        if serial > 6 {
            (registry.cache)
                .commit(&registry.key, serial - 1, &bytes, &sig)
                .unwrap();
        }
        let fetch = |url: String, max_bytes| {
            let (bytes, sig) = signed(&newer, &private);
            registry
                .cache
                .commit(&registry.key, serial, &bytes, &sig)
                .unwrap();
            fetcher(&client)(url, max_bytes)
        };
        let refused =
            block_on(install(&registry, &shown, &extensions, Vec::new(), fetch)).unwrap_err();
        let expected = match serial {
            6 => InstallError::registry_not_listed(ID),
            _ => InstallError::registry_changed(),
        };
        assert_eq!(refused, expected);
        assert!(is_empty(&extensions));
    }
    assert_eq!(server.downloads().len(), 2);
}

/// 'Extensions: Install Plugin from Registry…' with the app's own hooks: the
/// picker lists what the fake registry serves, and the plugin picked is read
/// again and asked about. Cancel downloads nothing.
#[gpui::test]
fn the_registry_command_asks_to_install_through_the_apps_hooks(cx: &mut TestAppContext) {
    let (public, private) = keys();
    let (archive, entries) = plugin_zip(&["buffer.read"]);
    let listed_entry = entry(&archive, entries, &["buffer.read"]);
    let server = serving(5, &listed_entry, &archive, &private);
    let state = tempfile::tempdir().unwrap();
    let registry = server.registry(state.path(), &public);
    let extensions = state.path().join("extensions");
    // The fetches are real sockets, on threads the scheduler doesn't drive.
    cx.executor().allow_parking();
    let (_workbench, vcx) = fe_workbench::registry_window(cx, &extensions);
    vcx.update(|_, cx| set_with(registry, loopback, cx));

    let run = RunCommand(
        Invocation::of("workbench.install_plugin_from_registry")
            .unwrap()
            .context(ContextStack::new().with(ContextFrame::new("workbench"))),
    );
    vcx.update(|window, cx| window.dispatch_action(Box::new(run), cx));
    // Enter picks once the picker has the listing; until then it does
    // nothing.
    let deadline = Instant::now() + Duration::from_secs(30);
    while !vcx.has_pending_prompt() {
        assert!(Instant::now() < deadline, "no install prompt");
        vcx.run_until_parked();
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        vcx.simulate_keystrokes("enter");
        thread::sleep(Duration::from_millis(5));
    }
    let (question, detail) = vcx.pending_prompt().expect("the install prompt");
    assert_eq!(question, "Install the plugin Tool 1.0.0 from the registry?");
    assert!(detail.contains(ID), "{detail}");
    vcx.simulate_prompt_answer("Cancel");
    vcx.run_until_parked();
    assert!(server.downloads().is_empty());
    assert!(is_empty(&extensions));
}
