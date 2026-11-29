---
task_uid: "01m8hw05zkzp55n9dk9q5sc9yb"
task: "T772"
rev: 3
type: "bugfix"
complexity: "m"
criteria:
  - id: "C1"
    text: "crates/fe-syntax/tests/m_file_missing_grammar.rs: with only objc registered, fe_syntax::detect_language gives None for a.m with the text of extensions/grammars/matlab/test/sample.m (and for m_file_sniff's MATLAB fixtures); with only matlab registered, None for extensions/grammars/objc/test/sample.m; no later step (shebang, first line, content) gives one either"
    required: true
    manual: false
  - id: "C2"
    text: "Unsure content is unchanged: objc when registered, else the path's language (matlab when only it is), and with both registered each sample gets its own language; a modeline, files.associations, a compound-extension owner (special.m) and a third claimant registered first (mercury) still win as today; an association to another language, loaded or still loading, suppresses every content- and path-based offer (tested with F1's Python-shebang + JSON-association example while JSON loads)"
    required: true
    manual: false
  - id: "C3"
    text: "crates/fe-workbench/src/tests/file_associations_redetect/grammar_prompt_m_file.rs: opening a .m file whose content says MATLAB, with objc registered and installed and matlab released but not installed, shows the Install MATLAB offer (the same toast as any missing grammar); the reverse (objc content, only matlab installed) offers Objective-C; unsure content offers nothing while either is installed, and objc while neither is"
    required: true
    manual: false
  - id: "C4"
    text: "After the offered grammar registers (fixture registered in the test), the open plain .m editor is detected again and shows that language, also when the other .m language is installed; an editor whose language was chosen by hand is left alone"
    required: true
    manual: false
  - id: "C5"
    text: "The regression tests use only base APIs, fail at the base and pass with the fix; m_file_sniff.rs's two fallback tests are updated to the new rule, and nothing else in it changes"
    required: true
    manual: false
  - id: "C6"
    text: "cargo nextest run -p fe-syntax passes (whole crate, incl. m_file_sniff and wasm_parity), and the fe-workbench grammar_prompt tests (src and tests/) pass"
    required: true
    manual: false
---

# A .m file whose content says MATLAB is drawn plain and offered the MATLAB grammar when only Objective-C is installed, and the reverse (Mac T2218)

# A .m file's content decides which grammar to offer, and it's drawn plain until that one is installed

User report 11-28: `extensions/grammars/matlab/test/sample.m` (a `%` comment, then a `%{ %}` block) opened as Objective-C (status bar "objc"). tenmoku.grammar_objc was installed, tenmoku.grammar_matlab was not.

## Today

- `crates/fe-syntax/src/detect.rs` `m_file_language`: the sniff (`language_name_for_m_file`, `src/sniff.rs`) says `matlab` correctly. But only a loaded language (`language_names()`) is taken, so the file falls back to `by_path`, which is `objc`.
- `crates/fe-workbench/src/grammar_prompt.rs` `sweep` → `offer_for(path, first_line, offers)`: the app's `detect` (`Catalog::language_to_offer`, `crates/fastedit/src/grammar_registry.rs`) offers nothing once a registered language claims `.m`. So MATLAB is never offered while objc is installed.
- `rehighlight_editor` (same file) detects again only when the path alone names the new language. With objc installed, a `.m` file's path names objc, so installing MATLAB wouldn't redraw it.

## Do

