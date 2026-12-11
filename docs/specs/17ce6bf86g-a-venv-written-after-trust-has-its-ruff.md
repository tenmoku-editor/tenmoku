---
task_uid: "01m94jh9wj2htm6617ce6bf86g"
task: "T520"
rev: 2
type: "feature"
complexity: "m"
criteria:
  - id: "C1"
    text: "A Python server that resolves to a file under \u003croot\u003e/.venv or \u003croot\u003e/venv that was not there, or was a different file, when the folder's consent record was made waits for the consent prompt, which names the file"
    required: true
    manual: false
  - id: "C2"
    text: "One that was there at trust and is unchanged starts as before; an environment outside the root is unchanged"
    required: true
    manual: false
---

# A .venv written after trust has its ruff, pyrefly or ty run as the Python language server unasked: record the detected in-root environment's programs at trust and ask when one changes (security review 2 W3, T2250 follow-up) (Mac T2314)

Security review 2 (2026-12-01), finding W3: a sibling of T2250 (finalized). Low-medium.

## The gap

T2250 made a project's `lsp.python_environment` wait for consent when it changes after trust. The environment found with no setting is not covered: `python_env` falls back to `<root>/.venv` or `<root>/venv` (`crates/fe-lsp/src/python_env.rs:132-137`), the launcher puts its `bin` ahead of the login PATH (`crates/fe-lsp/src/launcher.rs:468-474`), and consent only tracks Python servers when `merged.python_environment` is set (`crates/fe-workbench/src/lsp_project_consent.rs:561-568`, :714-717; `runs_consented_files` returns true with no entry, :415-417).

So in a trusted root, whatever writes `.venv/bin/python` and `.venv/bin/ruff` (or `pyrefly`, `ty`) after trust, a plugin with only `fs.write:workspace` or a `git pull`, has its file run as the Python language server, unasked, on the next start.

## The fix

Treat a detected in-root environment as the project's: at trust (first read) record the Python servers' resolved programs when they resolve inside `<root>/.venv` or `<root>/venv` (path and file identity, as T2250 records a relative command's file). A server that later resolves to a file under the root that isn't the recorded one waits for consent through the same prompt, naming the file. An environment outside the root (`VIRTUAL_ENV`, a user setting) is unchanged.

## Tests

New file `crates/fe-workbench/src/tests/lsp_detected_venv_consent.rs`, declared from `src/tests/mod.rs`, in the style of `tests/lsp_project_command_consent.rs`: a `.venv` server written after trust waits for consent; one there at trust starts; one whose file changed after trust asks again.

## Implementation notes

- Reused the `run_files` record, the launch gate (`runs_consented_files`) and
  the Files prompt. A Python server whose program resolves under `.venv` or
  `venv` (`PythonEnv::project_holds`) joins the checked servers; the gate also
  checks it when the environment was written after the settings were read.
- A nested server root's environment (`<root>/pkg/.venv`) isn't scanned at
  trust, so its server asks once on its first launch.
- The files-prompt header now also covers a file that's new.
- Follow-up candidate, outside this card: a server found outside the root
  (a global pyright) still runs `<root>/.venv/bin/python` to find packages, and
  that interpreter isn't checked.
