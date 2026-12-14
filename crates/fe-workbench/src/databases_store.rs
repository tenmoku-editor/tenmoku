//! The user's saved database connections, one list per app that every
//! window's Databases panel shows ([`crate::databases_panel`]).
//!
//! - **Where.** `<state dir>/databases/connections.json`
//!   ([`fe_config::paths::state_dir`]), never settings or the project: a
//!   connection names a file on this machine. It's read when the store is
//!   first asked for and written, whole ([`write_atomic`]), each time the
//!   list changes. A file that can't be read or parsed is logged and the
//!   list starts empty, but the file is left as it is until the user changes
//!   the list, so a newer build's isn't lost to an older one that only
//!   looked.
//! - **What.** Each [`Connection`]: an id, its name, the engine with what it
//!   opens ([`Engine`]), and whether it's read-only or production, which
//!   running SQL acts on (`sql_run.rs`).
//! - **Open databases.** A connection's [`fe_db::Database`] is opened the
//!   first time its schema is asked for, off this thread (opening reads
//!   the file), and closed when the connection is removed.
//! - **Schemas.** Each connection's [`Schema`], as last read: [`refresh`]
//!   reads it again and [`schema`] gives it. A read that lands after a newer
//!   one was asked for, or after the connection went, is dropped. A read
//!   takes a database of its own first, then, once no run holds it, the one
//!   runs use, which also sees that one's `TEMP` objects, attached databases
//!   and uncommitted changes.
//! - **Runs.** [`database`] gives a connection's database to run SQL on
//!   (`sql_run.rs`), opening it first, off this thread, if it isn't: one a
//!   connection, which every run shares, so statements share its
//!   transaction. Schema reads have a database of their own, so a run
//!   holding rows for the asking never holds them up. Once the connection's
//!   read-only flag changes, the next ask reopens it, unless a transaction
//!   that may have written is open.
//! - **Files' connections.** The connection a `.sql` file runs against, by
//!   the file's canonical path, in `<state dir>/databases/files.json`,
//!   written whole ([`write_atomic`]) each time one is chosen. A file whose
//!   connection was removed has none.
//!
//! [`refresh`]: DatabasesStore::refresh
//! [`schema`]: DatabasesStore::schema
//! [`database`]: DatabasesStore::database

use std::{
    collections::{BTreeMap, HashMap},
    hash::{BuildHasher as _, Hasher as _},
    io::Read as _,
    path::{Path, PathBuf},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use fe_db::{Database, DbError, OpenOptions, Schema};
use gpui::{App, AppContext as _, Context, Entity, Global, Task};
use kiln_core::platform::{WriteOptions, write_atomic};
use kiln_l10n::verbatim;
use serde::{Deserialize, Serialize};

/// A saved connection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Connection {
    /// Random, [`ID_LEN`] characters: what the store and the panel know it
    /// by, its name being the user's to change.
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) engine: Engine,
    /// Writes are refused before they run, and it's opened read-only.
    pub(crate) read_only: bool,
    /// Writes ask first.
    pub(crate) production: bool,
}

/// What a connection opens.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Engine {
    /// The SQLite database file at `path`.
    Sqlite { path: PathBuf },
}

/// How many characters a connection's id has.
pub(crate) const ID_LEN: usize = 10;

/// The first bytes of every SQLite 3 database file.
const SQLITE_HEADER: &[u8; 16] = b"SQLite format 3\0";

/// A connection's schema, as far as it has been read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SchemaState {
    /// Not asked for yet.
    Unread,
    /// Being opened or read; what was read before, if anything, meanwhile.
    Loading(Option<Schema>),
    Read(Schema),
    /// Opening or reading failed: the engine's message.
    Failed(String),
}

/// A connection's open database and its schema.
struct Opened {
    /// What schema reads use.
    database: Option<Arc<Database>>,
    /// What runs use ([`DatabasesStore::database`]), and whether it was
    /// opened read-only.
    runs: Option<(Arc<Database>, bool)>,
    schema: SchemaState,
    /// The latest read's number: a read that lands with another is dropped.
    reading: u64,
    _task: Option<Task<()>>,
}

impl Default for Opened {
    fn default() -> Self {
        Self {
            database: None,
            runs: None,
            schema: SchemaState::Unread,
            reading: 0,
            _task: None,
        }
    }
}

/// The saved connections: see the [module](self).
pub(crate) struct DatabasesStore {
    /// `connections.json`, if there's a state directory.
    file: Option<PathBuf>,
    connections: Vec<Connection>,
    /// By connection id, once its schema or database has been asked for.
    opened: HashMap<String, Opened>,
    /// Each `.sql` file's connection id, by its canonical path.
    files: BTreeMap<PathBuf, String>,
}

