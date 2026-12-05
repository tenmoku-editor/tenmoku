---
task_uid: "01m8taxwmkbzcjgak8wtx096gg"
task: "T2281"
rev: 3
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "fe-lsp tests tests::registry::lemminx::lemminx_serves_xml_and_xslt, xslt_opens_as_xsl, settings_reach_lemminx and install_names_this_machines_zip pass, and cargo nextest run -p fe-lsp passes"
    required: true
    manual: false
  - id: "C2"
    text: "real_server_lemminx exists in crates/fe-lsp/tests/real_server.rs as an #[ignore]d test that skips when lemminx is not on the PATH (or FE_LSP_LEMMINX unset), and asserts a schema validation diagnostic, schema element completion, hover and definition to the schema declaration. Running it against a real lemminx is the human check card T2281 hands to, not this task"
    required: true
    manual: false
  - id: "C3"
    text: "README.md, the LspSettings servers doc comment, settings.schema.json and settings.ftl list lemminx; cargo nextest run -p fe-config passes"
    required: true
    manual: false
  - id: "C4"
    text: "docs/decisions has the lemminx record: native binaries per platform (no Java needed; the jar via a command override), EPL-2.0 needs no deny.toml or THIRD_PARTY.md entry because nothing is shipped or downloaded by Tenmoku, remote schema fetches only in trusted folders"
    required: true
    manual: false
---

# LemMinX (Eclipse XML language server) as a built-in server for XML, XSD, WSDL, SVG and XSLT: validation against XSD/DTD/catalogs, schema-driven completion, hover and go to definition

# LemMinX (Eclipse XML language server) as a built-in server for XML, XSD, WSDL, SVG and XSLT: validation against XSD/DTD/catalogs, schema-driven completion, hover and go to definition

User request: LemMinX as a built-in language server for XML, XSD, WSDL, XSLT
and SVG. Today no server serves `xml` (`crates/fe-lsp/src/registry.rs`
`builtin_specs` has none), so XML gets syntax only.

## How built-in servers work here (read first)

- `builtin_specs()` in `crates/fe-lsp/src/registry.rs` lists the built-in
  servers: a name, a command found on the `PATH` (`crates/fe-lsp/src/launcher.rs`
  `finds`), args, languages, root markers, optional `install` (the hint a
  server-not-found status names, `launcher.rs` `ServerSpec::install`) and
  `package`. The app installs no server: rust-analyzer, gopls, jdtls,
  kotlin-lsp, csharp-ls and the rest are the user's to install, and README's
  "Language servers" bullet says how. Users override any of them with
  `[lsp.servers.<name>]`.
