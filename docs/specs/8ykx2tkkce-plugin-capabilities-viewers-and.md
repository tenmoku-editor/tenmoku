---
task_uid: "01ma3s8cbzjddhq68ykx2tkkce"
task: "T557"
rev: 1
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "kiln-command tests capability_viewers::viewers_and_clipboard_parse_print_and_serialize and ::neither_is_implied_by_another_grant pass: viewers and clipboard round-trip through parse, Display and serde as strings; viewers:pdf and clipboard:x are refused as taking no argument; grants [net:*, fs.read:workspace, panels] allow neither, and each allows only itself"
    required: true
    manual: false
  - id: "C2"
    text: "kiln-plugin test viewers_capability::viewers_with_net_is_refused_at_manifest_load passes: capabilities [viewers, net:fonts.example.com] and [viewers, net:*] give PluginManifestError::ViewersWithNet whose text (an ftl message) names the plugin id and the net capability; [viewers], [viewers, clipboard] and [net:*] alone load"
    required: true
    manual: false
  - id: "C3"
    text: "kiln-plugin tests viewers_capability::adding_viewers_or_clipboard_is_an_escalation and ::the_prompt_says_what_they_grant pass: a record granting [commands] evaluated against [commands, viewers] (and [commands, clipboard]) is Decision::Escalation adding just that capability; describe gives 'show views of the file types it claims' and 'copy text you select in its views'"
    required: true
    manual: false
---

# Plugin capabilities viewers and clipboard (parse, print, serde, grants, escalation, prompt wording), and a manifest asking for viewers with any net: capability is refused (V1) (Mac T2578)

# V1: `viewers` and `clipboard` capabilities, and a plugin with `viewers` may not have `net`

## Problem

The plugin viewers design (`docs/decisions/kg1gmjce2n-plugin-viewers.md` §9, §10 row 3) needs two new
capabilities before the viewer model (V2) can exist:

- **`viewers`**: the plugin's `[[contributes.plugin.viewers]]` claims, and sessions with a `document`
  handle to the file the user opened, only. No `fs` grant is implied.
- **`clipboard`**: text the plugin returned may go on the clipboard when **the user** copies a
  selection in its view. The plugin itself never writes the clipboard.

The user approved the design on 2026-12-18 and answered **Q2: `net` is refused to any plugin that
claims file types** (T2572 records it). So the design's "read-plus-net" combined warning is **not**
built. Instead, a manifest asking for `viewers` together with any `net:` capability is refused when the
manifest is read.

## Change

Precedents: K1 (0fe2c6514, T328 / Mac T1697) added `jobs`, `language`, `panels`, `tasks` and
`lsp:<server>`; T2005 (4aa953b9c) added `panels.realtime` and a **manifest refusal** tied to a
capability (`PanelError::RealtimeWithoutCapability`, `manifest.rs:755`). Follow both.