1. In `detect.rs`, add `pub fn m_file_missing_language(path: &Path, text_start: &str) -> Option<&'static str>` and export it from `src/lib.rs`. It returns the language a bare `.m` file's start surely says (`language_name_for_m_file` is Some) when that language isn't loaded. It returns None for a file that isn't `.m`, a compound-extension owner, a path claimed by a language other than objc or matlab, unsure content, or a language that is loaded.
2. When it's Some, `detect_language` / `detect_language_associated` give the file no language: plain, and the shebang, first-line and content steps don't run either. Otherwise `m_file_language` works as today; unsure content still goes to objc (decision 11-26).
3. In `grammar_prompt.rs`, `sweep` passes the editor's first 512 bytes as well. `offer_for` asks `fe_syntax::m_file_missing_language` first. When it names a released catalog entry that `installed` says isn't installed, that entry is the offer, through the existing `ask` (Install / pack / Not now / Don't ask). Otherwise `detect` / `catalog_claim` run as today.
4. `rehighlight_editor` also detects again an editor whose path is `.m` and whose start that function (or the sniff, once loaded) says is `language`, unless the language was chosen by hand.

## Scope and requirements

- Don't touch `sniff.rs` (T2176 has it), `grammar_registry.rs` / `TIE_WINNERS`, `DetectGrammar` or `crates/fastedit`.
- New tests go in new files only. `crates/fe-syntax/tests/m_file_missing_grammar.rs` is an integration test that registers the JSON fixture the way `m_file_sniff.rs` does and reads both `test/sample.m` files at run time. `crates/fe-workbench/src/tests/file_associations_redetect/grammar_prompt_m_file.rs` is a submodule declared from `src/tests/file_associations_redetect.rs` (`mod grammar_prompt_m_file;`), following that file's pattern (fixture grammar plus `set_grammar_offers`).
- Both regression test files must compile against base APIs: don't call `m_file_missing_language` from them.
- In `m_file_sniff.rs`, update only `the_sniff_keeps_the_paths_language_when_its_pick_isnt_loaded` and the objc + mercury case of `a_third_claimant_of_m_is_left_alone` (MATLAB content with only objc loaded → None).
- No new setting, picker row or remembered choice. Don't ask for MATLAB leaves the file plain; Change Language Mode still works.

## Helium layout note (lead, 11-28)
On helium, rgt finish's regression check finds 0 tests at base for a new `src/tests/<y>.rs` declared from `src/tests/mod.rs`, which fails a bugfix finish as needs_human:infra (T667). So the fe-workbench regression test is a submodule of the existing `src/tests/file_associations_redetect.rs`, at `crates/fe-workbench/src/tests/file_associations_redetect/grammar_prompt_m_file.rs`. That parent file and `crates/fe-workbench/src/tests/file_associations_redetect/**` are test-support paths, and `src/tests/mod.rs` is left alone.

## Respec (helium lead, 11-28, after review round 3, F1 of review zn9yah)
- F1: an association is missed while its language is loading if detection without the association returns any language. Example: neither .m grammar is installed, an unsure a.m starts with a Python shebang and is associated with JSON. JSON is loading, so unassociated detection returns Python, and the path-based Objective-C offer goes ahead. The editor is marked seen first, so the load completing doesn't correct it.
- Fix it at the source. `crates/fe-workbench/src/workbench_root.rs` is now in scope only to add one narrow `pub(crate)` accessor: the language a path's file association names in this window (from `RootAssociations`), and whether that language is still pending (`pending_languages`). Change nothing else in that file. Before making any offer, grammar_prompt.rs asks it: an association to any language, loaded or loading, means no content- or path-based offer.
- Add a workbench test in the same submodule for F1's example (an association to another language while it loads, and unassociated detection returning a language). It must show no offer, and the associated language once it registers. This test is not a regression test.
- Remove the Implementation-notes edge you recorded in round 1 once the accessor covers it.

## Implementation notes

- `fe_syntax::m_file_missing_language` (`crates/fe-syntax/src/detect.rs`) shares its `.m` / compound-owner test with `m_file_language` through a new `is_bare_m_file`; `detect_language_associated` returns `None` right after the modeline and association steps when it's Some.
- `grammar_prompt.rs`: `sweep` passes `text_start(view)` (first 512 bytes, as `fe_gpui`'s `DETECT_BYTES`) to `offer_for`, which asks `m_file_missing_language` before `detect` / `catalog_claim`, and `sweep` offers nothing at all for a file whose language a modeline or `files.associations` decide (`overridden`; review rounds 1-3, F1), so neither the content's offer nor the path's `detect` / `catalog_claim` one applies. The association comes from the new `Workbench::file_association` in `workbench_root.rs` (respec rev 3): the registered language `associated_language` gives, else a language on its way (`pending_languages`) that a matching pattern names. As `FileAssociations::language_for` only names registered languages, a pending language's patterns are matched under a registered stand-in name. `associated_language`'s choice of whose associations apply moved into `associations_for`, which both use, unchanged in behaviour. `text_end` repeats the 1 KiB tail cut of `EditorView::detect_language` (`crates/fe-gpui/src/pane_item.rs:884`), which is inline there; a shared `fe_gpui` helper would be the follow-up. `rehighlight_editor` also detects again a `.m` editor whose start `fe_syntax::detect_language_name` now gives `language` (the sniff, as the language has registered by then); a language chosen by hand is still left alone.
- `m_file_sniff.rs`: only the two tests named in the spec change (review F2 restored the module doc). In both updated tests one OBJC fixture (`int r = a % b; /* ...`) is objc only as unsure content is, so with only matlab loaded it still gets matlab; the matlab + mercury case of `a_third_claimant_of_m_is_left_alone` follows the same rule (objc content → None), as `mercury` there is registered after matlab, so the path is matlab's (Do step 1, C1); review round 2 F3 asked for a follow-up on it.
- Reused: the parent module's `open`, `draw`, `language`, `open_root`; `Workbench::grammar_prompt_toasts` and the `toast-choice-0-0` click from `tests/grammar_prompt.rs`; the JSON fixture registration pattern from `m_file_sniff.rs` and `grammar_prompt_tests.rs`.
