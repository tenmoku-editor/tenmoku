---
task_uid: "01m8ts8v54t6wb9x1640j5jxrn"
task: "T507"
rev: 1
type: "feature"
complexity: "xs"
criteria:
  - id: "C1"
    text: "A Content-Length over 64 MiB ends the session with a protocol error before any body is allocated"
    required: true
    manual: false
  - id: "C2"
    text: "A header line over 8 KiB ends the session with a protocol error"
    required: true
    manual: false
  - id: "C3"
    text: "A 1 MiB message is still read"
    required: true
    manual: false
---

# A language server's Content-Length is allocated unchecked, so one header aborts the editor: cap an LSP message at 64 MiB and a header line at 8 KiB in the vendored async-lsp (security review 2 L2) (Mac T2307)

Security review 2 (2026-12-01), finding L2. Low (the editor aborts; no code runs).

## The gap

The vendored LSP transport allocates whatever a server's header says: `let mut buf = vec![0u8; content_len];` straight from the parsed `Content-Length` (`vendor/async-lsp/src/lib.rs:436-445`). A language server (or a remote one, T2069) sending `Content-Length: 99999999999999` aborts the editor on allocation, losing unsaved work in every window. The debug adapter transport already caps a body at 64 MiB and a header at 8 KiB (`crates/fe-dap/src/transport.rs:28-31`).

## The fix

In the vendored reader: a `Content-Length` over 64 MiB is `Error::Protocol` before any allocation, and a header line over 8 KiB likewise (read the header with a bounded read, not an unbounded `read_line`). The session ends as for any protocol error; the editor keeps running and the LSP log names the size. Record the change in `vendor/async-lsp/README.md` under "What changed".

## Tests

New file `vendor/async-lsp/tests/frame_cap.rs`: a reader fed `Content-Length: 99999999999\r\n\r\n` ends with a protocol error and allocates no body; a 9 KiB header line is a protocol error; a 1 MiB message still arrives. If the read loop isn't reachable from an integration test, put the tests in a new `#[cfg(test)]` module file under `vendor/async-lsp/src/` and say so in the notes.

## Implementation notes

- `Message::read` is private, so the tests are in `vendor/async-lsp/src/frame_cap_tests.rs`
  (declared from lib.rs), not `tests/frame_cap.rs`; `Cargo.toml` is out of scope for registering one.
- Reused `futures` `AsyncReadExt::take` for the bounded header read; no new components.
