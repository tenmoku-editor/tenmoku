---
task_uid: "01m8cre9jt44mbdy1kg9dm57ka"
task: "T2148"
rev: 1
type: "chore"
complexity: "m"
criteria: []
---

# Follow-ups from review of T1750

Findings of the review of T1750 that don't block the merge (below merge.block_severity):

- F2 medium crates/fe-workbench/src/project_panel_menu.rs:218: Paste availability is captured only when the menu opens. Copy a file, open another folder's menu, then delete the copied file externally: clipboard reconciliation clears the clipboard and notifies, but the menu retains Paste, which now silently does nothing. This violates the requirement to omit unavailable actions.
  fix: Reconcile menu entries when clipboard availability changes, evaluating against the menu target and maintaining a valid highlight, or dismiss the affected menu. Test clipboard-source deletion while another row's menu remains open.
  instances: crates/fe-workbench/src/project_panel_menu.rs:218

## Implementation notes

- F2: the open tree menu now follows Paste's availability
  (`ProjectPanel::update_menu_paste`) rather than closing. It's called when a
  look at the disk drops an entry to paste, and when a cut's paste or a drop's
  move stops waiting for language servers.
- Availability is judged on the menu's own row: `can_paste` and `paste_folder`
  take the row instead of reading the selection.
- The highlight stays on its item. If Paste was highlighted and goes, nothing
  is highlighted, so Enter can't choose a neighbouring item.
- Tested: the copied file deleted outside while another row's menu is open.
  The return of Paste after a waiting move has no test of its own.
- Reused `PopupMenu::set_entries` and `set_highlighted` (kiln-ui), and the
  menu's `kept` and `menu_entries`.
