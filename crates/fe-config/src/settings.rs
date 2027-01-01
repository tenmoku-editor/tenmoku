//! The editor's settings, layered from defaults, the user file and the
//! project file, on kiln-core's typed [`kiln_core::SettingsStore`]: a
//! project file's `lsp` keys are narrowed and its `theme` dropped
//! ([`ProjectFilter`]), and each
//! file is checked against the schema with its servers listed.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, RwLock},
};

use kiln_core::{ProjectFilter, SettingsOptions};
use kiln_l10n::LanguageIdentifier;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use toml::{
    Table,
    de::{DeTable, DeValue},
};

use crate::agent_settings::{
    PROJECT_AGENTS, PROJECT_PERMISSIONS_SET, drop_project_permissions, hide_project_permissions,
    narrow_agents,
};
use crate::debug_settings::{PROJECT_DEBUG, narrow_debug};
use crate::remote_settings::PortForward;
use crate::{
    diagnostic::{Diagnostic, Severity},
    layers::Layer,
};

/// Tenmoku's settings, as written in `settings.toml`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Settings {
    /// The text editor.
    pub editor: EditorSettings,
    /// Vim mode.
    #[serde(default)]
    pub vim: VimSettings,
    /// The status bar.
    #[serde(default)]
    pub status_bar: StatusBarSettings,
    /// The workbench: its panes and tabs.
    #[serde(default)]
    pub workbench: WorkbenchSettings,
    /// Language servers. A project file may only turn them off, but in a
    /// trusted folder its settings for them apply.
    pub lsp: LspSettings,
    /// The colour theme.
    #[serde(default)]
    pub theme: ThemeSettings,
    /// The terminal panel.
    #[serde(default)]
    pub terminal: TerminalSettings,
    /// The project tree.
    #[serde(default)]
    pub tree: TreeSettings,
    /// Files: the languages patterns give them.
    #[serde(default)]
    pub files: FilesSettings,
    /// Git, in the Changes panel.
    #[serde(default)]
    pub git: GitSettings,
    /// The AI chat.
    #[serde(default)]
    pub chat: ChatSettings,
    /// AI agents. A project file can only tighten their permissions.
    #[serde(default)]
    pub agents: crate::agent_settings::AgentSettings,
    /// The debugger. A project file can only set its timeouts.
    #[serde(default)]
    pub debug: crate::debug_settings::DebugSettings,
    /// Installed extensions. A project file can't set them.
    #[serde(default)]
    pub extensions: ExtensionsSettings,
    /// Updates to Tenmoku itself.
    #[serde(default)]
    pub update: UpdateSettings,
    /// The clipboard history: what you copy, cut, yank and delete. A
    /// project file can't set it.
    #[serde(default)]
    pub clipboard: ClipboardSettings,
    /// Features still being proved out. A project file can't set them.
    #[serde(default)]
    pub experimental: ExperimentalSettings,
    /// Emmet: abbreviations such as `ul>li*3` and `m10` expanded to markup
    /// and CSS.
    #[serde(default)]
    pub emmet: EmmetSettings,
    /// Working on a remote host over ssh. All four are the user's own: a
    /// project file can't set them.
    #[serde(default)]
    pub remote: crate::remote_settings::RemoteSettings,
    /// External formatters, by language name (`rust`, `python`,
    /// `typescript`, ...: the names `lsp.servers.<name>.languages` uses). A
    /// project file can't set them: a cloned repo shouldn't choose a program
    /// to run on save.
    #[serde(default)]
    pub formatters: BTreeMap<String, FormatterSettings>,
}

/// `[formatters.<language>]`: an external program that formats a buffer of
/// that language.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FormatterSettings {
    /// The program and its arguments. `{file}` in any of them is replaced
    /// with the buffer's absolute path, so a tool such as prettier finds its
    /// config. Not empty.
    #[schemars(length(min = 1))]
    pub command: Vec<String>,
    /// true: the text goes to the program's stdin and the formatted text is
    /// read from its stdout. false: a temporary copy is passed as `{file}`
    /// and read back, for tools that only format files.
    #[serde(default = "default_formatter_stdin")]
    pub stdin: bool,
    /// Which formatter runs first, this one or the language server's; the
    /// other is the fallback when the first has nothing to do or fails.
    #[serde(default)]
    pub prefer: FormatterPrefer,
    /// How long, in milliseconds, the program may run before it is killed
    /// and nothing changes.
    #[serde(default = "default_formatter_timeout_ms")]
    #[schemars(range(min = 1, max = 60000))]
    pub timeout_ms: u64,
}

fn default_formatter_stdin() -> bool {
    true
}

fn default_formatter_timeout_ms() -> u64 {
    3000
}

/// `formatters.<language>.prefer`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FormatterPrefer {
    /// The external formatter runs first.
    #[default]
    External,
    /// The language server formats first.
    Lsp,
}

/// Settings for the installed extensions (extensions record §10). They're
/// the user's, not a folder's, so a project file may not set them.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ExtensionsSettings {
    /// The IDs of installed extensions that contribute nothing, as in
    /// "acme.solarized": they stay installed and listed. An ID no
    /// extension has is ignored.
    pub disabled: Vec<String>,
    /// Run code plugins (WebAssembly) from installed extensions. A preview:
    /// their API can change in any release. Each plugin still asks for what
    /// it may do before it runs.
    pub plugins_preview: bool,
    /// Limits for one installed plugin, by its ID, over what its manifest
    /// declares: `background_memory`, `background_wall` and `background_data`
    /// for its jobs and its stored data,
    /// `call_deadline_ms` and `memory` for what you wait on. A value past
    /// what this computer allows is lowered to it. A project file can't
    /// set them.
    pub plugin_limits: BTreeMap<String, PluginLimitsSettings>,
}

/// One plugin's limits in `[extensions.plugin_limits."<id>"]`: each unset
/// key leaves the manifest's value, or the default, as it is.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct PluginLimitsSettings {
    /// The memory one background job may hold, as "512MiB" (KiB, MiB or
    /// GiB), from 1MiB up to 2GiB or a quarter of this computer's RAM.
    pub background_memory: Option<String>,
    /// How long one background job runs before it is cancelled, as "30m"
    /// (s or m), from 1s up to 60m.
    pub background_wall: Option<String>,
    /// The most data the plugin may keep for itself on disk, as "256MiB"
    /// (KiB, MiB or GiB), up to 2GiB. Lowered below what it holds, it
    /// can read and delete but not add.
    pub background_data: Option<String>,
    /// How long one call may take of the plugin's own time, in
    /// milliseconds, from 50 to 1000.
    pub call_deadline_ms: Option<u64>,
    /// The memory the plugin holds for what you wait on, as "128MiB", up
    /// to 256MiB.
    pub memory: Option<String>,
}

/// What a plugin's limits may be, whatever this computer's RAM: the most a
/// background job's memory (`JOB_MEMORY_CAP`), its wall time
/// (`BACKGROUND_WALL_CEILING`) and an interactive memory may be, and the
/// call deadline's range. The host lowers the memory further to a quarter
/// of the RAM.
pub const PLUGIN_BACKGROUND_MEMORY_MAX: u64 = 2 << 30;

/// The most memory one background job may have on a computer with
/// `ram_bytes` of RAM: [`PLUGIN_BACKGROUND_MEMORY_MAX`] or a quarter of it.
pub fn background_memory_ceiling(ram_bytes: u64) -> u64 {
    PLUGIN_BACKGROUND_MEMORY_MAX.min(ram_bytes / 4)
}

/// What this computer's ceiling is, 4 GiB of RAM where it won't say.
fn host_background_memory_ceiling() -> u64 {
    background_memory_ceiling(kiln_core::platform::physical_ram_bytes().unwrap_or(4 << 30))
}
pub const PLUGIN_BACKGROUND_WALL_MAX_SECS: u64 = 60 * 60;
/// The most a plugin's data quota may be (`DATA_QUOTA_CEILING`).
pub const PLUGIN_DATA_MAX: u64 = 2 << 30;
pub const PLUGIN_MEMORY_MAX: u64 = 256 << 20;
pub const PLUGIN_CALL_DEADLINE_MS: std::ops::RangeInclusive<u64> = 50..=1000;
const PLUGIN_BACKGROUND_MEMORY_MIN: u64 = 1 << 20;
const PLUGIN_MEMORY_MIN: u64 = 1 << 20;

/// `text` as a whole number of `units`, each a suffix and its size.
fn with_unit(text: &str, units: &[(&str, u64)]) -> Option<u64> {
    let text = text.trim();
    let (suffix, size) = units
        .iter()
        .filter(|(suffix, _)| text.ends_with(suffix))
        .max_by_key(|(suffix, _)| suffix.len())?;
    let digits = text[..text.len() - suffix.len()].trim_end();
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    digits.parse::<u64>().ok()?.checked_mul(*size)
}

/// A size such as "512MiB", in bytes.
pub fn parse_plugin_size(text: &str) -> Option<u64> {
    with_unit(
        text,
        &[
            (kiln_l10n::verbatim!("KiB"), 1 << 10),
            (kiln_l10n::verbatim!("MiB"), 1 << 20),
            (kiln_l10n::verbatim!("GiB"), 1 << 30),
        ],
    )
}

/// A wall time such as "30m", in seconds.
pub fn parse_plugin_wall_secs(text: &str) -> Option<u64> {
    with_unit(text, &[("s", 1), ("m", 60)])
}

impl PluginLimitsSettings {
    /// `background_memory` in bytes, if set (already checked on load).
    pub fn background_memory_bytes(&self) -> Option<u64> {
        self.background_memory
            .as_deref()
            .and_then(parse_plugin_size)
    }

    /// `background_wall` in seconds, if set.
    pub fn background_wall_secs(&self) -> Option<u64> {
        (self.background_wall.as_deref()).and_then(parse_plugin_wall_secs)
    }

    /// `background_data` in bytes, if set.
    pub fn background_data_bytes(&self) -> Option<u64> {
        self.background_data.as_deref().and_then(parse_plugin_size)
    }

    /// `memory` in bytes, if set.
    pub fn memory_bytes(&self) -> Option<u64> {
        self.memory.as_deref().and_then(parse_plugin_size)
    }
}

/// Settings for the project tree.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct TreeSettings {
    /// List entries that `.gitignore` and `.ignore` files match (`target`,
    /// `.idea`), greyed. Off hides them. `.git` is never listed. Applies to
    /// trees opened after it changes.
    pub show_ignored: bool,
}

impl Default for TreeSettings {
    fn default() -> Self {
        Self { show_ignored: true }
    }
}

/// `[files]`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct FilesSettings {
    /// Languages for files by glob pattern, as in `"*.conf" = "ini"` or
    /// `"**/templates/*.html" = "xml"`: each a language's name, as Change
    /// Language Mode lists it. A pattern with no `/` matches a file's name,
    /// one with a `/` its path relative to the project root (`**` crosses
    /// directories), so a file outside the root matches only those with
    /// none. A project file's patterns come before the user's, and replace
    /// the user's that are the same; then the most specific wins: the most
    /// literal (not wildcard) characters, then one with a `/`, then the
    /// pattern written later in its file. They come before the built-in
    /// extensions and file names, a shebang and the content, after a
    /// modeline and a language picked for the file. A pattern that isn't a
    /// glob, or a language that isn't installed, is ignored with a warning.
    pub associations: BTreeMap<String, String>,
    /// The user's file's `associations`, each a pattern then a language,
    /// in the file's order: filled from them, and no file can set it.
    pub user_entries: Vec<[String; 2]>,
    /// A project file's `associations`, as `user_entries` has the user's.
    pub project_entries: Vec<[String; 2]>,
}

impl FilesSettings {
    /// The user's file's associations, in its order, those a project's
    /// file replaces too: each a pattern and a language.
    pub fn user_associations(&self) -> impl Iterator<Item = (&str, &str)> {
        entries(&self.user_entries)
    }

    /// The project's file's associations, in its order.
    pub fn project_associations(&self) -> impl Iterator<Item = (&str, &str)> {
        entries(&self.project_entries)
    }
}

fn entries(entries: &[[String; 2]]) -> impl Iterator<Item = (&str, &str)> {
    (entries.iter()).map(|[pattern, language]| (pattern.as_str(), language.as_str()))
}

/// `[git]`: the Changes panel's git.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct GitSettings {
    /// Fetch from the remote in the background every `auto_fetch_minutes`
    /// while the app is active, so the branch's ahead and behind counts stay
    /// current. It never asks for credentials: a remote that wants them is
    /// left alone until a fetch, pull or push you run succeeds there.
    pub auto_fetch: bool,
    /// How many minutes apart background fetches are. A failed one waits
    /// twice as long each time, up to 30 minutes.
    #[schemars(range(min = 1, max = 60))]
    pub auto_fetch_minutes: u32,
    /// The labels of project tasks to run, one at a time in this order, as
    /// pre-commit checks above the commit message: each time the staged
    /// files change and then stay as they are for 2 seconds, in a trusted
    /// folder. A label no task has shows as unavailable. A failing check
    /// doesn't stop a commit. Empty runs nothing.
    pub pre_commit_checks: Vec<String>,
}

impl Default for GitSettings {
    fn default() -> Self {
        Self {
            auto_fetch: true,
            auto_fetch_minutes: 3,
            pre_commit_checks: Vec::new(),
        }
    }
}

/// Settings for the AI chat (docs/decisions/*-ai-chat.md §12). A project
/// file can't set them: a cloned repo shouldn't pick the model, raise the
/// spend or turn fallbacks off.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ChatSettings {
    /// The Claude model new chats start with.
    #[schemars(length(min = 1))]
    pub model: String,
    /// How much Claude thinks before it answers: lower is faster and
    /// cheaper. Applies to new chats.
    pub effort: ChatEffort,
    /// Show a summary of Claude's reasoning above each reply. Applies to new
    /// chats.
    pub show_thinking: bool,
    /// The most a reply may use, its thinking included.
    #[schemars(range(min = 1024, max = 128000))]
    pub max_tokens: u32,
    /// The most tokens of attached context (files, selection, diagnostics)
    /// one message sends.
    #[schemars(range(min = 0, max = 500000))]
    pub context_budget: u32,
    /// When Claude declines a request, let Anthropic's API answer with its
    /// recommended fallback model.
    pub fallbacks: bool,
}

impl Default for ChatSettings {
    fn default() -> Self {
        Self {
            model: "claude-opus-5-5".into(),
            effort: ChatEffort::default(),
            show_thinking: false,
            max_tokens: 64_000,
            context_budget: 32_000,
            fallbacks: true,
        }
    }
}

/// `chat.effort`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ChatEffort {
    /// The least thinking.
    Low,
    /// A balance of speed and depth.
    #[default]
    Medium,
    /// More thinking.
    High,
    /// Even more thinking.
    Xhigh,
    /// The most thinking.
    Max,
}

/// `terminal.clipboard_write`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum TerminalClipboardWrite {
    /// Only the terminal that has keyboard focus.
    #[default]
    Focused,
    /// Any terminal, focused or not.
    Always,
    /// No terminal.
    Never,
}

