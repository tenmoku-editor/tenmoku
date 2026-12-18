---
task_uid: "01m9xc28wb2dkt888pnchq79rt"
task: "T927"
rev: 1
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "On main fb7bfb9d8's post-merge rerun (run 01m9x07vm1g9656eqsb8hyb0fs, 12-15, ~1322 s test stage under load) both tests got Ok(Path(None)) at crates/tenmoku-server/tests/process_service.rs:641 and :654: session_on_a_login_path's stand-in login shell was starved past fe-lsp's LOGIN_SHELL_TIMEOUT (2 s), so HostShell's LoginPath cached no PATH. Same class as T2507 (fe-dap registry, c139555ae), which retried LoginPath::new until it gave a PATH, with no deadline of the test's own. Fix the tests so load can't starve them (e.g. the same retry: build the LoginPath until it has a PATH, then hand it to the host; a small test-facing HostShell constructor taking an Arc\u003cLoginPath\u003e in services/mod.rs is fine). No production behaviour changes; reuse the T2507 pattern rather than a new one."
    required: true
    manual: false
  - id: "C2"
    text: "Proof: both tests pass 20 times under load (cargo nextest run -p tenmoku-server -E 'test(login_path_is_the_login_shells) | test(which_finds_a_bare_name_on_the_login_shells_path)' --stress-count 20 beside a parallel build); the finish note gives the command and counts."
    required: true
    manual: false
---

# Flake: tenmoku-server process_service login_path_is_the_login_shells and which_finds_a_bare_name_on_the_login_shells_path get Path(None) under gate load: the stand-in login shell misses fe-lsp's 2 s LOGIN_SHELL_TIMEOUT (Mac T2512)

## Implementation notes

- Reused T2507's pattern (fe-dap registry `login_with`): retry `LoginPath::new` until it has a PATH, with no deadline of the test's own. Added `HostShell::from_login` (services/mod.rs) as the test-facing constructor.
- C2 proof: Ran at 2026-12-18 03:06 UTC on helium beside the sync gate's parallel cargo build and test run (cargo test -p fastedit --test user_docs_fresh compiling and linking the tenmoku binary, plus a kiln-plugin nextest stress). Load average 14.31 (1 min) when the stress began, 12.53 over 5 and 15 min; 5.51 a few seconds earlier. Command: cargo nextest run -p tenmoku-server -E 'test(login_path_is_the_login_shells) | test(which_finds_a_bare_name_on_the_login_shells_path)' --stress-count 20. Result: 20/20 stress run iterations passed (2 tests each, 40 runs, no failures). Earlier, unreviewed runs: 20/20 beside 48 busy loops.
