---
task_uid: "01m9y2apvg7ks98ja08ffpzdqa"
task: "T2518"
rev: 1
type: "chore"
complexity: "xs"
criteria:
  - id: "C1"
    text: "In main's post-merge check for T2506 (run 01m9xwh5587yab6a0zzrxedmw7, 12-15, load ~50) the system spell server timed out ('NSSpellServer findMisspelledWordInString timed out, index is 0') and its check reported 'teh' as correctly spelled. flags_a_misspelling_and_suggests failed at crates/fastedit/tests/mac_speller.rs:74. In distinct_spellers_can_run_concurrently the main thread's first answers() call, which sets expected at :158, timed out the same way and gave (false, false, true), so all 8 threads, which got the right (true, false, true), failed at :165. The tests stop depending on the system spell server answering its first call quickly: warm it up before asserting (retry the native check of 'teh' until it is flagged, with a deadline load can't reach, e.g. 60 s, and a clear message if it never is), and compare the threads against the known (true, false, true) rather than a first run that may have timed out. Keep what each test proves. Test-only: crates/fastedit/src/mac_speller.rs does not change."
    required: true
    manual: false
  - id: "C2"
    text: "Proof: the mac_speller tests pass 20 times under load (cargo nextest run -p fastedit --test mac_speller --stress-count 20 beside a parallel build); the finish note gives the command and counts."
    required: true
    manual: false
---

# Flake: fastedit mac_speller::flags_a_misspelling_and_suggests and distinct_spellers_can_run_concurrently fail after 'NSSpellServer findMisspelledWordInString timed out' under load
