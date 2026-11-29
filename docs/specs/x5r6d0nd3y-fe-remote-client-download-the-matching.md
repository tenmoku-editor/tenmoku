---
task_uid: "01m7xbb6qae7c88sx5r6d0nd3y"
task: "T398"
rev: 2
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "The archive `tenmoku-server-\u003cversion\u003e-\u003cos\u003e-\u003carch\u003e.tar.gz`, `tenmoku-server-\u003cversion\u003e-SHA256SUMS` and its `.sig` come from `https://github.com/tenmoku-editor/tenmoku/releases/download/v\u003cversion\u003e/` through fe-net's `fetch_bounded` (redirects only to granted hosts)"
    required: true
    manual: false
  - id: "C2"
    text: "tests/fetch_verify.rs: a sums file signed with a test key verifies, a tampered sums file or a wrong signature is refused and nothing is cached, and an archive whose SHA-256 differs from its sums line is refused (\"The downloaded tenmoku-server failed its signature check and was deleted.\")"
    required: true
    manual: false
  - id: "C3"
    text: "A verified archive is cached in the platform cache dir under `remote-server/\u003cbuild\u003e/` and a second connect uses it with no request; with no cache and no network the error is \"Couldn't download tenmoku-server \u003cversion\u003e: \u003cerror\u003e\""
    required: true
    manual: false
  - id: "C4"
    text: "Verification uses the same code as the app's update check (`crates/fastedit/src/update_signature.rs`, shared by `#[path]` as `examples/sign_update_feed.rs` does) and the key from `option_env!(\"TENMOKU_UPDATE_PUBLIC_KEY\")`"
    required: true
    manual: false
---

# fe-remote-client: download the matching tenmoku-server archive from the GitHub release, verify the Ed25519-signed SHA256SUMS with the update key, and cache it per build (remote 4b) (Mac T2048)

# Server archive download and verification (remote 4b)

D § 4 ("Release assets", "The client downloads, verifies and uploads", "Offline client"). Design § 2.2 (Downloading, Verifying states with progress), § 2.4 (offline and verification errors).
Read `crates/fe-net/src/grammar_fetch.rs` (fetch_bounded) and `crates/fastedit/src/update_signature.rs`; change neither. Progress for "Downloading… 43%" is reported when the response gives a length; otherwise indeterminate. A dev build never downloads (4a's dev_server path).

## Rules
Read the decision sections named above in `docs/decisions/j8wvgszah0-remote-development.md` (and the design file `docs/designs/remote-development.md` where cited) before starting; they are the spec, this card only cuts a slice of them. Do not widen --scope; if a file outside it is needed, stop and respec (notes and choices go in your lane's `docs/decisions/<lane>-*.md`, which is exempt). New tests go in new files, one fn per behaviour, small fixtures, no sleeps for timing (D § 12 spike notes). Gate tests on the affected crates only. Not here: anything the decision assigns to another phase (D § 13).

## Implementation notes

- `fe_remote_client::Download` (src/fetch.rs) is the release side of
  `ServerSource::Release`: `Download::new(build, cache_dir).release(on_fetching)`
  gives the `Release` closure 4a's connect calls after the probe. The caller
  passes the platform cache dir (kiln-core's `AppPaths::cache_dir`); archives
  go in `remote-server/<build>/`. The version is the build before its `+`.
- The client is granted only `github.com`, `objects.githubusercontent.com`
  and `release-assets.githubusercontent.com`, the hosts the grammar download
  uses, so `fetch_bounded`'s redirects reach nothing else.
- Order: sums, `.sig`, archive (Downloading), then Verifying: the signature,
  then the archive's SHA-256 against its `sha256sum` line. Only a verified
  archive is written, by a rename from a temp file beside it. A cached
  archive is used with no request and no states.
- Progress: `fetch_bounded` returns only the whole body, so Downloading is
  reported indeterminate (`total: None`) at the start and complete at the
  end; no percentage in between. A real percentage needs fe-net to report
  progress, which this card may not change: a follow-up.
- Errors: `FetchError`'s messages are design § 2.4's, literal like the
  rest of the crate's (`ConnectError`). A kiln-l10n catalogue here fails
  fastedit's `l10n_catalogue` test until the app links fe-remote-client
  (phase 5), so the strings move to one with the crate's others. Through the connect they arrive inside `ConnectError::Archive`'s
  `io::Error`; `FetchError::of` finds them for the dialog. A build with no
  `TENMOKU_UPDATE_PUBLIC_KEY` refuses to download ("…: this build has no
  update key to check it with") rather than trust an unsigned archive.
