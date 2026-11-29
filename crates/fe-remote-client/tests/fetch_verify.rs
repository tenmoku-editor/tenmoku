//! A release's server archive (D § 4; design § 2.2, § 2.4): fetched from
//! the release `v<version>` over fe-net, its sums file's signature checked
//! with the update key and its SHA-256 with the sums, and cached per build.
//! Each test serves a release, signed with a key of its own, from a
//! loopback server.

use fe_net::{Client, GrammarFetchError};
use fe_remote_client::{
    Archive, Asset, ConnectError, Download, DownloadError, FetchError, Fetching, ServerSource,
    VerifyError,
};
use kiln_command::{Capability, Grants};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

// The scheme's other half, which the release workflow signs with.
#[allow(dead_code)]
#[path = "../../fastedit/src/update_signature.rs"]
mod update_signature;

const BUILD: &str = "0.3.0+ab12cd3";
const ARCHIVE: &str = "tenmoku-server-0.3.0-linux-x86_64.tar.gz";
const SUMS: &str = "tenmoku-server-0.3.0-SHA256SUMS";
const SIG: &str = "tenmoku-server-0.3.0-SHA256SUMS.sig";
const VERIFY_FAILED: &str =
    "The downloaded tenmoku-server failed its signature check and was deleted.";

/// A loopback server answering each path from its table, 404 otherwise, and
/// keeping the paths asked for.
struct Server {
    addr: SocketAddr,
    asked: Arc<Mutex<Vec<String>>>,
}

impl Server {
    fn start(files: HashMap<String, Vec<u8>>) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let asked = Arc::new(Mutex::new(Vec::new()));
        let kept = asked.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let path = request_path(&mut stream);
                let response = match files.get(&path) {
                    Some(body) => ok(body),
                    None => b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_vec(),
                };
                kept.lock().unwrap().push(path);
                let _ = stream.write_all(&response);
            }
        });
        Server { addr, asked }
    }

    fn url(&self) -> String {
        format!("http://{}/releases/download", self.addr)
    }

    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

/// The request line's path, once the whole head has been read.
fn request_path(stream: &mut TcpStream) -> String {
    let mut head = Vec::new();
    let mut byte = [0];
    while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap_or(0) == 1 {
        head.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&head);
    head.split(' ').nth(1).unwrap_or_default().to_owned()
}

fn ok(body: &[u8]) -> Vec<u8> {
    let mut response = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .into_bytes();
    response.extend_from_slice(body);
    response
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A release: an archive, its sums file and the sums' signature.
struct Release {
    archive: Vec<u8>,
    sums: Vec<u8>,
    sig: Vec<u8>,
    /// The base64 public key it's signed with.
    public: String,
}

impl Release {
    fn signed() -> Release {
        let archive = b"a tenmoku-server archive".to_vec();
        let sums = format!(
            "{}  {ARCHIVE}\n{}  tenmoku-server-0.3.0-macos-arm64.tar.gz\n",
            hex(&Sha256::digest(&archive)),
            hex(&Sha256::digest(b"another")),
        )
        .into_bytes();
        let (public, private) = update_signature::generate();
        let key = update_signature::PrivateKey::from_base64(&private).unwrap();
        let sig = format!("{}\n", update_signature::sign(&key, &sums)).into_bytes();
        Release {
            archive,
            sums,
            sig,
            public,
        }
    }

    fn serve(&self) -> Server {
        let at = |file: &str| format!("/releases/download/v0.3.0/{file}");
        Server::start(HashMap::from([
            (at(ARCHIVE), self.archive.clone()),
            (at(SUMS), self.sums.clone()),
            (at(SIG), self.sig.clone()),
        ]))
    }
}

fn loopback() -> Client {
    let grants: Grants = [Capability::parse("net:127.0.0.1").unwrap()]
        .into_iter()
        .collect();
    Client::new(&grants).with_idle_timeout(Duration::from_secs(20))
}

fn download(releases: String, public: &str, cache: &Path) -> Download {
    Download {
        client: loopback(),
        releases,
        build: BUILD.into(),
        cache: cache.to_owned(),
        public_key: Some(public.to_owned()),
    }
}

fn download_from(server: &Server, release: &Release, cache: &Path) -> Download {
    download(server.url(), &release.public, cache)
}

fn fetch(download: &Download) -> Result<PathBuf, FetchError> {
    download.archive(Asset::LinuxX86_64, &|_| {})
}

/// Every file under `dir`.
fn files(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return found;
    };
    for entry in entries {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(files(&path));
        } else {
            found.push(path);
        }
    }
    found
}

