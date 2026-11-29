# native_scanners regressions

A minimized input for each crash or timeout `fuzz_targets/native_scanners.rs`
finds, named `<language>-<hash>`, where the hash is the SHA-1 of the file.
Each was found with `NATIVE_SCANNER=<language>`, so the file holds no
language byte: it is the text, then, after a `0xff` byte, the edit script.
`crates/fe-syntax/tests/native_scanner_inputs.rs` replays every file here in
the gate, as a crash-only check: each parse must end, with a tree or giving
up. See `docs/decisions/khgdxezget-fuzzing.md`, "Native scanners".