1. **`kiln/crates/kiln-command/src/capability.rs`**: `Capability::Viewers` (`viewers`) and
   `Capability::Clipboard` (`clipboard`), no argument (`viewers:x` is refused as "this capability takes
   no argument", in the same arm as the others). Doc comments as above. `Display`, `FromStr` and serde
   (as the string) follow from the existing impls; `Grants::allows` needs no new arm (exact match):
   neither is implied by any other capability, `net:*` included.
2. **Prompt wording** (`kiln/crates/kiln-plugin/src/warnings.rs` `describe`,
   `kiln/crates/kiln-plugin/l10n/en-US/kiln-plugin.ftl`), infinitives because they render under "It
   asks to:" (T2005's lesson):
   - `kiln-plugin-capability-viewers = show views of the file types it claims`
   - `kiln-plugin-capability-clipboard = copy text you select in its views`

   The claimed extensions (§9's "…: .pdf") are appended by V2 once claims are parsed; not here.
   `kiln/crates/kiln-plugin/tests/l10n.rs` matches `Capability` exhaustively (`pinned_english`) and
   lists one of each in `described`: add both there, pinned to the English above.
3. **The refusal** (`kiln/crates/kiln-plugin/src/manifest.rs`, `PluginManifest::from_extension`):
   after the capabilities are parsed, if they hold `Viewers` and any `Net(_)` (named or `*`), return a
   new `PluginManifestError::ViewersWithNet { id, net }` (`net` is the first `net:` capability as
   written). Its `Display` is an ftl message,
   `kiln-plugin-manifest-viewers-with-net = { $id }: a plugin with `viewers` can't also have { $net }:
   a plugin that shows your files can't reach the network`. Refused, not warned: the plugin doesn't load.
4. **Escalation** needs no code (`kiln-plugin/src/grants.rs` `evaluate` is generic); prove it in the
   tests below.

Not in this card: `kiln-plugin/src/grants.rs`, `fe-workbench/src/plugin_prompt.rs`,
`plugin_prompt_tests.rs` and `fe-workbench/l10n/en-US/extensions.ftl` were in §10's row only for the
read-plus-net warning, which Q2 removed. `plugin_prompt.rs` renders every capability through
`describe` (its `prompt_description` falls through for anything but `lsp:`), so the new wording
reaches the grant prompt without touching it.

## Tests (new files)

- `kiln/crates/kiln-command/tests/capability_viewers.rs`:
  - `viewers_and_clipboard_parse_print_and_serialize`: both parse, print back unchanged, serialize as
    the string and back; `viewers:pdf` and `clipboard:x` are refused with "takes no argument".
  - `neither_is_implied_by_another_grant`: Grants `[net:*, fs.read:workspace, panels]` allow neither;
    `[viewers]` allows `viewers` and not `clipboard`, and vice versa.
- `kiln/crates/kiln-plugin/tests/viewers_capability.rs`:
  - `viewers_with_net_is_refused_at_manifest_load`: `["viewers", "net:fonts.example.com"]` and
    `["viewers", "net:*"]` are `Err(PluginManifestError::ViewersWithNet { .. })`, whose text names the
    plugin id and the `net:` capability; `["viewers"]`, `["viewers", "clipboard"]` and `["net:*"]`
    alone load.
  - `adding_viewers_or_clipboard_is_an_escalation`: a record granting `[commands]` evaluated against
    `[commands, viewers]` is `Decision::Escalation` with `added == [viewers]`; likewise `clipboard`.
  - `the_prompt_says_what_they_grant`: `describe` gives the two English strings above.

The manifest helpers (`api()`, `dir_with`, `load`) already exist as private copies in
`kiln/crates/kiln-plugin/tests/manifest.rs`, `manifest_bindings.rs` and `panel_realtime.rs`. Don't make
a fourth: put one shared copy in a new `kiln/crates/kiln-plugin/tests/support/manifest.rs`, included
with `#[path = "support/manifest.rs"] mod manifest_support;` as `support/script.rs` is, and use it from
the new test file. Leave the three old copies alone (out of scope) and list them with file:line in
Implementation notes for a follow-up.

## Implementation notes

Reused: the `Capability` parse/Display arms, `describe`/ftl pattern and `PanelsRealtime`-style manifest refusal. New shared test helper: `kiln/crates/kiln-plugin/tests/support/manifest.rs`.

Private copies of `api()`/`dir_with`/`load` (and a tempdir) left alone for a follow-up to switch to the shared helper:

- kiln/crates/kiln-plugin/tests/manifest.rs:11:fn api() -> ExtensionApi {
- kiln/crates/kiln-plugin/tests/manifest.rs:22:fn dir_with(plugin: &str) -> tempdir::Dir {
- kiln/crates/kiln-plugin/tests/manifest.rs:33:fn load(dir: &Path) -> Manifest {
- kiln/crates/kiln-plugin/tests/manifest.rs:41:mod tempdir {
- kiln/crates/kiln-plugin/tests/manifest_bindings.rs:18:fn api() -> ExtensionApi {
- kiln/crates/kiln-plugin/tests/manifest_bindings.rs:29:fn dir_with(plugin: &str) -> tempdir::Dir {
- kiln/crates/kiln-plugin/tests/manifest_bindings.rs:40:fn load(dir: &Path) -> Manifest {
- kiln/crates/kiln-plugin/tests/manifest_bindings.rs:383:mod tempdir {
- kiln/crates/kiln-plugin/tests/panel_realtime.rs:24:fn api() -> ExtensionApi {
- kiln/crates/kiln-plugin/tests/panel_realtime.rs:35:fn dir_with(name: &str, plugin: &str) -> tempdir::Dir {
- kiln/crates/kiln-plugin/tests/panel_realtime.rs:46:fn load(dir: &Path) -> Manifest {
- kiln/crates/kiln-plugin/tests/panel_realtime.rs:210:mod tempdir {