impl DatabasesStore {
    /// The store kept in `file`, read from it now; empty with no file, or
    /// one that can't be read (logged). The files' connections are read
    /// from `files.json` beside it.
    pub(crate) fn read(file: Option<PathBuf>) -> Self {
        let connections = file.as_deref().map(read_json).unwrap_or_default();
        let files = (file.as_deref())
            .map(|file| read_json(&files_file(file)))
            .unwrap_or_default();
        Self {
            file,
            connections,
            opened: HashMap::new(),
            files,
        }
    }

    /// The file under `state_dir` the connections are kept in.
    pub(crate) fn file_in(state_dir: &Path) -> PathBuf {
        state_dir
            .join(verbatim!("databases"))
            .join(verbatim!("connections.json"))
    }

    pub(crate) fn connections(&self) -> &[Connection] {
        &self.connections
    }

    pub(crate) fn connection(&self, id: &str) -> Option<&Connection> {
        self.connections
            .iter()
            .find(|connection| connection.id == id)
    }

    /// The connection chosen for the `.sql` file at `path` (canonical), if
    /// one was and it's still saved.
    pub(crate) fn file_connection(&self, path: &Path) -> Option<&Connection> {
        self.connection(self.files.get(path)?)
    }

    /// Chooses connection `id` for the `.sql` file at `path` (canonical),
    /// and writes the choices down.
    pub(crate) fn set_file_connection(&mut self, path: PathBuf, id: &str, cx: &mut Context<Self>) {
        if self.files.get(&path).map(String::as_str) == Some(id) {
            return;
        }
        self.files.insert(path, id.to_owned());
        if let Some(file) = self.file.as_deref().map(files_file)
            && let Err(error) = write_json(&file, &self.files)
        {
            log::warn!("databases: can't save {}: {error}", file.display());
        }
        cx.notify();
    }

    /// Connection `id`'s open database, to run statements on: opened now,
    /// off this thread, if it isn't yet. `None` once the connection is gone.
    pub(crate) fn database(
        &mut self,
        id: &str,
        cx: &mut Context<Self>,
    ) -> Task<Option<Result<Arc<Database>, DbError>>> {
        let Some(connection) = self.connection(id).cloned() else {
            return Task::ready(None);
        };
        let opened = self.opened.entry(id.to_owned()).or_default();
        let mut reopened = false;
        if let Some((database, read_only)) = &opened.runs {
            if usable(database, *read_only, &connection) {
                return Task::ready(Some(Ok(database.clone())));
            }
            // Dropping it lets go of any rows it holds.
            opened.runs = None;
            reopened = true;
        }
        let id = id.to_owned();
        cx.spawn(async move |store, cx| {
            let read_only = connection.read_only;
            let database = cx
                .background_spawn(async move { open(&connection).map(Arc::new) })
                .await;
            store
                .update(cx, |store, cx| {
                    let opened = store.opened.get_mut(&id)?;
                    // Another run may have opened it meanwhile.
                    let database = database.map(|database| {
                        let (database, _) = opened.runs.get_or_insert((database, read_only));
                        database.clone()
                    });
                    // The last one's `TEMP` objects went with it.
                    if reopened && store.schema_state(&id) != SchemaState::Unread {
                        store.refresh(&id, cx);
                    }
                    Some(database)
                })
                .ok()
                .flatten()
        })
    }

    /// Whether `database` is what connection `id` would run on now.
    pub(crate) fn is_current(&self, id: &str, database: &Arc<Database>) -> bool {
        let runs = self.opened.get(id).and_then(|opened| opened.runs.as_ref());
        (self.connection(id).zip(runs)).is_some_and(|(connection, (runs, read_only))| {
            Arc::ptr_eq(runs, database) && usable(runs, *read_only, connection)
        })
    }

    /// Adds a read-write connection to the SQLite file at `path`, named after
    /// its stem: its id. The caller has checked it's a database
    /// ([`is_sqlite`]).
    pub(crate) fn add_sqlite(&mut self, path: PathBuf, cx: &mut Context<Self>) -> String {
        let name = path
            .file_stem()
            .or(path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_string_lossy().into_owned());
        let id = loop {
            let id = random_id();
            if self.connection(&id).is_none() {
                break id;
            }
        };
        self.connections.push(Connection {
            id: id.clone(),
            name,
            engine: Engine::Sqlite { path },
            read_only: false,
            production: false,
        });
        self.changed(cx);
        id
    }