- "Add-on" in the T1645 design (docs/decisions/q5j03ax2af-lsp-add-on-servers.md)
  means a server that runs beside a language's main server
  (`add_on: true`, as ruff and T1742's css-variables-language-server). XML
  has no main server, so LemMinX is a main server (`add_on: false`), like
  jdtls; nothing of the add-on routing (T1735-T1737) is involved.
- LSP `languageId` comes from `crates/fe-lsp/src/document.rs` `language_id`:
  fe-syntax's name passes through except for a fixed table.

## The server

- LemMinX, https://github.com/eclipse-lemminx/lemminx, EPL-2.0. Red Hat's
  vscode-xml release 0.30.0 (2026-11-30) ships GraalVM native binaries for
  every platform we ship: `lemminx-osx-aarch_64.zip`,
  `lemminx-osx-x86_64.zip`, `lemminx-linux-aarch_64.zip`,
  `lemminx-linux-x86_64.zip` (glibc) and `lemminx-win32.zip` (x64; runs
  under emulation on Windows arm64), each with a `.sha256`
  (https://github.com/redhat-developer/vscode-xml/releases). The binary in
  each zip is named after it (`lemminx-osx-aarch_64`, `lemminx-win32.exe`);
  Mason installs it as `lemminx`. There is no Homebrew formula or npm
  package. The uber jar (`org.eclipse.lemminx-uber.jar`) needs Java 11+.
- So Java is not a hard dependency: the built-in spec runs the native
  `lemminx` command, speaking LSP on stdio with no args. A user who prefers
  the jar sets `[lsp.servers.lemminx] command = "java"`, `args = ["-jar",
  "/path/org.eclipse.lemminx-uber.jar"]`, through the existing override; the
  README says so.
- Licence: we neither ship, vendor nor download LemMinX; the user installs
  it, as jdtls (also EPL-2.0) today, which has no `THIRD_PARTY.md` row and
  isn't in `deny.toml` (cargo-deny checks Cargo dependencies only). So
  EPL-2.0 needs no entry in either. If Tenmoku ever downloads servers for the
  user (T1860's hash-pinned fetch is the model), that card decides the
  notice; record this reasoning in `docs/decisions/<lane>-lemminx-server.md`.
- macOS: the release binaries are not notarized as far as we know; a zip
  downloaded with a browser is quarantined and Gatekeeper may refuse the
  binary. Check on the Mac (manual criterion) and, if so, the README's
  install line includes `xattr -d com.apple.quarantine`.

## The spec row

In `builtin_specs()`, after the CSS server:

- `spec("lemminx", "lemminx", &[], &["xml", "xslt"])`. fe-syntax's `xml`
  covers `.xml`, `.xsd`, `.wsdl`, `.svg`, `.plist`, the MSBuild and .NET
  files and the rest of the `xml` Def. `xslt` is the batch's XSLT language
  (`.xsl`, `.xslt`), a WebAssembly grammar; listing it before it exists is
  fine (the CSS server lists `less` the same way). No DTD language exists
  in fe-syntax, so `.dtd` gets nothing.
- `language_id`: `xslt` opens as `xsl` (vscode-xml's id, which LemMinX
  knows); `xml` passes through. Add the arm to the table and its doc comment.
- Root markers: none of its own (`pom.xml` etc. would root a Maven module,
  but LemMinX needs no root); use what `ServerSpec::new` gives and check a
  loose XML file outside any project still gets the server (as
  `tests/registry/outside_root.rs` checks for others).
- `install`: one line per platform chosen at run time from
  `std::env::consts::{OS, ARCH}` (no `cfg`), naming the release zip for this
  machine, e.g. "Download lemminx-osx-aarch_64.zip from
  https://github.com/redhat-developer/vscode-xml/releases, unzip it and put
  the binary on your PATH as lemminx". Check how `install` is shown
  (`crates/fe-workbench` server status) and keep it one line.
- Settings: LemMinX reads `initializationOptions.settings.xml` and
  `workspace/didChangeConfiguration` `{ "xml": … }` (its
  `docs/Configuration.md`). Send the user's `[lsp.servers.lemminx] settings`
  through the existing settings path and give no defaults beyond what's
  needed to start; LemMinX's own defaults apply (it fetches remote schemas
  named by `xsi:schemaLocation` and caches them under `~/.lemminx`). Servers
  start only in trusted folders already; say in the decision record that
  remote schema fetches happen for trusted folders only, and that
  `xml.downloadExternalResources.enabled = false` turns them off.

## Docs and settings text

The list of built-in servers is repeated in four places; add LemMinX to each:
`README.md` ("Language servers" bullet, plus one install sentence with the
release link and the Java alternative), `crates/fe-config/src/settings.rs`
(the `LspSettings::servers` doc comment), `crates/fe-config/settings.schema.json`
(regenerated or edited to match, as the schema test wants) and
`crates/fe-config/l10n/en-US/settings.ftl`.

## Tests (new files)

- `crates/fe-lsp/src/tests/registry/lemminx.rs`, declared in
  `crates/fe-lsp/src/tests/registry.rs`: `lemminx_serves_xml_and_xslt` (an
  `.xml`, `.xsd`, `.svg` and `.wsdl` document of language `xml` and an
  `.xsl` document of language `xslt` route to `lemminx`, which isn't an
  add-on); `xslt_opens_as_xsl` (`language_id("xslt", …)` is `xsl`,
  `language_id("xml", …)` is `xml`, through the fake server's `didOpen`);
  `settings_reach_lemminx` (`[lsp.servers.lemminx] settings = { xml = {
  validation = { enabled = false } } }` reaches the server in
  `initializationOptions` and `didChangeConfiguration`, by whichever of the
  two the existing path uses); and `install_names_this_machines_zip` (the
  hint names the zip for `OS`/`ARCH`).
- `real_server_lemminx` in `crates/fe-lsp/tests/real_server.rs`, `#[ignore]`d
  and skipping when `lemminx` isn't on the `PATH`, as the others: open a
  small XML file with an inline XSD (`xsi:noNamespaceSchemaLocation` to a
  schema file in `crates/fe-lsp/tests/fixtures/real/lemminx/`), get a
  validation diagnostic for an invalid element, completion offering the
  schema's elements, hover text, and definition from an element to its
  schema declaration.

## Out of scope

Downloading or updating LemMinX for the user; LemMinX extensions (jars on
its classpath); a DTD language; `xml.fileAssociations`/catalog UI;
formatting defaults (format on save follows the existing setting).

## Implementation notes

- Reused: the `spec(...)` row builder and `ServerSpec::new`'s default root
  markers in `builtin_specs`; the registry tests'
  `routed`/`open`/`server`/`strings`/`uri` helpers, `tests::manager` with a
  `ManualClock` for the crash restart, and `initialization_options`;
  `LoginPath::resolve` for the real test's PATH lookup; `real_server.rs`'s `Session`, `retry`,
  `wait_diagnostics`, `targets` and `stop_cleanly`.
- Settings: fe-lsp hands servers their settings at start only by answering
  `workspace/configuration`, which LemMinX never asks. So a new
  `ServerSpec::settings_in_initialization_options` (launcher.rs), set by the
  lemminx row, has each session's `initialize` (server.rs
  `with_settings_in_options`) carry that session's configured settings under
  `initializationOptions.settings`; changes go by `didChangeConfiguration`
  as for every server, without a restart. Review r1 F1: a first version
  copied them in at launch (registry.rs `with_root_defaults`), which a crash
  restart reused stale; `settings_reach_lemminx` now crashes the fake after a
  change and checks the restart's `initialize`.
- Review r1 F3: the `initialization_options` test helper moved from
  `tests/java_debug.rs` to `tests/mod.rs`, used by both.
- Install hint: `lsp-server-not-found-install` renders "{why}; install it
  with {install}", so the hint reads "lemminx-osx-aarch_64.zip from
  https://github.com/redhat-developer/vscode-xml/releases, its binary
  unzipped onto your PATH as lemminx".
- `real_server_lemminx` finds the binary from `FE_LSP_LEMMINX`, then the
  `PATH`, and skips when missing even under `FE_LSP_REQUIRE_SERVERS=1`,
  since `scripts/lsp-real.sh` (out of scope) doesn't install it; installing
  it there (the release zip, checked against its `.sha256`, which hashes the
  unzipped binary, not the zip) is a follow-up.
- Follow-up (out of scope): `crates/fe-workbench/src/plugin_prompt.rs:353`
  `BUILT_IN_SERVERS` is a hand-kept copy of `builtin_specs`' names and now
  lacks `lemminx`, so a plugin asking for `lsp:lemminx` is told it isn't
  built in. It should come from fe-lsp (a public list of built-in names) or
  a test should pin the two together.
- Scope: `docs/user/src/reference/settings.md` is generated from the
  `LspSettings::servers` doc comment (C3), and the gate's
  `user_docs_fresh::reference_pages_are_up_to_date` fails until it's
  regenerated (`cargo run -p fastedit --example gen_user_docs`), so it
  carries the same one-line change.
