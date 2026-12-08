---
task_uid: "01m8te85gzn2qkts65tgz9h3n8"
task: "T2312"
rev: 1
type: "chore"
complexity: "s"
criteria:
  - id: "C1"
    text: "Every uses: in release.yml and grammars.yml is a 40-hex commit SHA, and scripts/check-workflows.sh fails CI on one that is not"
    required: true
    manual: false
  - id: "C2"
    text: "No job whose output is signed or published restores a build cache"
    required: true
    manual: false
  - id: "C3"
    text: "The signing keys are read only in jobs in the release environment, and only for a tag push or a dispatch on the default branch; other runs build unsigned"
    required: true
    manual: false
---

# Release workflow hardening: pin actions to commit SHAs, build signed releases without a restored cache, and sign only for tags or the default branch behind a release environment (security review 2 U1)

Security review 2 (2026-12-01), finding U1. Hardening; the signing keys are the root of the update chain for every user.

## The gap

`.github/workflows/release.yml` holds `SPARKLE_ED_PRIVATE_KEY`, `TENMOKU_UPDATE_PRIVATE_KEY` and the Apple signing and notarization secrets (:121-126, :141, :281, :417, :549).

1. Every action is pinned by a tag that its owner can move: `actions/checkout@v7`, `Swatinem/rust-cache@v2` (:84, :217, :353, :499), `actions/setup-dotnet@v5`, `actions/upload-artifact@v7`, `actions/download-artifact@v8`. A moved tag runs in the job whose output is then signed.
2. The release build restores a shared `target/` cache (`Swatinem/rust-cache@v2` just before `cargo build --release`, :84-86), so whatever can write that cache scope can put build outputs under a signed release.
3. The secrets have no `environment:` gate, and `workflow_dispatch` (:38) runs on any ref: a branch run by anyone with write access gets validly signed feeds and SHA256SUMS as artifacts (the sums job passes the key whatever the trigger, :546-558). `grammars.yml:96` already uses an environment.

## The fix

- Pin every `uses:` in release.yml (and in grammars.yml's signing job) to a full commit SHA with the tag in a comment.
- Build release binaries without a restored cache: drop `Swatinem/rust-cache` from the jobs whose output is signed or published.
- Put the signing and publish steps' jobs in a `release` environment, and sign only for a tag push or a dispatch on the default branch; any other run builds unsigned.
- `scripts/check-workflows.sh` (new, run by ci.yml's lint job): fails on a `uses:` in release.yml or grammars.yml that isn't a 40-hex SHA.

Human follow-up (not this card's): create the `release` environment in the repository settings with required reviewers and move the secrets into it. The card's notes ask for an action card for that when it finishes.

## Implementation notes

- Scope additions, asked for in the block note before the unblock: `scripts/test-release-workflow.sh`
  (it pinned `@vN` tags and ungated secret lines; it now also checks C2 and C3) and
  `docs/release/macos-signing.md` (the secrets belong to the `release` environment).
- Signing is decided once, in the version job's `sign` output. The build and sums jobs name the
  `release` environment only when it is true (an empty name otherwise), so an unsigned run of a
  branch isn't blocked by the environment's rules. Not tried on GitHub: run the workflow by hand
  from a branch once.
- The grammar registry's build job lost its cache too: the publish job signs what it builds.
- Follow-up for an action card (human): create the `release` environment with required
  reviewers, limit it to the default branch and `v*` tags, and move the eight signing secrets
  into it (docs/release/channels.md, "Signing and the release environment").
