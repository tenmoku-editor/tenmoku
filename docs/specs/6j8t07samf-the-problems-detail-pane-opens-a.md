---
task_uid: "01m8pdx57qd6nd5j6j8t07samf"
task: "T2246"
rev: 1
type: "bugfix"
complexity: "xs"
criteria:
  - id: "C1"
    text: "The Problems detail pane draws a diagnostic's code as a link, and opens it on click, only when its href is an http or https URL"
    required: true
    manual: false
  - id: "C2"
    text: "Any other href (file:, javascript:, vscode:, x-man-page: and the rest) draws the code as plain text with no click, as a code with no href"
    required: true
    manual: false
---

# The Problems detail pane opens a diagnostic's code link whatever its URL scheme, so a language server can make a click open a local app or any registered handler: link only http and https pages (security review F5)

Security review F5 (Low, confirmed on main c775f7299).

## The defect

A diagnostic's `codeDescription.href` is opened whatever its scheme. fe-lsp keeps any `Url` (crates/fe-lsp/src/diagnostics.rs:114, :267); the workbench copies it to `code_href` (crates/fe-workbench/src/lsp.rs:3156, crates/fe-workbench/src/problems_panel.rs:549); the Problems detail pane draws the code as a link and its click calls `cx.open_url(&href)` (crates/fe-workbench/src/problems_detail.rs:481-487). A language server (or a project-configured one) can make a click on a diagnostic's code open `file:///…/Some.app`, `x-man-page:`, `vscode:` or any other registered handler. The editor's own links allow only `http`, `https` and `mailto` (lsp_links.rs:624).

## The fix

In problems_detail.rs, where the code part is drawn, the code is a link only when its href parses as a URL whose scheme is `http` or `https` (a code's page is a web page; no `mailto`). Any other href draws the code as plain muted text with no click and no pointer cursor, exactly as a code with no href does. The test-only `DrawnDetail::linked` (problems_detail.rs:719) follows the same predicate, so it says what's drawn.

One predicate, in problems_detail.rs, so every source of problems (language servers, task problems, the audit scenes) is covered. Dropping such hrefs earlier, in fe-lsp or the two builders, is not needed for this card.

## Tests

Every file under a `tests/` directory or named `*_tests.rs` is carried to the base for the regression run and must compile there, edited existing ones included. Tests that need the fix's new APIs go in a `#[cfg(test)]` module of a src file not named `*_tests.rs` (or one declared from a src file outside `tests/`).

Regression test, a new file `crates/fe-workbench/src/tests/problems_detail_scheme.rs` declared from `src/tests/mod.rs` (test-support path), against base APIs only: set up as `src/tests/problems_detail.rs` does at :70-125 (a root with `a.rs`, `set_diagnostics_for_audit` with a `Diagnostic` whose `code` is `E0308` and `code_href` is `file:///System/Applications/Calculator.app`; its `draw` and `panel_of` helpers are private, so copy them), `problems.show`, `down`, draw.

`a_code_link_with_a_non_web_scheme_is_not_a_link`: `assert!(!shown.linked)` (at base it's linked). Also check an `https` href is still linked, and that `javascript:alert(1)` and `vscode://x` aren't.

## Implementation notes

- One predicate, `web_page` in `crates/fe-workbench/src/problems_detail.rs`,
  decides both the drawn link and `DrawnDetail::linked`. It returns the URL as
  parsed (`lsp_types::Url`, as `DocumentLink::scheme` parses), so what's opened
  is what was checked. The editor's document links
  (`crates/fe-workbench/src/lsp_links.rs:617`) allow `file` and `mailto` too, a
  different rule, so they're unchanged.
- The regression test reuses `tests::open_root`, and also clicks each row's
  code and checks `opened_url`.
- Follow-up (outside this scope): the test's `draw` and `panel_of`
  (`src/tests/problems_detail_scheme.rs`) copy
  `src/tests/problems_detail.rs:37` and `:45`; `draw` is also copied across many
  other files in `src/tests/` (e.g. `problems_b3.rs:81`,
  `problems_ask_agent.rs:30`). Both belong in `src/tests/mod.rs` beside
  `open_root`.