#[test]
fn the_files_come_from_the_github_release_of_the_version() {
    let download = Download::new(BUILD, PathBuf::from("/cache"));
    assert_eq!(download.version(), "0.3.0");
    assert_eq!(
        download.url(&download.archive_name(Asset::LinuxX86_64)),
        format!("https://github.com/tenmoku-editor/tenmoku/releases/download/v0.3.0/{ARCHIVE}")
    );
    assert_eq!(download.sums_name(), SUMS);
    assert_eq!(
        download.public_key.as_deref(),
        option_env!("TENMOKU_UPDATE_PUBLIC_KEY")
    );

    let release = Release::signed();
    let server = release.serve();
    let cache = tempfile::tempdir().unwrap();
    fetch(&download_from(&server, &release, cache.path())).unwrap();
    let at = |file: &str| format!("/releases/download/v0.3.0/{file}");
    assert_eq!(server.asked(), [at(SUMS), at(SIG), at(ARCHIVE)]);
}

#[test]
fn a_redirect_to_a_host_outside_the_grants_is_refused() {
    let release = Release::signed();
    // The release redirects to storage on a host the loopback client isn't
    // granted.
    let redirect = Redirect::start("https://storage.example/releases/download");
    let cache = tempfile::tempdir().unwrap();
    let error = fetch(&download(redirect.url(), &release.public, cache.path())).unwrap_err();
    assert!(
        matches!(
            &error,
            FetchError::Download {
                error: DownloadError::Fetch(GrammarFetchError::HostNotAllowed(host)),
                ..
            } if host == "storage.example"
        ),
        "{error:?}"
    );
    assert_eq!(files(cache.path()), Vec::<PathBuf>::new());
}

/// A server redirecting every request to the same path under `to`.
struct Redirect {
    addr: SocketAddr,
}

impl Redirect {
    fn start(to: &str) -> Redirect {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let to = to.to_owned();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let path = request_path(&mut stream);
                let rest = path.strip_prefix("/releases/download").unwrap_or(&path);
                let _ = stream.write_all(
                    format!(
                        "HTTP/1.1 302 Found\r\nLocation: {to}{rest}\r\nContent-Length: 0\r\n\r\n"
                    )
                    .as_bytes(),
                );
            }
        });
        Redirect { addr }
    }

    fn url(&self) -> String {
        format!("http://{}/releases/download", self.addr)
    }
}

#[test]
fn a_signed_sums_file_verifies_and_the_archive_is_cached_per_build() {
    let release = Release::signed();
    let server = release.serve();
    let cache = tempfile::tempdir().unwrap();
    let seen = Mutex::new(Vec::new());
    let path = download_from(&server, &release, cache.path())
        .archive(Asset::LinuxX86_64, &|fetching| {
            seen.lock().unwrap().push(fetching.clone())
        })
        .unwrap();
    assert_eq!(
        path,
        cache.path().join("remote-server").join(BUILD).join(ARCHIVE)
    );
    assert_eq!(std::fs::read(&path).unwrap(), release.archive);
    assert_eq!(files(cache.path()), [path]);
    let total = release.archive.len() as u64;
    assert_eq!(
        seen.into_inner().unwrap(),
        [
            Fetching::Downloading {
                received: 0,
                total: None
            },
            Fetching::Downloading {
                received: total,
                total: Some(total)
            },
            Fetching::Verifying,
        ]
    );
}

#[test]
fn a_tampered_sums_file_is_refused_and_nothing_is_cached() {
    let mut release = Release::signed();
    release.sums[0] ^= 1;
    let server = release.serve();
    let cache = tempfile::tempdir().unwrap();
    let error = fetch(&download_from(&server, &release, cache.path())).unwrap_err();
    assert!(
        matches!(error, FetchError::Verify(VerifyError::Signature(_))),
        "{error:?}"
    );
    assert_eq!(error.to_string(), VERIFY_FAILED);
    assert_eq!(files(cache.path()), Vec::<PathBuf>::new());
}

