# fe-workbench's Settings tab (settings_editor.rs, settings_editor_layout.rs,
# settings_editor_controls.rs, settings_editor_choices.rs). Every key here
# starts `workbench-settings-`. A setting's help line is fe-config's
# `settings-<key>` message, not one of these.

## The page

# The tab's title, and the page title at its top.
workbench-settings-title = Settings
workbench-settings-search = Search settings and keys
# The scope switch: which settings file the page shows and writes.
workbench-settings-scope = Settings scope
workbench-settings-scope-user = You
workbench-settings-scope-project = This project
workbench-settings-open-file = Open settings.toml
# The Open button's tooltip, with no config directory to open.
workbench-settings-no-config-dir = There's no config directory
workbench-settings-nothing-found = No settings found
# The section index: a section with a setting you changed.
workbench-settings-section-changed = { $section }, changed

## The Common section, first

workbench-settings-common = Common
workbench-settings-common-description = The settings most people change first.
# The theme cards: each is theme.mode's value.
workbench-settings-theme-cards = Theme
workbench-settings-theme-yohen = Yohen
workbench-settings-theme-hakuji = Hakuji
workbench-settings-theme-system = Match system

## A setting's row

workbench-settings-reset = Reset
workbench-settings-reset-tooltip = Reset to Default
workbench-settings-restricted = This project's settings can't change this setting
workbench-settings-cant-change = Can't change { $key }

## The controls (settings_editor_controls.rs, settings_editor_choices.rs)

workbench-settings-default-choice = Default (built-in)
workbench-settings-not-installed = not installed
workbench-settings-other-choice = Other…
workbench-settings-not-set = Not set
workbench-settings-add-item = Add Item
workbench-settings-remove-item = Remove item
workbench-settings-edit-in-file = Edit in settings.toml
workbench-settings-cant-open = Can't open settings
workbench-settings-cant-create = Can't create { $path }
# Why a write failed: the file is there but can't be opened for writing.
workbench-settings-cant-write = { $path } can't be written to: { $error }
# Why a typed value wasn't written, under its input.
workbench-settings-not-whole-number = must be a whole number
workbench-settings-not-number = must be a number
# A bundled theme's appearance, beside its title in theme.name's list.
workbench-settings-appearance-dark = dark
workbench-settings-appearance-light = light

## Each setting's label, by its dotted key with dashes for dots: the name
## its key ends in, as a title, but the Common section's, which the design
## names (Colour-blind mode, Rail position, Editor font, Font size, Vim
## mode). Looked up by key (`workbench-settings-label-` is a dynamic
## prefix).

