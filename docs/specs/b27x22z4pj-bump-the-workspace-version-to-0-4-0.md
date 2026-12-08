---
task_uid: "01m97whrc2m31158b27x22z4pj"
task: "T2384"
rev: 1
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "scripts/check-release-version.sh v0.4.0-preview.4 exits 0"
    required: true
    manual: false
  - id: "C2"
    text: "git diff of Cargo.lock changes only workspace crates' version lines from 0.4.0-preview.3 to 0.4.0-preview.4"
    required: true
    manual: false
  - id: "C3"
    text: "release-notes/0.4.0-preview.4.md has New/Improved/Fixed sections in release-notes/0.4.0-preview.3.md's style, lists only user-visible changes since v0.4.0-preview.3, and passes scripts/check-release-version.sh --notes 0.4.0-preview.4"
    required: true
    manual: false
---

# Bump the workspace version to 0.4.0-preview.4 for the v0.4.0-preview.4 release

The user asked (12-07) to cut the next preview, 0.4.0-preview.4, now (shipping without T2331).

Follow docs/release/channels.md "Cutting a preview", steps 1-4:
1. `scripts/draft-release-notes.sh --version 0.4.0-preview.4` (drafts from v0.4.0-preview.3).
2. Edit release-notes/0.4.0-preview.4.md into what a user would notice, in release-notes/0.4.0-preview.3.md's style: short bullets under `## New`, `## Improved`, `## Fixed` only; delete Internal and Unsorted. Worth naming:
   - New: AI Changes can request changes and comment on a hunk, sent as the chat's next message (T1794); choose the agent in the chat header, with ACP (Claude Agent) chats that persist and resume (T1792, T1793); New agent terminal, Review lane and Update lane (T1813); syntax for Puppet, Pascal/Delphi, OpenSSH client config and Jsonnet; LemMinX as a built-in XML language server (XML, XSD, WSDL, SVG, XSLT); file mappings (.jsonl/.ndjson as JSON, .mm as Objective-C, .mli as OCaml interface, Helm chart templates, ~/.ssh/config); file icons for all supported languages; the Kohiki warm-paper light theme; setting editor.shade_embedded and shading of template islands in Jinja, ERB, EJS, Handlebars, Liquid, Razor, Vue, Svelte and Astro.
   - Improved: remote workspace trust per folder per host, with the prompt naming the host and a remote project's own plugins never loaded; layout is final on the first frame (status-bar items don't shuffle; tree rows reserve the git badge column); restored tabs pick up a grammar that registers after launch.
   - Fixed: OSC 52 terminal clipboard writes only from the focused terminal, capped and shown, with terminal.clipboard_write; LSP messages capped (one header could abort the editor); a language server's pushed edit can't rewrite closed files outside the root; a folder trusted only by an ancestor asks before its LSP servers, tasks and launch entries first run; an untrusted folder can't switch off update checks; the Linux AppImage updater keeps downloads in a per-user 0700 cache, not /var/tmp; replacing a plugin from a file forgets its grants unless the package is identical; a plugin's code-action edit is one undo step; a main-thread stall no longer unloads a waiting plugin; Disconnect and Cancel stop a remote connection; Draft from diff leaves out files that became symlinks.
   Leave out tests, CI, flaky-test fixes, batch seams, dependency bumps, refactors with no behaviour change, and review follow-ups nobody would notice.
3. Set `version` under `[workspace.package]` to `0.4.0-preview.4`; refresh Cargo.lock with `cargo check --workspace`.
4. One version bump commit with Cargo.toml, Cargo.lock and the notes. Don't tag: the lead tags after it lands.
