---
task_uid: "01m8h3nhfgf50q7gg731y6h6ea"
task: "T2194"
rev: 1
type: "chore"
complexity: "m"
criteria: []
---

# Follow-ups from review of T1583

Findings of the review of T1583 that don't block the merge (below merge.block_severity):

- F3 medium crates/fe-workbench/src/notification_inbox_view.rs:269: Focus preservation remains incomplete when notifications change groups asynchronously. For example, tab to a running Vim filter's Cancel answer, then let the filter finish: its notification moves to Earlier and the focused answer disappears. changed() reconciles notification IDs but not the available buttons, so GPUI emits focus-out and closes the inbox without restoring focus. Notification eviction has the same problem. The mutation test only exercises popup focus and user-driven dismissal.
  fix: Reconcile the focused button against the new button set before rendering removes it. Transfer focus to the same notification's remaining control or the popup, using a fallback when the notification disappears. Add tests for asynchronous resolution and eviction while a child button has focus.
  instances: crates/fe-workbench/src/notification_inbox_view.rs:269, crates/fe-workbench/src/notification_inbox_view.rs:584, crates/fe-workbench/src/notification_inbox_view.rs:603

## Implementation notes

- F3: `NotificationInboxView::changed` now observes the layer with the window
  (`observe_in`) and calls `keep_focus` before the next render. The new button
  set is `tab_order`, so what counts as drawn has one definition. A focused
  button missing from it passes focus to its notification's dismiss (selecting
  and scrolling to the row), or to the popup when the notification is gone or
  the button is Clear earlier.
- Reused `tab_order`, `handle` and `select`, and the tests' `opened`, `press`,
  `layer` and `is_open` helpers. User dismissal still goes through `refocus`.
- Tests cover a question dismissed by its producer, an action resolved
  elsewhere, eviction under a focused action, and eviction of the last Earlier
  row under a focused Clear earlier. All four fail without the fix.
- Not changed (`toast.rs` is out of scope): `ToastLayer::resolve` notifies only
  if the queue still held the toast, so dismissing an action toast that had
  already timed out would change the inbox without telling the bell or popup.
  By reading the callers, none does this today.