workbench-settings-label-agents-claude_code-adapter = Adapter
workbench-settings-label-agents-claude_code-claude = Claude
workbench-settings-label-agents-claude_code-mcp_servers = Mcp Servers
workbench-settings-label-agents-claude_code-sandbox_allow_write = Sandbox Allow Write
workbench-settings-label-agents-command_timeout_secs = Command Timeout Secs
workbench-settings-label-agents-max_rounds = Max Rounds
workbench-settings-label-agents-permissions-commands_allow = Commands Allow
workbench-settings-label-agents-permissions-commands_ask = Commands Ask
workbench-settings-label-agents-permissions-commands_deny = Commands Deny
workbench-settings-label-agents-permissions-fetch = Fetch
workbench-settings-label-agents-permissions-other = Other
workbench-settings-label-agents-permissions-propose_edit = Propose Edit
workbench-settings-label-agents-permissions-read = Read
workbench-settings-label-agents-permissions-run_command = Run Command
workbench-settings-label-agents-permissions-search = Search
workbench-settings-label-agents-task_budget = Task Budget
workbench-settings-label-agents-tool_loop = Tool Loop
workbench-settings-label-agents-turn_time_limit_secs = Turn Time Limit Secs
workbench-settings-label-chat-context_budget = Context Budget
workbench-settings-label-chat-effort = Effort
workbench-settings-label-chat-fallbacks = Fallbacks
workbench-settings-label-chat-max_tokens = Max Tokens
workbench-settings-label-chat-model = Model
workbench-settings-label-chat-show_thinking = Show Thinking
workbench-settings-label-experimental-ai = AI
workbench-settings-label-clipboard-history = History
workbench-settings-label-clipboard-history_max_entries = History Max Entries
workbench-settings-label-clipboard-history_max_entry_kb = History Max Entry KB
workbench-settings-label-clipboard-history_persist = History Persist
workbench-settings-label-clipboard-history_terminal = History Terminal
workbench-settings-label-debug-adapters = Adapters
workbench-settings-label-debug-log_payloads = Log Payloads
workbench-settings-label-debug-timeouts-connect = Connect
workbench-settings-label-debug-timeouts-launch = Launch
workbench-settings-label-debug-timeouts-request = Request
workbench-settings-label-editor-auto_close_pairs = Auto Close Pairs
workbench-settings-label-editor-auto_save = Auto Save
workbench-settings-label-editor-auto_save_delay = Auto Save Delay
workbench-settings-label-editor-bracket_pair_colors = Bracket Pair Colors
workbench-settings-label-editor-underline_reassigned = Underline Reassigned
workbench-settings-label-editor-shade_embedded = Shade Embedded Languages
workbench-settings-label-editor-rainbow_variables = Rainbow Variables
workbench-settings-label-editor-open_csv_as_table = Open CSV as Table
workbench-settings-label-editor-diff_mode = Diff Mode
workbench-settings-label-editor-closing_brace_hints = Closing Brace Hints
workbench-settings-label-editor-closing_brace_hints_min_rows = Closing Brace Hints Minimum Rows
workbench-settings-label-editor-code_actions_on_save = Code Actions On Save
workbench-settings-label-editor-code_lens = Code Lens
workbench-settings-label-editor-color_decorators = Color Decorators
workbench-settings-label-editor-completion-accept_on_enter = Accept On Enter
workbench-settings-label-editor-completion-auto_trigger = Auto Trigger
workbench-settings-label-editor-completion-delay_ms = Delay
workbench-settings-label-editor-completion-in_comments = In Comments
workbench-settings-label-editor-completion-in_strings = In Strings
workbench-settings-label-editor-completion-min_word_chars = Min Word Chars
workbench-settings-label-editor-completion-words = Words
workbench-settings-label-editor-cursor_line = Cursor Line
workbench-settings-label-editor-cursor_surrounding_lines = Cursor Surrounding Lines
workbench-settings-label-editor-smooth_caret = Smooth Caret
workbench-settings-label-editor-default_color_decorators = Default Color Decorators
workbench-settings-label-editor-cursive_font_family = Cursive Font
workbench-settings-label-editor-cursive_font_features = Cursive Font Features
workbench-settings-label-editor-font_family = Editor font
workbench-settings-label-editor-font_ligatures = Font Ligatures
workbench-settings-label-editor-font_size = Font size
workbench-settings-label-editor-format_on_paste = Format On Paste
workbench-settings-label-editor-format_on_save = Format On Save
workbench-settings-label-editor-format_on_type = Format On Type
workbench-settings-label-editor-indent_guides = Indent Guides
workbench-settings-label-editor-inlay_hints = Inlay Hints
workbench-settings-label-editor-inline_blame = Inline Blame
workbench-settings-label-editor-inline_diagnostics = Inline Diagnostics
workbench-settings-label-editor-lightbulb = Lightbulb
workbench-settings-label-editor-line_height = Line Height
workbench-settings-label-editor-line_numbers = Line Numbers
workbench-settings-label-editor-linked_editing = Linked Editing
workbench-settings-label-editor-links = Links
workbench-settings-label-editor-minimap-enabled = Enabled
workbench-settings-label-editor-minimap-max_column = Max Column
workbench-settings-label-editor-minimap-render_characters = Render Characters
workbench-settings-label-editor-minimap-scale = Scale
workbench-settings-label-editor-minimap-show_slider = Show Slider
workbench-settings-label-editor-minimap-side = Side
workbench-settings-label-editor-minimap-size = Size
workbench-settings-label-editor-notebook_cells = Notebook Cells
workbench-settings-label-editor-persistent_undo = Persistent Undo
workbench-settings-label-editor-render_whitespace = Render Whitespace
workbench-settings-label-editor-rulers = Rulers
workbench-settings-label-editor-semantic_highlighting = Semantic Highlighting
workbench-settings-label-editor-soft_wrap = Soft Wrap
workbench-settings-label-editor-spell_check = Spell Check
workbench-settings-label-editor-spell_check_language = Spell Check Language
workbench-settings-label-editor-spell_check_scopes = Spell Check Scopes
workbench-settings-label-editor-sticky_scroll-default_model = Default Model
workbench-settings-label-editor-sticky_scroll-enabled = Enabled
workbench-settings-label-editor-sticky_scroll-max_line_count = Max Line Count
workbench-settings-label-editor-sticky_scroll-scroll_with_editor = Scroll With Editor
workbench-settings-label-editor-tab_size = Tab Size
workbench-settings-label-editor-todo_comments = Todo Comments
workbench-settings-label-editor-wrap_column = Wrap Column
workbench-settings-label-editor-wrap_mode = Wrap Mode
workbench-settings-label-emmet-completions = Completions
workbench-settings-label-emmet-enabled = Enabled
workbench-settings-label-emmet-languages = Languages
workbench-settings-label-emmet-tab = Tab
workbench-settings-label-extensions-disabled = Disabled
workbench-settings-label-extensions-plugin_limits = Plugin Limits
workbench-settings-label-extensions-plugins_preview = Plugins Preview
workbench-settings-label-files-associations = Associations
workbench-settings-label-files-project_entries = Project Entries
workbench-settings-label-files-user_entries = User Entries
workbench-settings-label-git-auto_fetch = Auto Fetch
workbench-settings-label-git-auto_fetch_minutes = Auto Fetch Minutes
workbench-settings-label-git-pre_commit_checks = Pre-commit Checks
workbench-settings-label-lsp-enabled = Enabled
workbench-settings-label-lsp-max_file_bytes = Max File Bytes
workbench-settings-label-lsp-python_environment = Python Environment
workbench-settings-label-lsp-python_server = Python Server
workbench-settings-label-lsp-servers = Servers
workbench-settings-label-lsp-timeouts-code_action = Code Action
workbench-settings-label-lsp-timeouts-completion = Completion
workbench-settings-label-lsp-timeouts-definition = Definition
workbench-settings-label-lsp-timeouts-hover = Hover
workbench-settings-label-lsp-timeouts-references = References
workbench-settings-label-lsp-timeouts-resolve = Resolve
workbench-settings-label-lsp-timeouts-signature_help = Signature Help
workbench-settings-label-lsp-timeouts-workspace_symbol = Workspace Symbol
workbench-settings-label-lsp-typescript_server = Typescript Server
workbench-settings-label-remote-auto_forward = Auto Forward
workbench-settings-label-remote-dev_server = Dev Server
workbench-settings-label-remote-ports = Ports
workbench-settings-label-remote-reconnect_grace = Reconnect Grace
workbench-settings-label-status_bar-visible = Visible
workbench-settings-label-terminal-clipboard_write = Clipboard Write
workbench-settings-label-terminal-command_blocks = Command Blocks
workbench-settings-label-terminal-default_profile = Default Profile
workbench-settings-label-terminal-font_fallbacks = Font Fallbacks
workbench-settings-label-terminal-font_family = Font Family
workbench-settings-label-terminal-font_size = Font Size
workbench-settings-label-terminal-history_suggestions = History Suggestions
workbench-settings-label-terminal-profiles = Profiles
workbench-settings-label-terminal-scrollback = Scrollback
workbench-settings-label-terminal-shell = Shell
workbench-settings-label-terminal-shell_args = Shell Args
workbench-settings-label-theme-dark = Dark
workbench-settings-label-theme-light = Light
workbench-settings-label-theme-mode = Mode
workbench-settings-label-theme-name = Name
workbench-settings-label-tree-show_ignored = Show Ignored
workbench-settings-label-update-automatic_checks = Automatic Checks
workbench-settings-label-update-channel = Channel
workbench-settings-label-vim-clipboard = Clipboard
workbench-settings-label-vim-enabled = Vim mode
workbench-settings-label-vim-filter_time_limit = Filter Time Limit
workbench-settings-label-vim-highlight_yank = Highlight Yank
workbench-settings-label-vim-highlight_yank_ms = Highlight Yank Ms
workbench-settings-label-vim-ignorecase = Ignorecase
workbench-settings-label-vim-inccommand = Inccommand
workbench-settings-label-vim-incsearch = Incsearch
workbench-settings-label-vim-jump_on_s = Jump On S
workbench-settings-label-vim-jump_style = Jump Style
workbench-settings-label-vim-leader = Leader
workbench-settings-label-vim-preset = Preset
workbench-settings-label-vim-quick_scope = Quick Scope
workbench-settings-label-vim-regex_time_limit = Regex Time Limit
workbench-settings-label-vim-remap = Remap
workbench-settings-label-vim-replace_with_register = Replace With Register
workbench-settings-label-vim-shell = Shell
workbench-settings-label-vim-smartcase = Smartcase
workbench-settings-label-vim-subword_motions = Subword Motions
workbench-settings-label-vim-which_key = Which Key
workbench-settings-label-vim-which_key_delay_ms = Which Key Delay Ms
workbench-settings-label-vim-which_key_group = Which Key Group
workbench-settings-label-workbench-color_blind_mode = Colour-blind mode
workbench-settings-label-workbench-contrast = Contrast
workbench-settings-label-workbench-icon_theme = Icon Theme
workbench-settings-label-workbench-locale = Locale
workbench-settings-label-workbench-notifications = Notifications
workbench-settings-label-workbench-preview_tabs = Preview Tabs
workbench-settings-label-workbench-rail = Rail position
workbench-settings-label-workbench-reduce_motion = Reduce motion
workbench-settings-label-workbench-start_page = Start Page
workbench-settings-label-workbench-zen_mode-center_layout = Center Layout
workbench-settings-label-workbench-zen_mode-hide_status_bar = Hide Status Bar
workbench-settings-label-workbench-zen_mode-hide_tabs = Hide Tabs
