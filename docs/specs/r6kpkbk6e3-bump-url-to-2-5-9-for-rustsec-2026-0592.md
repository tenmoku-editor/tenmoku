---
task_uid: "01m81e233hbenqyxr6kpkbk6e3"
task: "T410"
rev: 1
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "Cargo.lock has url \u003e= 2.5.9 and no other url version; `cargo deny check advisories` reports no RUSTSEC-2026-0592."
    required: true
    manual: false
  - id: "C2"
    text: "`cargo build --workspace --locked` and `cargo nextest run -p kiln-plugin` pass with the new lock."
    required: true
    manual: false
---

# Bump url to 2.5.9 for RUSTSEC-2026-0592 (GitHub CI deny fails on main) (Mac T2097)

# Bump url to 2.5.9 for RUSTSEC-2026-0592

GitHub CI's `deny` job failed on main 5f8fabeaf (run 45011030559): RUSTSEC-2026-0592, a stack overflow in `Url::origin()` on nested `blob:` URLs, in `url` 2.5.8 (Cargo.lock). It is pulled in by gpui-pre 0.3.9 and kiln-plugin (`url = "2.5"`). The fixed release is url >= 2.5.9. Deny passed on f3ba1971a, so this advisory is new.

Run `cargo update -p url --precise <latest 2.5.x>`. Check that gpui-pre's requirement allows it. If it doesn't, stop and respec; don't add a deny.toml ignore. Change Cargo.lock only, unless a pin elsewhere forces a manifest edit (then respec).

Read the files named before starting. Do not widen --scope; if a file outside it is needed, stop and respec.