/// Settings for the terminal panel. A project file may set all but the
/// program it runs and whether its output writes the clipboard.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct TerminalSettings {
    /// The program the terminal runs. Empty runs your login shell. A running
    /// terminal keeps its shell; the next one started uses the new one.
    pub shell: String,
    /// The shell's arguments. Ignored when `shell` is empty.
    pub shell_args: Vec<String>,
    /// How many lines the terminal keeps above the screen. Applies to
    /// terminals started after it changes.
    #[schemars(range(min = 0, max = 100000))]
    pub scrollback: usize,
    /// The terminal's font family. Unset uses the editor's.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(length(min = 1))]
    pub font_family: Option<String>,
    /// The terminal's font size, in points. Unset, 12, the design's small
    /// code size.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 6.0, max = 72.0))]
    pub font_size: Option<f64>,
    /// Fonts to take a character from when the terminal's font lacks it, in
    /// order: "Symbols Nerd Font Mono" gives Nerd Font icons with any font.
    pub font_fallbacks: Vec<String>,
    /// Mark each command the shell marks (OSC 133) with an edge at its left,
    /// green if it exited 0 and red if not, and its exit code and how long
    /// it ran at the right of its prompt row.
    pub command_blocks: bool,
    /// Show a faint suggestion after what you type at the prompt: the rest of
    /// the newest command you ran in any terminal that starts with it. Right
    /// or End at the end of the line accepts it. Kept in memory only, never
    /// written to disk.
    pub history_suggestions: bool,
    /// The profile a new terminal starts, by name: one found on this
    /// machine ("PowerShell 7", "Command Prompt", "Git Bash", a WSL distro's
    /// name, "zsh") or one of `profiles`. Empty runs `shell`, else your login
    /// shell.
    pub default_profile: String,
    /// Your own terminal profiles, which the `+` button's menu lists with
    /// the ones found on this machine. One named as a found one replaces it.
    pub profiles: Vec<TerminalProfileSettings>,
    /// Which terminals' output (OSC 52) may replace the clipboard, as tmux and
    /// vim over ssh do to copy: focused, always or never. At most 100 KiB, and
    /// the status line says when it did. An agent's terminal never does. A
    /// project file can't set it.
    pub clipboard_write: TerminalClipboardWrite,
}

impl Default for TerminalSettings {
    fn default() -> Self {
        Self {
            shell: String::new(),
            shell_args: Vec::new(),
            scrollback: 10_000,
            font_family: None,
            font_size: None,
            font_fallbacks: Vec::new(),
            command_blocks: true,
            history_suggestions: true,
            default_profile: String::new(),
            profiles: Vec::new(),
            clipboard_write: TerminalClipboardWrite::default(),
        }
    }
}

impl TerminalSettings {
    /// The profiles a terminal can start: `detected`, the ones found on this
    /// machine, each replaced in place by the user's profile of its name
    /// (`name_of`, ignoring ASCII case), then the user's others in order,
    /// each made by `from_user`. A user profile without a name or a command
    /// is left out; of two with one name, the later wins.
    pub fn profiles_over<T>(
        &self,
        detected: Vec<T>,
        name_of: impl Fn(&T) -> &str,
        from_user: impl Fn(&TerminalProfileSettings) -> T,
    ) -> Vec<T> {
        let mut profiles = detected;
        let usable = (self.profiles.iter()).filter(|profile| {
            !profile.name.trim().is_empty() && !profile.command.trim().is_empty()
        });
        for user in usable {
            let name = user.name.trim();
            match (profiles.iter()).position(|profile| name_of(profile).eq_ignore_ascii_case(name))
            {
                Some(ix) => profiles[ix] = from_user(user),
                None => profiles.push(from_user(user)),
            }
        }
        profiles
    }
}

/// A terminal profile of your own, as `[[terminal.profiles]]`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct TerminalProfileSettings {
    /// What the profile menu calls it, and `default_profile` names it by.
    pub name: String,
    /// The program it runs.
    pub command: String,
    /// The program's arguments.
    pub args: Vec<String>,
    /// The folder it starts in. Unset starts where a new terminal would.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// What it adds to the program's environment.
    pub env: BTreeMap<String, String>,
    /// An icon's name from the app's icon set, such as "terminal" or
    /// "square-terminal". Unset uses the terminal's own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}

/// Settings for the colour theme. The theme is the app's, not a window's,
/// so a project file may not set them.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ThemeSettings {
    /// dark, light, or system to follow the system's appearance. Your own
    /// colours go in theme.toml beside this file; its appearance says whether
    /// it replaces the dark or the light theme.
    pub mode: ThemeModeSetting,
    /// The installed theme the dark theme is, by ID: an extension's
    /// theme file, as in "acme.solarized/solarized-dark". Unset is Yohen,
    /// Tenmoku's own dark theme.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(length(min = 1))]
    pub dark: Option<String>,
    /// The installed theme the light theme is, by ID. Unset is Hakuji,
    /// Tenmoku's own light theme.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(length(min = 1))]
    pub light: Option<String>,
    /// A bundled theme by its title or ID, as in "Dark Modern" or "Tenmoku
    /// Ember": the dark or the light theme, as its appearance is. "dark" and
    /// "light" are Yohen and Hakuji. theme.dark or theme.light, if set, wins
    /// for that one.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(length(min = 1))]
    pub name: Option<String>,
}

/// `theme.mode`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ThemeModeSetting {
    /// The dark theme.
    #[default]
    Dark,
    /// The light theme.
    Light,
    /// The dark or light theme as the system's appearance is.
    System,
}

/// Settings for vim mode.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct VimSettings {
    /// Whether the editor starts in vim's normal mode, where keys run vim
    /// commands rather than type. View > Toggle Vim Mode flips it and saves
    /// it here.
    pub enabled: bool,
    /// Which register vim's unnamed register shares with the system
    /// clipboard: `"unnamedplus"` makes `yy` copy to it and `p` paste from
    /// it, as nvim's `clipboard=unnamedplus` does. Empty, only `"+` and `"*`
    /// reach it.
    pub clipboard: VimClipboard,
    /// true: `s` and `S` start the forward and backward jump, as leap and
    /// flash map them, instead of changing a char or a line (`cl` and `cc`
    /// still do). `gs` and `gS` start it either way.
    pub jump_on_s: bool,
    /// How the jump (`gs`, `gS`, and `s` and `S` with `jump_on_s`) reads
    /// its target: `"leap"` takes two chars, then labels the matches in the
    /// view; `"flash"` takes one char, then labels every match of it in the
    /// view at once, before and after the caret (`gS` before only), as
    /// flash.nvim does.
    pub jump_style: VimJumpStyle,
    /// true: a search with `/`, `?`, `n` or `N` ignores case, as nvim's
    /// 'ignorecase' does. `\c` and `\C` in a pattern override it.
    pub ignorecase: bool,
    /// true: with `ignorecase` on, a typed search pattern with an uppercase
    /// letter matches case (`*` and `#` still ignore it), as nvim's
    /// 'smartcase' does.
    pub smartcase: bool,
    /// true: a search shows its first match as the pattern is typed, as
    /// nvim's 'incsearch' does.
    pub incsearch: bool,
    /// true: a `:s` shows what it would replace as it is typed, its matches
    /// highlighted and each row it changes as it would read after the row,
    /// as nvim's 'inccommand' (`nosplit`) does; Esc puts everything back.
    pub inccommand: bool,
    /// true: `gr{motion}`, `grr` and visual `gr` replace text with a
    /// register's contents, as the ReplaceWithRegister plugin does, instead
    /// of running nvim 0.12's language-server `gr` keys (`grr` references,
    /// `grn` rename, `gra` code action, `gri`, `grt`).
    pub replace_with_register: bool,
    /// true: `w`, `b`, `e` and `ge` stop at each part of a camelCase,
    /// PascalCase, snake_case or digit-joined name, as vim-wordmotion does;
    /// `W B E gE` still move by WORDs. `iS` and `aS` select a subword either
    /// way.
    pub subword_motions: bool,
    /// How long, in milliseconds, a vim search or :s may run on one command
    /// before it stops with Interrupted and changes nothing (nvim's
    /// 'redrawtime' is the same default).
    #[schemars(range(min = 1))]
    pub regex_time_limit: u64,
    /// The program vim's `!` filter and `:r !` run commands with, as
    /// `shell -c command`. Empty: your shell (`$SHELL`, else `/bin/sh`; on
    /// Windows `%COMSPEC%`). A project file can't set it.
    pub shell: String,
    /// How long, in milliseconds, a `!` filter or `:r !` may run before it is
    /// killed and nothing changes.
    #[schemars(range(min = 100))]
    pub filter_time_limit: u64,
    /// true: a popup lists the keys that go on from a pending prefix (`g`,
    /// `z`, `<leader>`, a remap's first keys) with what each does, as
    /// which-key.nvim's does, once `which_key_delay_ms` passes with no key.
    pub which_key: bool,
    /// How long, in milliseconds, a prefix waits for its next key before the
    /// which-key popup shows (which-key.nvim's default). 0 shows it at once.
    #[schemars(range(min = 0, max = 5000))]
    pub which_key_delay_ms: u64,
    /// true: a yank briefly highlights the text it took, as nvim's
    /// vim.hl.on_yank does.
    pub highlight_yank: bool,
    /// How long, in milliseconds, the yank highlight stays.
    #[schemars(range(min = 1, max = 5000))]
    pub highlight_yank_ms: u64,
    /// Underlines the first char of each word on the caret's row that `f` or
    /// `F` reaches in one or two presses, as quick-scope does: `always` in
    /// normal and visual mode; `on_keys` only while `f`, `F`, `t` or `T`
    /// waits for its char, in that direction.
    pub quick_scope: VimQuickScope,
    /// The leader key `<leader>` stands for in a remap, in vim notation
    /// (`"<Space>"` works). Left at `"\\"`, a preset's leader applies.
    pub leader: String,
    /// A bundled set of remaps loaded beneath the vimrc and `[[vim.remap]]`,
    /// which replace any of its maps for the same keys: `"none"`, plain vim,
    /// or `"lazyvim"`, LazyVim's, with `<Space>` as the leader unless
    /// `leader` is set.
    pub preset: VimPreset,
    /// Key remaps, as vim's `:map` makes them. Each is a `[[vim.remap]]`
    /// table; a later one for the same keys in the same mode replaces an
    /// earlier one.
    pub remap: Vec<VimRemap>,
    /// Names for groups of remaps, which the which-key popup shows as
    /// `+{name}` in place of `+{count}`. Each is a `[[vim.which_key_group]]`
    /// table; it loads after the vimrc's `:fegroup`s and the preset's, and
    /// a later name for the same keys in the same mode wins, as does a
    /// later icon.
    pub which_key_group: Vec<VimWhichKeyGroup>,
}

impl Default for VimSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            clipboard: VimClipboard::default(),
            jump_on_s: false,
            jump_style: VimJumpStyle::default(),
            ignorecase: false,
            smartcase: false,
            incsearch: true,
            inccommand: true,
            replace_with_register: false,
            subword_motions: false,
            // `fe_vim::search::DEFAULT_TIME_LIMIT`; fe-config doesn't depend on fe-vim.
            regex_time_limit: 2000,
            shell: String::new(),
            filter_time_limit: 10_000,
            which_key: true,
            which_key_delay_ms: 200,
            highlight_yank: true,
            highlight_yank_ms: 150,
            quick_scope: VimQuickScope::default(),
            leader: "\\".to_string(),
            preset: VimPreset::default(),
            remap: Vec::new(),
            which_key_group: Vec::new(),
        }
    }
}

/// One `[[vim.which_key_group]]` entry.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VimWhichKeyGroup {
    /// The modes the name applies in, as `vim.remap`'s `mode`: `"n"`
    /// (normal) unless set.
    #[serde(default = "normal_mode")]
    pub mode: VimRemapModes,
    /// The prefix the group's remaps start with, in vim notation
    /// (`"<leader>f"`).
    #[serde(deserialize_with = "not_blank")]
    #[schemars(length(min = 1))]
    pub keys: String,
    /// What the popup calls the group (`"file/find"`), after a `+`.
    #[serde(deserialize_with = "not_blank")]
    #[schemars(length(min = 1))]
    pub name: String,
    /// An icon the popup draws beside the group, by its name in the bundled
    /// Lucide set (`"search"`, `"git-branch"`, `"bug"`). Unset keeps an
    /// icon an earlier name for the same keys gives, as the preset's; a
    /// name not in the set draws none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = r"^[a-z0-9]+(-[a-z0-9]+)*$"))]
    pub icon: Option<String>,
}

fn normal_mode() -> VimRemapModes {
    VimRemapModes::One(VimRemapMode::Normal)
}

/// A string with something besides blanks in it.
fn not_blank<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    let text = String::deserialize(deserializer)?;
    if text.trim().is_empty() {
        return Err(serde::de::Error::custom(kiln_l10n::tr!(
            "config-value-empty"
        )));
    }
    Ok(text)
}

/// One `[[vim.remap]]` entry.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VimRemap {
    /// The modes the remap applies in: one of `"n"` (normal), `"x"` or `"v"`
    /// (visual), `"o"` (operator-pending), `"i"` (insert and replace), `"c"`
    /// (command line), or a list of them.
    pub mode: VimRemapModes,
    /// The keys to map, in vim notation (`"<leader>w"`, `"H"`).
    pub from: String,
    /// The keys they stand for, in vim notation (`":w<CR>"`).
    pub to: String,
    /// true: the keys `to` produces are themselves remapped, as `:map` does
    /// rather than `:noremap`.
    #[serde(default)]
    pub recursive: bool,
}

/// `vim.remap.mode`: one mode or a list.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum VimRemapModes {
    One(VimRemapMode),
    Many(Vec<VimRemapMode>),
}

impl VimRemapModes {
    pub fn modes(&self) -> &[VimRemapMode] {
        match self {
            Self::One(mode) => std::slice::from_ref(mode),
            Self::Many(modes) => modes,
        }
    }
}

/// A map mode of `vim.remap`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum VimRemapMode {
    /// Normal mode.
    #[serde(rename = "n")]
    Normal,
    /// Visual mode.
    #[serde(rename = "x")]
    Visual,
    /// Visual mode, as `x` (vim's `v` also maps select mode).
    #[serde(rename = "v")]
    VisualSelect,
    /// Operator-pending mode.
    #[serde(rename = "o")]
    OperatorPending,
    /// Insert and replace mode.
    #[serde(rename = "i")]
    Insert,
    /// Command-line mode.
    #[serde(rename = "c")]
    CmdLine,
}

/// `vim.clipboard`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum VimClipboard {
    /// Only the `+` and `*` registers reach the system clipboard.
    #[default]
    #[serde(rename = "")]
    Off,
    /// Yanks, deletes and puts that name no register use the system clipboard.
    #[serde(rename = "unnamedplus")]
    Unnamedplus,
}

/// `vim.jump_style`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum VimJumpStyle {
    /// Two chars, then a label, as leap.nvim does.
    #[default]
    Leap,
    /// One char, then a label on every match in the view, both ways, as
    /// flash.nvim does.
    Flash,
}

/// `vim.quick_scope`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VimQuickScope {
    /// No underlines.
    Off,
    /// While `f`, `F`, `t` or `T` waits for its char, that direction's.
    #[default]
    OnKeys,
    /// In normal and visual mode both directions', or the waiting one's.
    Always,
}

/// `vim.preset`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum VimPreset {
    /// Plain vim: no maps but the user's, and `\` as the leader.
    #[default]
    #[serde(rename = "none")]
    None,
    /// LazyVim's maps, with `<Space>` as the leader.
    #[serde(rename = "lazyvim")]
    Lazyvim,
}

/// Settings for the status bar.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct StatusBarSettings {
    /// Whether the status bar shows at the bottom of the window. View >
    /// Toggle Status Bar flips it and saves it here.
    pub visible: bool,
}

impl Default for StatusBarSettings {
    fn default() -> Self {
        Self { visible: true }
    }
}

/// `[update]`: how Tenmoku looks for a newer version of itself.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct UpdateSettings {
    /// Check for a newer Tenmoku in the background once a day and offer to
    /// install it. Check for Updates… always works. A project file can't set
    /// it.
    pub automatic_checks: bool,
    /// Which releases to update to: `stable`, or `preview`, whose builds
    /// arrive more often and may be less polished. Switching back to stable
    /// waits for the next stable release that is newer than what is
    /// installed, never downgrading. A project file can't set it.
    pub channel: ReleaseChannel,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self {
            automatic_checks: true,
            channel: ReleaseChannel::default(),
        }
    }
}

/// `[clipboard]`: the history of what you copy, cut, yank and delete. A
/// project file can't set any of it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ClipboardSettings {
    /// Keep a history of the text you copy, cut, yank and delete, in memory
    /// only: it's gone when Tenmoku quits. Off clears it and records nothing.
    /// A project file can't set it.
    pub history: bool,
    /// How many entries the history keeps, pins aside: past it the oldest
    /// goes. A project file can't set it.
    #[schemars(range(min = 1, max = 1000))]
    pub history_max_entries: u32,
    /// The longest text, in KiB, the history records: a longer one is still
    /// copied, but not kept. A project file can't set it.
    #[schemars(range(min = 1, max = 8192))]
    pub history_max_entry_kb: u32,
    /// Record what terminals copy too. Not in effect yet: a coming release
    /// reads it. A project file can't set it.
    pub history_terminal: bool,
    /// Keep the history between launches, on disk. Not in effect yet: a
    /// coming release reads it. A project file can't set it.
    pub history_persist: bool,
}

