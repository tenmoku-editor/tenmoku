// SPDX-License-Identifier: Apache-2.0

//! Paths: a first-party plugin that reads the relative paths written in string literals. It
//! completes them from the filesystem (resolving an item adds the file's details), goes to the
//! file one names, and shows each named file's size as an inlay hint (resolving the hint adds its
//! exact size). It asks for `language`, `buffer.read` and `fs.read:workspace` only: it writes
//! nothing, and reads nothing outside the open folders.
//!
//! The reading of literals is [`paths_core`], which has no host; this file is its calls, over the
//! WASI preopens, and the plugin's two settings.

mod paths_core;

use paths_core::{Files, Found};

wit_bindgen::generate!({
    // The editor's world, with the language handler a plugin with `language` exports.
    inline: "
        package tenmoku:paths;

        world paths {
            include fastedit:editor/editor-extension@1.1.0;
            export fastedit:editor/language-handler@1.1.0;
        }
    ",
    // kiln:extension is read from its one copy, as the host's bindgen reads it.
    path: ["../../../kiln/crates/kiln-plugin/wit", "../../../crates/fe-plugin/wit"],
    world: "tenmoku:paths/paths",
    generate_all,
});

use exports::fastedit::editor::language_handler as handler;
use fastedit::editor::buffer;
use fastedit::editor::language::{
    self, At, CodeAction, CompletionItem, CompletionKind, CompletionList, Features, HintKind,
    HoverText, InlayHint, Location, LocationKind, Position, Provider, Replace, Signatures, Symbol,
    WorkspaceSymbol,
};
use kiln::extension::events::{self, Event, EventKinds};
use kiln::extension::log::{Level, log};
use kiln::extension::settings;
use kiln::extension::types::{Diagnostic, Range};

/// The one provider the plugin registers.
const PROVIDER: &str = "paths";

/// The plugin's preopens: the open folders, at their guest paths.
struct Disk;

impl Files for Disk {
    fn stat(&self, path: &str) -> Option<Found> {
        let metadata = std::fs::metadata(path).ok()?;
        if metadata.is_dir() {
            Some(Found::Folder)
        } else if metadata.is_file() {
            Some(Found::File {
                size: metadata.len(),
            })
        } else {
            None
        }
    }

    fn link(&self, path: &str) -> Option<String> {
        std::fs::read_link(path)
            .ok()?
            .into_os_string()
            .into_string()
            .ok()
    }

    fn list(&self, path: &str) -> Vec<(String, bool)> {
        let Ok(entries) = std::fs::read_dir(path) else {
            return Vec::new();
        };
        entries
            .filter_map(|entry| {
                let entry = entry.ok()?;
                let kind = entry.file_type().ok()?;
                // A link is what it leads to, if that is inside the folders.
                let folder = if kind.is_symlink() {
                    std::fs::metadata(entry.path()).ok()?.is_dir()
                } else {
                    kind.is_dir()
                };
                Some((entry.file_name().into_string().ok()?, folder))
            })
            .collect()
    }
}

/// A buffer's text at the version asked about, with the file and language it is: none once the
/// buffer has moved on, or for one with no file.
struct Document {
    text: String,
    path: String,
    language: String,
}

fn document(id: u64, version: u64) -> Result<Option<Document>, Error> {
    let snapshot = buffer::read(id, None)?;
    if snapshot.version != version {
        return Ok(None);
    }
    Ok(snapshot.path.map(|path| Document {
        text: snapshot.text,
        path,
        language: snapshot.language.unwrap_or_default(),
    }))
}

/// The document at `at`, and the offset there.
fn at(at: At) -> Result<Option<(Document, usize)>, Error> {
    let offset = usize::try_from(at.offset)
        .map_err(|_| Error::InvalidArgument("offset out of range".to_owned()))?;
    Ok(document(at.buffer, at.version)?.map(|document| (document, offset)))
}

/// The strings of setting `key`.
fn strings(settings: &serde_json::Value, key: &str) -> Vec<String> {
    (settings[key].as_array().into_iter().flatten())
        .filter_map(|value| value.as_str().map(str::to_owned))
        .collect()
}

/// Registers the provider as the settings say now, replacing it if it is registered.
fn register() -> Result<(), Error> {
    let settings: serde_json::Value = serde_json::from_str(&settings::get(None)?)
        .map_err(|error| Error::Failed(error.to_string()))?;
    language::register(
        PROVIDER,
        &Provider {
            languages: strings(&settings, "languages"),
            features: Features::COMPLETION | Features::DEFINITION | Features::INLAY_HINTS,
            completion_triggers: strings(&settings, "trigger_characters"),
            signature_triggers: Vec::new(),
            resolves_completions: true,
        },
    )
}

fn item(entry: paths_core::Entry) -> CompletionItem {
    CompletionItem {
        kind: if entry.folder {
            CompletionKind::Folder
        } else {
            CompletionKind::File
        },
        detail: None,
        documentation: None,
        // The editor filters by the word before the caret, which `insert` finishes.
        filter_text: Some(entry.insert.clone()),
        // Folders first.
        sort_text: Some(format!("{}{}", u8::from(!entry.folder), entry.name)),
        text: entry.insert,
        replace: Replace::Word,
        additional_edits: Vec::new(),
        snippet: false,
        commit_characters: Vec::new(),
        command: None,
        data: Some(entry.path),
        label: entry.name,
    }
}

/// `path` as a Markdown code span, whatever backticks it holds.
fn code(path: &str) -> String {
    let longest = path.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest + 1);
    let pad = if longest > 0 { " " } else { "" };
    format!("{fence}{pad}{path}{pad}{fence}")
}

struct Plugin;

impl Guest for Plugin {
    fn init() -> Result<(), Error> {
        events::subscribe(EventKinds::CONFIG_RELOADED)?;
        register()
    }

    fn shutdown() {}
}

impl exports::kiln::extension::command_handler::Guest for Plugin {
    fn run_command(id: String, _args: String) -> Result<(), Error> {
        Err(Error::NotFound(id))
    }
}

impl exports::kiln::extension::event_handler::Guest for Plugin {
    fn handle_events(events: Vec<Event>) {
        let reload =
            (events.iter()).any(|event| matches!(event, Event::ConfigReloaded | Event::Lagged(_)));
        if reload && let Err(error) = register() {
            log(
                Level::Warn,
                &format!("the settings weren't applied: {error:?}"),
            );
        }
    }
}

impl handler::Guest for Plugin {
    fn complete(
        _provider: String,
        position: At,
        _trigger: Option<String>,
    ) -> Result<CompletionList, Error> {
        let (entries, more) = match at(position)? {
            Some((document, offset)) => paths_core::complete(
                &Disk,
                &document.path,
                &document.text,
                offset,
                &document.language,
            ),
            None => (Vec::new(), false),
        };
        Ok(CompletionList {
            incomplete: more,
            items: entries.into_iter().map(item).collect(),
        })
    }

    fn resolve_completion(
        _provider: String,
        mut item: CompletionItem,
    ) -> Result<CompletionItem, Error> {
        let Some(path) = item.data.as_deref() else {
            return Ok(item);
        };
        let detail = match Disk.stat(path) {
            Some(Found::File { size }) => format!("File, {}", paths_core::size(size)),
            Some(Found::Folder) => match Disk.list(path).len() {
                1 => "Folder, 1 entry".to_owned(),
                count => format!("Folder, {count} entries"),
            },
            None => return Err(Error::NotFound(path.to_owned())),
        };
        item.documentation = Some(code(path));
        item.detail = Some(detail);
        Ok(item)
    }

    fn locations(
        _provider: String,
        kind: LocationKind,
        position: At,
    ) -> Result<Vec<Location>, Error> {
        if kind != LocationKind::Definition {
            return Ok(Vec::new());
        }
        let found = at(position)?.and_then(|(document, offset)| {
            paths_core::definition(
                &Disk,
                &document.path,
                &document.text,
                offset,
                &document.language,
            )
        });
        let start = Position { line: 0, byte: 0 };
        Ok((found.into_iter())
            .map(|path| Location {
                path,
                start,
                end: start,
            })
            .collect())
    }

    fn inlay_hints(
        _provider: String,
        id: u64,
        version: u64,
        range: Range,
    ) -> Result<Vec<InlayHint>, Error> {
        let Some(document) = document(id, version)? else {
            return Ok(Vec::new());
        };
        let range = range.start as usize..range.end as usize;
        let found = paths_core::sizes(
            &Disk,
            &document.path,
            &document.text,
            range,
            &document.language,
        );
        Ok((found.into_iter())
            .map(|found| InlayHint {
                offset: found.offset as u64,
                label: paths_core::size(found.size),
                kind: HintKind::Other,
                tooltip: None,
                pad_left: true,
                pad_right: false,
                data: Some(found.path),
            })
            .collect())
    }

    fn resolve_inlay_hint(_provider: String, mut hint: InlayHint) -> Result<InlayHint, Error> {
        let Some(path) = hint.data.as_deref() else {
            return Ok(hint);
        };
        let Some(Found::File { size }) = Disk.stat(path) else {
            return Err(Error::NotFound(path.to_owned()));
        };
        let bytes = if size == 1 { "byte" } else { "bytes" };
        hint.label = paths_core::size(size);
        hint.tooltip = Some(format!("{}\n\n{size} {bytes}", code(path)));
        Ok(hint)
    }

    fn hover(_provider: String, _at: At) -> Result<Option<HoverText>, Error> {
        Ok(None)
    }

    fn signature_help(
        _provider: String,
        _at: At,
        _trigger: Option<String>,
    ) -> Result<Option<Signatures>, Error> {
        Ok(None)
    }

    fn document_symbols(_provider: String, _id: u64, _version: u64) -> Result<Vec<Symbol>, Error> {
        Ok(Vec::new())
    }

    fn workspace_symbols(
        _provider: String,
        _root: String,
        _query: String,
    ) -> Result<Vec<WorkspaceSymbol>, Error> {
        Ok(Vec::new())
    }

    fn code_actions(
        _provider: String,
        _id: u64,
        _version: u64,
        _range: Range,
        _diagnostics: Vec<Diagnostic>,
    ) -> Result<Vec<CodeAction>, Error> {
        Ok(Vec::new())
    }

    fn resolve_code_action(_provider: String, action: CodeAction) -> Result<CodeAction, Error> {
        Ok(action)
    }
}

export!(Plugin);