    /// Forgets connection `id`, closing its database; its file is left
    /// alone. Whether there was one.
    pub(crate) fn remove(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        let Some(at) = self.connections.iter().position(|c| c.id == id) else {
            return false;
        };
        self.connections.remove(at);
        // Dropping it closes the database, and drops a read in flight.
        self.opened.remove(id);
        self.changed(cx);
        true
    }

    /// Renames connection `id`; a blank name is refused. Whether it changed.
    pub(crate) fn rename(&mut self, id: &str, name: &str, cx: &mut Context<Self>) -> bool {
        let name = name.trim();
        let Some(connection) = self.connections.iter_mut().find(|c| c.id == id) else {
            return false;
        };
        if name.is_empty() || connection.name == name {
            return false;
        }
        connection.name = name.to_owned();
        self.changed(cx);
        true
    }

    /// Sets whether connection `id` is read-only.
    pub(crate) fn set_read_only(&mut self, id: &str, read_only: bool, cx: &mut Context<Self>) {
        self.edit(id, cx, |connection| connection.read_only = read_only);
    }

    /// Sets whether connection `id` is production.
    pub(crate) fn set_production(&mut self, id: &str, production: bool, cx: &mut Context<Self>) {
        self.edit(id, cx, |connection| connection.production = production);
    }

    /// Changes connection `id`, if it's still saved, and writes the list.
    fn edit(&mut self, id: &str, cx: &mut Context<Self>, edit: impl FnOnce(&mut Connection)) {
        if let Some(connection) = self.connections.iter_mut().find(|c| c.id == id) {
            edit(connection);
            self.changed(cx);
        }
    }

    /// Reads connection `id`'s schema again, if it has been read, once the
    /// run just started on `database` is over, however it ends: finished,
    /// cancelled, or replaced before anyone saw what it did.
    pub(crate) fn refresh_after_run(
        &mut self,
        id: String,
        database: &Database,
        cx: &mut Context<Self>,
    ) {
        // Answered once the run is over.
        let over = database.schema();
        cx.spawn(async move |store, cx| {
            // Read again whether or not that read worked.
            drop(over.await);
            store
                .update(cx, |store, cx| {
                    if store.schema_state(&id) != SchemaState::Unread {
                        store.refresh(&id, cx);
                    }
                })
                .ok();
        })
        .detach();
    }

    /// Connection `id`'s schema as far as it's been read.
    pub(crate) fn schema_state(&self, id: &str) -> SchemaState {
        match self.opened.get(id) {
            Some(opened) => opened.schema.clone(),
            None => SchemaState::Unread,
        }
    }

    /// Connection `id`'s schema as last read, if it has been: what
    /// completion reads (card 10).
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn schema(&self, id: &str) -> Option<&Schema> {
        match &self.opened.get(id)?.schema {
            SchemaState::Read(schema) | SchemaState::Loading(Some(schema)) => Some(schema),
            _ => None,
        }
    }

    /// Reads connection `id`'s schema if it hasn't been asked for yet.
    pub(crate) fn load(&mut self, id: &str, cx: &mut Context<Self>) {
        if matches!(self.schema_state(id), SchemaState::Unread) {
            self.refresh(id, cx);
        }
    }

    /// Reads connection `id`'s schema again, opening its database first if
    /// it isn't open (or failed to open), off this thread.
    pub(crate) fn refresh(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(connection) = self.connection(id).cloned() else {
            return;
        };
        let opened = self.opened.entry(id.to_owned()).or_default();
        opened.reading += 1;
        let reading = opened.reading;
        let before = match std::mem::replace(&mut opened.schema, SchemaState::Unread) {
            SchemaState::Read(schema) | SchemaState::Loading(Some(schema)) => Some(schema),
            _ => None,
        };
        opened.schema = SchemaState::Loading(before);
        let database = opened.database.clone();
        let runs = opened.runs.as_ref().map(|(database, _)| database.schema());
        let id = id.to_owned();
        opened._task = Some(cx.spawn(async move |store, cx| {
            let read = cx
                .background_spawn(async move {
                    let database = match database {
                        Some(database) => database,
                        None => Arc::new(open(&connection)?),
                    };
                    let schema = database.schema().await;
                    Ok::<_, DbError>((database, schema?))
                })
                .await;
            store
                .update(cx, |store, cx| {
                    let Some(opened) = store.opened.get_mut(&id) else {
                        return;
                    };
                    if opened.reading != reading {
                        return;
                    }
                    opened.schema = match read {
                        Ok((database, schema)) => {
                            opened.database = Some(database);
                            SchemaState::Read(schema)
                        }
                        Err(error) => SchemaState::Failed(error.to_string()),
                    };
                    cx.notify();
                })
                .ok();
            let Some(Ok(schema)) = (match runs {
                Some(runs) => Some(runs.await),
                None => None,
            }) else {
                return;
            };
            store
                .update(cx, |store, cx| {
                    if let Some(opened) = store.opened.get_mut(&id)
                        && opened.reading == reading
                    {
                        opened.schema = SchemaState::Read(schema);
                        cx.notify();
                    }
                })
                .ok();
        }));
        cx.notify();
    }