impl Default for ClipboardSettings {
    fn default() -> Self {
        Self {
            history: true,
            history_max_entries: 100,
            history_max_entry_kb: 512,
            history_terminal: false,
            history_persist: false,
        }
    }
}

/// `[experimental]`: features still being proved out. A project file can't
/// set any of it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ExperimentalSettings {
    /// Offer the AI features. Unset, they're on in development builds and
    /// off in releases. Applies at the next launch. A project file can't set
    /// it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ai: Option<bool>,
}

impl ExperimentalSettings {
    /// Whether the AI features are offered, for a debug build or a release
    /// one: `ai` if set, else `debug_build`.
    pub fn ai_enabled_in(&self, debug_build: bool) -> bool {
        self.ai.unwrap_or(debug_build)
    }

    /// Whether the AI features are offered in this build.
    pub fn ai_enabled(&self) -> bool {
        self.ai_enabled_in(cfg!(debug_assertions))
    }
}

/// `[emmet]`: abbreviations such as `ul>li*3` and `m10` expanded to markup
/// and CSS.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct EmmetSettings {
    /// Expand Emmet abbreviations. Off turns off Emmet everywhere.
    pub enabled: bool,
    /// Tab after an abbreviation expands it; where there's nothing to
    /// expand, Tab does what it otherwise does. Not in effect yet: a coming
    /// release reads it.
    pub tab: bool,
    /// Offer the abbreviation before the caret's expansion in the completion
    /// menu. Not in effect yet: a coming release reads it.
    pub completions: bool,
    /// The languages Emmet works in, by name (`html`, `tsx`, `css`, ...).
    /// One outside the default list is treated as HTML.
    pub languages: Vec<String>,
}

/// `emmet.languages` by default.
pub const EMMET_DEFAULT_LANGUAGES: &[&str] = &[
    "html",
    "javascript",
    "tsx",
    "vue",
    "svelte",
    "astro",
    "erb",
    "ejs",
    "blade",
    "php",
    "twig",
    "handlebars",
    "css",
    "scss",
    "less",
];

impl Default for EmmetSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            tab: true,
            completions: true,
            languages: EMMET_DEFAULT_LANGUAGES
                .iter()
                .map(|name| (*name).to_owned())
                .collect(),
        }
    }
}

/// `update.channel`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ReleaseChannel {
    /// Stable releases only.
    #[default]
    Stable,
    /// The newest build, preview or stable.
    Preview,
}

/// Settings for the workbench.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct WorkbenchSettings {
    /// Whether a file single-clicked in the project tree opens in a preview
    /// tab, in italics, that the next one replaces. Editing it,
    /// double-clicking it or its tab, or pinning it keeps it open.
    pub preview_tabs: bool,
    /// Zen Mode: the editor alone, VS Code's `zenMode.*`.
    pub zen_mode: ZenModeSettings,
    /// The file and folder icons: `tenmoku` draws line icons tinted from the
    /// theme, by file type and folder role; `material` draws Material Icon
    /// Theme's, in colour, by language, file name and folder name; `minimal`
    /// draws plain line icons in the theme's colours. A project file can't
    /// set it.
    pub icon_theme: IconTheme,
    /// Whether a window with no tabs open shows the Start page in its empty
    /// pane: New File, Open File, Open Folder, the recent folders and files,
    /// and the settings, with LazyVim's dashboard keys while vim is on.
    /// Off, the pane says "No open files".
    pub start_page: bool,
    /// Which edge of the window the activity rail is on, `left` or
    /// `right`. The sidebar opens beside it, so they move together, at
    /// once.
    pub rail: RailSide,
    /// The language of Tenmoku's own text: `auto` follows the system's
    /// preferred languages; a tag such as `de` or `pt-BR` picks a shipped
    /// one. Menus and panels change at once; macOS's own panels and the
    /// updater follow the system (System Settings › Language & Region ›
    /// Applications). A language Tenmoku doesn't ship is skipped, with a
    /// warning naming the one used. A project file can't set it.
    pub locale: LocaleSetting,
    /// Whether animation is reduced: `system` follows the system's Reduce
    /// Motion option (System Settings › Accessibility › Display), `on` and
    /// `off` decide it here, whatever the system says.
    pub reduce_motion: ReduceMotion,
    /// Whether colours are drawn at high contrast: `system` follows the
    /// system's Increase Contrast option (System Settings › Accessibility ›
    /// Display), `high` and `normal` decide it here, whatever the system
    /// says. High contrast strengthens every theme's borders, focus ring,
    /// selections, muted text and the editor's line numbers.
    pub contrast: ContrastSetting,
    /// Colour-blind mode: the signals that tell green from red (added,
    /// passed and INSERT; removed, failed and errors) are drawn in blue and
    /// orange instead, with their soft grounds, in a theme that has
    /// colour-blind colours, as Yohen and Hakuji do. Warnings, modified
    /// and every glyph stay as they are. It applies at once.
    pub color_blind_mode: bool,
    /// Which notifications show as toasts: `all` shows every one; `needs_you`
    /// only those that need you (they have an action or a question), the
    /// rest going straight to the notifications inbox; `off` sends every
    /// one to the inbox, though an error still shows once. A project file
    /// can't set it.
    pub notifications: NotificationLevel,
}

/// `workbench.notifications`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NotificationLevel {
    /// Every notification shows as a toast.
    #[default]
    All,
    /// Only a notification that needs you shows as a toast.
    NeedsYou,
    /// None shows as a toast but an error, once.
    Off,
}

/// `workbench.contrast`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ContrastSetting {
    /// As the system's Increase Contrast option is.
    #[default]
    System,
    /// High contrast, whatever the system says.
    High,
    /// The theme's own contrast, whatever the system says.
    Normal,
}

impl ContrastSetting {
    /// Whether colours are drawn at high contrast, given the system's
    /// Increase Contrast option.
    pub fn resolve(self, system: bool) -> bool {
        match self {
            Self::System => system,
            Self::High => true,
            Self::Normal => false,
        }
    }
}

/// `workbench.reduce_motion`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ReduceMotion {
    /// As the system's Reduce Motion option is.
    #[default]
    System,
    /// Reduced, whatever the system says.
    On,
    /// Not reduced, whatever the system says.
    Off,
}

impl ReduceMotion {
    /// Whether motion is reduced, given the system's Reduce Motion option.
    pub fn resolve(self, system: bool) -> bool {
        match self {
            Self::System => system,
            Self::On => true,
            Self::Off => false,
        }
    }
}

/// `workbench.icon_theme`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum IconTheme {
    /// Line icons tinted from the theme, by file type and folder role.
    #[default]
    Tenmoku,
    /// Material Icon Theme's coloured icons, by language, file name and
    /// folder name.
    Material,
    /// Plain line icons in the theme's colours.
    Minimal,
}

/// `workbench.rail`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum RailSide {
    /// On the window's left edge, the sidebar to its right.
    #[default]
    Left,
    /// On the window's right edge, the sidebar to its left.
    Right,
}

/// `workbench.locale`: `auto`, or a BCP 47 language tag such as `de` or
/// `pt-BR`. Any string is accepted; [`LocaleSetting::choose`] skips a tag
/// nothing ships, or that isn't a language tag, with a diagnostic.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum LocaleSetting {
    /// The system's preferred languages.
    #[default]
    Auto,
    /// A language tag, as written, before the system's languages.
    Tag(String),
}

impl LocaleSetting {
    /// The setting's value as written: `auto`, or the tag.
    pub fn as_str(&self) -> &str {
        match self {
            Self::Auto => "auto",
            Self::Tag(tag) => tag,
        }
    }

    /// The tag, unless it's `auto`.
    pub fn tag(&self) -> Option<&str> {
        match self {
            Self::Auto => None,
            Self::Tag(tag) => Some(tag),
        }
    }

    /// What the setting chooses for a system whose preferred languages are
    /// `system`, best first, among the `shipped` locales: the tag, if it
    /// parses, before the system's languages, negotiated as the catalogue
    /// negotiates them (`kiln_l10n::negotiate`), ending in `en-US`.
    ///
    /// A tag that ships no translation is dropped, so negotiation goes on
    /// with the system's languages, and [`LocaleChoice::problem`] names the
    /// language chosen instead: `xx` on a German system with `de` shipped
    /// chooses `de`; on a French system with no `fr`, `en-US`.
    pub fn choose(
        &self,
        system: &[LanguageIdentifier],
        shipped: &[LanguageIdentifier],
    ) -> LocaleChoice {
        let tag = self.tag();
        let parsed = tag.and_then(|tag| tag.parse::<LanguageIdentifier>().ok());
        let mut requested: Vec<LanguageIdentifier> = parsed.iter().cloned().collect();
        for language in system {
            if !requested.contains(language) {
                requested.push(language.clone());
            }
        }
        let chain = kiln_l10n::negotiate(&requested, shipped);
        // The tag on its own, so a system language can't stand in for it:
        // `zh-Hant` isn't used because the system's `zh-Hans` ships. The
        // negotiation still takes a region loosely (`de-AT` for `de`).
        let used = parsed.as_ref().is_some_and(|parsed| {
            !fluent_langneg::negotiate_languages(
                std::slice::from_ref(parsed),
                shipped,
                None,
                fluent_langneg::NegotiationStrategy::Filtering,
            )
            .is_empty()
        });
        let problem = tag.filter(|_| !used).map(|tag| {
            kiln_l10n::tr!(
                "config-locale-unshipped",
                requested = tag,
                chosen = chain[0].to_string()
            )
            .to_string()
        });
        LocaleChoice {
            requested,
            chain,
            problem,
        }
    }

    /// [`LocaleSetting::choose`]'s problem, if any, as a warning at
    /// `workbench.locale` in the user's settings file `path`, whose text is
    /// `source`.
    pub fn diagnostic(choice: &LocaleChoice, path: &Path, source: &str) -> Option<Diagnostic> {
        let problem = choice.problem.clone()?;
        let layer = crate::layers::parse_layer(path, source.to_owned());
        let offset = DeTable::parse(source).ok().map_or(0, |document| {
            key_offset(document.get_ref(), "workbench", &["locale".to_owned()])
        });
        Some(layer.diagnostic_at(
            Severity::Warning,
            Some("workbench.locale".to_owned()),
            offset,
            problem,
        ))
    }
}

/// What a [`LocaleSetting`] chooses: see [`LocaleSetting::choose`].
#[derive(Clone, Debug, PartialEq)]
pub struct LocaleChoice {
    /// The languages to ask the catalogue for, best first: the setting's
    /// tag, if it parses, then the system's.
    pub requested: Vec<LanguageIdentifier>,
    /// What they negotiate: the shipped locales lookups walk, ending in
    /// `en-US`.
    pub chain: Vec<LanguageIdentifier>,
    /// Why the setting's tag isn't used, naming the language that is: for a
    /// tag nothing ships, or that isn't a language tag.
    pub problem: Option<String>,
}

impl Serialize for LocaleSetting {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for LocaleSetting {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        Ok(match value.as_str() {
            "auto" => Self::Auto,
            _ => Self::Tag(value),
        })
    }
}

/// A string, completed from `auto` and the locales the linked crates ship
/// (`kiln_l10n::shipped_locales`), so the list grows as translations ship.
/// The settings store doesn't check `enum`s, so any tag still loads.
impl JsonSchema for LocaleSetting {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> std::borrow::Cow<'static, str> {
        kiln_l10n::verbatim!("LocaleSetting").into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        let mut values = vec![serde_json::Value::from("auto")];
        values.extend(
            kiln_l10n::shipped_locales()
                .iter()
                .map(|locale| serde_json::Value::from(locale.to_string())),
        );
        schemars::json_schema!({
            "type": "string",
            "enum": values,
        })
    }
}

impl Default for WorkbenchSettings {
    fn default() -> Self {
        Self {
            preview_tabs: true,
            zen_mode: ZenModeSettings::default(),
            icon_theme: IconTheme::default(),
            start_page: true,
            rail: RailSide::default(),
            reduce_motion: ReduceMotion::default(),
            contrast: ContrastSetting::default(),
            color_blind_mode: false,
            notifications: NotificationLevel::default(),
            locale: LocaleSetting::default(),
        }
    }
}

/// `[workbench.zen_mode]`: what Zen Mode hides beyond the docks, the
/// panels and the activity rail, which it always hides, after VS Code's
/// `zenMode.*` settings, with its defaults.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ZenModeSettings {
    /// Hide the panes' tab strips and breadcrumbs.
    pub hide_tabs: bool,
    /// Hide the status bar.
    pub hide_status_bar: bool,
    /// Center the editors, with margins of a fifth of the window's width on
    /// each side.
    pub center_layout: bool,
}

impl Default for ZenModeSettings {
    fn default() -> Self {
        Self {
            hide_tabs: true,
            hide_status_bar: true,
            center_layout: true,
        }
    }
}

