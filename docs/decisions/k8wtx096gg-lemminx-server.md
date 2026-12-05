# LemMinX, the built-in XML server (T2281)

## Decision

- **LemMinX** (Eclipse, https://github.com/eclipse-lemminx/lemminx) is the
  built-in server for fe-syntax's `xml` (`.xml`, `.xsd`, `.wsdl`, `.svg`,
  `.plist`, the MSBuild and .NET files and the rest of that Def) and `xslt`
  (`.xsl`, `.xslt`, listed before its grammar lands, as the CSS server lists
  `less`). It is a row in `builtin_specs` after the CSS servers:
  `lemminx`, no args, LSP on stdio, a main server (`add_on: false`) since XML
  has no other. `.dtd` gets nothing: fe-syntax has no DTD language.
- **Native binaries, no Java.** Red Hat's vscode-xml releases ship GraalVM
  native builds for every platform Tenmoku ships:
  `lemminx-osx-aarch_64.zip`, `lemminx-osx-x86_64.zip`,
  `lemminx-linux-aarch_64.zip`, `lemminx-linux-x86_64.zip` (glibc) and
  `lemminx-win32.zip` (x64, run under emulation on Windows on Arm), each with
  a `.sha256` (checked against 0.30.0, 2026-11-30). The user puts the binary
  on the `PATH` as `lemminx` (Mason installs it under that name too); there is
  no Homebrew formula or npm package. The not-found status's install hint is
  one line naming this machine's zip, picked at run time from
  `std::env::consts::{OS, ARCH}` (`registry::lemminx_install`); a platform
  with no native build is pointed at the jar.
- **The jar through the override.** `org.eclipse.lemminx-uber.jar` needs
  Java 11+. Whoever prefers it sets `[lsp.servers.lemminx] command = "java"`,
  `args = ["-jar", "/path/org.eclipse.lemminx-uber.jar"]`; nothing else
  changes. README says so.
- **Licence: no entry.** LemMinX is EPL-2.0. Tenmoku neither ships, vendors
  nor downloads it: the user installs it, as jdtls (also EPL-2.0) today, which
  has no `THIRD_PARTY.md` row and isn't in `deny.toml` (cargo-deny checks Cargo
  dependencies only). So EPL-2.0 needs no entry in either. If Tenmoku ever
  downloads servers for the user (T1860's hash-pinned fetch is the model),
  that card decides the notice.
- **Settings in `initializationOptions`.** LemMinX reads its settings from
  `initializationOptions.settings` at `initialize` and from
  `workspace/didChangeConfiguration` `{ "xml": … }` after; it never asks
  `workspace/configuration`, which is how fe-lsp hands most servers their
  settings at start. So the built-in LemMinX's spec sets
  `settings_in_initialization_options`, and each session's `initialize`
  (server.rs) carries its `[lsp.servers.lemminx] settings`, as configured for
  that session, under `initializationOptions.settings`. Taking them per
  session, not once at launch, means a crash restart starts with the
  settings as last changed (a `downloadExternalResources` turned off stays
  off), and the spec a server gives up with compares as before for the crash
  budget. A settings change still goes by didChangeConfiguration without a
  restart. Options the user sets keep their own `settings` key. No defaults
  are added: LemMinX's own apply.
- **Root**: no markers of its own (`pom.xml` would root a Maven module, but
  LemMinX needs no root), so a file under the window root uses that, and a
  loose file its own folder.
- **`languageId`**: `xml` passes through; `xslt` opens as `xsl`,
  vscode-xml's id, which LemMinX knows (document.rs `language_id`).

## Remote schemas: trusted folders only

With its defaults LemMinX downloads the schemas and DTDs an XML file names
(`xsi:schemaLocation`, `xsi:noNamespaceSchemaLocation`, a DOCTYPE's system id)
over http(s) and caches them under `~/.lemminx`. Language servers start only
for trusted folders (the manager's trust check before any launch), so those
fetches happen for trusted folders only; an untrusted folder's XML starts no
server and fetches nothing. A user who wants none at all sets
`[lsp.servers.lemminx.settings.xml.downloadExternalResources] enabled = false`.

## macOS Gatekeeper

The release binaries are ad-hoc signed and not notarized: `codesign -dv` on
0.30.0's `lemminx-osx-aarch_64` says `Signature=adhoc`, and
`spctl -a -t exec` rejects it. A zip fetched with `curl` carries no
quarantine attribute, so its binary runs; one downloaded with a browser is
quarantined, and Gatekeeper refuses the binary until
`xattr -d com.apple.quarantine <binary>` clears it. README's install line
says so.

## Not here

Downloading or updating LemMinX; its extensions (jars on its classpath); a
DTD language; `xml.fileAssociations` or a catalog UI; formatting defaults
(format on save follows the existing setting). `scripts/lsp-real.sh` doesn't
install it, so `real_server_lemminx` skips without it even under
`FE_LSP_REQUIRE_SERVERS=1`.