    /// The list changed: written, then told.
    fn changed(&mut self, cx: &mut Context<Self>) {
        if let Some(file) = &self.file
            && let Err(error) = write_json(file, &self.connections)
        {
            log::warn!("databases: can't save {}: {error}", file.display());
        }
        cx.notify();
    }
}

/// Whether `database`, opened read-only or not, still serves `connection`'s
/// runs: it's open as the connection now says, or closing it would roll back
/// what a transaction wrote.
fn usable(database: &Database, read_only: bool, connection: &Connection) -> bool {
    read_only == connection.read_only || (!read_only && database.in_transaction())
}

/// Opens `connection`'s database. Blocks while the file's header is read.
fn open(connection: &Connection) -> Result<Database, DbError> {
    match &connection.engine {
        Engine::Sqlite { path } => Database::open_sqlite(
            path,
            OpenOptions {
                read_only: connection.read_only,
            },
        ),
    }
}

/// What `file` holds; the default, logged, if it can't be read, and
/// silently if it isn't there.
fn read_json<T: Default + serde::de::DeserializeOwned>(file: &Path) -> T {
    let text = match std::fs::read(file) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return T::default(),
        Err(error) => {
            log::warn!("databases: can't read {}: {error}", file.display());
            return T::default();
        }
    };
    serde_json::from_slice(&text).unwrap_or_else(|error| {
        log::warn!("databases: can't read {}: {error}", file.display());
        T::default()
    })
}

/// `files.json`, beside `connections.json` (`file`).
fn files_file(file: &Path) -> PathBuf {
    file.with_file_name(verbatim!("files.json"))
}

/// Writes `value` to `file` as JSON, making its folder.
fn write_json<T: Serialize + ?Sized>(file: &Path, value: &T) -> std::io::Result<()> {
    let mut json = serde_json::to_vec_pretty(value).map_err(std::io::Error::other)?;
    json.push(b'\n');
    write_atomic(
        file,
        &json,
        WriteOptions {
            create_dirs: true,
            ..WriteOptions::default()
        },
    )
}

/// Whether `path` is a file that starts with the SQLite header. Blocks
/// while it's read.
pub(crate) fn is_sqlite(path: &Path) -> bool {
    let mut header = [0; SQLITE_HEADER.len()];
    std::fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut header))
        .is_ok_and(|()| header == *SQLITE_HEADER)
}

/// [`ID_LEN`] random lowercase letters and digits, from std's randomly
/// keyed SipHash (no `rand` dependency here): plenty to keep one user's
/// connections apart, as they're checked against each other besides.
fn random_id() -> String {
    const CHARS: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    hasher.write_u128(now.as_nanos());
    let mut bits = hasher.finish();
    (0..ID_LEN)
        .map(|_| {
            let char = CHARS[(bits & 31) as usize];
            bits >>= 5;
            char as char
        })
        .collect()
}

/// The app's store, made on first use.
struct Store(Entity<DatabasesStore>);

impl Global for Store {}

/// Where the store is kept, if not under the user's state directory.
struct StateDir(Option<PathBuf>);

impl Global for StateDir {}

/// Keeps the store under `dir` from now on (`None`: nowhere), for a store
/// not made yet.
#[cfg(test)]
pub(crate) fn set_state_dir(cx: &mut App, dir: Option<PathBuf>) {
    cx.set_global(StateDir(dir));
}

/// Forgets the app's store, so the next ask reads it from its files again,
/// as a newly started app would.
#[cfg(test)]
pub(crate) fn forget_store(cx: &mut App) {
    cx.remove_global::<Store>();
}

/// The state directory set, or the user's. Under test, none unless set,
/// so no test touches the user's.
fn state_dir(cx: &App) -> Option<PathBuf> {
    match cx.try_global::<StateDir>() {
        Some(StateDir(dir)) => dir.clone(),
        None if cfg!(test) => None,
        None => fe_config::paths::state_dir(),
    }
}

/// The app's store, read the first time it's asked for.
pub(crate) fn store(cx: &mut App) -> Entity<DatabasesStore> {
    if let Some(Store(store)) = cx.try_global::<Store>() {
        return store.clone();
    }
    let file = state_dir(cx).map(|dir| DatabasesStore::file_in(&dir));
    let store = cx.new(|_| DatabasesStore::read(file));
    cx.set_global(Store(store.clone()));
    store
}