/// Settings for the text editor.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct EditorSettings {
    /// The font family. Unset, Spline Sans Mono, which Tenmoku bundles, or
    /// else the first installed of JetBrains Mono, SF Mono, Menlo, DejaVu Sans
    /// Mono, Ubuntu Mono, Liberation Mono and Noto Sans Mono.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(length(min = 1))]
    pub font_family: Option<String>,
    /// The font size, in points.
    #[schemars(range(min = 6.0, max = 72.0))]
    pub font_size: f64,
    /// The line height, as a multiple of the font size. Rows round to whole
    /// pixels: 1.54 gives 20 px rows at 13 px.
    #[schemars(range(min = 1.0, max = 3.0))]
    pub line_height: f64,
    /// How many columns a tab advances to the next multiple of.
    #[schemars(range(min = 1, max = 16))]
    pub tab_size: usize,
    /// Whether long lines wrap at the window's edge. `alt-z` toggles it per
    /// editor.
    pub soft_wrap: bool,
    /// The column soft wrap wraps at, 20 to 500, for `wrap_mode` `column` and
    /// `bounded`; 0 leaves wrapping at the window's edge. Only meaningful
    /// when `soft_wrap` is on.
    #[schemars(schema_with = "wrap_column_schema")]
    pub wrap_column: u32,
    /// Where soft wrap wraps: `viewport` (the window's edge), `column`
    /// (`wrap_column` columns whatever the window, so wider text scrolls) or
    /// `bounded` (the smaller of the two). Only meaningful when `soft_wrap`
    /// is on, as VS Code's `editor.wordWrap`.
    pub wrap_mode: WrapMode,
    /// Format a file with its language server before saving it. A server that
    /// doesn't answer within a second is skipped and the file saves unformatted.
    pub format_on_save: bool,
    /// Format the row as you type with the language server's on-type
    /// formatting (`textDocument/onTypeFormatting`): typing one of its
    /// trigger characters, such as `}` or `;`, with one caret applies its
    /// edits, which one undo takes back with the character.
    pub format_on_type: bool,
    /// Format pasted text spanning more than one row with the language
    /// server's range formatting, which one undo takes back with the paste.
    pub format_on_paste: bool,
    /// Show language servers' inlay hints (type and parameter names) inside
    /// the text.
    pub inlay_hints: bool,
    /// Show the item's keyword and name faintly after the last row of a long
    /// block (`} fn render`), from the outline, in every language.
    pub closing_brace_hints: bool,
    /// The fewest rows a block spans to get a closing-brace hint.
    pub closing_brace_hints_min_rows: u32,
    /// Colour code with language servers' semantic tokens over the syntax
    /// colours.
    pub semantic_highlighting: bool,
    /// Show a lightbulb by the caret's row when a language server has quick
    /// fixes or refactorings there.
    pub lightbulb: bool,
    /// Show language servers' code lenses ("3 references", "Run") above rows.
    pub code_lens: bool,
    /// Run a Python file's `# %%` cells as a notebook's: a Run Cell and Run
    /// Below header above each cell marker, shift-enter to run a cell, and
    /// its output under it.
    pub notebook_cells: bool,
    /// Underline language servers' links (URLs and file paths) under the
    /// pointer while cmd (ctrl off macOS) is held, and open them on
    /// cmd-click.
    pub links: bool,
    /// Draw a small square in the colour before each colour in the text
    /// (CSS, SCSS, Tailwind…), from a language server or found by Tenmoku,
    /// as `default_color_decorators` says. Off, there are none of either.
    pub color_decorators: bool,
    /// Where colour squares come from: `"auto"` finds colours itself (CSS
    /// colours, and `#rrggbb` in other languages' strings) unless the
    /// language server finds some, `"always"` finds them itself and never
    /// asks the server, `"never"` shows only the server's.
    pub default_color_decorators: DefaultColorDecorators,
    /// Rename an HTML tag's pair as you type in the open or close tag, and
    /// other ranges a language server links (`textDocument/linkedEditingRange`).
    pub linked_editing: bool,
    /// Code action kinds to run, in order, when you save a file, before
    /// `format_on_save`, such as `["source.organizeImports", "source.fixAll"]`.
    pub code_actions_on_save: Vec<String>,
    /// Type the closing bracket or quote when typing an opening one, type over
    /// it, and delete both with backspace. Off, typing inserts only what's
    /// typed.
    pub auto_close_pairs: bool,
    /// Keep each file's undo history on disk when it's saved or closed, so
    /// `u` and `<C-r>` reach edits made before it was last closed, as nvim's
    /// `undofile`. History is kept only while the file's text is what it was
    /// left at; one changed outside the editor starts with none. Off, none is
    /// read or written, and none kept is removed.
    pub persistent_undo: bool,
    /// When a changed file saves itself.
    pub auto_save: AutoSave,
    /// How long after the last edit, in milliseconds, `after_delay` saves.
    /// Used only by `after_delay`.
    #[schemars(range(min = 100, max = 60000))]
    pub auto_save_delay: u64,
    /// Draw a thin vertical line at each indent level.
    pub indent_guides: bool,
    /// Show the caret row's git blame after the line in every new window; Git:
    /// Toggle Line Blame turns it on or off for one window.
    pub inline_blame: bool,
    /// Colour bracket pairs by how deeply they nest, in the theme's
    /// `bracket_1`, `bracket_2` and `bracket_3`, then round again. Brackets
    /// in strings and comments, and ones without a pair, keep their colour.
    pub bracket_pair_colors: bool,
    /// Underline variables and parameters that are assigned again, in
    /// JavaScript, TypeScript and Python. Rust's underlines come from
    /// rust-analyzer and are not affected.
    pub underline_reassigned: bool,
    /// Shade code in another language than the text around it (a Markdown
    /// fence, an HTML `<style>` or `<script>`, a template's islands) with a
    /// faint ground. On by default.
    pub shade_embedded: bool,
    /// Colour each local variable and parameter by a hash of its name, so the
    /// same name is the same colour everywhere (JetBrains' semantic
    /// highlighting). Off by default.
    pub rainbow_variables: bool,
    /// CSV and TSV files open as a table. Off, they open as text.
    pub open_csv_as_table: bool,
    /// How diff views compare a file's versions when they open: `lines` by row
    /// and word, `syntax` by the language's syntax tree, highlighting only
    /// tokens that changed. Each view's header switches its own.
    pub diff_mode: DiffMode,
    /// The minimap: the whole file drawn small beside the text, VS Code's
    /// `editor.minimap.*`.
    pub minimap: MinimapSettings,
    /// Sticky scroll: the header rows of the scopes enclosing the top of the
    /// view stay pinned there, VS Code's `editor.stickyScroll.*`.
    pub sticky_scroll: StickyScrollSettings,
    /// The completion menu as you type, and the words of open files it
    /// offers, VS Code's `editor.quickSuggestions`,
    /// `editor.acceptSuggestionOnEnter` and `editor.wordBasedSuggestions`.
    pub completion: CompletionSettings,
    /// Draw the font's ligatures, such as `=>` as ⇒ and `->` as →. Off, as in
    /// VS Code's `editor.fontLigatures`.
    pub font_ligatures: bool,
    /// The family that captures a theme styles `cursive` are drawn in, such as
    /// "Victor Mono", "Operator Mono", "Cascadia Code" (with `ss01`) or
    /// "MonoLisa" (with `ss02`). Its italic face is scaled so its advance
    /// matches the editor font's. Unset, or not installed, `cursive` draws as
    /// italic.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(length(min = 1))]
    pub cursive_font_family: Option<String>,
    /// OpenType feature tags turned on in the cursive font, such as `["ss01"]`.
    /// They apply only to the cursive font, not to the editor font.
    #[schemars(inner(length(min = 4, max = 4)))]
    pub cursive_font_features: Vec<String>,
    /// Which spaces and tabs show a mark, a dot or an arrow, in the theme's
    /// `whitespace` colour, as VS Code's `editor.renderWhitespace`.
    pub render_whitespace: RenderWhitespace,
    /// A thin vertical line at each of these columns, in the theme's `ruler`
    /// colour, as VS Code's `editor.rulers`. Columns of 0 or less are
    /// ignored.
    pub rulers: Vec<i32>,
    /// The gutter's line numbers: `"on"` (absolute), `"off"`, `"relative"`
    /// (rows from the caret's, as vim's `nonu rnu`) or `"hybrid"`
    /// (relative, the caret's row absolute, as vim's `nu rnu`). `:set nu`
    /// and `:set rnu` change one editor's.
    pub line_numbers: LineNumbersSetting,
    /// How many rows autoscroll keeps between the caret and the window's
    /// edge, as VS Code's `editor.cursorSurroundingLines` and vim's
    /// 'scrolloff'. A value past half the window's rows centres the caret.
    /// `:set scrolloff` changes one editor's.
    #[schemars(range(min = 0, max = 100))]
    pub cursor_surrounding_lines: u32,
    /// Fill the caret's row with the theme's active-line colour, as VS
    /// Code's `editor.renderLineHighlight` and vim's 'cursorline'. nvim's
    /// default is off and VS Code's on; Tenmoku keeps the editor default.
    /// `:set cursorline` changes one editor's.
    pub cursor_line: bool,
    /// Glide a lone caret to where it moves, over 80 ms, when it moves up
    /// to a screen away. Typing, a click and an edit place it at once, as
    /// does the system's Reduce Motion.
    pub smooth_caret: bool,
    /// Which diagnostics show their message, dimmed, after the end of their
    /// row, as VS Code's Error Lens extension: `"off"`, `"error"`,
    /// `"warning"` (errors and warnings) or `"all"` (information and hints
    /// too).
    pub inline_diagnostics: InlineDiagnostics,
    /// Underline misspelled words.
    pub spell_check: bool,
    /// Where words are checked: `"comments"` and `"strings"` in code, and
    /// `"text"` for plain text and Markdown prose. Anything else is ignored,
    /// with a warning.
    pub spell_check_scopes: Vec<SpellScope>,
    /// The language to check words in: `"auto"` for the system's languages,
    /// or a BCP-47 tag such as `"en-GB"`.
    #[schemars(length(min = 1))]
    pub spell_check_language: String,
    /// Highlight `TODO:`, `FIXME:`, `HACK:`, `NOTE:`, `PERF:` and `WARN:`
    /// keywords (and their aliases) in comments.
    pub todo_comments: bool,
}

/// One of `editor.spell_check_scopes`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SpellScope {
    /// Comments in code.
    Comments,
    /// String literals in code.
    Strings,
    /// Plain text and Markdown prose.
    Text,
}

/// `editor.inline_diagnostics`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InlineDiagnostics {
    /// No messages after rows.
    Off,
    /// Errors' messages only.
    Error,
    /// Errors' and warnings' messages.
    #[default]
    Warning,
    /// Every diagnostic's message, information and hints too.
    All,
}

/// `editor.default_color_decorators`, as VS Code's
/// `editor.defaultColorDecorators`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DefaultColorDecorators {
    /// Tenmoku's own squares, unless the language server finds colours:
    /// then the server's in their place.
    #[default]
    Auto,
    /// Tenmoku's own squares only; the server isn't asked for colours.
    Always,
    /// The language server's squares only.
    Never,
}

/// `editor.wrap_column`: 0, or 20 to 500.
fn wrap_column_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({
        "type": "integer",
        "anyOf": [
            { "const": 0 },
            { "minimum": 20, "maximum": 500 }
        ]
    })
}

/// `editor.wrap_mode`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WrapMode {
    /// Wrap at the window's edge.
    #[default]
    Viewport,
    /// Wrap at `wrap_column` columns, however wide the window.
    Column,
    /// Wrap at the smaller of the window's edge and `wrap_column` columns.
    Bounded,
}

impl EditorSettings {
    /// `wrap_column` as soft wrap uses it: `None` for 0 (off), else clamped
    /// to 20..=500.
    pub fn effective_wrap_column(&self) -> Option<u32> {
        (self.wrap_column != 0).then(|| self.wrap_column.clamp(20, 500))
    }
}

/// `editor.line_numbers`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LineNumbersSetting {
    /// Each row's number.
    #[default]
    On,
    /// No numbers.
    Off,
    /// How many rows each row is from the caret's, which shows 0.
    Relative,
    /// Relative, with the caret's row showing its number.
    Hybrid,
}

/// `editor.diff_mode`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DiffMode {
    /// By row and word.
    #[default]
    Lines,
    /// By the language's syntax tree.
    Syntax,
}

/// `editor.render_whitespace`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RenderWhitespace {
    /// No marks.
    None,
    /// Every space and tab except a single space between two words.
    Boundary,
    /// Only spaces and tabs inside a selection.
    #[default]
    Selection,
    /// Only spaces and tabs after a row's last other character.
    Trailing,
    /// Every space and tab.
    All,
}

/// `[editor.minimap]`: VS Code's `editor.minimap.*` settings, with its
/// defaults.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct MinimapSettings {
    /// Show the minimap.
    pub enabled: bool,
    /// Which side of the text the minimap is on.
    pub side: MinimapSide,
    /// Draw each character's shape; off, draw blocks of colour.
    pub render_characters: bool,
    /// The most columns of a row the minimap draws.
    #[schemars(range(min = 1))]
    pub max_column: u32,
    /// How big the minimap draws: each column scale pixels wide and each
    /// row 2 × scale pixels tall (3 × scale drawing blocks).
    #[schemars(range(min = 1, max = 3))]
    pub scale: u32,
    /// When the slider over the visible rows shows.
    pub show_slider: MinimapShowSlider,
    /// How tall the minimap's rows are.
    pub size: MinimapSize,
}

impl Default for MinimapSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            side: MinimapSide::default(),
            render_characters: true,
            max_column: 120,
            scale: 1,
            show_slider: MinimapShowSlider::default(),
            size: MinimapSize::default(),
        }
    }
}

/// `[editor.sticky_scroll]`: VS Code's `editor.stickyScroll.*` settings,
/// with its defaults.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct StickyScrollSettings {
    /// Pin the header rows of the functions, types and other scopes the top
    /// of the view is inside, as you scroll.
    pub enabled: bool,
    /// The most header rows pinned at once.
    #[schemars(range(min = 1, max = 20))]
    pub max_line_count: u32,
    /// Where the pinned scopes come from first. Each falls back to the next
    /// for a file it can't serve: the outline for a language without one,
    /// the folding ranges for text without a syntax tree.
    pub default_model: StickyScrollModel,
    /// The pinned rows' text scrolls sideways with the editor's; off, it
    /// stays at the first column. Their line numbers never scroll.
    pub scroll_with_editor: bool,
}

impl Default for StickyScrollSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            max_line_count: 5,
            default_model: StickyScrollModel::default(),
            scroll_with_editor: true,
        }
    }
}

/// `[editor.completion]`: the completion menu opening by itself as a word
/// is typed, VS Code's `editor.quickSuggestions`, and the words of open
/// files it offers, `editor.wordBasedSuggestions`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct CompletionSettings {
    /// Open the completion menu by itself as you type a word. Off, only
    /// `ctrl-space` and a language server's trigger characters (such as `.`)
    /// open it.
    pub auto_trigger: bool,
    /// How long after the last key typed, in milliseconds, the menu is asked
    /// for: another key typed sooner waits again.
    #[schemars(range(min = 0, max = 2000))]
    pub delay_ms: u64,
    /// The fewest characters of the word before the caret that open the menu
    /// by itself.
    #[schemars(range(min = 1, max = 20))]
    pub min_word_chars: u32,
    /// Open the menu by itself in comments too.
    pub in_comments: bool,
    /// Open the menu by itself in strings too.
    pub in_strings: bool,
    /// What `enter` does while the menu shows: `"explicit"` accepts the
    /// selected item only once you've moved the selection or opened the menu
    /// with `ctrl-space`, so a menu that opened by itself never takes the new
    /// line; `"always"` accepts it; `"never"` types a new line and closes the
    /// menu. `tab` accepts either way.
    pub accept_on_enter: AcceptOnEnter,
    /// Where the menu's words come from, after a language server's items or
    /// alone without one: `"open_buffers"` (this file and the open files in
    /// its language), `"current_buffer"` or `"off"`.
    pub words: CompletionWords,
}

impl Default for CompletionSettings {
    fn default() -> Self {
        Self {
            auto_trigger: true,
            delay_ms: 50,
            min_word_chars: 1,
            in_comments: false,
            in_strings: false,
            accept_on_enter: AcceptOnEnter::default(),
            words: CompletionWords::default(),
        }
    }
}

/// `editor.completion.accept_on_enter`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AcceptOnEnter {
    /// Only once the selection has moved, or the menu was opened with
    /// `ctrl-space` or a trigger character.
    #[default]
    Explicit,
    /// Whenever the menu shows.
    Always,
    /// Never: `enter` types a new line and closes the menu.
    Never,
}

/// `editor.completion.words`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CompletionWords {
    /// This file's words, and those of the open files in its language.
    #[default]
    OpenBuffers,
    /// This file's words only.
    CurrentBuffer,
    /// No words.
    Off,
}

/// `editor.sticky_scroll.default_model`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StickyScrollModel {
    /// The file's symbols: functions, types, sections. Languages without an
    /// outline use folding.
    #[default]
    Outline,
    /// The ranges the fold gutter folds. Text without a syntax tree uses
    /// indentation.
    Folding,
    /// Blocks of rows indented under a less indented one.
    Indentation,
}

/// `editor.minimap.side`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MinimapSide {
    /// Right of the text.
    #[default]
    Right,
    /// Left of the text.
    Left,
}

/// `editor.minimap.show_slider`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MinimapShowSlider {
    /// While the pointer is over the minimap.
    #[default]
    Mouseover,
    /// All the time.
    Always,
}

/// `editor.minimap.size`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MinimapSize {
    /// Rows keep their size, and the minimap scrolls with the editor when
    /// they don't all fit.
    #[default]
    Proportional,
    /// Rows stretch or shrink so the file fills the minimap's height, no
    /// taller than the editor's rows; it never scrolls.
    Fill,
    /// As `proportional` when the file fits the minimap's height, else
    /// shrunk as `fill`.
    Fit,
}

/// `editor.auto_save`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AutoSave {
    /// Files save only when you save them.
    #[default]
    Off,
    /// Save a changed file `auto_save_delay` ms after the last edit; in vim
    /// insert mode, once insert mode ends.
    AfterDelay,
    /// Save a changed file when its editor loses focus or the window does.
    OnFocusChange,
    /// Save changed files when the window loses focus.
    OnWindowChange,
    /// With vim on, save a changed file when insert mode ends and after each
    /// normal-mode change; with vim off, as `on_focus_change`.
    OnInsertLeave,
}

impl Default for EditorSettings {
    fn default() -> Self {
        Self {
            font_family: None,
            font_size: 13.0,
            line_height: 1.54,
            tab_size: 4,
            soft_wrap: false,
            wrap_column: 0,
            wrap_mode: WrapMode::default(),
            format_on_save: false,
            format_on_type: false,
            format_on_paste: false,
            inlay_hints: true,
            closing_brace_hints: true,
            closing_brace_hints_min_rows: 25,
            semantic_highlighting: true,
            lightbulb: true,
            code_lens: true,
            notebook_cells: true,
            links: true,
            color_decorators: true,
            default_color_decorators: DefaultColorDecorators::default(),
            linked_editing: false,
            code_actions_on_save: Vec::new(),
            auto_close_pairs: true,
            persistent_undo: true,
            auto_save: AutoSave::default(),
            auto_save_delay: 1000,
            indent_guides: true,
            inline_blame: false,
            bracket_pair_colors: true,
            underline_reassigned: true,
            shade_embedded: true,
            rainbow_variables: false,
            open_csv_as_table: true,
            diff_mode: DiffMode::default(),
            minimap: MinimapSettings::default(),
            sticky_scroll: StickyScrollSettings::default(),
            completion: CompletionSettings::default(),
            font_ligatures: false,
            cursive_font_family: None,
            cursive_font_features: Vec::new(),
            render_whitespace: RenderWhitespace::default(),
            rulers: Vec::new(),
            line_numbers: LineNumbersSetting::default(),
            cursor_surrounding_lines: 3,
            cursor_line: true,
            smooth_caret: true,
            inline_diagnostics: InlineDiagnostics::default(),
            spell_check: true,
            spell_check_scopes: vec![SpellScope::Comments, SpellScope::Strings, SpellScope::Text],
            spell_check_language: "auto".into(),
            todo_comments: true,
        }
    }
}

/// Settings for language servers (docs/decisions/lsp-client.md §3.3).
///
/// A server's spec is executable configuration, so a project's settings
/// file may only turn servers off: `lsp.enabled = false` and
/// `lsp.servers.<name>.enabled = false` apply from it, and every other
/// `lsp` key there is ignored with a warning, except in a trusted folder,
/// where its language servers get them all.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct LspSettings {
    /// Whether language servers run at all.
    pub enabled: bool,
    /// The largest file, in bytes, synced to a language server. Applies to
    /// files opened after it changes.
    #[schemars(range(min = 0))]
    pub max_file_bytes: u64,
    /// Which built-in server TypeScript and JavaScript files get.
    pub typescript_server: TypescriptServer,
    /// Which built-in server Python files get: only that one runs, and
    /// with it ruff, if it's installed. Unset, it's pyrefly, unless
    /// `[lsp.servers.ty]` or `[lsp.servers.pyright]` is there: then that
    /// one (ty first), so settings written for it keep it. A project
    /// file's applies only in a trusted folder.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub python_server: Option<PythonServer>,
    /// The Python environment (a virtualenv) Python's language servers run
    /// in: a server's program is looked for in its bin before the `PATH`,
    /// and the server is told of its interpreter. An absolute path, one
    /// under `~`, or one relative to the server's project root. Unset, it's
    /// `$VIRTUAL_ENV`, else the project's `.venv` or `venv`: the first with
    /// a `bin/python`. A user setting: a project file's applies only in a
    /// trusted folder.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub python_environment: Option<String>,
    /// How long requests may take, in milliseconds, by method.
    pub timeouts: LspTimeouts,
    /// Servers by name: changes to the built-in rust-analyzer, pyrefly, ty,
    /// pyright, ruff, typescript-language-server, typescript-go, gopls,
    /// vscode-css-language-server, css-variables-language-server, lemminx, jdtls,
    /// kotlin-lsp, csharp-ls and lean (`lake serve`), or servers of your own, which need a
    /// `command`.
    pub servers: BTreeMap<String, LspServerSettings>,
}

impl Default for LspSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            max_file_bytes: 50 * 1024 * 1024,
            typescript_server: TypescriptServer::default(),
            python_server: None,
            python_environment: None,
            timeouts: LspTimeouts::default(),
            servers: BTreeMap::new(),
        }
    }
}

impl LspSettings {
    /// The built-in server Python files get: `python_server`, or, unset,
    /// the first of pyrefly, ty and pyright that `servers` has a table for
    /// (turned on or off), else pyrefly. One with a table turned off is
    /// still the one chosen, so none of them runs, as before the setting.
    pub fn chosen_python_server(&self) -> PythonServer {
        self.python_server.unwrap_or_else(|| {
            PythonServer::ALL
                .into_iter()
                .find(|server| self.servers.contains_key(server.name()))
                .unwrap_or_default()
        })
    }
}

/// The built-in server for TypeScript and JavaScript.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum TypescriptServer {
    /// typescript-language-server, over tsserver.
    TypescriptLanguageServer,
    /// typescript-go's `tsc --lsp`.
    #[default]
    TypescriptGo,
}

/// The built-in server for Python.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum PythonServer {
    /// pyrefly's `pyrefly lsp`.
    #[default]
    Pyrefly,
    /// ty's `ty server`.
    Ty,
    /// pyright's `pyright-langserver --stdio`.
    Pyright,
}

impl PythonServer {
    /// Every one, in the order the setting lists them.
    pub const ALL: [PythonServer; 3] = [Self::Pyrefly, Self::Ty, Self::Pyright];

    /// Its name: the setting's value, and its server's under `[lsp.servers]`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Pyrefly => "pyrefly",
            Self::Ty => "ty",
            Self::Pyright => "pyright",
        }
    }
}

/// Request timeouts, in milliseconds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct LspTimeouts {
    /// Go to definition.
    #[schemars(range(min = 1))]
    pub definition: u64,
    /// Workspace symbols.
    #[schemars(range(min = 1))]
    pub workspace_symbol: u64,
    /// Find references.
    #[schemars(range(min = 1))]
    pub references: u64,
    #[schemars(range(min = 1))]
    pub hover: u64,
    /// Code actions (cmd-.), an explicit request: the picker says there are
    /// none only once this has passed.
    #[schemars(range(min = 1))]
    pub code_action: u64,
    /// Signature help, which pops up while typing.
    #[schemars(range(min = 1))]
    pub signature_help: u64,
    #[schemars(range(min = 1))]
    pub completion: u64,
    /// Resolving a completion item.
    #[schemars(range(min = 1))]
    pub resolve: u64,
}

impl Default for LspTimeouts {
    fn default() -> Self {
        Self {
            definition: 5000,
            workspace_symbol: 5000,
            references: 30000,
            hover: 3000,
            code_action: 10000,
            signature_help: 3000,
            completion: 3000,
            resolve: 2000,
        }
    }
}

/// One server's settings. Each key left unset keeps the built-in value.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct LspServerSettings {
    /// Whether the server runs.
    pub enabled: bool,
    /// The program: a bare name is looked up on the login shell's `PATH`.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(length(min = 1))]
    pub command: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub args: Option<Vec<String>>,
    /// Set on top of Tenmoku's environment.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub env: Option<BTreeMap<String, String>>,
    /// The languages it serves, by Tenmoku's names: rust, python,
    /// javascript, typescript, tsx and so on. A file gets the first enabled
    /// server listing its language.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub languages: Option<Vec<String>>,
    /// How Tenmoku tells the server is ready.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub readiness: Option<LspReadiness>,
    /// Work-done progress token prefixes that don't hold back readiness.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ready_ignores_progress: Option<Vec<String>>,
    /// File or folder names that mark a project root, in priority order;
    /// replaces the server's built-in list. `*.ext` matches any name ending
    /// in `.ext`, such as `*.sln`; there is no other glob syntax.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root_markers: Option<Vec<String>>,
    /// Whether the server only adds to the language's main server instead
    /// of being it: a language's lead is its first server that isn't an
    /// add-on, and a file also gets every add-on listing its language.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub add_on: Option<bool>,
    /// Globs, relative to the server's root, of the files whose changes on
    /// disk it's told of, whether or not it asks: `**/*.css`, say. Files
    /// outside its root are never sent. Replaces the built-in list or
    /// pointer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub watch_files: Option<Vec<String>>,
    /// Globs, relative to the server's root, of the files and folders left
    /// out of `watch_files`: a folder matching one leaves out everything in
    /// it, as `**/node_modules` does.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub watch_excludes: Option<Vec<String>>,
    /// A JSON pointer into `settings` to the list `watch_files` takes, read
    /// again whenever they change: `/cssVariables/lookupFiles`, say.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(length(min = 1))]
    pub watch_files_from: Option<String>,
    /// A JSON pointer into `settings` to the list `watch_excludes` takes.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(length(min = 1))]
    pub watch_excludes_from: Option<String>,
    /// How often, in milliseconds, the colours, hints, lenses and links of
    /// the files shown are asked of the server again, for a server whose
    /// answers change with no edit. 0 or unset never.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repoll_ms: Option<u64>,
    /// Sent with `initialize`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub initialization_options: Option<serde_json::Value>,
    /// Answers the server's `workspace/configuration` requests, by section:
    /// `[lsp.servers.rust-analyzer.settings.rust-analyzer]` is the
    /// `rust-analyzer` section. Changing it doesn't restart the server.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub settings: Option<serde_json::Map<String, serde_json::Value>>,
}

impl Default for LspServerSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            command: None,
            args: None,
            env: None,
            languages: None,
            readiness: None,
            ready_ignores_progress: None,
            root_markers: None,
            add_on: None,
            watch_files: None,
            watch_excludes: None,
            watch_files_from: None,
            watch_excludes_from: None,
            repoll_ms: None,
            initialization_options: None,
            settings: None,
        }
    }
}

/// How a server's readiness is told.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum LspReadiness {
    /// rust-analyzer's `experimental/serverStatus`.
    ServerStatus,
    /// No work-done progress open.
    Progress,
}

/// The JSON schema of `settings.toml`, which `settings.schema.json` holds,
/// with its keys sorted. It leaves out `agents.project_permissions`, which
/// no file may set.
pub fn settings_schema() -> serde_json::Value {
    let mut schema = serde_json::Value::clone(&SCHEMA);
    hide_project_permissions(&mut schema);
    schema
}

/// The schema of all of [`Settings`], which the store checks files against:
/// a project's narrowed table holds `agents.project_permissions`.
static SCHEMA: LazyLock<Arc<serde_json::Value>> =
    LazyLock::new(|| Arc::new(sorted(schemars::schema_for!(Settings).to_value())));

/// `value` with every object's keys in order, whether or not another crate
/// turns on serde_json's `preserve_order`.
fn sorted(value: serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(object) => {
            let mut entries: Vec<_> = object.into_iter().collect();
            entries.sort_by(|(a, _), (b, _)| a.cmp(b));
            entries
                .into_iter()
                .map(|(key, value)| (key, sorted(value)))
                .collect()
        }
        serde_json::Value::Array(values) => values.into_iter().map(sorted).collect(),
        value => value,
    }
}

/// What a reload changed: kiln's, for Tenmoku's [`Settings`].
pub type SettingsEvent = kiln_core::SettingsEvent<Settings>;

/// The effective settings: built-in defaults, then the user file, then the
/// project file, merged key by key.
///
/// A file with an error (syntax, type or range) keeps its layer's last good
/// table, which is empty until the file has loaded cleanly once, so a typo
/// never resets a setting to its default. Warnings, such as unknown keys,
/// don't reject a file. A project file's `lsp` keys may only turn servers
/// off ([`LspSettings`]); [`trusted_lsp`] applies them all, for a trusted
/// root.
///
/// kiln-core's typed store for [`Settings`], with Tenmoku's checks:
/// [`SettingsStore::into_inner`] gives it to kiln's config service.
pub struct SettingsStore(kiln_core::SettingsStore<Settings>);

impl SettingsStore {
    /// Loads the user and project settings files, either of which may be
    /// absent or missing.
    pub fn load(user: Option<PathBuf>, project: Option<PathBuf>) -> Self {
        Self(kiln_core::SettingsStore::load_with(
            user,
            project,
            options(),
        ))
    }

    /// [`SettingsStore::load`] with `schemas` as the installed plugins'
    /// settings contributions, in place of the ones
    /// [`set_plugin_schemas`] holds: for a caller that has them to hand,
    /// and for tests, which then share no state.
    pub fn load_with_plugins(
        user: Option<PathBuf>,
        project: Option<PathBuf>,
        schemas: Vec<PluginSettingsSchema>,
    ) -> Self {
        Self(kiln_core::SettingsStore::load_with(
            user,
            project,
            options_with(Arc::from(schemas)),
        ))
    }

    pub fn settings(&self) -> &Arc<Settings> {
        self.0.settings()
    }

    /// Every layer's diagnostics, the user file's first.
    pub fn diagnostics(&self) -> &[Diagnostic] {
        self.0.diagnostics()
    }

    /// The text each layer's last good table came from, the user's first:
    /// what the store accepted, which may differ from the files now.
    pub fn accepted_sources(&self) -> Vec<&str> {
        self.0.accepted_sources()
    }

    /// The settings files, for a [`crate::ConfigWatcher`].
    pub fn paths(&self) -> Vec<PathBuf> {
        self.0.paths()
    }

    /// The user's settings file, if it was given.
    pub fn user_path(&self) -> Option<&Path> {
        self.0.user_path()
    }

    /// Re-reads the layers whose files are in `changed`. Returns what changed
    /// if the effective settings or the diagnostics did, and `None` if
    /// neither did.
    pub fn reload(&mut self, changed: &[PathBuf]) -> Option<SettingsEvent> {
        self.0.reload(changed)
    }

    /// kiln-core's store underneath, for kiln's config service.
    pub fn into_inner(self) -> kiln_core::SettingsStore<Settings> {
        self.0
    }
}

/// How Tenmoku's settings files are checked: against [`SCHEMA`] with each
/// server listed ([`schema_for`]), a project's `lsp` keys narrowed
/// ([`narrow_lsp`]) and its `theme` and `extensions` dropped
/// ([`drop_theme`], [`drop_extensions`]); any file's bad formatters and spell
/// check scopes are dropped too ([`drop_bad_formatters`],
/// [`drop_bad_spell_scopes`]).
/// One installed plugin's settings contribution, as the plugin host hands
/// it to the config store (T2094).
///
/// `schema` is the JSON schema the plugin's `[plugins."<id>"]` table is
/// checked against, so an unknown key or a value of the wrong type is a
/// positioned diagnostic from [`Layer::check_schema`] like any other.
/// `secret_keys` and `user_only_keys` are what no file, and what no project
/// file, may set: this crate drops them with the warning each one carries.
///
/// The warnings come in already in the active locale. They belong to
/// kiln-plugin's catalogue, which this crate doesn't depend on, so the host
/// writes the text and fe-config only puts a position on it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PluginSettingsSchema {
    /// The plugin's id, the `<id>` of `[plugins."<id>"]`.
    pub id: String,
    /// The JSON schema of the plugin's own table.
    pub schema: Arc<serde_json::Value>,
    /// Key -> warning: a secret, never read from a settings file.
    pub secret_keys: BTreeMap<String, String>,
    /// Key -> warning: a `user`-scope key, which a project file may not set.
    pub user_only_keys: BTreeMap<String, String>,
}

/// The installed plugins' schemas, which [`set_plugin_schemas`] replaces as
/// plugins load and unload. The plugin host is app-wide and has no handle on
/// the store the config service owns, so this is where the two meet.
static PLUGIN_SCHEMAS: RwLock<Option<Arc<[PluginSettingsSchema]>>> = RwLock::new(None);

/// The schemas of the plugins installed now, for a store that
/// [`SettingsStore::load`] builds.
pub fn plugin_schemas() -> Arc<[PluginSettingsSchema]> {
    PLUGIN_SCHEMAS
        .read()
        .ok()
        .and_then(|schemas| schemas.clone())
        .unwrap_or_else(|| Arc::from(Vec::new()))
}

/// Replaces the installed plugins' schemas: the plugin host calls it when a
/// plugin that contributes settings loads or unloads, and then has the
/// config service re-read the settings files, which re-checks them.
pub fn set_plugin_schemas(schemas: Vec<PluginSettingsSchema>) {
    if let Ok(mut held) = PLUGIN_SCHEMAS.write() {
        *held = Some(Arc::from(schemas));
    }
}

