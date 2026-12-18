# GitHub sign-in (`github_auth.rs`): the token the Pull Requests panel uses.

command-github-set_token = GitHub: Set Token…
command-github-clear_token = GitHub: Clear Token

workbench-github-token-title = GitHub Token
workbench-github-token-placeholder = GitHub personal access token
workbench-github-token-note = Kept in the system keychain. GH_TOKEN or GITHUB_TOKEN, if set, is used instead.
workbench-github-token-saved = GitHub token saved in the system keychain.
workbench-github-token-cleared = GitHub token removed from the system keychain.
workbench-github-token-save-failed = Couldn't save the GitHub token: { $error }
workbench-github-token-clear-failed = Couldn't remove the GitHub token: { $error }

# The Pull Requests panel (`pull_requests_panel.rs`): the repository's open
# pull requests.

command-pr-show_panel = Pull Requests: Show
command-pr-refresh = Pull Requests: Refresh

workbench-pr-refresh = Refresh
workbench-pr-filter = Which pull requests
workbench-pr-filter-mine = Mine
workbench-pr-filter-review-requested = Review requested
workbench-pr-filter-all = All
workbench-pr-list = Pull requests
workbench-pr-number = #{ $number }
workbench-pr-draft = Draft
workbench-pr-fork = Fork
workbench-pr-refs = { $head } → { $base }
workbench-pr-row-detail = { $author } · { $refs } · updated { $ago }
workbench-pr-none = No open pull requests
workbench-pr-signed-out = Sign in to GitHub to see pull requests
workbench-pr-refused = GitHub refused the token
workbench-pr-signed-out-hint = Set a token here, or run gh auth login in a terminal.
workbench-pr-set-token = Set GitHub Token…
workbench-pr-rate-limited = GitHub's rate limit was reached
workbench-pr-rate-limited-until =
    { $minutes ->
        [one] It resets in { $minutes } minute.
       *[other] It resets in { $minutes } minutes.
    }
workbench-pr-rate-limited-later = Try again later.
workbench-pr-not-github = This repository's origin isn't on github.com
workbench-pr-no-repository = This folder isn't in a git repository
workbench-pr-no-folder = Open a folder to see its pull requests
workbench-pr-failed = Couldn't read the pull requests
workbench-pr-open = Open on GitHub
workbench-pr-copy-link = Copy Link
# Shown when Pull Requests: Show is run in a remote window, which doesn't offer the panel.
workbench-pr-remote = Pull requests aren't available in remote windows yet

# A pull request's files changed, opened from the panel (`pull_request.rs`):
# its tab.

# The tab's title before its files are counted: the number, then the
# title. Once counted, the count follows it as a commit's does.
workbench-pr-diff-title = #{ $number } { $title }
# Shown in the tab while the pull request is read and its commits fetched.
workbench-pr-fetching = Fetching #{ $number }…
# The line under the tab's toolbar when the pull request's head moved on
# since GitHub was asked, with Refresh (workbench-pr-refresh) after it.
workbench-pr-changed = This pull request changed
# Shown in the tab when the remote the pull request was listed from points
# elsewhere by the time it's fetched.
workbench-pr-remote-changed = The remote { $remote } no longer points where it did when the pull requests were read; refresh them and open it again

# A pull request's review threads, among its diff's rows (`commit_diff.rs`).

# A part of a thread's header after the one before it: `octocat · 2 days ago`.
workbench-pr-thread-joined = { $head } · { $part }
# The badge on a resolved thread's header.
workbench-pr-thread-resolved = Resolved
# A resolved thread, collapsed: its first comment's author and first line.
workbench-pr-thread-resolved-line = Resolved · { $author }: { $text }…
# How many replies a thread has, after its first comment.
workbench-pr-thread-replies =
    { $count ->
        [one] 1 reply
       *[other] { $count } replies
    }
# An outdated thread's line in the diff it was left on.
workbench-pr-thread-was-line = was line { $line }
# The row under a file's header for its threads with no line to sit under:
# their comments, outdated ones and those on the whole file.
workbench-pr-outdated-comments =
    { $count ->
        [one] 1 outdated comment
       *[other] { $count } outdated comments
    }
workbench-pr-file-comments =
    { $count ->
        [one] 1 comment on this file
       *[other] { $count } comments on this file
    }
# The comment count beside a file's header's line counts, as a screen
# reader hears it.
workbench-pr-file-comment-count =
    { $count ->
        [one] 1 comment
       *[other] { $count } comments
    }
