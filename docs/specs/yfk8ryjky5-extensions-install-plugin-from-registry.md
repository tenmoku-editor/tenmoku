---
task_uid: "01m7ywdmq7z9ycx7yfk8ryjky5"
task: "T735"
rev: 4
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "A palette command 'Extensions: Install Plugin from Registry…' lists the verified cached index's plugins and runs Workbench::install_from_registry on the chosen id; with no verified index it says so and installs nothing"
    required: true
    manual: false
  - id: "C2"
    text: "The command is in the command catalogue, typed command ids and docs/user/src/reference/commands.md; an fe-workbench test runs the command over the verified index to the install prompt for the chosen id (the_registry_command_lists_the_index_and_asks_to_install, in-process registry hooks), and a fastedit test lists every plugin of the verified index over the loopback fake registry (the_picker_lists_every_plugin_of_the_verified_index). One test joining the two, through fastedit's real hooks to the prompt, is follow-up T792 (needs a fe-workbench test-support export)."
    required: true
    manual: false
---

# Extensions: Install Plugin from Registry… palette command picks from the verified index and runs install_from_registry (T729 follow-up) (Mac T2080)

# Extensions: Install Plugin from Registry… command

Follow-up from T729 (Mac T2076). T729 built the in-app install pipeline. `Workbench::install_from_registry(id)` reads the verified cached index (with its persisted serial floor), prompts with the listed capabilities, does the capped download, and installs through `verified_install` / `Installed::from_registry` / `install_listed`. main.rs sets fe-workbench's registry hooks at launch. Nothing the user can do reaches the pipeline yet: it is reached only from tests, the same gap as T1709 F1. The command files were held by T696 (Mac T1975) while T729 ran.

Change: add a palette command, "Extensions: Install Plugin from Registry…". It opens a picker over the verified cached index's plugins and calls `install_from_registry` with the chosen id. When there's no verified index, it shows a plain message and installs nothing. Add the command id, its catalogue entry and l10n string, and a docs/user reference row.

Tests: the command is in the catalogue and typed command ids. Running it against a loopback fake registry index (T729's test fake) lists the index's plugins, and choosing one reaches the install prompt.

## Implementation notes

- Reused: `Workbench::install_from_registry`, the `Picker`/`PickerDelegate` pattern of `line_ending_picker.rs`, `registry_install_asking`'s prompt; `Registry::checked` and the refresh in `plugin_registry_install.rs` (refresh factored into `refresh_if_due`, shared by `listing` and `listing_all`); `verified_entry`'s checks factored into `verified_index`, shared with the new `verified_plugins`.
- `set_plugin_registry` gained a list-all hook and the install hook now takes the reserved namespaces (T729 F2): `Installed::from_registry` passes them to the manifest check.
- The loopback fake registry lives in fastedit's tests (`the_picker_lists_every_plugin_of_the_verified_index`); the workbench test `the_registry_command_lists_the_index_and_asks_to_install` runs the command against in-process hooks, as fe-workbench cannot depend on fastedit.