/// Whether `key` names something in a `[plugins."<id>"]` table.
fn is_plugin_key(key: Option<&str>) -> bool {
    key.is_some_and(|key| key == "plugins" || key.starts_with("plugins."))
}

/// The problems in the `[plugins."<id>"]` tables of `user` and `project`,
/// checked against `schemas`: what the config service reports for them at
/// its next read of the files, for a caller that has to publish them now.
///
/// A plugin loading or unloading changes these problems with no file
/// changed, so the plugin host computes them itself and puts them in
/// `ConfigDiagnostics` in place of the ones it published before. Everything
/// else in the files is the service's to report, so nothing else is
/// returned.
pub fn plugin_settings_problems(
    user: Option<PathBuf>,
    project: Option<PathBuf>,
    schemas: Vec<PluginSettingsSchema>,
) -> Vec<Diagnostic> {
    let store = SettingsStore::load_with_plugins(user, project, schemas);
    store
        .diagnostics()
        .iter()
        .filter(|diagnostic| is_plugin_key(diagnostic.key.as_deref()))
        .cloned()
        .collect()
}

/// [`schema_for`], with a `plugins` property holding each installed plugin's
/// own schema, so its table is checked like any other.
///
/// Ids that no installed plugin has are accepted and not descended into (an
/// empty `additionalProperties` schema): settings for a plugin that isn't
/// loaded yet are not a problem to report.
fn schema_with_plugins(table: &Table, schemas: &[PluginSettingsSchema]) -> Arc<serde_json::Value> {
    // `plugins` is declared even when nothing is installed: a table for a
    // plugin that is not loaded right now (disabled, or not yet started) is
    // not a mistake in the file, and must not be reported as an unknown key.
    // That is what `additionalProperties: {}` below is for.
    let mut schema = serde_json::Value::clone(&schema_for(table));
    let properties: serde_json::Map<String, serde_json::Value> = schemas
        .iter()
        .map(|plugin| (plugin.id.clone(), serde_json::Value::clone(&plugin.schema)))
        .collect();
    schema["properties"][kiln_l10n::verbatim!("plugins")] = serde_json::json!({
        "type": "object",
        "properties": properties,
        "additionalProperties": {},
    });
    Arc::new(schema)
}

/// Drops from `layer` each `[plugins."<id>"]` key in `keys` for an installed
/// plugin, with that key's warning at the key itself. `keys` picks the map
/// to use for a plugin: its secrets, or its user-only keys.
fn drop_plugin_keys(
    layer: &mut Layer,
    schemas: &[PluginSettingsSchema],
    keys: impl Fn(&PluginSettingsSchema) -> &BTreeMap<String, String>,
) {
    let Some(toml::Value::Table(plugins)) = layer.table.get_mut("plugins") else {
        return;
    };
    let mut dropped: Vec<(Vec<String>, String)> = Vec::new();
    for plugin in schemas {
        let Some(toml::Value::Table(table)) = plugins.get_mut(&plugin.id) else {
            continue;
        };
        for (key, warning) in keys(plugin) {
            if table.remove(key).is_some() {
                dropped.push((
                    vec!["plugins".to_owned(), plugin.id.clone(), key.clone()],
                    warning.clone(),
                ));
            }
        }
    }
    for (path, warning) in dropped {
        let diagnostic = layer.key_diagnostic(Severity::Warning, &path, warning);
        layer.diagnostics.push(diagnostic);
    }
}

/// Which plugin schemas a [`SettingsOptions`] checks against: the installed
/// set as it stands at each check, or a fixed set a caller passes in.
///
/// The app's path is [`Schemas::Live`], and it has to be. The options' filters
/// and `schema_for` outlive the store they are built into, so capturing the
/// set once at construction would pin the store to whatever was installed at
/// that moment: a plugin loading or unloading afterwards could never change a
/// re-read, and the service's own re-check would then disagree with the
/// problems `republish_plugin_settings` publishes directly. One source of
/// truth, read at each check.
#[derive(Clone)]
enum Schemas {
    Live,
    Fixed(Arc<[PluginSettingsSchema]>),
}

impl Schemas {
    fn get(&self) -> Arc<[PluginSettingsSchema]> {
        match self {
            Self::Live => plugin_schemas(),
            Self::Fixed(schemas) => schemas.clone(),
        }
    }
}

fn options() -> SettingsOptions {
    options_for(Schemas::Live)
}

/// [`options`], with `schemas` as the installed plugins\' settings
/// contributions: their tables are checked, and the keys no file (or no
/// project file) may set are dropped with a positioned warning.
fn options_with(schemas: Arc<[PluginSettingsSchema]>) -> SettingsOptions {
    options_for(Schemas::Fixed(schemas))
}

fn options_for(schemas: Schemas) -> SettingsOptions {
    let for_schema = schemas.clone();
    let for_secrets = schemas.clone();
    let for_user_only = schemas;
    SettingsOptions::new()
        .schema_for(move |table| schema_with_plugins(table, &for_schema.get()))
        .layer_filter(ProjectFilter::new("plugins", move |layer| {
            drop_plugin_keys(layer, &for_secrets.get(), |plugin| &plugin.secret_keys);
        }))
        .project_filter(ProjectFilter::new("plugins", move |layer| {
            drop_plugin_keys(layer, &for_user_only.get(), |plugin| &plugin.user_only_keys);
        }))
        .layer_filter(ProjectFilter::new(
            "agents.project_permissions",
            drop_project_permissions,
        ))
        .layer_filter(ProjectFilter::new("formatters", drop_bad_formatters))
        .layer_filter(ProjectFilter::new(USER_ENTRIES_KEY, |layer: &mut Layer| {
            drop_entries(layer, "user_entries")
        }))
        .layer_filter(ProjectFilter::new(
            PROJECT_ENTRIES_KEY,
            |layer: &mut Layer| drop_entries(layer, "project_entries"),
        ))
        .layer_filter(ProjectFilter::new(ASSOCIATIONS_KEY, drop_bad_associations))
        .layer_filter(ProjectFilter::new(SPELL_SCOPES_KEY, drop_bad_spell_scopes))
        .layer_filter(ProjectFilter::new(
            PYTHON_SERVER_KEY,
            drop_bad_python_server,
        ))
        .layer_filter(ProjectFilter::new("extensions", clamp_plugin_limits))
        .layer_filter(ProjectFilter::new(REMOTE_PORTS_KEY, drop_bad_ports))
        .project_filter(ProjectFilter::new(USER_ENTRIES_KEY, move_project_entries))
        .project_filter(ProjectFilter::new("formatters", drop_formatters))
        .project_filter(ProjectFilter::new("lsp", narrow_lsp))
        .project_filter(ProjectFilter::new("theme", drop_theme))
        .project_filter(ProjectFilter::new("terminal", drop_terminal_shell))
        .project_filter(ProjectFilter::new("vim", drop_vim_user_only))
        .project_filter(ProjectFilter::new("chat", drop_chat))
        .project_filter(ProjectFilter::new("agents", narrow_agents))
        .project_filter(ProjectFilter::new("debug", narrow_debug))
        .project_filter(ProjectFilter::new("extensions", drop_extensions))
        .project_filter(ProjectFilter::new("workbench", drop_workbench_user_only))
        .project_filter(ProjectFilter::new("remote", drop_remote))
        .project_filter(ProjectFilter::new("update", drop_update))
        .project_filter(ProjectFilter::new("clipboard", drop_clipboard))
        .project_filter(ProjectFilter::new("experimental", drop_experimental))
}

/// [`SCHEMA`], with each server `table` names under `lsp.servers` listed
/// as a property, so its keys get checked like any other table's: a schema
/// map (`additionalProperties`) isn't descended into.
fn schema_for(table: &Table) -> Arc<serde_json::Value> {
    let names: Vec<&String> = match table.get("lsp").and_then(|lsp| lsp.get("servers")) {
        Some(toml::Value::Table(servers)) => servers.keys().collect(),
        _ => Vec::new(),
    };
    if names.is_empty() {
        return SCHEMA.clone();
    }
    let mut schema = serde_json::Value::clone(&SCHEMA);
    let server = serde_json::json!({ "$ref": "#/$defs/LspServerSettings" });
    let properties = names
        .into_iter()
        .map(|name| (name.clone(), server.clone()))
        .collect();
    schema["$defs"][kiln_l10n::verbatim!("LspSettings")]["properties"]["servers"]["properties"] =
        serde_json::Value::Object(properties);
    Arc::new(schema)
}

/// The `lsp` settings of the user and project files for a trusted root:
/// each file's `lsp` table checked as [`SettingsStore::load`] checks a
/// file, the project's applied as written, not narrowed, over the user's,
/// over the defaults. Either file may be absent or missing.
///
/// It reads the files, blocking: call it off the main thread. A workbench
/// keeps an [`LspLayer`] for each file instead, so an invalid file keeps
/// its last good table, whatever the host's own reads of the files give.
pub fn trusted_lsp(user: Option<PathBuf>, project: Option<PathBuf>) -> LspSettings {
    let mut settings = LspSettings::default();
    if let Some(user) = user {
        let mut layer = LspLayer::user(user);
        layer.read();
        settings = layer.apply(&settings);
    }
    if let Some(project) = project {
        let mut layer = LspLayer::project(project);
        layer.read();
        settings = layer.apply(&settings);
    }
    settings
}

/// A settings file's `lsp` table, for a trusted root: checked as the
/// settings store checks a file (TOML, serde, then the schema), and kept
/// at its last good value while the file has errors, which is empty until
/// it has read cleanly once. A missing file has an empty table.
///
/// The user's file and the project's are layers of their own, applied over
/// the defaults in turn ([`LspLayer::apply`]), never over the host's
/// effective settings: those have the project's keys narrowed, and may
/// have come from a read of the user's file the host has no last good
/// table for.
#[derive(Clone, Debug, PartialEq)]
pub struct LspLayer {
    path: PathBuf,
    good: Table,
    /// The `theme` isn't the project's to set, so it can't reject its file.
    project: bool,
    /// The last read's problems at `lsp` keys.
    problems: Vec<Diagnostic>,
}

impl LspLayer {
    /// The user's file `path`'s table, not read yet: empty.
    pub fn user(path: PathBuf) -> Self {
        Self {
            path,
            good: Table::new(),
            project: false,
            problems: Vec::new(),
        }
    }

    /// A project's file `path`'s table, not read yet: empty.
    pub fn project(path: PathBuf) -> Self {
        Self {
            project: true,
            ..Self::user(path)
        }
    }

    /// The settings file.
    pub fn path(&self) -> &std::path::Path {
        &self.path
    }

    /// The problems the last read found at the file's `lsp` keys. Of a
    /// project's file, the settings store says nothing but that they need a
    /// trusted folder ([`untrusted_lsp_folder`]), having dropped them before
    /// it checks the file. A file that doesn't parse has none here: the
    /// store says why.
    pub fn problems(&self) -> &[Diagnostic] {
        &self.problems
    }

    /// Reads the file again, blocking, keeping the last good table if it
    /// has errors.
    pub fn read(&mut self) {
        self.problems.clear();
        let mut layer = kiln_core::load_layer(&self.path);
        if layer.has_errors() {
            return;
        }
        if self.project {
            layer.table.remove("theme");
        }
        // Only warnings to the store, so they can't reject the file here.
        drop_bad_spell_scopes(&mut layer);
        drop_bad_python_server(&mut layer);
        let checked = layer.check_schema(&schema_for(&layer.table));
        self.problems = (layer.diagnostics.iter().chain(&checked))
            .filter(|problem| is_lsp_key(problem.key.as_deref()))
            .cloned()
            .collect();
        if toml::Value::Table(layer.table.clone())
            .try_into::<Settings>()
            .is_err()
        {
            return;
        }
        if checked.iter().any(Diagnostic::is_error) {
            return;
        }
        self.good = match layer.table.remove("lsp") {
            Some(toml::Value::Table(lsp)) => lsp,
            _ => Table::new(),
        };
    }

    /// `base` with this layer's `lsp` table laid over it as written. If the
    /// two don't merge into valid settings, `base`.
    pub fn apply(&self, base: &LspSettings) -> LspSettings {
        if self.good.is_empty() {
            return base.clone();
        }
        let mut table = match Table::try_from(base) {
            Ok(table) => table,
            Err(error) => {
                log::error!("the LSP settings don't serialize to a table: {error}");
                return base.clone();
            }
        };
        crate::layers::merge(&mut table, &self.good);
        let mut settings = Table::new();
        settings.insert("lsp".into(), toml::Value::Table(table.clone()));
        let errors = schema_errors(&settings);
        if !errors.is_empty() {
            log::warn!(
                "the LSP settings of {} don't apply: {errors}",
                self.path.display()
            );
            return base.clone();
        }
        toml::Value::Table(table)
            .try_into()
            .unwrap_or_else(|error| {
                log::warn!(
                    "the LSP settings of {} don't apply: {error}",
                    self.path.display()
                );
                base.clone()
            })
    }
}

/// `table`'s schema errors, joined, or empty.
fn schema_errors(table: &Table) -> String {
    let mut layer = kiln_core::Layer::default();
    layer.table = table.clone();
    layer
        .check_schema(&schema_for(table))
        .iter()
        .filter(|diagnostic| diagnostic.is_error())
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("; ")
}

/// The warning for each `lsp` key a project file sets that it may not, in
/// en-US: the diagnostic is `config-project-lsp-untrusted` in the active
/// locale.
pub const UNTRUSTED_LSP: &str = "LSP settings in project files apply only in trusted folders";

/// The folder whose project settings file `problem` is about, if it says an
/// `lsp` key there applies only in a trusted folder: one [`narrow_lsp`]
/// dropped. What it leaves, `enabled = false`, has no other problem, so
/// every one the settings store has at such a file's `lsp` keys is that.
///
/// The store narrows the file whether or not the folder is trusted, as trust
/// is each window's to know: a window asks this to leave out the warnings
/// of a folder it trusts, whose keys do apply ([`LspLayer`]).
pub fn untrusted_lsp_folder(problem: &Diagnostic) -> Option<&Path> {
    if !is_lsp_key(problem.key.as_deref()) {
        return None;
    }
    let folder = problem.file.parent()?.parent()?;
    (crate::paths::project_settings_path(folder) == problem.file).then_some(folder)
}

/// Whether `key` is `lsp` or in it.
fn is_lsp_key(key: Option<&str>) -> bool {
    key.is_some_and(|key| key == "lsp" || key.starts_with("lsp."))
}

