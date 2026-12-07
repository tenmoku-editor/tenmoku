# fe-workbench's Changes panel and its commit box (i18n design, T345):
# `workbench-changes-…`.

## The panel (source_control.rs, git_panel.rs)

# The sidebar's Changes panel, and its view in Source Control.
workbench-changes-title = Changes
workbench-changes-not-a-repository = Not a git repository
# In place of the list while the folder isn't trusted: git reads nothing there.
workbench-changes-untrusted = Git is off until you trust this folder
workbench-changes-none = No changes

## The groups' headers

workbench-changes-group-merge = Merge Changes
workbench-changes-group-staged = Staged Changes
workbench-changes-group-changes = Changes

## A lane's group (docs/designs/agent-lanes.md § Changes): one per lane with
## pending work, under the user's groups, its rows not stageable.

# Its header. $lane is the lane's number, $name its name, such as
# claude-code.
workbench-changes-group-lane = lane { $lane } · { $name }
# The link at the header's right, which reviews the lane's work.
workbench-changes-review = Review
# The link's tooltip and accessible name.
workbench-changes-review-lane = Review the Lane's Changes
# A row's lines its pending hunks add, and remove, as a diff counts them.
workbench-changes-lane-added = +{ $count }
workbench-changes-lane-removed = −{ $count }
# A row's hunks still to decide.
workbench-changes-lane-pending = { $count } pending

## A row's and a header's checkbox and buttons: their tooltips and
## accessible names

workbench-changes-open-file = Open File
workbench-changes-discard = Discard Changes
workbench-changes-discard-all = Discard All Changes
workbench-changes-stage = Stage Changes
workbench-changes-stage-all = Stage All Changes
workbench-changes-stage-all-merge = Stage All Merge Changes
workbench-changes-unstage = Unstage Changes
workbench-changes-unstage-all = Unstage All Changes

## The sync header's buttons (git_panel.rs): their tooltips and accessible
## names. Publish Branch is Push's on a branch with no upstream.

workbench-changes-pull = Pull
workbench-changes-push = Push
workbench-changes-publish = Publish Branch
workbench-changes-fetch = Fetch

## The commit box (git_panel.rs)

# The empty box's placeholder.
workbench-changes-message = Message
# The empty box's placeholder after a commit was refused for an empty
# message, and the warning under a box of only blanks or comments.
workbench-changes-enter-a-message = Enter a commit message
workbench-changes-amend = Amend
# The commit button. $count is how many files are staged; with none, a
# commit asks to stage every change first.
workbench-changes-commit = { $count ->
    [0] Commit
    [one] Commit { $count } file
   *[other] Commit { $count } files
}
# The commit button with the key that commits from the box. $label is the
# button's own text, and $key the key as this platform prints it, such as
# ⌘↩ or Ctrl+Enter.
workbench-changes-commit-with-key = { $label } { $key }
# The commit button while Amend is checked.
workbench-changes-commit-amend = Amend
workbench-changes-committing = Committing…
# The commit button's split part: it commits, then pushes.
workbench-changes-and-push = and push
# The counter in the box's corner. $count is how many characters the caret's
# row has, and $limit how many a row should have at most.
workbench-changes-counter = { $count }/{ $limit }

## Committing (git_commit.rs)

workbench-changes-message-kept = Message kept; :wq commits
workbench-changes-e37 = E37: No write since last change (add ! to override)
workbench-changes-e99 = E99: Current buffer is not in diff mode
workbench-changes-not-in-the-box = Not supported in the commit box
workbench-changes-no-repository = Not in a git repository
workbench-changes-nothing-staged = There are no staged changes to commit.
workbench-changes-stage-all-detail = Would you like to stage all your changes and commit them directly?
workbench-changes-stage-all-and-commit = Stage All and Commit
workbench-changes-cancel = Cancel
workbench-changes-ok = OK
# $hook is the hook's name, such as pre-commit.
workbench-changes-hook-failed = Git: { $hook } hook failed
workbench-changes-commit-failed = Git: commit failed

## Draft from diff, beside Amend (git_commit.rs, git_panel.rs): a commit
## message for the staged changes, asked of the chat's model.

command-git-draft_commit_message = Git: Draft Commit Message from Diff
workbench-changes-draft = Draft from diff
workbench-changes-drafting = Drafting…
# The button's tooltip, and the command's notice, when it can't run.
workbench-changes-draft-nothing-staged = Nothing is staged to draft a message from
workbench-changes-draft-untrusted = Draft from diff runs only in a trusted folder
workbench-changes-draft-no-key = Draft from diff needs the chat's Claude API key
workbench-changes-draft-read-failed = Git: couldn't read the staged changes
# $error is the provider's own message.
workbench-changes-draft-failed = Draft from diff failed: { $error }
workbench-changes-draft-empty = The reply had no commit message
# $count is the drafted subject's length in characters, and $limit the most
# a subject should have.
workbench-changes-draft-long-subject = { $count ->
    [one] The drafted subject has { $count } character, over { $limit }
   *[other] The drafted subject has { $count } characters, over { $limit }
}
# Asked when the box already has a message; the draft shows under it.
workbench-changes-draft-replace = Replace the message in the box with the draft?
workbench-changes-draft-replace-button = Replace

## The commit box's bottom edge, which resizes it (git_panel.rs): its
## accessible name and its value, the box's height.

workbench-changes-resize-box = Resize Commit Message Box
workbench-changes-resize-box-rows = { $rows ->
    [one] { $rows } row
   *[other] { $rows } rows
}

## The pre-commit checks above the message (pre_commit_checks.rs): each
## row is a project task's label, then where its check is.

workbench-changes-check-nothing-staged = No staged changes
workbench-changes-check-untrusted = Not run: this folder isn't trusted
workbench-changes-check-unavailable = No task has this label
workbench-changes-check-pending = Pending
workbench-changes-check-running = Running
workbench-changes-check-passed = Passed
workbench-changes-check-failed = Failed
workbench-changes-check-cancelled = Cancelled
# A check whose task is new or changed since the folder was trusted waits
# until the user allows it, which running the task asks.
workbench-changes-check-needs-consent = Not run: run this task yourself to allow it
workbench-changes-check-refused = Not run: you didn't allow this task
# The link that shows the check's run in the Runs panel.
workbench-changes-check-show-run = Show Run

## The AI Changes panel's Request changes box (ai_changes_panel.rs)

# A hunk's button, which adds its path:rows to the box.
workbench-changes-request-comment = Comment
# The box's button: it sends the text as the chat's next message.
workbench-changes-request-send = Send
# Over the hunks the user rejected, and stale ones, which the message quotes under the request.
workbench-changes-request-rejected = Rejected hunks:
