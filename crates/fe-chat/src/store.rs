//! A folder's chats on disk (the record's § 11): one `<id>.json` each,
//! written atomically, kept until deleted.
//!
//! A file holds one of two kinds of chat ([`ChatKind`]): an API chat's
//! [`Conversation`], or, with `"kind": "acp"`, a Claude Agent chat's
//! [`AcpChat`] (the AI agents record, § 5 "Persistence and resume"). A file
//! with no `kind` is an API chat, as every file written before Claude Agent
//! is.

use kiln_l10n::tr;
use std::fmt;
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Attachment, ChatId, Conversation, TurnState};

/// The file format's version.
const VERSION: u64 = 1;

/// A chat as listed: enough to show it and pick it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatSummary {
    pub id: ChatId,
    pub title: String,
    /// The file's modified time.
    pub updated: SystemTime,
    pub kind: ChatKind,
}

/// Which agent a chat talks to, fixed at its first send.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatKind {
    /// Claude over the API, with the chat's own history.
    #[default]
    Api,
    /// Claude Agent over ACP: the adapter keeps the history.
    Acp,
}

/// A Claude Agent chat as saved: where its session and lane are, and its
/// transcript as it was shown. Nothing is ever sent from the transcript:
/// reopening loads the session from the adapter, whose replay replaces it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AcpChat {
    pub id: ChatId,
    /// The agent: its lanes', proposals' and audit lines' agent id.
    pub agent: String,
    /// The ACP session id.
    pub session: String,
    /// The number of its worktree lane.
    pub lane: u32,
    pub worktree: PathBuf,
    pub title: String,
    pub transcript: Vec<AcpTurn>,
}

/// One turn of a Claude Agent chat's transcript, as it was shown.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AcpTurn {
    /// What the user typed.
    pub prompt: String,
    /// What was attached, for the chips.
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    /// The agent's thinking, its chunks joined.
    #[serde(default)]
    pub thinking: String,
    /// The agent's reply, its chunks joined.
    #[serde(default)]
    pub reply: String,
    /// How it ended; one still running when saved is saved stopped.
    pub state: TurnState,
    /// Whether it ended at the token limit.
    #[serde(default)]
    pub cut_off: bool,
    /// Its tool calls, each with its updates merged in, in the order
    /// called: ACP's `ToolCall` JSON, which the host renders as rows.
    #[serde(default)]
    pub tool_calls: Vec<Value>,
    /// Its plan as last sent: ACP's `Plan` JSON.
    #[serde(default)]
    pub plan: Option<Value>,
}

/// A chat file's contents, of either kind.
#[derive(Clone, Debug, PartialEq)]
pub enum ChatRecord {
    Api(Conversation),
    Acp(AcpChat),
}

impl ChatRecord {
    pub fn id(&self) -> ChatId {
        match self {
            ChatRecord::Api(conversation) => conversation.id,
            ChatRecord::Acp(chat) => chat.id,
        }
    }

    pub fn title(&self) -> &str {
        match self {
            ChatRecord::Api(conversation) => &conversation.title,
            ChatRecord::Acp(chat) => &chat.title,
        }
    }

    pub fn kind(&self) -> ChatKind {
        match self {
            ChatRecord::Api(_) => ChatKind::Api,
            ChatRecord::Acp(_) => ChatKind::Acp,
        }
    }
}

/// Why a chat couldn't be saved, loaded or deleted.
#[derive(Debug)]
pub enum StoreError {
    Io {
        path: PathBuf,
        error: io::Error,
    },
    /// The file isn't a chat this version reads.
    Unreadable {
        path: PathBuf,
        reason: String,
    },
    /// A compare-and-swap save found the file at another revision than the
    /// one the saved chat was derived from: it was written meanwhile.
    Diverged {
        path: PathBuf,
        current: u64,
    },
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::Io { path, error } => write!(f, "{}: {error}", path.display()),
            StoreError::Diverged { path, current } => f.write_str(&tr!(
                "chat-store-diverged",
                path = path.display().to_string(),
                current = current.to_string()
            )),
            StoreError::Unreadable { path, reason } => f.write_str(&tr!(
                "chat-store-unreadable",
                path = path.display().to_string(),
                reason = reason
            )),
        }
    }
}

impl std::error::Error for StoreError {}

/// Held while a file is written or removed, so two windows of the process
/// saving or deleting one chat take turns.
static WRITING: Mutex<()> = Mutex::new(());

/// Tells the temporary files of concurrent saves apart.
static TEMPORARIES: AtomicU64 = AtomicU64::new(0);

/// What a file holds, to write.
#[derive(Serialize)]
struct Saved<'a> {
    version: u64,
    /// Counts the accepted saves of this chat; a file from before it has 0.
    revision: u64,
    #[serde(flatten)]
    body: Body<'a>,
}

/// A file's chat, by kind: an API chat's has no `kind`, as before there
/// were two.
#[derive(Clone, Copy, Serialize)]
#[serde(untagged)]
enum Body<'a> {
    Api { conversation: &'a Conversation },
    Acp { kind: ChatKind, acp: &'a AcpChat },
}

impl Body<'_> {
    fn id(&self) -> ChatId {
        match self {
            Body::Api { conversation } => conversation.id,
            Body::Acp { acp, .. } => acp.id,
        }
    }
}

/// What a file holds, as read: the version first, so a newer file's other
/// shape isn't a parse error.
#[derive(Deserialize)]
struct Versioned {
    version: u64,
}

#[derive(Deserialize)]
struct Loaded {
    #[serde(default)]
    revision: u64,
    #[serde(default)]
    kind: ChatKind,
    conversation: Option<Conversation>,
    acp: Option<AcpChat>,
}

/// One folder's chats, in a directory.
#[derive(Clone, Debug)]
pub struct ChatStore {
    dir: PathBuf,
}

impl ChatStore {
    pub fn new(dir: impl Into<PathBuf>) -> ChatStore {
        ChatStore { dir: dir.into() }
    }

    fn file(&self, id: ChatId) -> PathBuf {
        self.dir.join(format!("{id}.json"))
    }

    /// Writes `conversation` to `<id>.json` through `<id>.json.tmp` and a
    /// rename, making the directory (0700) and the file (0600) on unix.
    pub fn save(&self, conversation: &Conversation) -> Result<(), StoreError> {
        self.write(Body::Api { conversation }, None).map(|_| ())
    }

    /// As [`save`](Self::save), but only if the file is at revision `base`
    /// (0 for a chat not written yet): else it is [`StoreError::Diverged`]
    /// and nothing is written. Gives the new revision.
    pub fn save_if(&self, conversation: &Conversation, base: u64) -> Result<u64, StoreError> {
        self.write(Body::Api { conversation }, Some(base))
    }

    /// Writes Claude Agent chat `chat` as [`save`](Self::save) writes an
    /// API chat, as a `"kind": "acp"` record.
    pub fn save_acp(&self, chat: &AcpChat) -> Result<(), StoreError> {
        let body = Body::Acp {
            kind: ChatKind::Acp,
            acp: chat,
        };
        self.write(body, None).map(|_| ())
    }

    /// Writes `record` as its kind is written, if the file is at revision
    /// `base` when one is given ([`save_if`](Self::save_if)). Gives the new
    /// revision.
    pub fn save_record_if(
        &self,
        record: &ChatRecord,
        base: Option<u64>,
    ) -> Result<u64, StoreError> {
        let body = match record {
            ChatRecord::Api(conversation) => Body::Api { conversation },
            ChatRecord::Acp(acp) => Body::Acp {
                kind: ChatKind::Acp,
                acp,
            },
        };
        self.write(body, base)
    }

    fn write(&self, body: Body<'_>, base: Option<u64>) -> Result<u64, StoreError> {
        let file = self.file(body.id());
        let unique = TEMPORARIES.fetch_add(1, Ordering::Relaxed);
        let tmp = file.with_extension(format!("json.{}-{unique}.tmp", std::process::id()));
        let io = |path: &Path| {
            let path = path.to_owned();
            move |error| StoreError::Io { path, error }
        };
        let _writing = WRITING
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let current = fs::read(&file)
            .ok()
            .and_then(|bytes| parse(&file, &bytes).ok())
            .map_or(0, |(_, revision)| revision);
        if base.is_some_and(|base| base != current) {
            return Err(StoreError::Diverged {
                path: file,
                current,
            });
        }
        let revision = current + 1;
        let text = serde_json::to_vec(&Saved {
            version: VERSION,
            revision,
            body,
        })
        .map_err(|error| StoreError::Unreadable {
            path: file.clone(),
            reason: error.to_string(),
        })?;
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(&self.dir).map_err(io(&self.dir))?;
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let written = options.open(&tmp).and_then(|mut out| {
            out.write_all(&text)?;
            out.sync_all()
        });
        if let Err(error) = written {
            fs::remove_file(&tmp).ok();
            return Err(StoreError::Io { path: tmp, error });
        }
        fs::rename(&tmp, &file).map(|()| revision).map_err(|error| {
            fs::remove_file(&tmp).ok();
            StoreError::Io { path: file, error }
        })
    }

    /// The API chat `id`, or an error naming its file if that can't be
    /// read or holds a Claude Agent chat.
    pub fn load(&self, id: ChatId) -> Result<Conversation, StoreError> {
        self.load_revision(id).map(|(conversation, _)| conversation)
    }

    /// The API chat `id` with the revision of the file it was read from.
    pub fn load_revision(&self, id: ChatId) -> Result<(Conversation, u64), StoreError> {
        match self.load_record(id)? {
            (ChatRecord::Api(conversation), revision) => Ok((conversation, revision)),
            (ChatRecord::Acp(_), _) => Err(StoreError::Unreadable {
                path: self.file(id),
                // An API chat's field isn't there.
                reason: kind_missing(ChatKind::Api),
            }),
        }
    }

    /// The chat `id`, of either kind, with the revision of the file it was
    /// read from.
    pub fn load_record(&self, id: ChatId) -> Result<(ChatRecord, u64), StoreError> {
        let file = self.file(id);
        let bytes = fs::read(&file).map_err(|error| StoreError::Io {
            path: file.clone(),
            error,
        })?;
        parse(&file, &bytes)
    }

    /// The readable chats, newest first. A file that doesn't parse or is of
    /// a newer version stays on disk and is logged, once, and skipped.
    pub fn list(&self) -> Vec<ChatSummary> {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut chats = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(id) = path
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| name.strip_suffix(".json"))
                .and_then(|stem| stem.parse::<ChatId>().ok())
            else {
                continue;
            };
            let read = fs::read(&path)
                .map_err(|error| StoreError::Io {
                    path: path.clone(),
                    error,
                })
                .and_then(|bytes| parse(&path, &bytes));
            match read {
                Ok((record, _)) => {
                    let updated = (entry.metadata().and_then(|meta| meta.modified()))
                        .unwrap_or(SystemTime::UNIX_EPOCH);
                    chats.push(ChatSummary {
                        id,
                        title: record.title().to_owned(),
                        updated,
                        kind: record.kind(),
                    });
                }
                Err(error) => log_once(&path, &error),
            }
        }
        chats.sort_by(|a, b| b.updated.cmp(&a.updated).then(b.id.cmp(&a.id)));
        chats
    }

    /// Removes the chat's file; one already gone is fine.
    pub fn delete(&self, id: ChatId) -> Result<(), StoreError> {
        let file = self.file(id);
        let _writing = WRITING
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match fs::remove_file(&file) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                Err(StoreError::Io { path: file, error })
            }
            _ => Ok(()),
        }
    }
}

fn parse(path: &Path, bytes: &[u8]) -> Result<(ChatRecord, u64), StoreError> {
    let unreadable = |reason: String| StoreError::Unreadable {
        path: path.to_owned(),
        reason,
    };
    let Versioned { version } =
        serde_json::from_slice(bytes).map_err(|error| unreadable(error.to_string()))?;
    if version != VERSION {
        return Err(unreadable(
            tr!("chat-store-version", version = version.to_string()).to_string(),
        ));
    }
    let loaded: Loaded =
        serde_json::from_slice(bytes).map_err(|error| unreadable(error.to_string()))?;
    let record = match (loaded.kind, loaded.conversation, loaded.acp) {
        (ChatKind::Api, Some(conversation), _) => ChatRecord::Api(conversation),
        (ChatKind::Acp, _, Some(chat)) => ChatRecord::Acp(chat),
        (kind, _, _) => return Err(unreadable(kind_missing(kind))),
    };
    Ok((record, loaded.revision))
}

/// Why a file isn't a chat of `kind`: it lacks that kind's field, as
/// serde says it.
fn kind_missing(kind: ChatKind) -> String {
    <serde_json::Error as serde::de::Error>::missing_field(kind.field()).to_string()
}

impl ChatKind {
    /// The field its chat is in.
    fn field(self) -> &'static str {
        match self {
            ChatKind::Api => "conversation",
            ChatKind::Acp => "acp",
        }
    }
}

/// Logs that `path` was skipped, the first time only.
fn log_once(path: &Path, error: &StoreError) {
    use std::collections::HashSet;
    use std::sync::{Mutex, OnceLock};
    static LOGGED: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    let logged = LOGGED.get_or_init(Default::default);
    if logged
        .lock()
        .is_ok_and(|mut logged| logged.insert(path.to_owned()))
    {
        eprintln!("chat: skipping {}: {error}", path.display());
    }
}
