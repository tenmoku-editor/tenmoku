---
task_uid: "01m9xpbwhrsd0tevdhf40vqrt2"
task: "T2516"
rev: 2
type: "chore"
complexity: "s"
criteria:
  - id: "C1"
    text: "F1 fixed: app_icon reads CFBundleIconFile from the Info.plist's root dictionary by parsing the plist structurally (an XML parser already in Cargo.lock, e.g. roxmltree, rather than a new dependency), keeps the decoded string value, and checks that resource. Tests in app_icon_tests.rs: a nested dictionary's CFBundleIconFile before the root key does not suppress the fallback; significant whitespace in the filename is kept; XML entities in the filename are decoded."
    required: true
    manual: false
---

# Follow-ups from review of T2255

Findings of the review of T2255 that don't block the merge (below merge.block_severity):

- F1 medium crates/fastedit/src/app_icon.rs:50: The substring parser still accepts CFBundleIconFile anywhere in the plist rather than reading the root dictionary's configured icon. For example, a nested Metadata dictionary naming Tenmoku before a root CFBundleIconFile naming MissingIcon causes the fallback to be suppressed when only Tenmoku.icns exists. String trimming and missing XML entity decoding also make the extracted filename differ from the actual configured value.
  fix: Parse the plist structurally, read CFBundleIconFile from its root dictionary, and preserve the decoded string value when checking the resource. Add regression tests for a nested key preceding the root key, significant filename whitespace, and XML entities.
  instances: crates/fastedit/src/app_icon.rs:50, crates/fastedit/src/app_icon.rs:52
