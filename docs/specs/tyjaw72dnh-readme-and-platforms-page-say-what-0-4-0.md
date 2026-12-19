---
task_uid: "01ma5phjr4xbdrsptyjaw72dnh"
task: "T2605"
rev: 1
type: "docs"
complexity: "xs"
criteria:
  - id: "C1"
    text: "README.md no longer says releases are ad-hoc signed; its platform section and docs/release/platforms.md agree with docs/release/macos-signing.md and channels.md"
    required: true
    manual: false
---

# README and platforms page say what 0.4.0 ships: macOS Developer ID signed and notarized; Windows and Linux on Stable, less tested; Windows unsigned (0.4 GA)

## Why
0.4.0 GA plan (USER-approved 12-18). README.md still says a release is "ad-hoc signed and not notarized unless its notes say" (README.md:20) and frames other platforms loosely. The GA decision: macOS (Apple Silicon) is the supported platform, Developer ID signed and notarized, updating through Sparkle. Windows and Linux ship the same build on Stable, labelled less tested; Windows has no publisher certificate, so SmartScreen warns.
## Change
- README.md's install/signing steps (~13-40) and "## Platform support" (~57): say the macOS build is Developer ID signed and notarized; drop the ad-hoc wording; Windows and Linux are on Stable and less tested; Windows keeps the SmartScreen steps; how each updates (Sparkle on macOS, Velopack elsewhere).
- docs/release/platforms.md: the same facts, so the two agree.
- Check every claim against docs/release/macos-signing.md and docs/release/channels.md; don't invent states.
