---
task_uid: "01ma8bnxvasbek98jjm61j1h53"
task: "T2623"
rev: 2
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "scripts/check-release-version.sh v0.4.0 exits 0"
    required: true
    manual: false
  - id: "C2"
    text: "git diff of Cargo.lock changes only workspace crates' version lines to 0.4.0"
    required: true
    manual: false
  - id: "C3"
    text: "release-notes/0.4.0.md mentions AI being off by default (experimental.ai), the find bar's Escape/close button and real Bold text, keeps New/Improved/Fixed sections, and has no Internal or Unsorted section"
    required: true
    manual: false
---

# Bump the workspace version to 0.4.0 and finish release-notes/0.4.0.md with what landed since the T2611 draft (0.4.0 cut)

The user (12-19 evening): cut 0.4.0 tonight, then pause development. This card is the 0.4.0 version bump and the final release-notes pass, written while the last must-land card (T2586) lands; the user ships without T2603 (AI off 4), which stays for a later release. It is the last card before the tag.

1. Edit release-notes/0.4.0.md (drafted by T2611 at 36813827a; keep its style and sections). Add only what a Stable user would notice from `git log 36813827a..HEAD`, e.g.:
   - AI features are off by default in release builds, behind the user-only `[experimental] ai` setting (T2600, T2601, T2602, T2604): with it off there are no Chat or Agents panels, rail buttons or palette commands, no AI keys or AI menu items, and no chat preflight, API key read or chat store. Don't claim every AI button or command is hidden: T2603 (inline and other AI commands, buttons and items) is not in 0.4.0.
   - The find bar closes with Escape (vim NORMAL mode too) and has a close button (T2617).
   - Bold text draws at a real Bold weight (T2616).
   - Underlines, highlights, the hover link underline and diagnostic squiggles start at their first character (T2586).
   - The Open Remote sheet no longer stays drawn under the ssh sign-in prompt (T2566).
   - Log rows past 64 KiB and rows after a large fold get styled (T2581).
   Leave out flake fixes, review follow-ups that change nothing visible, test-only and CI commits. If the draft already mentions AI features as available, reword that for AI being off by default.
2. Set `version` under `[workspace.package]` to `0.4.0`; refresh Cargo.lock with `cargo check --workspace`.
3. One commit with Cargo.toml, Cargo.lock and the notes. Don't tag: the user tags after it lands.

## Implementation notes

- Before tagging: at hand-in this lane's base (32314e5) did not hold the AI-off
  commits (T2600, T2601, T2602, T2604), the find bar change (T2617) or T2586.
  The first five were on `argon/main`, and T2586 was still in its own lane. The
  notes describe all of them as the spec asks. If any of them has not landed by
  the tag, remove its line from `release-notes/0.4.0.md`.