#[test]
fn a_signature_by_another_key_is_refused_and_nothing_is_cached() {
    let release = Release::signed();
    let server = release.serve();
    let (other, _) = update_signature::generate();
    let cache = tempfile::tempdir().unwrap();
    let error = fetch(&download(server.url(), &other, cache.path())).unwrap_err();
    assert!(
        matches!(error, FetchError::Verify(VerifyError::Signature(_))),
        "{error:?}"
    );
    assert_eq!(error.to_string(), VERIFY_FAILED);
    assert_eq!(files(cache.path()), Vec::<PathBuf>::new());
}

#[test]
fn an_archive_whose_sha256_differs_from_its_sums_line_is_refused() {
    let mut release = Release::signed();
    release.archive.push(b'!');
    let server = release.serve();
    let cache = tempfile::tempdir().unwrap();
    let error = fetch(&download_from(&server, &release, cache.path())).unwrap_err();
    let FetchError::Verify(VerifyError::Sha256 {
        file,
        expected,
        actual,
    }) = &error
    else {
        panic!("{error:?}");
    };
    assert_eq!(file, ARCHIVE);
    assert_eq!(actual, &hex(&Sha256::digest(&release.archive)));
    assert_ne!(expected, actual);
    assert_eq!(error.to_string(), VERIFY_FAILED);
    assert_eq!(files(cache.path()), Vec::<PathBuf>::new());
}

#[test]
fn a_build_with_no_update_key_downloads_nothing() {
    let release = Release::signed();
    let server = release.serve();
    let cache = tempfile::tempdir().unwrap();
    let mut download = download_from(&server, &release, cache.path());
    download.public_key = None;
    let error = fetch(&download).unwrap_err();
    assert_eq!(
        error.to_string(),
        "Couldn't download tenmoku-server 0.3.0: this build has no update key to check it with"
    );
    assert!(server.asked().is_empty());
}

#[test]
fn a_second_connect_uses_the_cached_archive_with_no_request() {
    let release = Release::signed();
    let server = release.serve();
    let cache = tempfile::tempdir().unwrap();
    let source = download_from(&server, &release, cache.path()).release(|_, _| {});
    let first = source(Asset::LinuxX86_64).unwrap();
    assert_eq!(server.asked().len(), 3);

    let fetched = Arc::new(Mutex::new(Vec::new()));
    let seen = fetched.clone();
    let again = download_from(&server, &release, cache.path())
        .release(move |_, fetching| seen.lock().unwrap().push(fetching.clone()));
    let second = again(Asset::LinuxX86_64).unwrap();
    assert_eq!(server.asked().len(), 3);
    assert!(fetched.lock().unwrap().is_empty());
    let (Archive::Path(first), Archive::Path(second)) = (first, second) else {
        panic!("archives by path");
    };
    assert_eq!(first, second);
    assert_eq!(std::fs::read(second).unwrap(), release.archive);
}

#[test]
fn with_no_cache_and_no_network_the_download_fails() {
    let release = Release::signed();
    // A port nothing listens on: the connection is refused.
    let closed = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let cache = tempfile::tempdir().unwrap();
    let releases = format!("http://{closed}/releases/download");
    let source = download(releases, &release.public, cache.path()).release(|_, _| {});
    let error = source(Asset::LinuxX86_64).unwrap_err();
    let connect = ConnectError::Archive {
        asset: Asset::LinuxX86_64,
        error,
    };
    let error = FetchError::of(&connect).expect("the download's error");
    assert!(
        matches!(
            error,
            FetchError::Download {
                error: DownloadError::Fetch(GrammarFetchError::Net(_)),
                ..
            }
        ),
        "{error:?}"
    );
    let message = error.to_string();
    assert!(
        message.starts_with("Couldn't download tenmoku-server 0.3.0: couldn't connect: "),
        "{message}"
    );
    assert_eq!(files(cache.path()), Vec::<PathBuf>::new());
}

#[test]
fn a_dev_build_never_downloads() {
    let release = Release::signed();
    let server = release.serve();
    let cache = tempfile::tempdir().unwrap();
    let source = ServerSource::for_build(
        "0.3.0+ab12cd3-dirty",
        None,
        download_from(&server, &release, cache.path()).release(|_, _| {}),
    );
    assert!(matches!(source, ServerSource::NoRelease));
    assert!(server.asked().is_empty());
}