/// Drops every `lsp` key of a project layer's table except
/// `lsp.enabled = false` and `lsp.servers.<name>.enabled = false`, with
/// an [`UNTRUSTED_LSP`] warning at each, whatever its value.
fn narrow_lsp(layer: &mut Layer) {
    let off = toml::Value::Boolean(false);
    let mut kept = Table::new();
    let mut dropped: Vec<Vec<String>> = Vec::new();
    let lsp = match layer.table.remove("lsp") {
        None => return,
        Some(toml::Value::Table(lsp)) => lsp,
        Some(_) => {
            dropped.push(Vec::new());
            Table::new()
        }
    };
    for (key, value) in lsp {
        match (key.as_str(), value) {
            ("enabled", value) if value == off => {
                kept.insert(key, value);
            }
            ("servers", toml::Value::Table(servers)) => {
                let mut kept_servers = Table::new();
                for (name, server) in servers {
                    let toml::Value::Table(server) = server else {
                        dropped.push(vec![key.clone(), name]);
                        continue;
                    };
                    let mut kept_server = Table::new();
                    for (field, value) in server {
                        if field == "enabled" && value == off {
                            kept_server.insert(field, value);
                        } else {
                            dropped.push(vec![key.clone(), name.clone(), field]);
                        }
                    }
                    if !kept_server.is_empty() {
                        kept_servers.insert(name, toml::Value::Table(kept_server));
                    }
                }
                if !kept_servers.is_empty() {
                    kept.insert(key, toml::Value::Table(kept_servers));
                }
            }
            _ => dropped.push(vec![key]),
        }
    }
    if !kept.is_empty() {
        layer.table.insert("lsp".into(), toml::Value::Table(kept));
    }
    let document = DeTable::parse(&layer.source).ok();
    for path in dropped {
        let offset = document
            .as_ref()
            .map_or(0, |document| key_offset(document.get_ref(), "lsp", &path));
        let key = std::iter::once("lsp")
            .chain(path.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join(".");
        let warning = layer.diagnostic_at(
            Severity::Warning,
            Some(key),
            offset,
            project_warning(UNTRUSTED_LSP),
        );
        layer.diagnostics.push(warning);
    }
}

/// A project file's warning in the active locale, by its en-US text, one
/// of the `PROJECT_*` constants or [`UNTRUSTED_LSP`], which tests compare
/// with.
pub(crate) fn project_warning(en_us: &str) -> String {
    use kiln_l10n::tr;
    match en_us {
        UNTRUSTED_LSP => tr!("config-project-lsp-untrusted"),
        PROJECT_THEME => tr!("config-project-theme-ignored"),
        PROJECT_FORMATTERS => tr!("config-project-formatters-ignored"),
        PROJECT_EXTENSIONS => tr!("config-project-extensions-ignored"),
        PROJECT_CHAT => tr!("config-project-chat-ignored"),
        PROJECT_AGENTS => tr!("config-project-agents-ignored"),
        PROJECT_PERMISSIONS_SET => tr!("config-agents-project-permissions-set"),
        PROJECT_DEBUG => tr!("config-project-debug-ignored"),
        PROJECT_TERMINAL_SHELL => tr!("config-project-terminal-shell-ignored"),
        PROJECT_VIM_USER_ONLY => tr!("config-project-vim-user-only"),
        PROJECT_ICON_THEME => tr!("config-project-icon-theme-ignored"),
        PROJECT_REMOTE => tr!("config-project-remote-ignored"),
        PROJECT_UPDATE_CHANNEL => tr!("config-project-update-channel-ignored"),
        PROJECT_UPDATE => tr!("config-project-update-ignored"),
        PROJECT_CLIPBOARD => tr!("config-project-clipboard-ignored"),
        PROJECT_EXPERIMENTAL => tr!("config-project-experimental-ignored"),
        _ => return en_us.to_owned(),
    }
    .to_string()
}

/// The warning for each `theme` key a project file sets, in en-US.
pub const PROJECT_THEME: &str =
    "theme settings in project files are ignored: the theme is the same in every window";

/// Drops a project layer's `theme` table, with a [`PROJECT_THEME`] warning
/// at each key it set (at `theme` itself if it isn't a table).
fn drop_theme(layer: &mut Layer) {
    drop_table(layer, "theme", PROJECT_THEME);
}

/// The warning for each `remote` key a project file sets, in en-US.
pub const PROJECT_REMOTE: &str = "remote settings in project files are ignored: a folder can't choose the server a connect uploads, the ports it forwards or how long a host holds your session";

/// Drops a project layer's `remote` table, with a [`PROJECT_REMOTE`] warning
/// at each key it set (at `remote` itself if it isn't a table). Design § 9:
/// all four are in user settings only.
fn drop_remote(layer: &mut Layer) {
    drop_table(layer, "remote", PROJECT_REMOTE);
}

/// Drops a project layer's `name` table, with a `message` warning at each
/// key it set (at `name` itself if it isn't a table).
fn drop_table(layer: &mut Layer, name: &str, message: &str) {
    let dropped: Vec<Vec<String>> = match layer.table.remove(name) {
        None => return,
        Some(toml::Value::Table(table)) => table.into_iter().map(|(key, _)| vec![key]).collect(),
        Some(_) => vec![Vec::new()],
    };
    let document = DeTable::parse(&layer.source).ok();
    for path in dropped {
        let offset = document
            .as_ref()
            .map_or(0, |document| key_offset(document.get_ref(), name, &path));
        let key = std::iter::once(name)
            .chain(path.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join(".");
        let warning = layer.diagnostic_at(
            Severity::Warning,
            Some(key),
            offset,
            project_warning(message),
        );
        layer.diagnostics.push(warning);
    }
}

/// The warning for each `formatters` entry a project file sets, in en-US.
pub const PROJECT_FORMATTERS: &str = "formatters in project files are ignored: a folder can't choose the program that formats its files";

/// Drops a project layer's `formatters` table, with a [`PROJECT_FORMATTERS`]
/// warning at each entry.
fn drop_formatters(layer: &mut Layer) {
    drop_table(layer, "formatters", PROJECT_FORMATTERS);
}

/// What is wrong with one `[formatters.<language>]` value, or `None`: the
/// key that is wrong (none for the entry) and the warning, for `language`.
fn formatter_problem(language: &str, entry: &toml::Value) -> Option<(&'static str, String)> {
    use kiln_l10n::tr;
    let toml::Value::Table(entry) = entry else {
        return Some((
            "",
            tr!("config-formatter-not-table", language = language).to_string(),
        ));
    };
    match entry.get("command") {
        Some(toml::Value::Array(words))
            if !words.is_empty() && words.iter().all(toml::Value::is_str) => {}
        Some(toml::Value::Array(words)) if words.is_empty() => {
            return Some((
                "command",
                tr!("config-formatter-command-empty", language = language).to_string(),
            ));
        }
        Some(_) => {
            return Some((
                "command",
                tr!("config-formatter-command-not-strings", language = language).to_string(),
            ));
        }
        None => {
            return Some((
                "command",
                tr!("config-formatter-command-missing", language = language).to_string(),
            ));
        }
    }
    if entry.get("stdin").is_some_and(|stdin| !stdin.is_bool()) {
        return Some((
            "stdin",
            tr!("config-formatter-stdin-not-bool", language = language).to_string(),
        ));
    }
    if entry
        .get("prefer")
        .is_some_and(|prefer| !matches!(prefer.as_str(), Some("external" | "lsp")))
    {
        return Some((
            "prefer",
            tr!("config-formatter-prefer-unknown", language = language).to_string(),
        ));
    }
    if entry.get("timeout_ms").is_some_and(|timeout| {
        !timeout
            .as_integer()
            .is_some_and(|ms| (1..=60000).contains(&ms))
    }) {
        return Some((
            "timeout_ms",
            tr!("config-formatter-timeout-out-of-range", language = language).to_string(),
        ));
    }
    None
}

/// Drops each `[formatters.<language>]` entry that is invalid, with a
/// warning naming its bad key, so the other languages' entries still apply.
fn drop_bad_formatters(layer: &mut Layer) {
    let mut problems: Vec<(Vec<String>, String)> = Vec::new();
    match layer.table.get_mut("formatters") {
        None => return,
        Some(toml::Value::Table(formatters)) => {
            formatters.retain(|language, entry| match formatter_problem(language, entry) {
                None => true,
                Some((field, message)) => {
                    let mut path: Vec<String> = vec![language.to_string()];
                    if !field.is_empty() {
                        path.push(field.to_owned());
                    }
                    problems.push((path, message));
                    false
                }
            });
        }
        Some(_) => {
            layer.table.remove("formatters");
            problems.push((
                Vec::new(),
                kiln_l10n::tr!("config-formatters-not-table").to_string(),
            ));
        }
    }
    let document = DeTable::parse(&layer.source).ok();
    for (path, message) in problems {
        let offset = document.as_ref().map_or(0, |document| {
            key_offset(document.get_ref(), "formatters", &path)
        });
        let key = std::iter::once("formatters")
            .chain(path.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join(".");
        let warning = layer.diagnostic_at(Severity::Warning, Some(key), offset, message);
        layer.diagnostics.push(warning);
    }
}

/// `files.associations`, as a diagnostic names it.
const ASSOCIATIONS_KEY: &str = "files.associations";

/// `files.user_entries`, as a diagnostic names it.
const USER_ENTRIES_KEY: &str = "files.user_entries";

/// `files.project_entries`, as a diagnostic names it.
const PROJECT_ENTRIES_KEY: &str = "files.project_entries";

/// Drops each `files.associations` entry whose value isn't a language's
/// name (a string, not empty), with a warning at it, so the others still
/// apply; a value that isn't a table goes the same way. Whether a pattern
/// is a glob and a language is there, the host checks: a grammar may be
/// installed after the file loads. Then lists the rest, in the file's
/// order, as `files.user_entries`: a table's keys come sorted, and the
/// order breaks ties.
fn drop_bad_associations(layer: &mut Layer) {
    let Some(toml::Value::Table(files)) = layer.table.get_mut("files") else {
        return;
    };
    let mut problems: Vec<(Vec<String>, String)> = Vec::new();
    let key = |rest: &[&str]| -> Vec<String> {
        ["files", "associations"]
            .iter()
            .chain(rest)
            .map(|key| key.to_string())
            .collect()
    };
    match files.get_mut("associations") {
        None => return,
        Some(toml::Value::Table(associations)) => {
            associations.retain(|pattern, language| {
                let good = language.as_str().is_some_and(|name| !name.is_empty());
                if !good {
                    let message = kiln_l10n::tr!(
                        "config-association-not-language",
                        pattern = pattern.to_owned()
                    );
                    problems.push((key(&[pattern]), message.to_string()));
                }
                good
            });
        }
        Some(_) => {
            files.remove("associations");
            let message = kiln_l10n::tr!("config-associations-not-table");
            problems.push((key(&[]), message.to_string()));
        }
    }
    for (path, message) in problems {
        let warning = layer.value_diagnostic(Severity::Warning, &path, message);
        layer.diagnostics.push(warning);
    }
    let Some(toml::Value::Table(files)) = layer.table.get("files") else {
        return;
    };
    let Some(toml::Value::Table(associations)) = files.get("associations") else {
        return;
    };
    let mut ordered: Vec<(Option<usize>, &String, &toml::Value)> = (associations.iter())
        .map(|(pattern, language)| (layer.key_offset(&key(&[pattern])), pattern, language))
        .collect();
    // Stable, and a key not found (none should be) goes last.
    ordered.sort_by_key(|&(offset, _, _)| offset.unwrap_or(usize::MAX));
    let entries: Vec<toml::Value> = (ordered.into_iter())
        .map(|(_, pattern, language)| {
            toml::Value::Array(vec![toml::Value::String(pattern.clone()), language.clone()])
        })
        .collect();
    if let Some(toml::Value::Table(files)) = layer.table.get_mut("files") {
        files.insert("user_entries".into(), toml::Value::Array(entries));
    }
}

/// Drops `files.<name>`, `user_entries` or `project_entries`, from any
/// layer, with a warning: only [`drop_bad_associations`] and
/// [`move_project_entries`] fill them, from a file's own
/// `files.associations`, so a file can't pass its patterns off as
/// another's.
fn drop_entries(layer: &mut Layer, name: &str) {
    let Some(toml::Value::Table(files)) = layer.table.get_mut("files") else {
        return;
    };
    if files.remove(name).is_none() {
        return;
    }
    let path = ["files".to_owned(), name.to_owned()];
    let message = kiln_l10n::tr!("config-files-entries-set", key = path.join(".")).to_string();
    let warning = layer.key_diagnostic(Severity::Warning, &path, message);
    layer.diagnostics.push(warning);
}

/// Moves a project layer's `files.user_entries` to
/// `files.project_entries`, so its patterns can come before the user's
/// and the user's own stay whole: merged, `files.associations` has both
/// files' patterns, the project's replacing the user's that are the same.
fn move_project_entries(layer: &mut Layer) {
    let Some(toml::Value::Table(files)) = layer.table.get_mut("files") else {
        return;
    };
    if let Some(entries) = files.remove("user_entries") {
        files.insert("project_entries".into(), entries);
    }
}

/// `remote.ports`, as a diagnostic names it.
const REMOTE_PORTS_KEY: &str = "remote.ports";

/// Drops each `remote.ports` entry that isn't a port (1 to 65535) or a
/// `"<host>:<local>"` pair of them, with a warning at it, so the entry is
/// ignored rather than the file rejected. The schema describes both forms,
/// but a bad one inside the array goes unreported, so this is what refuses
/// it.
fn drop_bad_ports(layer: &mut Layer) {
    let Some(toml::Value::Table(remote)) = layer.table.get_mut("remote") else {
        return;
    };
    let mut problems: Vec<String> = Vec::new();
    match remote.get_mut("ports") {
        None => return,
        Some(toml::Value::Array(ports)) => {
            ports.retain(|port| match PortForward::from_toml(port) {
                Ok(_) => true,
                Err(problem) => {
                    problems.push(problem);
                    false
                }
            });
        }
        Some(_) => {
            remote.remove("ports");
            problems.push(kiln_l10n::tr!("config-remote-ports-not-array").to_string());
        }
    }
    if problems.is_empty() {
        return;
    }
    let document = DeTable::parse(&layer.source).ok();
    let offset = document.as_ref().map_or(0, |document| {
        key_offset(document.get_ref(), "remote", &["ports".to_owned()])
    });
    for message in problems {
        let warning = layer.diagnostic_at(
            Severity::Warning,
            Some(REMOTE_PORTS_KEY.into()),
            offset,
            message,
        );
        layer.diagnostics.push(warning);
    }
}

/// `lsp.python_server`, as a diagnostic names it.
const PYTHON_SERVER_KEY: &str = "lsp.python_server";

/// Drops an `lsp.python_server` that isn't one of [`PythonServer`]'s
/// values, with a warning at it, so it's unset (and the default applies)
/// rather than the file rejected.
fn drop_bad_python_server(layer: &mut Layer) {
    let Some(toml::Value::Table(lsp)) = layer.table.get_mut("lsp") else {
        return;
    };
    let Some(value) = lsp.get("python_server") else {
        return;
    };
    let known = value.as_str().is_some_and(|value| {
        PythonServer::ALL
            .iter()
            .any(|server| server.name() == value)
    });
    if known {
        return;
    }
    let message =
        kiln_l10n::tr!("config-python-server-unknown", value = value.to_string()).to_string();
    lsp.remove("python_server");
    let document = DeTable::parse(&layer.source).ok();
    let offset = document.as_ref().map_or(0, |document| {
        key_offset(document.get_ref(), "lsp", &["python_server".to_owned()])
    });
    let warning = layer.diagnostic_at(
        Severity::Warning,
        Some(PYTHON_SERVER_KEY.into()),
        offset,
        message,
    );
    layer.diagnostics.push(warning);
}

/// `editor.spell_check_scopes`, as a diagnostic names it.
const SPELL_SCOPES_KEY: &str = "editor.spell_check_scopes";

/// What's wrong with a `spell_check_scopes` entry, or `None` for a scope.
fn spell_scope_problem(scope: &toml::Value) -> Option<String> {
    if matches!(scope.as_str(), Some("comments" | "strings" | "text")) {
        return None;
    }
    Some(kiln_l10n::tr!("config-spell-scope-unknown", scope = scope.to_string()).to_string())
}

/// Drops each `editor.spell_check_scopes` entry that isn't a scope, with a
/// warning at it, so the valid ones still apply; a value that isn't a list
/// goes the same way, leaving the default.
fn drop_bad_spell_scopes(layer: &mut Layer) {
    let Some(toml::Value::Table(editor)) = layer.table.get_mut("editor") else {
        return;
    };
    // Each problem, with the entry it's about: `None` for the whole value.
    let mut problems: Vec<(Option<usize>, String)> = Vec::new();
    match editor.get_mut("spell_check_scopes") {
        None => return,
        Some(toml::Value::Array(scopes)) => {
            let mut index = 0;
            scopes.retain(|scope| {
                let problem = spell_scope_problem(scope);
                let keep = problem.is_none();
                problems.extend(problem.map(|problem| (Some(index), problem)));
                index += 1;
                keep
            });
        }
        Some(_) => {
            editor.remove("spell_check_scopes");
            problems.push((
                None,
                kiln_l10n::tr!("config-spell-scopes-not-list").to_string(),
            ));
        }
    }
    let document = DeTable::parse(&layer.source).ok();
    for (index, message) in problems {
        let offset = document
            .as_ref()
            .map_or(0, |document| spell_scope_offset(document.get_ref(), index));
        let warning = layer.diagnostic_at(
            Severity::Warning,
            Some(SPELL_SCOPES_KEY.into()),
            offset,
            message,
        );
        layer.diagnostics.push(warning);
    }
}

/// Where `spell_check_scopes` entry `index` is in the source, or the key if
/// `index` is `None`.
fn spell_scope_offset(document: &DeTable<'_>, index: Option<usize>) -> usize {
    let key = ["spell_check_scopes".to_owned()];
    let at_key = key_offset(document, "editor", &key);
    let scopes = document
        .iter()
        .find(|(name, _)| name.get_ref() == "editor")
        .and_then(|(_, editor)| match editor.get_ref() {
            DeValue::Table(editor) => editor
                .iter()
                .find(|(name, _)| name.get_ref() == key[0].as_str()),
            _ => None,
        });
    match (scopes.map(|(_, value)| value.get_ref()), index) {
        (Some(DeValue::Array(scopes)), Some(index)) => {
            scopes.get(index).map_or(at_key, |scope| scope.span().start)
        }
        _ => at_key,
    }
}

/// The warning for each `extensions` key a project file sets, in en-US.
pub const PROJECT_EXTENSIONS: &str =
    "extensions settings in project files are ignored: they're your own, in every window";

/// Drops a project layer's `extensions` table, with a [`PROJECT_EXTENSIONS`]
/// warning at each key it set (at `extensions` itself if it isn't a table).
fn drop_extensions(layer: &mut Layer) {
    drop_table(layer, "extensions", PROJECT_EXTENSIONS);
}

/// Checks each `[extensions.plugin_limits."<id>"]` value: one that isn't
/// valid is dropped with a warning, one past what the host allows is
/// lowered to it with a warning, so the plugin still runs. An ID no plugin
/// has is kept. A project layer's table is dropped by [`drop_extensions`].
fn clamp_plugin_limits(layer: &mut Layer) {
    clamp_plugin_limits_to(layer, host_background_memory_ceiling());
}

/// [`clamp_plugin_limits`], with `memory_ceiling` as a computer's most for
/// one background job's memory.
fn clamp_plugin_limits_to(layer: &mut Layer, memory_ceiling: u64) {
    use kiln_l10n::tr;
    let Some(toml::Value::Table(extensions)) = layer.table.get_mut("extensions") else {
        return;
    };
    let Some(toml::Value::Table(plugins)) = extensions.get_mut("plugin_limits") else {
        return;
    };
    // (id, key, message)
    let mut problems: Vec<(String, String, String)> = Vec::new();
    for (id, entry) in plugins.iter_mut() {
        let toml::Value::Table(entry) = entry else {
            continue;
        };
        let mut check = |key: &str,
                         entry: &mut toml::Table,
                         parse: &dyn Fn(&toml::Value) -> Option<u64>,
                         range: (u64, u64),
                         show: &dyn Fn(u64) -> String| {
            let Some(value) = entry.get(key) else { return };
            let Some(got) = parse(value) else {
                entry.remove(key);
                problems.push((
                    id.clone(),
                    key.to_owned(),
                    tr!(
                        "config-plugin-limit-invalid",
                        key = key,
                        example = show(range.1)
                    )
                    .to_string(),
                ));
                return;
            };
            let (min, max) = range;
            if got < min || got > max {
                let to = got.clamp(min, max);
                let shown = show(to);
                entry.insert(
                    key.to_owned(),
                    if key == "call_deadline_ms" {
                        toml::Value::Integer(to as i64)
                    } else {
                        toml::Value::String(shown.clone())
                    },
                );
                problems.push((
                    id.clone(),
                    key.to_owned(),
                    tr!("config-plugin-limit-clamped", key = key, limit = shown).to_string(),
                ));
            }
        };
        let size = |value: &toml::Value| value.as_str().and_then(parse_plugin_size);
        let wall = |value: &toml::Value| value.as_str().and_then(parse_plugin_wall_secs);
        let millis = |value: &toml::Value| value.as_integer().and_then(|ms| u64::try_from(ms).ok());
        let mib = |bytes: u64| {
            if bytes.is_multiple_of(1 << 20) {
                format!("{}{}", bytes >> 20, kiln_l10n::verbatim!("MiB"))
            } else {
                format!("{}{}", bytes.div_ceil(1 << 10), kiln_l10n::verbatim!("KiB"))
            }
        };
        check(
            "background_memory",
            entry,
            &size,
            (PLUGIN_BACKGROUND_MEMORY_MIN, memory_ceiling),
            &mib,
        );
        check(
            "background_wall",
            entry,
            &wall,
            (1, PLUGIN_BACKGROUND_WALL_MAX_SECS),
            &|secs| format!("{secs}s"),
        );
        check("background_data", entry, &size, (0, PLUGIN_DATA_MAX), &mib);
        check(
            "call_deadline_ms",
            entry,
            &millis,
            (
                *PLUGIN_CALL_DEADLINE_MS.start(),
                *PLUGIN_CALL_DEADLINE_MS.end(),
            ),
            &|ms| ms.to_string(),
        );
        check(
            "memory",
            entry,
            &size,
            (PLUGIN_MEMORY_MIN, PLUGIN_MEMORY_MAX),
            &mib,
        );
    }
    let document = DeTable::parse(&layer.source).ok();
    for (id, key, message) in problems {
        let offset = document.as_ref().map_or(0, |document| {
            key_offset(
                document.get_ref(),
                "extensions",
                &["plugin_limits".to_owned(), id.clone(), key.clone()],
            )
        });
        let warning = layer.diagnostic_at(
            Severity::Warning,
            Some(format!(
                "{}.\"{id}\".{key}",
                kiln_l10n::verbatim!("extensions.plugin_limits")
            )),
            offset,
            message,
        );
        layer.diagnostics.push(warning);
    }
}

/// The warning for a project file's `[chat]` table, in en-US.
pub const PROJECT_CHAT: &str =
    "A project's settings can't set `chat`; set it in your own settings.toml";

/// Drops a project layer's `chat` table, with one [`PROJECT_CHAT`] warning at
/// the table.
fn drop_chat(layer: &mut Layer) {
    if layer.table.remove("chat").is_none() {
        return;
    }
    let offset = DeTable::parse(&layer.source)
        .ok()
        .map_or(0, |document| key_offset(document.get_ref(), "chat", &[]));
    let warning = layer.diagnostic_at(
        Severity::Warning,
        Some("chat".into()),
        offset,
        project_warning(PROJECT_CHAT),
    );
    layer.diagnostics.push(warning);
}

/// The warning for each `terminal.shell`, `terminal.shell_args`,
/// `terminal.profiles`, `terminal.default_profile` and `terminal.clipboard_write` a project file sets,
/// in en-US.
pub const PROJECT_TERMINAL_SHELL: &str = "terminal.shell, terminal.shell_args, terminal.profiles, terminal.default_profile and terminal.clipboard_write in project files are ignored: a folder can't choose the program its terminal runs";

/// The `terminal` keys a project file may not set: [`PROJECT_TERMINAL_SHELL`]'s.
pub(crate) const TERMINAL_USER_ONLY: [&str; 5] = [
    "shell",
    "shell_args",
    "profiles",
    "default_profile",
    "clipboard_write",
];

/// Drops a project layer's `terminal.shell`, `terminal.shell_args`,
/// `terminal.profiles`, `terminal.default_profile` and `terminal.clipboard_write`, with
/// a [`PROJECT_TERMINAL_SHELL`] warning at each; its other `terminal` keys stay.
fn drop_terminal_shell(layer: &mut Layer) {
    let Some(toml::Value::Table(terminal)) = layer.table.get_mut("terminal") else {
        return;
    };
    let dropped: Vec<&str> = TERMINAL_USER_ONLY
        .into_iter()
        .filter(|key| terminal.remove(*key).is_some())
        .collect();
    let document = DeTable::parse(&layer.source).ok();
    for key in dropped {
        let offset = document.as_ref().map_or(0, |document| {
            key_offset(document.get_ref(), "terminal", &[key.to_owned()])
        });
        let warning = layer.diagnostic_at(
            Severity::Warning,
            Some(["terminal", key].join(".")),
            offset,
            project_warning(PROJECT_TERMINAL_SHELL),
        );
        layer.diagnostics.push(warning);
    }
}

/// The warning for each `vim.shell` and `vim.remap` a project file sets, in
/// en-US.
pub const PROJECT_VIM_USER_ONLY: &str = "vim.shell and vim.remap in project files are ignored: a folder can't choose the program ! runs or type keys as you";

/// Drops a project layer's `vim.shell` and `vim.remap`, with a
/// [`PROJECT_VIM_USER_ONLY`] warning at each; its other `vim` keys stay.
fn drop_vim_user_only(layer: &mut Layer) {
    let Some(toml::Value::Table(vim)) = layer.table.get_mut("vim") else {
        return;
    };
    let dropped: Vec<&str> = ["shell", "remap"]
        .into_iter()
        .filter(|key| vim.remove(*key).is_some())
        .collect();
    let document = DeTable::parse(&layer.source).ok();
    for key in dropped {
        let offset = document.as_ref().map_or(0, |document| {
            key_offset(document.get_ref(), "vim", &[key.to_owned()])
        });
        let warning = layer.diagnostic_at(
            Severity::Warning,
            Some(["vim", key].join(".")),
            offset,
            project_warning(PROJECT_VIM_USER_ONLY),
        );
        layer.diagnostics.push(warning);
    }
}

/// The warning for a `workbench.icon_theme` a project file sets, in en-US.
pub const PROJECT_ICON_THEME: &str =
    "workbench.icon_theme in project files is ignored: the icons are the same in every window";

/// The warning for a `workbench.notifications` a project file sets.
pub fn project_notifications_warning() -> String {
    kiln_l10n::tr!("config-project-notifications-ignored").to_string()
}

/// The warning for an `update.channel` a project file sets, in en-US.
pub const PROJECT_UPDATE_CHANNEL: &str =
    "update.channel in project files is ignored: the release channel is the same in every window";

/// The warning for each other `update` key a project file sets, in en-US.
pub const PROJECT_UPDATE: &str =
    "update settings in project files are ignored: a folder can't switch off your update checks";

/// Drops a project layer's whole `update` table: a [`PROJECT_UPDATE_CHANNEL`]
/// warning at `update.channel` and a [`PROJECT_UPDATE`] warning at each other
/// key it set.
fn drop_update(layer: &mut Layer) {
    let Some(toml::Value::Table(update)) = layer.table.get_mut("update") else {
        return drop_table(layer, "update", PROJECT_UPDATE);
    };
    if update.remove("channel").is_some() {
        let offset = DeTable::parse(&layer.source).ok().map_or(0, |document| {
            key_offset(document.get_ref(), "update", &["channel".to_owned()])
        });
        let warning = layer.diagnostic_at(
            Severity::Warning,
            Some("update.channel".into()),
            offset,
            project_warning(PROJECT_UPDATE_CHANNEL),
        );
        layer.diagnostics.push(warning);
    }
    drop_table(layer, "update", PROJECT_UPDATE);
}

/// The warning for each `clipboard` key a project file sets, in en-US.
pub const PROJECT_CLIPBOARD: &str = "clipboard settings in project files are ignored: a folder can't choose what your clipboard history keeps";

/// Drops a project layer's `clipboard` table, with a [`PROJECT_CLIPBOARD`]
/// warning at each key it set (at `clipboard` itself if it isn't a table).
fn drop_clipboard(layer: &mut Layer) {
    drop_table(layer, "clipboard", PROJECT_CLIPBOARD);
}

/// The warning for each `experimental` key a project file sets, in en-US.
pub const PROJECT_EXPERIMENTAL: &str = "experimental settings in project files are ignored: a folder can't choose which features you try";

/// Drops a project layer's `experimental` table, with a
/// [`PROJECT_EXPERIMENTAL`] warning at each key it set.
fn drop_experimental(layer: &mut Layer) {
    drop_table(layer, "experimental", PROJECT_EXPERIMENTAL);
}

/// The warning for a `workbench.locale` a project file sets.
pub fn project_locale_warning() -> String {
    kiln_l10n::tr!("config-project-locale-ignored").to_string()
}

/// Drops a project layer's `workbench.icon_theme` and `workbench.locale`,
/// each with its warning ([`PROJECT_ICON_THEME`],
/// [`project_locale_warning`]); its other `workbench` keys stay.
fn drop_workbench_user_only(layer: &mut Layer) {
    let Some(toml::Value::Table(workbench)) = layer.table.get_mut("workbench") else {
        return;
    };
    let dropped: Vec<&str> = ["icon_theme", "locale", "notifications"]
        .into_iter()
        .filter(|key| workbench.remove(*key).is_some())
        .collect();
    if dropped.is_empty() {
        return;
    }
    let document = DeTable::parse(&layer.source).ok();
    for key in dropped {
        let offset = document.as_ref().map_or(0, |document| {
            key_offset(document.get_ref(), "workbench", &[key.to_owned()])
        });
        let message = match key {
            "icon_theme" => project_warning(PROJECT_ICON_THEME),
            "notifications" => project_notifications_warning(),
            _ => project_locale_warning(),
        };
        let warning = layer.diagnostic_at(
            Severity::Warning,
            Some(["workbench", key].join(".")),
            offset,
            message,
        );
        layer.diagnostics.push(warning);
    }
}

#[cfg(test)]
#[path = "settings_python_env_tests.rs"]
mod python_env_tests;

/// Where the key at `first` then `rest` is in the source, or where the
/// deepest of its tables found is.
pub(crate) fn key_offset(table: &DeTable<'_>, first: &str, rest: &[String]) -> usize {
    let mut table = table;
    let mut offset = 0;
    for key in std::iter::once(first).chain(rest.iter().map(String::as_str)) {
        let Some((found, value)) = table.iter().find(|(name, _)| name.get_ref() == key) else {
            break;
        };
        offset = found.span().start;
        match value.get_ref() {
            DeValue::Table(inner) => table = inner,
            _ => break,
        }
    }
    offset
}

/// The `[plugins."<id>"]` table of a settings file's `text`: a plugin's own keys, which its
/// manifest's schema checks (kiln-plugin's `settings`). Empty when the text isn't TOML or has
/// no such table.
pub fn plugin_table(text: &str, id: &str) -> toml::Table {
    let Ok(file) = text.parse::<toml::Table>() else {
        return toml::Table::new();
    };
    match file.get("plugins").and_then(|plugins| plugins.get(id)) {
        Some(toml::Value::Table(table)) => table.clone(),
        _ => toml::Table::new(),
    }
}

#[cfg(test)]
mod plugin_limit_ceiling_tests {
    use super::*;

    #[test]
    fn background_memory_ceiling_follows_the_ram() {
        assert_eq!(background_memory_ceiling(64 << 30), 2 << 30);
        assert_eq!(background_memory_ceiling(8 << 30), 2 << 30);
        assert_eq!(background_memory_ceiling(4 << 30), 1 << 30);
        assert_eq!(background_memory_ceiling(2 << 30), 512 << 20);
    }

    #[test]
    fn a_low_ram_ceiling_lowers_the_stored_memory_with_a_diagnostic() {
        let source = "[extensions.plugin_limits.\"acme.cargo\"]\nbackground_memory = \"2GiB\"\n";
        let mut layer =
            kiln_core::layers::parse_layer(std::path::Path::new("s.toml"), source.into());
        clamp_plugin_limits_to(&mut layer, background_memory_ceiling(4 << 30));
        let stored = layer.table["extensions"]["plugin_limits"]["acme.cargo"]["background_memory"]
            .as_str()
            .unwrap();
        assert_eq!(stored, "1024MiB");
        assert_eq!(layer.diagnostics.len(), 1, "{:?}", layer.diagnostics);
        let diagnostic = &layer.diagnostics[0];
        assert_eq!(diagnostic.severity, Severity::Warning);
        assert_eq!(
            diagnostic.key.as_deref(),
            Some("extensions.plugin_limits.\"acme.cargo\".background_memory")
        );
        assert!(
            diagnostic.message.contains("1024MiB"),
            "{}",
            diagnostic.message
        );
    }
}
