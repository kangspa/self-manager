//! SQLite access. The live database file *is* the "auto-save": every edit is
//! committed immediately and stamps `meta.last_modified`, so what the UI shows
//! always matches what is on disk.
//!
//! What lives here:
//! - [`Db`]: the one open connection to the active profile's `live.db`, shared
//!   by every command through `AppState::db`. `Db::with` runs a read,
//!   `Db::write` runs a write in a transaction and stamps `last_modified`.
//! - Opening a file: settings (`configure`), schema migrations (`migrate`),
//!   and repairs of rows another writer may have left (`open_live`).
//! - The `last_modified` stamp ([`touch`], [`parse_stamp`], [`next_stamp`]):
//!   sync compares it with the stamp of the last sync to tell "changed".
//! - Whole-file work for sync: [`Db::snapshot_to`] (a consistent copy) and
//!   [`Db::replace_with`] / [`Db::replace_if_unchanged`] (swap in a restored or
//!   merged file, keeping the old content as `live.db.before-load`).
//! - Generic CRUD ([`list`], [`stats`], [`get`], [`upsert`], [`delete`]) behind
//!   the `db_*` commands; table and column names are checked against
//!   `schema::TABLES` before they reach SQL text.
//! - JSON <-> SQLite value conversion ([`query_json`], [`to_sql`], [`from_sql`]).
//!
//! Rust notes: a `Connection` must not be used from two threads at once, so it
//! sits in a `Mutex` (a lock: `lock()` waits for it and gives exclusive access
//! until the guard goes out of scope - like `with lock:` in Python). Closures
//! passed to `with`/`write` (`|c| ...`) are like Python lambdas that receive
//! the connection.
//!
//! Used by: lib.rs (commands), sync.rs and merge.rs (files, stamps), queries.rs,
//! notif.rs, calendar.rs, attachments.rs, chat.rs, google.rs.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rusqlite::functions::FunctionFlags;
use rusqlite::types::{Value as SqlValue, ValueRef};
use rusqlite::{params_from_iter, Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::error::{Error, Result};
use crate::schema::{self, TableDef};

/// The live database of the active profile. One per app (in `AppState`).
pub struct Db {
    /// `Option` so the slot can in principle be empty (then `with` reports
    /// "DB가 닫혀 있습니다"); a profile switch puts another connection in it.
    conn: Mutex<Option<Connection>>,
    /// The live file. Changes only by `switch_to`, and only while `conn` is
    /// locked, so code holding the connection always sees the matching path.
    path: std::sync::RwLock<PathBuf>,
}

/// Current time in milliseconds since 1970 (UTC), the unit of every
/// `created_at` / `updated_at` / stamp in the app.
/// Used by: attachments.rs, calendar.rs, chat.rs, google.rs, profiles.rs, sync.rs.
pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// Row ids are unique across devices so two databases can be merged:
/// `ms * 1000 + random(0..1000)`, strictly increasing within this process.
/// Stays below 2^53 (JavaScript-safe) until the year ~2255.
/// `LAST` is a process-wide atomic (a thread-safe integer): if two calls land
/// on the same or a smaller candidate, the second takes `LAST + 1` instead.
/// Used by: `upsert`, attachments.rs, calendar.rs, chat_sync.rs.
pub fn new_id() -> i64 {
    use rand::Rng;
    use std::sync::atomic::{AtomicI64, Ordering};
    static LAST: AtomicI64 = AtomicI64::new(0);
    let cand = now_ms() * 1000 + rand::thread_rng().gen_range(0..1000);
    let prev = LAST.fetch_max(cand, Ordering::SeqCst);
    if cand > prev {
        cand
    } else {
        LAST.fetch_add(1, Ordering::SeqCst) + 1
    }
}

/// Per-connection SQLite settings, applied every time a file is opened.
fn configure(conn: &Connection) -> Result<()> {
    // WAL keeps reads fast while writing; NORMAL sync is durable enough with WAL
    // and avoids an fsync per keystroke-driven save.
    conn.execute_batch(
        "PRAGMA journal_mode=WAL;
         PRAGMA synchronous=NORMAL;
         PRAGMA foreign_keys=ON;
         PRAGMA temp_store=MEMORY;
         PRAGMA cache_size=-8000;
         PRAGMA busy_timeout=3000;",
    )?;
    conn.set_prepared_statement_cache_capacity(64);
    // For the free-text search (`search_sql`).
    add_text_function(conn, "rich_text", rich_text)?;
    add_text_function(conn, "diary_text", diary_text)
}

/// Lets SQL on this connection call `f` as `name(text)`; NULL stays NULL.
fn add_text_function(conn: &Connection, name: &str, f: fn(&str) -> String) -> Result<()> {
    let flags = FunctionFlags::SQLITE_UTF8
        | FunctionFlags::SQLITE_DETERMINISTIC
        | FunctionFlags::SQLITE_DIRECTONLY;
    conn.create_scalar_function(name, 1, flags, move |ctx| {
        Ok(match ctx.get_raw(0) {
            ValueRef::Text(t) => Some(f(&String::from_utf8_lossy(t))),
            _ => None,
        })
    })?;
    Ok(())
}

/// Brings a file up to the current schema: runs each migration it has not had
/// (`user_version` says how many it has), one transaction per step so a crash
/// leaves a valid earlier version. A brand-new file (version 0) also gets the
/// seed rows and its first `last_modified` / `created_at` stamps
/// (`created_at == last_modified` later means "never edited", see sync.rs).
fn migrate(conn: &mut Connection) -> Result<()> {
    let version = user_version(conn)?;
    let fresh = version == 0;
    for (i, sql) in schema::MIGRATIONS.iter().enumerate().skip(version as usize) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.execute_batch(&format!("PRAGMA user_version = {}", i + 1))?;
        tx.commit()?;
    }
    if fresh {
        let tx = conn.transaction()?;
        tx.execute_batch(schema::SEED)?;
        let now = now_ms().to_string();
        set_meta(&tx, "last_modified", &now)?;
        set_meta(&tx, "created_at", &now)?;
        set_meta(&tx, crate::notif::SORTED, "1")?;
        mark_writer(&tx)?;
        tx.commit()?;
    }
    Ok(())
}

/// Opens a DB file read-only, as it is: no settings, no migration, no repair.
/// For looking at a file that is not (yet) ours to change.
/// Used by: `schema_version`, `meta_of`, `writer_knows_bookings`, `validate_db_file`,
/// merge.rs (`lost_formatting`).
pub fn open_read_only(path: &Path) -> Result<Connection> {
    Ok(Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?)
}

/// The schema version of an open connection (`PRAGMA user_version`: how many
/// migrations the file has had).
/// Used by: `migrate`, `schema_version`, `writer_knows_bookings`.
fn user_version(conn: &Connection) -> Result<i64> {
    Ok(conn.query_row("PRAGMA user_version", [], |r| r.get(0))?)
}

/// The schema version a DB file was written with, read without migrating it.
/// Used by: merge.rs, sync.rs (is this a copy from an older app?),
/// chat_sync.rs (is a Drive conversations copy of a newer format?).
pub fn schema_version(path: &Path) -> Result<i64> {
    user_version(&open_read_only(path)?)
}

/// A random 16-hex-digit id (file names, profile ids, upload tokens).
/// Used by: db.rs (staged files), profiles.rs (new profile), stt.rs (recordings).
pub fn hex_id() -> String {
    format!("{:016x}", rand::random::<u64>())
}

/// Sets one key of the `meta` table (insert or replace).
/// Used by: db.rs (`touch`, staged loads), merge.rs, calendar.rs, chat_sync.rs.
pub fn set_meta(conn: &Connection, key: &str, value: &str) -> rusqlite::Result<()> {
    conn.execute("INSERT INTO meta(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value", [key, value])?;
    Ok(())
}

/// Records that the last change was made by this app: `writer_lm` follows
/// `last_modified` on every stamp written here. An older app moves only
/// `last_modified`, so the two differ once it has written - see
/// [`writer_knows_bookings`].
/// Used by: `touch`, `migrate`, `open_live`, merge.rs.
pub fn mark_writer(conn: &Connection) -> Result<()> {
    conn.execute(
        "INSERT INTO meta(key,value) SELECT 'writer_lm', value FROM meta WHERE key='last_modified'
         ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        [],
    )?;
    Ok(())
}

/// One value of the `meta` table of an open connection (None if the key is
/// absent). The one place a `meta` value is read; [`set_meta`] writes one.
/// Used by: `meta_of`, `writer_knows_bookings`, `open_live`, `validate_db_file`,
/// `read_stamp`, `open_at`, `Db::meta_get`, `pending_before_load`, calendar.rs,
/// chat_sync.rs.
pub fn meta_value(conn: &Connection, key: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row("SELECT value FROM meta WHERE key=?1", [key], |r| {
            r.get::<_, String>(0)
        })
        .optional()?)
}

/// A `meta` value of a DB file, read without migrating it.
/// Used by: merge.rs.
pub fn meta_of(path: &Path, key: &str) -> Result<Option<String>> {
    meta_value(&open_read_only(path)?, key)
}

/// Whether the last change to this file was made by an app that has timetable
/// bookings. One that hasn't keeps the table it found as it was (it can't
/// read it) - its bookings say nothing about what was added or removed since.
/// True only when the file is at least version `BOOKINGS_SINCE` *and* its
/// `writer_lm` equals `last_modified` (this app wrote last).
/// Used by: merge.rs, sync.rs.
pub fn writer_knows_bookings(path: &Path) -> Result<bool> {
    let c = open_read_only(path)?;
    if user_version(&c)? < schema::BOOKINGS_SINCE {
        return Ok(false);
    }
    Ok(
        matches!((meta_value(&c, "last_modified")?, meta_value(&c, "writer_lm")?), (Some(a), Some(b)) if a == b),
    )
}

/// Opens (or creates) a DB file read-write, configured and migrated, without
/// the live-file repairs of `open_live`. Used for throwaway copies.
/// Used by: merge.rs (the files being merged), the tests of chat.rs.
/// (Conversations are a file of their own, opened by chat_sync.rs.)
pub fn open_conn(path: &Path) -> Result<Connection> {
    let mut conn = Connection::open(path)?;
    configure(&conn)?;
    migrate(&mut conn)?;
    Ok(conn)
}

/// Opens the live DB. Its file can come from anywhere (a backup, another
/// device): the work tree is repaired first, and a repair counts as an edit -
/// it bumps `last_modified` so the next sync uploads the fixed rows.
fn open_live(path: &Path) -> Result<Connection> {
    let mut conn = open_conn(path)?;
    // Repair and stamp commit together: a crash can't keep one without the other.
    let tx = conn.transaction()?;
    // A stamp that can't advance any more (only a hand-edited file has one)
    // restarts at the clock, as a change, so sync notices later edits again.
    let lm = meta_value(&tx, "last_modified")?;
    if lm.is_some_and(|v| parse_stamp(&v).is_none()) {
        tx.execute(
            "UPDATE meta SET value=?1 WHERE key='last_modified'",
            [now_ms().to_string()],
        )?;
        mark_writer(&tx)?;
    }
    if normalize_work_all(&tx)? + normalize_expenses_all(&tx)? > 0 {
        touch(&tx)?;
    }
    tx.commit()?;
    Ok(conn)
}

/// Expense days are 'YYYY-MM-DD' (older writers added a time). An empty
/// withdrawal day means the purchase day; one that was set is kept as set,
/// even on the purchase day. Rows written some other way (an older app, a
/// restored file) are fixed here; fixed rows get a new `updated_at`, as in
/// [`normalize_work_all`]. Returns how many rows it fixed.
/// Used by: `open_live`, merge.rs.
pub fn normalize_expenses_all(conn: &Connection) -> Result<usize> {
    Ok(conn.execute(
        &format!("UPDATE expenses SET {EXPENSE_DAYS}, updated_at = ?1 WHERE {EXPENSE_DAYS_OFF}"),
        [now_ms()],
    )?)
}

// SQL fragments shared by `normalize_expenses_all` and `upsert`: cut both
// expense days to their first 10 characters, and "a day still has a time".
const EXPENSE_DAYS: &str =
    "purchased_at = substr(purchased_at, 1, 10), paid_at = substr(paid_at, 1, 10)";
const EXPENSE_DAYS_OFF: &str = "(length(purchased_at) > 10 OR length(paid_at) > 10)";

/// SQL for a column in a filter or an order. `paid_day` on expenses is the day
/// the money leaves: the withdrawal day, or the purchase day when none is set.
/// Any other name must pass `check_col` (the whitelist), so only known column
/// names are ever formatted into SQL.
fn col_sql(t: &TableDef, c: &str) -> Result<String> {
    if t.name == "expenses" && c == "paid_day" {
        return Ok("COALESCE(paid_at, purchased_at)".into());
    }
    check_col(t, c)?;
    Ok(c.to_string())
}

/// Moves a work item to another project with everything it holds - a phase's
/// items and every AI note inside either - in the caller's transaction. Done in
/// SQL so nothing is missed, however many rows there are.
/// The item itself becomes top-level (`parent_id = NULL`) in the new project.
/// Used by: the `work_move` command (lib.rs).
pub fn move_work_item(conn: &Connection, id: i64, project_id: Option<i64>) -> Result<()> {
    let now = now_ms();
    conn.execute(
        "UPDATE meetings SET project_id=?2, updated_at=?3 WHERE work_log_id=?1 OR work_log_id IN (SELECT id FROM work_logs WHERE parent_id=?1)",
        rusqlite::params![id, project_id, now],
    )?;
    conn.execute(
        "UPDATE work_logs SET project_id=?2, updated_at=?3 WHERE parent_id=?1",
        rusqlite::params![id, project_id, now],
    )?;
    conn.execute(
        "UPDATE work_logs SET project_id=?2, parent_id=NULL, updated_at=?3 WHERE id=?1",
        rusqlite::params![id, project_id, now],
    )?;
    normalize_work_tree(conn, id)
}

/// The stamp after `old`: the clock, or `old + 1` when the clock is at or
/// behind it (a device whose clock ran fast once keeps counting from there).
/// Never smaller, never equal; `None` only once `old` has reached the limit.
/// (`checked_add` returns `None` instead of overflowing; `?` then returns
/// `None` from the function.) Used by: `touch`, merge.rs, chat_sync.rs.
pub fn next_stamp(old: i64, now: i64) -> Option<i64> {
    let next = now.max(old.checked_add(1)?);
    (next <= MAX_STAMP).then_some(next)
}

/// Whole-table form of [`normalize_work_tree`]: only a phase of the same
/// project can be a parent, and a phase has none. Rows written without going
/// through `upsert` (sync merges, restored files) are fixed by this. One pass
/// is enough: it only clears `parent_id`, which no rule depends on.
/// Returns how many rows it fixed; those get a new `updated_at` so a later
/// merge sees the fix as the newer edit.
/// Used by: `open_live`, merge.rs.
pub fn normalize_work_all(conn: &Connection) -> Result<usize> {
    let now = now_ms();
    let a = conn.execute("UPDATE work_logs SET parent_id=NULL, updated_at=?1 WHERE parent_id IS NOT NULL AND (kind='phase' OR parent_id=id)", [now])?;
    let b = conn.execute(
        "UPDATE work_logs SET parent_id=NULL, updated_at=?1 WHERE parent_id IS NOT NULL AND NOT EXISTS (
           SELECT 1 FROM work_logs p WHERE p.id=work_logs.parent_id AND p.kind='phase' AND p.project_id IS work_logs.project_id)",
        [now],
    )?;
    Ok(a + b)
}

/// Opens a foreign database file read-only and checks that it looks like ours.
/// Checks: SQLite's integrity check passes, a `meta` table exists, and its
/// `last_modified` (if any) is a valid stamp. Returns that stamp (0 if none).
/// Used by: sync.rs (before any downloaded or manual file is used), tests.
pub fn validate_db_file(path: &Path) -> Result<i64> {
    let conn = open_read_only(path)?;
    let ok: String = conn.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
    if ok != "ok" {
        return Err(Error::msg(format!("손상된 DB 파일입니다: {ok}")));
    }
    let lm = meta_value(&conn, "last_modified")
        .map_err(|_| Error::msg("Self Manager DB 파일이 아닙니다"))?;
    // A missing stamp is an old/blank file (0); a present one must be a stamp
    // this app could have written. Anything else is refused, not guessed at.
    match lm {
        None => Ok(0),
        Some(v) => parse_stamp(&v)
            .ok_or_else(|| Error::msg(format!("DB 파일의 저장 시각이 올바르지 않습니다 ({v})"))),
    }
}

/// Highest `last_modified` a file may carry: the end of year 9999 (ms). Every
/// file this app writes stays at or below it (see `touch`).
pub const MAX_STAMP: i64 = 253_402_300_799_999;

/// The one way a stored stamp is read, everywhere: plain decimal digits (no
/// sign, spaces or other text), within 0..=MAX_STAMP.
/// Used by: this module, merge.rs.
pub fn parse_stamp(v: &str) -> Option<i64> {
    if v.is_empty() || !v.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    v.parse::<i64>().ok().filter(|n| *n <= MAX_STAMP)
}

/// Moves the whole WAL into the main file, or fails. SQLite reports a partial
/// checkpoint (another reader still needs old pages) in its result row rather
/// than as an error, so the row is checked: only then is the main file alone a
/// complete copy that may be copied, renamed or have its side files removed.
/// (WAL = write-ahead log: recent commits sit in a `-wal` side file until a
/// checkpoint copies them into the main file.) Used by: `replace_inner`, merge.rs.
pub fn checkpoint_fully(conn: &Connection) -> Result<()> {
    let (busy, log, done): (i64, i64, i64) =
        conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?;
    // Not in WAL mode: log and done are -1 and there is nothing to move.
    if busy != 0 || done != log {
        return Err(Error::msg("데이터베이스를 다른 작업이 사용 중이라 지금은 교체할 수 없습니다. 잠시 후 다시 시도해 주세요."));
    }
    Ok(())
}

/// The `last_modified` stamp of an open connection; 0 when missing or invalid.
/// Used by: `touch`, `replace_inner`, `Db::last_modified`, merge.rs, chat_sync.rs.
pub fn read_stamp(conn: &Connection) -> Result<i64> {
    Ok(meta_value(conn, "last_modified")?
        .and_then(|v| parse_stamp(&v))
        .unwrap_or(0))
}

/// Opens the live DB at `path` and finishes what a crash may have left there.
/// Side files it cleans up next to `live.db`: `live.db.incoming-*` (a staged
/// restore) and `live.db.before-load.new-*` that no committed restore points to.
fn open_at(path: &Path) -> Result<Connection> {
    // If the repair itself cannot run (only a hand-made file at the stamp
    // limit), the app still starts on the file as it is.
    let conn = open_live(path).or_else(|_| open_conn(path))?;
    // A restore cut short (crash) may have left work behind: its committed
    // before-load copy is put in place now; files of restores that never
    // committed are removed (the current before-load is never among them).
    let backup = path.with_extension("db.before-load");
    promote_before_load(&conn, &backup);
    let pending = meta_value(&conn, "before_load_pending").ok().flatten();
    if let (Some(dir), Some(base)) = (path.parent(), path.file_name().and_then(|n| n.to_str())) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            let still_pending = pending
                .as_ref()
                .is_some_and(|id| n.starts_with(&format!("{base}.before-load.new-{id}")));
            if n.starts_with(&format!("{base}.incoming-"))
                || (n.starts_with(&format!("{base}.before-load.new-")) && !still_pending)
            {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    Ok(conn)
}

// `impl Db` = the methods of `Db` (like a Python class body). `&self` is
// `self`; the struct is shared between threads, so mutation goes through its
// locks rather than `&mut self`.
impl Db {
    /// Opens the live DB at app start (lib.rs `run`).
    pub fn open(path: PathBuf) -> Result<Self> {
        let conn = open_at(&path)?;
        Ok(Db {
            conn: Mutex::new(Some(conn)),
            path: std::sync::RwLock::new(path),
        })
    }

    /// The live DB file in use.
    pub fn path(&self) -> PathBuf {
        self.path.read().map(|p| p.clone()).unwrap_or_default()
    }

    /// Continues on another live DB file (another profile's). The new file is
    /// opened before the current one is let go, so a failure changes nothing.
    /// Assigning into `*guard` drops (closes) the old connection.
    /// Used by: profiles.rs (`switch`).
    pub fn switch_to(&self, path: PathBuf) -> Result<()> {
        let conn = open_at(&path)?;
        let mut guard = self
            .conn
            .lock()
            .map_err(|_| Error::msg("db lock poisoned"))?;
        *guard = Some(conn);
        *self
            .path
            .write()
            .map_err(|_| Error::msg("db path lock poisoned"))? = path;
        Ok(())
    }

    /// Runs `f` with the connection while holding the lock, and returns what
    /// `f` returns. For reads (or writes that manage their own transaction);
    /// it does not stamp `last_modified` - use `write` for edits.
    /// `<T>` makes it generic: `f` may return any type.
    /// Used by: nearly every command and module that reads data.
    pub fn with<T>(&self, f: impl FnOnce(&mut Connection) -> Result<T>) -> Result<T> {
        let mut guard = self
            .conn
            .lock()
            .map_err(|_| Error::msg("db lock poisoned"))?;
        let conn = guard
            .as_mut()
            .ok_or_else(|| Error::msg("DB가 닫혀 있습니다"))?;
        f(conn)
    }

    /// Runs `f` in a transaction and stamps the auto-save time on success, if
    /// it changed any row: a stamp alone would have sync upload the whole DB.
    /// If `f` returns an error, `?` leaves before `commit`, and the dropped
    /// transaction rolls back: nothing of it is saved.
    /// Used by: every command and module that edits data.
    pub fn write<T>(&self, f: impl FnOnce(&rusqlite::Transaction) -> Result<T>) -> Result<T> {
        self.with(|conn| {
            let tx = conn.transaction()?;
            let before = tx.total_changes();
            let out = f(&tx)?;
            if tx.total_changes() != before {
                touch(&tx)?;
            }
            tx.commit()?;
            Ok(out)
        })
    }

    /// A value from the live DB's `meta` table (None if the key is absent).
    pub fn meta_get(&self, key: &str) -> Result<Option<String>> {
        self.with(|c| meta_value(c, key))
    }

    /// The live DB's auto-save stamp (0 if missing). Sync compares it with
    /// `device.synced_local_modified` to see whether this device has edits.
    pub fn last_modified(&self) -> Result<i64> {
        self.with(|c| read_stamp(c))
    }

    /// Consistent copy of the live DB (works while WAL has uncheckpointed pages).
    /// `VACUUM INTO` writes a fresh, compact single file; `dest` must not exist.
    /// Used by: sync.rs (manual save, upload, merge input).
    pub fn snapshot_to(&self, dest: &Path) -> Result<()> {
        if dest.exists() {
            std::fs::remove_file(dest)?;
        }
        let dest_str = dest.to_string_lossy().to_string();
        self.with(|c| {
            c.execute("VACUUM INTO ?1", [&dest_str])?;
            Ok(())
        })
    }

    /// Replaces the live DB's content with `src` (already validated), atomically
    /// and under SQLite's locks; the previous content is kept as
    /// `live.db.before-load`.
    /// Used by: sync.rs (manual load, "드라이브 백업 불러오기").
    pub fn replace_with(&self, src: &Path) -> Result<()> {
        self.replace_inner(src, None).map(|_| ())
    }

    /// Like `replace_with`, but only if the live DB is still at `expected_lm`.
    /// The check and the swap happen under the same lock, so an edit made after
    /// a sync decided "nothing changed here" can never be overwritten.
    /// Returns false (and changes nothing) when the DB was edited meanwhile.
    /// Used by: sync.rs (automatic download and merge results).
    pub fn replace_if_unchanged(&self, src: &Path, expected_lm: i64) -> Result<bool> {
        self.replace_inner(src, Some(expected_lm))
    }

    /// The work of `replace_with` (`expected_lm` None: always) and
    /// `replace_if_unchanged` (Some: only at that stamp). The content is copied
    /// table by table into the open live file instead of renaming files, so
    /// every open connection (also another process) stays valid and sees the
    /// change atomically. Steps are numbered in the comments below.
    ///
    /// Rust note: `(|| -> Result<..> { ... })()` defines a closure and calls it
    /// at once, so `?` inside only leaves that block; the code after it can
    /// then clean up (delete temp files) whatever the outcome. [`with_attached`]
    /// works the same way for the DETACH after each attached step.
    fn replace_inner(&self, src: &Path, expected_lm: Option<i64>) -> Result<bool> {
        // 1. Prepare the incoming file beside the live one: opened, migrated to
        //    this version and repaired there, so its tables match ours exactly.
        //    The live DB is not involved yet; a failure here changes nothing.
        // A name of its own per restore: two restores at once (manual and Drive)
        // never share - or overwrite - each other's prepared file.
        // The file this restore is for; checked again under the connection lock,
        // so a profile switch in between can never get another profile's content.
        let live = self.path();
        let staged = PathBuf::from(format!("{}.incoming-{}", live.display(), hex_id()));
        let remove_staged = || {
            let _ = std::fs::remove_file(&staged);
            for suffix in ["-wal", "-shm"] {
                let _ = std::fs::remove_file(format!("{}{suffix}", staged.display()));
            }
        };
        remove_staged();
        let prepared = (|| -> Result<()> {
            std::fs::copy(src, &staged)?;
            let c = open_live(&staged)?;
            checkpoint_fully(&c)?;
            Ok(())
        })();
        if let Err(e) = prepared {
            remove_staged();
            return Err(e);
        }

        // 2. Keep a copy of what will be replaced, then copy the new content in
        //    through SQLite in one write transaction. SQLite's locks cover every
        //    connection to the file (also another process, e.g. an older build of
        //    this app): nobody writes during a copy, readers see all old or all new.
        //
        //    The copy is made under the write lock and finished as its own file
        //    (`before-load.new-<id>`); the current `before-load` is not touched.
        //    The restore then commits only if no connection at all committed in
        //    between (SQLite's data_version, which every commit changes), so the
        //    copy is exactly what was replaced. The restore records "<id> is the
        //    new before-load" in the same transaction; afterwards the file is put
        //    in place - or at the next start, should the app stop first. A restore
        //    that doesn't commit just deletes its new file.
        let backup = live.with_extension("db.before-load");
        let result = self.with(|conn| {
            if self.path() != live {
                return Err(Error::msg("프로필이 바뀌어 불러오기를 중단했습니다"));
            }
            // An earlier restore's copy still waiting to be put in place holds the
            // only rollback of what that restore replaced: settle it first, and
            // restore nothing more until it is in place.
            promote_before_load(conn, &backup);
            let pending_error = || {
                Error::msg("지난번 불러오기의 이전 상태 사본(live.db.before-load)을 아직 제자리에 두지 못했습니다. 그 파일을 열어 둔 프로그램을 닫고 다시 시도해 주세요.")
            };
            // Checked again under each write lock below: another process may
            // commit its own pending copy at any moment in between.
            let has_pending = |c: &Connection| -> Result<bool> { Ok(c.query_row("SELECT 1 FROM meta WHERE key='before_load_pending'", [], |_| Ok(())).optional()?.is_some()) };
            if has_pending(conn)? {
                return Err(pending_error());
            }
            // Up to three tries: a try whose copy went stale (another
            // connection committed between a and b) starts over with a new id.
            for _attempt in 0..3 {
                let id = hex_id();
                let fresh = PathBuf::from(format!("{}.new-{id}", backup.display()));
                let drop_fresh = || {
                    let _ = std::fs::remove_file(&fresh);
                    let _ = std::fs::remove_file(format!("{}-journal", fresh.display()));
                };
                // a. The copy, under the write lock.
                let taken = with_attached(conn, &fresh, "prev", |conn| -> Result<Option<i64>> {
                    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
                    // "Only if nothing was typed meanwhile."
                    if expected_lm.is_some_and(|e| e != read_stamp(&tx).unwrap_or(-1)) {
                        return Ok(None);
                    }
                    if has_pending(&tx)? {
                        return Err(pending_error());
                    }
                    copy_schema_and_rows(&tx, "main", "prev")?;
                    let version = data_version(&tx)?;
                    tx.commit()?;
                    Ok(Some(version))
                });
                let version = match taken {
                    Ok(Some(v)) => v,
                    Ok(None) => {
                        drop_fresh();
                        return Ok(false);
                    }
                    Err(e) => {
                        drop_fresh();
                        return Err(e);
                    }
                };
                // b. The restore - only if nothing at all was committed since (a).
                let copied = with_attached(conn, &staged, "incoming", |conn| -> Result<bool> {
                    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
                    if data_version(&tx)? != version {
                        return Ok(false);
                    }
                    // Never replace another restore's marker, and only point to
                    // a copy that really is on disk.
                    if has_pending(&tx)? {
                        return Err(pending_error());
                    }
                    if !fresh.exists() {
                        return Err(Error::msg("이전 상태 사본을 만들지 못해 불러오지 않았습니다. 다시 시도해 주세요."));
                    }
                    let tables = strings(&tx, "SELECT name FROM main.sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'")?;
                    // Each table: empty it, then copy in the columns both
                    // files have (the staged file was migrated to this
                    // version above, so normally that is all of them).
                    for t in &tables {
                        let cols = |db: &str| strings(&tx, &format!("SELECT name FROM pragma_table_info('{t}', '{db}')"));
                        let theirs = cols("incoming")?;
                        let shared: Vec<String> = cols("main")?.into_iter().filter(|c| theirs.contains(c)).map(|c| format!("\"{c}\"")).collect();
                        tx.execute(&format!("DELETE FROM main.\"{t}\""), [])?;
                        if !shared.is_empty() {
                            let list = shared.join(",");
                            tx.execute(&format!("INSERT INTO main.\"{t}\" ({list}) SELECT {list} FROM incoming.\"{t}\""), [])?;
                        }
                    }
                    set_meta(&tx, "before_load_pending", &id)?;
                    tx.commit()?;
                    Ok(true)
                });
                match copied {
                    Ok(true) => {
                        promote_before_load(conn, &backup);
                        return Ok(true);
                    }
                    Ok(false) => {
                        drop_fresh();
                        if expected_lm.is_some() {
                            return Ok(false); // something changed: the caller asked for "unchanged only"
                        }
                    }
                    Err(e) => {
                        drop_fresh();
                        return Err(e);
                    }
                }
            }
            Err(Error::msg("다른 곳에서 계속 편집 중이라 불러오지 못했습니다. 다른 Self Manager 창을 닫고 다시 시도해 주세요."))
        });
        remove_staged();
        result
    }
}

/// SQLite's counter that changes whenever another connection commits to the file.
fn data_version(conn: &Connection) -> Result<i64> {
    Ok(conn.query_row("PRAGMA data_version", [], |r| r.get(0))?)
}

/// Runs `f` with the file `path` attached to `conn` as database `alias`
/// (its tables are then `alias.name`), and detaches it again afterwards
/// whatever `f` returned; a failed DETACH is ignored. Returns what `f` returns.
/// Used by: `replace_inner` (the rollback copy, the incoming file).
fn with_attached<T>(
    conn: &mut Connection,
    path: &Path,
    alias: &str,
    f: impl FnOnce(&mut Connection) -> Result<T>,
) -> Result<T> {
    conn.execute(
        &format!("ATTACH DATABASE ?1 AS {alias}"),
        [path.to_string_lossy().as_ref()],
    )?;
    let r = f(conn);
    let _ = conn.execute(&format!("DETACH DATABASE {alias}"), []);
    r
}

/// The first column of every row `sql` returns, as strings (a list of names).
/// (The `let rows` is needed: the rows borrow `st`, which must outlive them.)
/// Used by: `replace_inner` (table and column names).
fn strings(conn: &Connection, sql: &str) -> Result<Vec<String>> {
    let mut st = conn.prepare(sql)?;
    let rows = st
        .query_map([], |r| r.get(0))?
        .collect::<std::result::Result<_, _>>()?;
    Ok(rows)
}

/// Puts the before-load copy of the last committed restore in place, if one is
/// still waiting (the restore records its id; see `replace_inner`). Run after a
/// restore and whenever the DB opens; a failure just leaves it for next time.
fn promote_before_load(conn: &Connection, backup: &Path) {
    if let Some(id) = pending_before_load(conn) {
        settle_before_load(conn, backup, &id);
    }
}

/// The id of the before-load copy waiting to be put in place, if any.
fn pending_before_load(conn: &Connection) -> Option<String> {
    meta_value(conn, "before_load_pending")
        .ok()
        .flatten()
        .filter(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Puts the copy `id` in place and clears its marker - that marker only.
fn settle_before_load(conn: &Connection, backup: &Path, id: &str) {
    let fresh = PathBuf::from(format!("{}.new-{id}", backup.display()));
    let done = if fresh.exists() {
        std::fs::rename(&fresh, backup).is_ok()
    } else {
        true
    };
    if done {
        // Only the marker that was read: a newer restore (e.g. in another
        // process) may have left its own marker meanwhile, which must stay.
        let _ = conn.execute(
            "DELETE FROM meta WHERE key='before_load_pending' AND value=?1",
            [id],
        );
    }
}

/// Builds a full copy of database `from` in the (empty) attached database
/// `to` - same tables, indexes and rows, same schema version - inside the
/// caller's transaction. Used where VACUUM INTO can't be (it can't run in one).
/// It replays each object's stored `CREATE` statement with `to.` put before
/// the name (via the regex), then copies the rows.
fn copy_schema_and_rows(conn: &Connection, from: &str, to: &str) -> Result<()> {
    let objects: Vec<(String, String, String)> = {
        let mut st = conn.prepare(&format!(
            "SELECT type, name, sql FROM {from}.sqlite_master WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' AND type IN ('table','index')
             ORDER BY CASE type WHEN 'table' THEN 0 ELSE 1 END"
        ))?;
        let rows = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<std::result::Result<_, _>>()?;
        rows
    };
    // "CREATE [UNIQUE] TABLE|INDEX [IF NOT EXISTS] name" -> the same, in `to`.
    let head = crate::literal_regex(
        r#"(?is)^\s*(CREATE\s+(?:UNIQUE\s+)?(?:TABLE|INDEX)\s+(?:IF\s+NOT\s+EXISTS\s+)?)"#,
    );
    for (kind, name, sql) in &objects {
        let m = head
            .find(sql)
            .ok_or_else(|| Error::msg(format!("알 수 없는 스키마: {name}")))?;
        conn.execute_batch(&format!("{}{to}.{}", &sql[..m.end()], &sql[m.end()..]))?;
        if kind == "table" {
            conn.execute(
                &format!("INSERT INTO {to}.\"{name}\" SELECT * FROM {from}.\"{name}\""),
                [],
            )?;
        }
    }
    let version: i64 = conn.query_row(&format!("PRAGMA {from}.user_version"), [], |r| r.get(0))?;
    conn.execute_batch(&format!("PRAGMA {to}.user_version = {version};"))?;
    Ok(())
}

/// Marks the DB as changed. The stamp never goes back: sync takes "same stamp
/// as the last sync" to mean "unchanged", and every sync point is a stamp this
/// DB already passed, so a strictly increasing stamp can never land on one.
///
/// The limit (year 9999) is out of reach from any real clock; only a
/// hand-made file can bring a stamp there. Then saving fails loudly rather
/// than letting edits go unnoticed by sync.
/// Used by: `Db::write`, `open_live`, merge.rs.
pub fn touch(conn: &Connection) -> Result<()> {
    let next = next_stamp(read_stamp(conn)?, now_ms())
        .ok_or_else(|| Error::msg("이 DB의 저장 시각이 한계(9999년)에 도달해 더 저장할 수 없습니다. 정상적인 백업을 불러와 주세요."))?;
    set_meta(conn, "last_modified", &next.to_string())?;
    mark_writer(conn)?;
    Ok(())
}

// ---------- JSON <-> SQL conversion ----------

/// A JSON value from the frontend as an SQLite value: booleans become 0/1,
/// whole numbers INTEGER, other numbers REAL, arrays/objects their JSON text.
pub fn to_sql(v: &Value) -> SqlValue {
    match v {
        Value::Null => SqlValue::Null,
        Value::Bool(b) => SqlValue::Integer(*b as i64),
        Value::Number(n) => match n.as_i64() {
            Some(i) => SqlValue::Integer(i),
            None => SqlValue::Real(n.as_f64().unwrap_or(0.0)),
        },
        Value::String(s) => SqlValue::Text(s.clone()),
        other => SqlValue::Text(other.to_string()),
    }
}

/// An SQLite value as JSON. BLOBs (not used by the schema) become null.
pub fn from_sql(v: ValueRef) -> Value {
    match v {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => Value::from(i),
        ValueRef::Real(f) => serde_json::Number::from_f64(f)
            .map(Value::Number)
            .unwrap_or(Value::Null),
        ValueRef::Text(t) => Value::String(String::from_utf8_lossy(t).into_owned()),
        ValueRef::Blob(_) => Value::Null,
    }
}

/// Runs a query and returns every row as a JSON object keyed by column name.
/// `params` fill the `?` placeholders in order. `prepare_cached` reuses the
/// compiled statement when the same SQL text runs again.
/// Used by: this module, queries.rs, attachments.rs, calendar.rs, lib.rs.
pub fn query_json(conn: &Connection, sql: &str, params: &[SqlValue]) -> Result<Vec<Value>> {
    let mut stmt = conn.prepare_cached(sql)?;
    let names: Vec<String> = stmt.column_names().map(String::from).collect();
    let mut rows = stmt.query(params_from_iter(params.iter()))?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        let mut obj = Map::with_capacity(names.len());
        for (i, n) in names.iter().enumerate() {
            obj.insert(n.clone(), from_sql(row.get_ref(i)?));
        }
        out.push(Value::Object(obj));
    }
    Ok(out)
}

// ---------- Generic CRUD ----------

/// One condition of a list query, as the frontend sends it:
/// `{ col, op, value }`. `op` is one of `= != < <= > >= like null notnull in`
/// (`in` takes an array). `#[derive(Deserialize)]` lets serde build it from
/// the command's JSON argument; `Default` gives empty values for missing ones.
#[derive(Deserialize, Default)]
pub struct Filter {
    pub col: String,
    pub op: String,
    #[serde(default)]
    pub value: Value,
}

/// The `query` argument of `db_list` / `db_stats`: filters (all must match),
/// a free-text search over the table's `search` columns, the order, paging
/// (limit defaults to 500, at most 5000) and the columns to leave out.
#[derive(Deserialize, Default)]
pub struct ListQuery {
    #[serde(default)]
    pub filters: Vec<Filter>,
    #[serde(default)]
    pub search: Option<String>,
    /// e.g. [["due_at","asc"],["id","desc"]]
    #[serde(default)]
    pub order: Vec<(String, String)>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
    /// Large columns the list does not show. Each comes as `has_<column>`
    /// instead: 1 when it holds something, else 0. Only `db_list` reads it.
    #[serde(default)]
    pub omit: Vec<String>,
}

/// The whitelisted table `name`, or an "unknown table" error.
fn table_def(name: &str) -> Result<&'static TableDef> {
    schema::table(name).ok_or_else(|| Error::msg(format!("unknown table {name}")))
}

/// Accepts a column that may appear in a filter or order: a writable column,
/// or `id`, `updated_at` and (where the table has it) `created_at`.
fn check_col(t: &TableDef, col: &str) -> Result<()> {
    if col == "id"
        || col == "updated_at"
        || (col == "created_at" && t.has_created)
        || t.cols.contains(&col)
    {
        Ok(())
    } else {
        Err(Error::msg(format!("unknown column {}.{col}", t.name)))
    }
}

/// Everything a reader sees in a rich-text value (the editor's blocks as
/// JSON), a line per block: its text, table cells, link addresses, and the
/// name, caption and address of a file. Other text is returned as it is.
/// (`chat::rich_plain` is for reading aloud: it leaves tables and links out.)
fn rich_text(v: &str) -> String {
    /// The runs of one line joined, so a word that is half bold stays one;
    /// link addresses go to `out`.
    fn inline(c: &Value, out: &mut Vec<String>) -> String {
        match c {
            Value::String(s) => s.clone(),
            Value::Array(a) => a
                .iter()
                .map(|x| match x["text"].as_str() {
                    Some(t) => t.to_string(),
                    None => {
                        out.extend(x["href"].as_str().map(String::from));
                        inline(&x["content"], out)
                    }
                })
                .collect(),
            _ => String::new(),
        }
    }
    fn walk(blocks: &[Value], out: &mut Vec<String>) {
        for b in blocks {
            let content = &b["content"];
            let line = inline(content, out);
            out.push(line);
            for row in content["rows"].as_array().into_iter().flatten() {
                for cell in row["cells"].as_array().into_iter().flatten() {
                    // A cell is its runs, or (newer) an object holding them.
                    let runs = if cell.is_object() {
                        &cell["content"]
                    } else {
                        cell
                    };
                    let line = inline(runs, out);
                    out.push(line);
                }
            }
            for p in ["name", "caption", "url"] {
                // "sm-att://<id>" is this app's own address of a stored file.
                out.extend(
                    b["props"][p]
                        .as_str()
                        .filter(|s| !s.starts_with("sm-att://"))
                        .map(String::from),
                );
            }
            if let Some(children) = b["children"].as_array() {
                walk(children, out);
            }
        }
    }
    let blocks = v
        .trim_start()
        .starts_with('[')
        .then(|| serde_json::from_str::<Vec<Value>>(v).ok())
        .flatten();
    match blocks {
        Some(b) if b.iter().all(|x| x["type"].is_string()) => {
            let mut out = Vec::new();
            walk(&b, &mut out);
            out.join("\n")
        }
        _ => v.to_string(),
    }
}

/// The same for a diary entry's `values_json` ({field: text, ...}): the texts,
/// without the field names.
fn diary_text(v: &str) -> String {
    fn texts(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::String(s) => out.push(rich_text(s)),
            Value::Array(a) => a.iter().for_each(|x| texts(x, out)),
            Value::Object(o) => o.values().for_each(|x| texts(x, out)),
            _ => {}
        }
    }
    match serde_json::from_str::<Value>(v) {
        Ok(j @ Value::Object(_)) => {
            let mut out = Vec::new();
            texts(&j, &mut out);
            out.join("\n")
        }
        _ => v.to_string(),
    }
}

/// Search columns written with the rich editor (or, by older versions, as plain text).
const RICH: &[&str] = &["body", "note", "memo", "description", "summary_md"];

/// The condition "some search column of `t` contains `term`", as it reads on
/// screen. Adds its values to `params`.
fn search_sql(t: &TableDef, term: &str, params: &mut Vec<SqlValue>) -> String {
    // What the user types is text: % and _ are no wildcards.
    let like = |s: &str| {
        let s = s
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        SqlValue::Text(format!("%{s}%"))
    };
    let shown = like(term);
    // The term as the editor's JSON holds it (a quote is \" there).
    let json = Value::from(term).to_string();
    let stored = like(&json[1..json.len() - 1]);
    let mut ors = Vec::new();
    for c in t.search {
        if *c == "values_json" {
            params.push(shown.clone());
            ors.push(format!("diary_text({c}) LIKE ? ESCAPE '\\'"));
        } else if RICH.contains(c) {
            // Read as blocks only where the stored text has the term at all.
            params.extend([shown.clone(), stored.clone(), shown.clone()]);
            ors.push(format!("(({c} LIKE ? ESCAPE '\\' OR {c} LIKE ? ESCAPE '\\') AND rich_text({c}) LIKE ? ESCAPE '\\')"));
        } else {
            params.push(shown.clone());
            ors.push(format!("{c} LIKE ? ESCAPE '\\'"));
        }
    }
    format!("({})", ors.join(" OR "))
}

/// The WHERE part of a list query (filters and search), shared by [`list`] and [`stats`].
/// Returns the SQL text (empty, or starting with " WHERE") and the values for
/// its `?` placeholders, in order. An `in` with an empty list matches nothing
/// (`0` is false in SQL).
fn where_sql(t: &TableDef, q: &ListQuery) -> Result<(String, Vec<SqlValue>)> {
    let mut params: Vec<SqlValue> = Vec::new();
    let mut wheres: Vec<String> = Vec::new();
    for f in &q.filters {
        let col = col_sql(t, &f.col)?;
        let clause = match f.op.as_str() {
            "=" | "!=" | "<" | "<=" | ">" | ">=" => {
                params.push(to_sql(&f.value));
                format!("{col} {} ?", f.op)
            }
            "like" => {
                params.push(to_sql(&f.value));
                format!("{col} LIKE ?")
            }
            "null" => format!("{col} IS NULL"),
            "notnull" => format!("{col} IS NOT NULL"),
            "in" => {
                let arr = f.value.as_array().cloned().unwrap_or_default();
                if arr.is_empty() {
                    "0".to_string()
                } else {
                    let marks = vec!["?"; arr.len()].join(",");
                    params.extend(arr.iter().map(to_sql));
                    format!("{col} IN ({marks})")
                }
            }
            op => return Err(Error::msg(format!("bad operator {op}"))),
        };
        wheres.push(clause);
    }
    if let Some(s) = q.search.as_ref().filter(|s| !s.trim().is_empty()) {
        if !t.search.is_empty() {
            wheres.push(search_sql(t, s.trim(), &mut params));
        }
    }
    Ok((
        if wheres.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", wheres.join(" AND "))
        },
        params,
    ))
}

/// The columns a list query reads: all, or all but the ones in `q.omit`.
fn select_sql(t: &TableDef, q: &ListQuery) -> Result<String> {
    if q.omit.is_empty() {
        return Ok("*".into());
    }
    let mut out = vec!["id".to_string()];
    for c in &q.omit {
        check_col(t, c)?;
        out.push(format!(
            "({c} IS NOT NULL AND {c} NOT IN ('', '[]')) AS has_{c}"
        ));
    }
    let kept = t.cols.iter().filter(|c| !q.omit.iter().any(|o| o == *c));
    out.extend(kept.map(|c| c.to_string()));
    out.push("updated_at".into());
    if t.has_created {
        out.push("created_at".into());
    }
    Ok(out.join(", "))
}

/// Rows of `table` matching `q`, as JSON objects (all columns but `q.omit`).
/// Used by: the `db_list` command (lib.rs).
pub fn list(conn: &Connection, table: &str, q: &ListQuery) -> Result<Vec<Value>> {
    let t = table_def(table)?;
    let (wh, params) = where_sql(t, q)?;
    let mut sql = format!("SELECT {} FROM {}{wh}", select_sql(t, q)?, t.name);
    if !q.order.is_empty() {
        let mut parts = Vec::new();
        for (c, d) in &q.order {
            let c = col_sql(t, c)?;
            let dir = if d.eq_ignore_ascii_case("desc") {
                "DESC"
            } else {
                "ASC"
            };
            parts.push(format!("{c} {dir}"));
        }
        sql.push_str(" ORDER BY ");
        sql.push_str(&parts.join(", "));
    }
    sql.push_str(&format!(
        " LIMIT {} OFFSET {}",
        q.limit.unwrap_or(500).clamp(1, 5000),
        q.offset.unwrap_or(0).max(0)
    ));
    query_json(conn, &sql, &params)
}

/// Count, sum of `sum` and the range of `span` over every row the query
/// matches: a list is capped (5000 rows), its totals must not be.
/// Returns `{count, sum, first, last}` (`first`/`last` = the earliest and
/// latest 'YYYY-MM-DD' of `span`). Used by: the `db_stats` command (lib.rs).
pub fn stats(
    conn: &Connection,
    table: &str,
    q: &ListQuery,
    sum: &str,
    span: &str,
) -> Result<Value> {
    let t = table_def(table)?;
    let s = col_sql(t, sum)?;
    let d = col_sql(t, span)?;
    let (wh, params) = where_sql(t, q)?;
    let sql = format!("SELECT COUNT(*) AS count, COALESCE(SUM({s}), 0) AS sum, MIN(substr({d},1,10)) AS first, MAX(substr({d},1,10)) AS last FROM {}{wh}", t.name);
    Ok(query_json(conn, &sql, &params)?
        .into_iter()
        .next()
        .unwrap_or(Value::Null))
}

/// One row by id, or `None` if there is none.
/// Used by: lib.rs (`db_get` and meeting/attachment/event commands), `upsert`.
pub fn get(conn: &Connection, table: &str, id: i64) -> Result<Option<Value>> {
    let t = table_def(table)?;
    Ok(query_json(
        conn,
        &format!("SELECT * FROM {} WHERE id=?", t.name),
        &[SqlValue::Integer(id)],
    )?
    .into_iter()
    .next())
}

/// The error `check_unchanged` fails with (the frontend looks for this text).
pub const ROW_CHANGED: &str = "다른 곳에서 먼저 바뀐 내용이 있어 저장하지 않았습니다.";

/// Fails with [`ROW_CHANGED`] unless row `id` exists and holds every value of
/// `expect` (numbers compare by value: 1 == 1.0). A missing id fails too.
/// Used by: lib.rs (`db_bulk`).
pub fn check_unchanged(
    conn: &Connection,
    table: &str,
    id: Option<i64>,
    expect: &Map<String, Value>,
) -> Result<()> {
    let row = match id {
        Some(id) => get(conn, table, id)?,
        None => None,
    };
    let same = |a: &Value, b: &Value| {
        a == b || matches!((a.as_f64(), b.as_f64()), (Some(x), Some(y)) if x == y)
    };
    match row {
        Some(row)
            if expect
                .iter()
                .all(|(k, v)| same(row.get(k).unwrap_or(&Value::Null), v)) =>
        {
            Ok(())
        }
        _ => Err(Error::msg(ROW_CHANGED)),
    }
}

/// Insert when `row.id` is absent, otherwise update only the provided columns.
/// Every key of `row` must be a writable column (else an error, nothing
/// written); `id` / `created_at` / `updated_at` in it are ignored and set
/// here. A new row gets a [`new_id`]. Returns the row as stored afterwards, or
/// null when the row to update no longer exists. Also applies the per-table
/// rules (work tree, expense days). Runs in the caller's transaction (`Db::write`).
/// Used by: lib.rs (`db_upsert`, `db_bulk`, meetings), notif.rs, attachments.rs.
pub fn upsert(conn: &Connection, table: &str, row: &Map<String, Value>) -> Result<Value> {
    let t = table_def(table)?;
    let now = now_ms();
    let id = row.get("id").and_then(Value::as_i64);
    let mut cols: Vec<&str> = Vec::new();
    let mut vals: Vec<SqlValue> = Vec::new();
    for (k, v) in row {
        if k == "id" || k == "updated_at" || k == "created_at" {
            continue;
        }
        if !t.cols.contains(&k.as_str()) {
            return Err(Error::msg(format!("unknown column {}.{k}", t.name)));
        }
        cols.push(k.as_str());
        vals.push(to_sql(v));
    }
    let row_id = match id {
        Some(id) => {
            let mut sets: Vec<String> = cols.iter().map(|c| format!("{c}=?")).collect();
            sets.push("updated_at=?".into());
            vals.push(SqlValue::Integer(now));
            vals.push(SqlValue::Integer(id));
            let n = conn.execute(
                &format!("UPDATE {} SET {} WHERE id=?", t.name, sets.join(",")),
                params_from_iter(vals.iter()),
            )?;
            if n == 0 {
                // Row was deleted meanwhile (e.g. a debounced save landing after delete).
                return Ok(Value::Null);
            }
            id
        }
        None => {
            let id = new_id();
            cols.push("id");
            vals.push(SqlValue::Integer(id));
            cols.push("updated_at");
            vals.push(SqlValue::Integer(now));
            if t.has_created {
                cols.push("created_at");
                vals.push(SqlValue::Integer(now));
            }
            let marks = vec!["?"; cols.len()].join(",");
            conn.execute(
                &format!(
                    "INSERT INTO {} ({}) VALUES ({marks})",
                    t.name,
                    cols.join(",")
                ),
                params_from_iter(vals.iter()),
            )?;
            id
        }
    };
    if t.name == "work_logs" {
        normalize_work_tree(conn, row_id)?;
    }
    if t.name == "expenses" {
        // Dates only, whoever writes (notifications, subscriptions, the assistant).
        conn.execute(
            &format!("UPDATE expenses SET {EXPENSE_DAYS} WHERE id = ?1 AND {EXPENSE_DAYS_OFF}"),
            [row_id],
        )?;
    }
    get(conn, table, row_id)?.ok_or_else(|| Error::msg("row vanished"))
}

/// Work items form at most two levels: only a phase can be a parent, and a
/// phase is always top-level. Enforced on every write so no edit order (or
/// merge) can build a cycle.
fn normalize_work_tree(conn: &Connection, id: i64) -> Result<()> {
    // A phase has no parent; nothing is its own parent.
    conn.execute(
        "UPDATE work_logs SET parent_id=NULL WHERE id=?1 AND (kind='phase' OR parent_id=id)",
        [id],
    )?;
    // The parent must be a phase of the same project.
    conn.execute(
        "UPDATE work_logs SET parent_id=NULL WHERE id=?1 AND parent_id IS NOT NULL AND NOT EXISTS (
           SELECT 1 FROM work_logs p WHERE p.id=work_logs.parent_id AND p.kind='phase' AND p.project_id IS work_logs.project_id)",
        [id],
    )?;
    // An item that is not (or no longer) a phase, or moved project, lets its former children go.
    conn.execute(
        "UPDATE work_logs SET parent_id=NULL WHERE parent_id=?1 AND (
           (SELECT kind FROM work_logs WHERE id=?1) IS NOT 'phase'
           OR project_id IS NOT (SELECT project_id FROM work_logs WHERE id=?1))",
        [id],
    )?;
    Ok(())
}

/// Deletes one row and what hangs off it (see the cascade below). Deleting a
/// row that does not exist is not an error.
/// Used by: lib.rs (`db_delete`, `db_bulk`, `event_delete`, `meeting_delete`,
/// `att_delete`).
pub fn delete(conn: &Connection, table: &str, id: i64) -> Result<()> {
    let t = table_def(table)?;
    // Cascade by hand for parent/child pairs (keeps the schema FK-free so
    // whole-file restores never trip constraint checks).
    match t.name {
        "goals" => {
            conn.execute(
                "DELETE FROM attachments WHERE owner_table='goal_notes' AND owner_id IN (SELECT id FROM goal_notes WHERE goal_id=?)",
                [id],
            )?;
            conn.execute("DELETE FROM goal_notes WHERE goal_id=?", [id])?;
        }
        "daily_presets" => {
            conn.execute("DELETE FROM daily_rules WHERE preset_id=?", [id])?;
        }
        "projects" => {
            conn.execute(
                "UPDATE work_logs SET project_id=NULL WHERE project_id=?",
                [id],
            )?;
            conn.execute(
                "UPDATE meetings SET project_id=NULL WHERE project_id=?",
                [id],
            )?;
        }
        "work_logs" => {
            // Nothing is lost with an item: its AI notes and sub-items move up to
            // its parent (a phase) or to the project level.
            let parent: Option<i64> = conn
                .query_row("SELECT parent_id FROM work_logs WHERE id=?", [id], |r| {
                    r.get(0)
                })
                .optional()?
                .flatten();
            conn.execute(
                "UPDATE meetings SET work_log_id=?1 WHERE work_log_id=?2",
                rusqlite::params![parent, id],
            )?;
            conn.execute(
                "UPDATE work_logs SET parent_id=?1 WHERE parent_id=?2",
                rusqlite::params![parent, id],
            )?;
        }
        _ => {}
    }
    // Attachments belong to their record (the files themselves are garbage
    // collected once nothing references them).
    if t.name != "attachments" {
        conn.execute(
            "DELETE FROM attachments WHERE owner_table=?1 AND owner_id=?2",
            rusqlite::params![t.name, id],
        )?;
    }
    conn.execute(&format!("DELETE FROM {} WHERE id=?", t.name), [id])?;
    Ok(())
}

/// Tests only: a fresh, empty temp folder `sm-<area>-<pid>-<name>`. `area`
/// keeps the modules' folders apart (tests run in parallel), `name` the tests'
/// within one module; whatever an earlier run left there is removed first.
/// Used by: the tests of db.rs, merge.rs, profiles.rs, device.rs, calendar.rs,
/// chat_sync.rs, chat.rs.
#[cfg(test)]
pub(crate) fn test_dir(area: &str, name: &str) -> PathBuf {
    // Two tests with one folder delete each other's files, now and then: told at once
    // instead. (Each test runs on a thread with its name.)
    static OWNER: Mutex<std::collections::BTreeMap<String, String>> =
        Mutex::new(std::collections::BTreeMap::new());
    let me = std::thread::current().name().unwrap_or("").to_string();
    let owner = OWNER
        .lock()
        .unwrap()
        .entry(format!("{area}-{name}"))
        .or_insert_with(|| me.clone())
        .clone();
    assert_eq!(owner, me, "two tests use the folder {area}-{name}");
    let d = std::env::temp_dir().join(format!("sm-{area}-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A profile switch moves every later read and write to the other file, and back.
    #[test]
    fn switch_to_moves_reads_and_writes_to_the_other_file() {
        let dir = test_dir("test", "switch");
        let (a, b) = (dir.join("a").join("live.db"), dir.join("b").join("live.db"));
        std::fs::create_dir_all(a.parent().unwrap()).unwrap();
        std::fs::create_dir_all(b.parent().unwrap()).unwrap();
        let db = Db::open(a.clone()).unwrap();
        let count = |db: &Db| {
            db.with(|c| Ok(c.query_row("SELECT COUNT(*) FROM memos", [], |r| r.get::<_, i64>(0))?))
                .unwrap()
        };
        db.write(|tx| {
            upsert(
                tx,
                "memos",
                serde_json::json!({ "title": "in A" }).as_object().unwrap(),
            )
        })
        .unwrap();
        db.switch_to(b.clone()).unwrap();
        assert_eq!(db.path(), b);
        assert_eq!(count(&db), 0, "B starts empty");
        db.write(|tx| {
            upsert(
                tx,
                "memos",
                serde_json::json!({ "title": "in B" }).as_object().unwrap(),
            )
        })
        .unwrap();
        db.write(|tx| {
            upsert(
                tx,
                "memos",
                serde_json::json!({ "title": "in B too" })
                    .as_object()
                    .unwrap(),
            )
        })
        .unwrap();
        db.switch_to(a.clone()).unwrap();
        assert_eq!(count(&db), 1, "A kept only its own row");
        // A file that can't be opened leaves the current one in use.
        assert!(db
            .switch_to(dir.join("missing-dir").join("live.db"))
            .is_err());
        assert_eq!(db.path(), a);
        assert_eq!(count(&db), 1);
    }

    fn row(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    /// `check_unchanged` passes only while the row still holds the expected values.
    #[test]
    fn check_unchanged_refuses_a_row_edited_since_it_was_read() {
        let dir = test_dir("test", "unchanged");
        let db = Db::open(dir.join("live.db")).unwrap();
        let id = db
            .write(|tx| upsert(tx, "diary_entries", &row(serde_json::json!({ "date": "2026-01-02", "values_json": "{\"a\":1}", "mood": 3 }))))
            .unwrap()["id"]
            .as_i64()
            .unwrap();
        let check = |e: Value, id: Option<i64>| {
            db.with(|c| check_unchanged(c, "diary_entries", id, &row(e)))
        };
        assert!(check(
            serde_json::json!({ "values_json": "{\"a\":1}", "mood": 3.0 }),
            Some(id)
        )
        .is_ok());
        let err = check(serde_json::json!({ "values_json": "{\"a\":2}" }), Some(id)).unwrap_err();
        assert!(err.to_string().contains(ROW_CHANGED));
        assert!(check(serde_json::json!({ "mood": null }), Some(id)).is_err());
        assert!(
            check(serde_json::json!({ "mood": 3 }), Some(id + 1)).is_err(),
            "a missing row fails"
        );
        assert!(
            check(serde_json::json!({ "mood": 3 }), None).is_err(),
            "no id fails"
        );
    }

    #[test]
    fn opening_fills_withdrawal_days_left_by_an_older_app() {
        let dir = test_dir("test", "expense-open");
        let path = dir.join("live.db");
        drop(Db::open(path.clone()).unwrap());
        // What 0.2.0 writes into a file that already has the column.
        let c = Connection::open(&path).unwrap();
        c.execute("INSERT INTO expenses(id, name, amount, purchased_at, source) VALUES (7, 'old', 1, '2026-11-20 10:00', 'manual')", []).unwrap();
        drop(c);
        let db = Db::open(path).unwrap();
        let r = db.with(|c| get(c, "expenses", 7)).unwrap().unwrap();
        assert_eq!(r["purchased_at"], "2026-11-20");
        assert!(r["paid_at"].is_null());
        // Listed by the day the money leaves, which is the purchase day here.
        let q = ListQuery {
            filters: vec![Filter {
                col: "paid_day".into(),
                op: ">=".into(),
                value: serde_json::json!("2026-11-20"),
            }],
            ..Default::default()
        };
        assert_eq!(db.with(|c| list(c, "expenses", &q)).unwrap().len(), 1);
    }

    /// Only a write that changed a row counts as an edit (sync uploads after one).
    #[test]
    fn a_write_that_changes_nothing_is_no_edit() {
        let db = Db::open(test_dir("test", "no-edit").join("live.db")).unwrap();
        let at = || db.last_modified().unwrap();
        let first = at();
        db.write(|tx| Ok(tx.execute("UPDATE memos SET title='x' WHERE id=1", [])?))
            .unwrap();
        assert_eq!(at(), first);
        db.write(|tx| upsert(tx, "memos", &row(serde_json::json!({"title": "a"}))))
            .unwrap();
        let second = at();
        assert!(second > first);
        // The same value again, a key of `meta`, a deletion: all are writes.
        db.write(|tx| Ok(tx.execute("UPDATE memos SET title='a'", [])?))
            .unwrap();
        let third = at();
        assert!(third > second);
        db.write(|tx| Ok(set_meta(tx, "k", "v")?)).unwrap();
        let fourth = at();
        assert!(fourth > third);
        db.write(|tx| Ok(tx.execute("DELETE FROM memos", [])?))
            .unwrap();
        assert!(at() > fourth);
    }

    /// The files of a goal's notes go with the goal, nobody else's.
    #[test]
    fn deleting_a_goal_deletes_its_notes_files() {
        let db = Db::open(test_dir("test", "goal-files").join("live.db")).unwrap();
        db.write(|tx| {
            tx.execute_batch(
                "INSERT INTO goals(id, title) VALUES (1, 'a'), (2, 'b');
                 INSERT INTO goal_notes(id, goal_id, period_type, period_key) VALUES (10, 1, 'month', '2026-12'), (20, 2, 'month', '2026-12');
                 INSERT INTO attachments(id, owner_table, owner_id, name, sha256) VALUES
                   (1, 'goals', 1, 'x', 'x'), (2, 'goal_notes', 10, 'x', 'x'), (3, 'goal_notes', 20, 'x', 'x'), (4, 'memos', 10, 'x', 'x');",
            )?;
            delete(tx, "goals", 1)
        })
        .unwrap();
        let left = db
            .with(|c| query_json(c, "SELECT id FROM attachments ORDER BY id", &[]))
            .unwrap();
        assert_eq!(
            left,
            vec![serde_json::json!({"id": 3}), serde_json::json!({"id": 4})]
        );
    }

    /// Search finds what a reader sees, never the format it is stored in.
    #[test]
    fn search_reads_the_text_not_the_format() {
        let db = Db::open(test_dir("test", "search").join("live.db")).unwrap();
        let doc = serde_json::json!([
            {"id": "12ab", "type": "paragraph", "props": {"textAlignment": "left"}, "content": [
                {"type": "text", "text": "회의 \"확인\" ", "styles": {}},
                {"type": "link", "href": "https://example.com/map", "content": [{"type": "text", "text": "지도", "styles": {}}]}],
             "children": [{"id": "c", "type": "paragraph", "content": [{"type": "text", "text": "들여쓴 줄", "styles": {}}]}]},
            {"id": "34cd", "type": "table", "content": {"type": "tableContent", "rows": [
                {"cells": [[{"type": "text", "text": "옛 칸", "styles": {}}], {"type": "tableCell", "content": [{"type": "text", "text": "예산 50%", "styles": {}}]}]}]}},
            {"id": "56ef", "type": "image", "props": {"url": "sm-att://789", "name": "photo.png", "caption": "바다"}}
        ])
        .to_string();
        let diary = serde_json::json!({"body": doc, "mood": 4}).to_string();
        db.write(|tx| {
            for (table, v) in [
                ("memos", serde_json::json!({"title": "문서", "body": doc})),
                ("memos", serde_json::json!({"title": "옛 글", "body": "# 제목\n- \"따옴표\" 500원 a_b C:\\temp"})),
                ("diary_entries", serde_json::json!({"date": "2026-12-01", "values_json": diary})),
                ("expenses", serde_json::json!({"name": "가게", "amount": 7, "memo": doc, "url": "https://shop.example/a_b"})),
            ] {
                upsert(tx, table, &row(v))?;
            }
            Ok(())
        })
        .unwrap();
        let query = |s: &str| ListQuery {
            search: Some(s.into()),
            ..Default::default()
        };
        let found = |table: &str, s: &str| {
            db.with(|c| list(c, table, &query(s)))
                .unwrap()
                .iter()
                .map(|r| r["title"].as_str().unwrap_or("").to_string())
                .collect::<Vec<_>>()
        };
        for s in [
            "회의",
            "\"확인\"",
            "지도",
            "example.com/MAP",
            "들여쓴",
            "옛 칸",
            "50%",
            "photo",
            "바다",
        ] {
            assert!(found("memos", s).contains(&"문서".to_string()), "{s}");
            assert_eq!(found("diary_entries", s).len(), 1, "{s}");
            assert_eq!(found("expenses", s).len(), 1, "{s}");
            let st = db
                .with(|c| stats(c, "expenses", &query(s), "amount", "purchased_at"))
                .unwrap();
            assert_eq!((&st["count"], &st["sum"]), (&1.into(), &7.into()), "{s}");
        }
        for s in [
            "paragraph",
            "text",
            "left",
            "12ab",
            "789",
            "sm-att",
            "mood",
            "body",
            "4",
        ] {
            assert!(found("memos", s).is_empty(), "{s}");
            assert!(found("diary_entries", s).is_empty(), "{s}");
            assert!(found("expenses", s).is_empty(), "{s}");
        }
        // Plain text as before, with % _ " and \ meaning themselves.
        for s in ["# 제목", "\"따옴표\"", "500", "a_b", "C:\\temp"] {
            assert_eq!(found("memos", s), vec!["옛 글"], "{s}");
        }
        assert_eq!(found("memos", "50%"), vec!["문서"]);
        assert!(found("memos", "a%b").is_empty() && found("memos", "제_목").is_empty());
        assert_eq!(found("expenses", "shop.example/a_b").len(), 1);
        assert!(found("expenses", "shop_example").is_empty());
    }

    /// A list may leave a large column out; it then says whether it is filled.
    #[test]
    fn a_list_can_leave_a_column_out() {
        let db = Db::open(test_dir("test", "omit").join("live.db")).unwrap();
        db.write(|tx| {
            for t in [None, Some("[]"), Some("[{\"start\":0}]")] {
                upsert(
                    tx,
                    "meetings",
                    &row(serde_json::json!({"title": "m", "transcript_json": t})),
                )?;
            }
            Ok(())
        })
        .unwrap();
        let read = |omit: &[&str]| {
            let q = ListQuery {
                omit: omit.iter().map(|s| s.to_string()).collect(),
                order: vec![("id".into(), "asc".into())],
                ..Default::default()
            };
            db.with(|c| list(c, "meetings", &q))
        };
        let full = read(&[]).unwrap();
        let short = read(&["transcript_json"]).unwrap();
        let has: Vec<_> = short
            .iter()
            .map(|r| r["has_transcript_json"].as_i64())
            .collect();
        assert_eq!(has, vec![Some(0), Some(0), Some(1)]);
        // Otherwise the same row.
        for (f, s) in full.iter().zip(&short) {
            let (mut f, mut s) = (
                f.as_object().unwrap().clone(),
                s.as_object().unwrap().clone(),
            );
            assert!(
                f.remove("transcript_json").is_some() && s.remove("has_transcript_json").is_some()
            );
            assert_eq!(f, s);
        }
        assert!(read(&["1; DROP TABLE memos"]).is_err() && read(&["nope"]).is_err());
    }

    /// A damaged live file is an error to show (lib.rs `quit_unopened`), and is
    /// left as it was.
    #[test]
    fn a_damaged_file_is_not_opened_and_not_touched() {
        let path = test_dir("test", "damaged").join("live.db");
        let junk = "not a database ".repeat(1000);
        std::fs::write(&path, &junk).unwrap();
        assert!(Db::open(path.clone()).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), junk);
    }

    /// Totals cover every matching row, past the list's 5000-row cap.
    #[test]
    fn stats_count_past_the_list_cap() {
        let dir = test_dir("test", "stats");
        let db = Db::open(dir.join("live.db")).unwrap();
        db.write(|tx| {
            for i in 0..5003 {
                let day = if i % 2 == 0 {
                    "2026-01-10"
                } else {
                    "2026-03-05"
                };
                upsert(
                    tx,
                    "expenses",
                    &row(serde_json::json!({"name": "x", "amount": 10, "purchased_at": day})),
                )?;
            }
            Ok(())
        })
        .unwrap();
        let q: ListQuery = serde_json::from_value(serde_json::json!({"filters": [{"col": "paid_day", "op": ">=", "value": "2026-01-01"}], "limit": 20000})).unwrap();
        let listed = db.with(|c| list(c, "expenses", &q)).unwrap().len();
        let st = db
            .with(|c| stats(c, "expenses", &q, "amount", "paid_day"))
            .unwrap();
        assert_eq!(listed, 5000);
        assert_eq!(
            (st["count"].as_i64(), st["sum"].as_i64()),
            (Some(5003), Some(50030))
        );
        assert_eq!(
            (st["first"].as_str(), st["last"].as_str()),
            (Some("2026-01-10"), Some("2026-03-05"))
        );
    }

    #[test]
    fn expenses_keep_days_and_a_withdrawal_day() {
        let dir = test_dir("test", "expense");
        let db = Db::open(dir.join("live.db")).unwrap();
        let j = |v: Value| row(v);
        // A writer that still sends a time and no withdrawal day.
        let e = db.write(|tx| upsert(tx, "expenses", &j(serde_json::json!({"name": "카드", "amount": 1000, "purchased_at": "2026-11-28 14:30"})))).unwrap();
        assert_eq!(e["purchased_at"], "2026-11-28");
        assert!(
            e["paid_at"].is_null(),
            "not set apart: follows the purchase day"
        );
        let id = e["id"].as_i64().unwrap();
        // Set apart, it stays apart when the purchase day changes.
        db.write(|tx| {
            upsert(
                tx,
                "expenses",
                &j(serde_json::json!({"id": id, "paid_at": "2026-12-15"})),
            )
        })
        .unwrap();
        let e = db
            .write(|tx| {
                upsert(
                    tx,
                    "expenses",
                    &j(serde_json::json!({"id": id, "purchased_at": "2026-11-27"})),
                )
            })
            .unwrap();
        assert_eq!(
            (e["purchased_at"].as_str(), e["paid_at"].as_str()),
            (Some("2026-11-27"), Some("2026-12-15"))
        );
        // Moving the purchase day onto it and off again keeps it: it was chosen.
        db.write(|tx| {
            upsert(
                tx,
                "expenses",
                &j(serde_json::json!({"id": id, "purchased_at": "2026-12-15"})),
            )
        })
        .unwrap();
        let e = db
            .write(|tx| {
                upsert(
                    tx,
                    "expenses",
                    &j(serde_json::json!({"id": id, "purchased_at": "2026-11-26"})),
                )
            })
            .unwrap();
        assert_eq!(e["paid_at"], "2026-12-15");
    }

    #[test]
    fn work_items_nest_and_deleting_moves_contents_up() {
        let dir = test_dir("test", "work");
        let db = Db::open(dir.join("live.db")).unwrap();
        let j = |v: Value| row(v);
        let p = db.write(|tx| upsert(tx, "projects", &j(serde_json::json!({"name": "P", "start_date": "2026-11-01", "end_date": "2026-12-31"})))).unwrap()["id"].as_i64().unwrap();
        let ph = db.write(|tx| upsert(tx, "work_logs", &j(serde_json::json!({"kind": "phase", "date": "2026-11-01", "end_date": "2026-11-30", "project_id": p, "status": "진행"})))).unwrap()["id"].as_i64().unwrap();
        let it = db.write(|tx| upsert(tx, "work_logs", &j(serde_json::json!({"kind": "schedule", "date": "2026-11-10", "project_id": p, "parent_id": ph})))).unwrap()["id"].as_i64().unwrap();
        // Only a phase can hold items: a log put under a schedule stays top-level.
        let under_schedule = db.write(|tx| upsert(tx, "work_logs", &j(serde_json::json!({"kind": "log", "date": "2026-11-11", "project_id": p, "parent_id": it})))).unwrap();
        assert!(under_schedule["parent_id"].is_null());
        let sub = db.write(|tx| upsert(tx, "work_logs", &j(serde_json::json!({"kind": "log", "date": "2026-11-11", "project_id": p, "parent_id": ph})))).unwrap()["id"].as_i64().unwrap();
        let note = db
            .write(|tx| {
                upsert(
                    tx,
                    "meetings",
                    &j(serde_json::json!({"title": "n", "work_log_id": it, "project_id": p})),
                )
            })
            .unwrap()["id"]
            .as_i64()
            .unwrap();
        // A plain log keeps the default kind.
        let plain = db
            .write(|tx| {
                upsert(
                    tx,
                    "work_logs",
                    &j(serde_json::json!({"date": "2026-11-12"})),
                )
            })
            .unwrap();
        assert_eq!(plain["kind"], "log");
        assert_eq!(plain["sort"], 0);
        // Deleting the schedule moves its note up to its phase.
        db.write(|tx| delete(tx, "work_logs", it)).unwrap();
        let n = db.with(|c| get(c, "meetings", note)).unwrap().unwrap();
        assert_eq!(n["work_log_id"].as_i64(), Some(ph));
        // Deleting the phase moves its items and notes to the project level.
        db.write(|tx| delete(tx, "work_logs", ph)).unwrap();
        let s = db.with(|c| get(c, "work_logs", sub)).unwrap().unwrap();
        assert!(s["parent_id"].is_null());
        assert_eq!(s["project_id"].as_i64(), Some(p));
        let n = db.with(|c| get(c, "meetings", note)).unwrap().unwrap();
        assert!(n["work_log_id"].is_null());
        assert_eq!(n["project_id"].as_i64(), Some(p));
        // No cycles, whatever the edit order: A(phase) > B, then B -> phase, A -> log under B, A -> phase.
        let a = db
            .write(|tx| {
                upsert(
                    tx,
                    "work_logs",
                    &j(serde_json::json!({"kind": "phase", "date": "2026-11-01", "project_id": p})),
                )
            })
            .unwrap()["id"]
            .as_i64()
            .unwrap();
        let b = db.write(|tx| upsert(tx, "work_logs", &j(serde_json::json!({"kind": "log", "date": "2026-11-02", "project_id": p, "parent_id": a})))).unwrap()["id"].as_i64().unwrap();
        db.write(|tx| {
            upsert(
                tx,
                "work_logs",
                &j(serde_json::json!({"id": b, "kind": "phase"})),
            )
        })
        .unwrap();
        db.write(|tx| {
            upsert(
                tx,
                "work_logs",
                &j(serde_json::json!({"id": a, "kind": "log", "parent_id": b})),
            )
        })
        .unwrap();
        db.write(|tx| {
            upsert(
                tx,
                "work_logs",
                &j(serde_json::json!({"id": a, "kind": "phase"})),
            )
        })
        .unwrap();
        for x in [a, b] {
            let r = db.with(|c| get(c, "work_logs", x)).unwrap().unwrap();
            assert!(r["parent_id"].is_null(), "a phase never has a parent");
        }
        // A parent must be a phase of the same project; self-parenting is dropped.
        let q = db
            .write(|tx| upsert(tx, "projects", &j(serde_json::json!({"name": "Q"}))))
            .unwrap()["id"]
            .as_i64()
            .unwrap();
        let c1 = db.write(|tx| upsert(tx, "work_logs", &j(serde_json::json!({"kind": "log", "date": "2026-11-03", "project_id": q, "parent_id": a})))).unwrap();
        assert!(c1["parent_id"].is_null());
        let c2 = db.write(|tx| upsert(tx, "work_logs", &j(serde_json::json!({"kind": "log", "date": "2026-11-03", "project_id": p, "parent_id": a})))).unwrap();
        assert_eq!(c2["parent_id"].as_i64(), Some(a));
        let c2id = c2["id"].as_i64().unwrap();
        assert!(db
            .write(|tx| upsert(
                tx,
                "work_logs",
                &j(serde_json::json!({"id": c2id, "parent_id": c2id}))
            ))
            .unwrap()["parent_id"]
            .is_null());
        // Daily items carry an emoji.
        let d = db
            .write(|tx| {
                upsert(
                    tx,
                    "daily_presets",
                    &j(serde_json::json!({"label": "물", "emoji": "💧", "color": "#4b8bf5"})),
                )
            })
            .unwrap();
        assert_eq!(d["emoji"], "💧");
    }

    #[test]
    fn moving_a_phase_takes_every_item_and_note_along() {
        let dir = test_dir("test", "move");
        let db = Db::open(dir.join("live.db")).unwrap();
        let j = |v: Value| row(v);
        let a = db
            .write(|tx| upsert(tx, "projects", &j(serde_json::json!({"name": "A"}))))
            .unwrap()["id"]
            .as_i64()
            .unwrap();
        let b = db
            .write(|tx| upsert(tx, "projects", &j(serde_json::json!({"name": "B"}))))
            .unwrap()["id"]
            .as_i64()
            .unwrap();
        let ph = db
            .write(|tx| {
                upsert(
                    tx,
                    "work_logs",
                    &j(serde_json::json!({"kind": "phase", "date": "2026-11-01", "project_id": a})),
                )
            })
            .unwrap()["id"]
            .as_i64()
            .unwrap();
        // More children and notes than any list query returns at once.
        db.write(|tx| {
            for i in 0..5001 {
                let c = upsert(tx, "work_logs", &j(serde_json::json!({"kind": "log", "date": "2026-11-02", "project_id": a, "parent_id": ph})))?;
                if i % 2 == 0 {
                    upsert(tx, "meetings", &j(serde_json::json!({"title": "n", "work_log_id": c["id"], "project_id": a})))?;
                }
            }
            upsert(tx, "meetings", &j(serde_json::json!({"title": "phase note", "work_log_id": ph, "project_id": a})))
        })
        .unwrap();
        db.write(|tx| move_work_item(tx, ph, Some(b))).unwrap();
        let count = |sql: &str| {
            db.with(|c| Ok(c.query_row(sql, [], |r| r.get::<_, i64>(0))?))
                .unwrap()
        };
        assert_eq!(
            count(&format!(
                "SELECT COUNT(*) FROM work_logs WHERE project_id={a}"
            )),
            0,
            "nothing left in the old project"
        );
        assert_eq!(
            count(&format!(
                "SELECT COUNT(*) FROM work_logs WHERE project_id={b} AND parent_id={ph}"
            )),
            5001,
            "items stay inside the phase"
        );
        assert_eq!(
            count(&format!(
                "SELECT COUNT(*) FROM meetings WHERE project_id={a}"
            )),
            0,
            "no note left behind"
        );
        assert_eq!(
            count(&format!(
                "SELECT COUNT(*) FROM meetings WHERE project_id={b}"
            )),
            2502
        );
    }

    #[test]
    fn opening_a_file_repairs_its_work_tree() {
        let dir = test_dir("test", "repair");
        let path = dir.join("live.db");
        let db = Db::open(path.clone()).unwrap();
        let log = db
            .write(|tx| {
                upsert(
                    tx,
                    "work_logs",
                    &row(serde_json::json!({"kind": "log", "date": "2026-11-01"})),
                )
            })
            .unwrap()["id"]
            .as_i64()
            .unwrap();
        let child = db
            .write(|tx| {
                upsert(
                    tx,
                    "work_logs",
                    &row(serde_json::json!({"kind": "log", "date": "2026-11-02"})),
                )
            })
            .unwrap()["id"]
            .as_i64()
            .unwrap();
        drop(db);
        // A file written by something other than upsert (e.g. an old backup).
        Connection::open(&path)
            .unwrap()
            .execute(
                "UPDATE work_logs SET parent_id=?1 WHERE id=?2",
                [log, child],
            )
            .unwrap();
        let before = validate_db_file(&path).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        let db = Db::open(path.clone()).unwrap();
        assert!(db.with(|c| get(c, "work_logs", child)).unwrap().unwrap()["parent_id"].is_null());
        // The repair is an edit: the stamp moves on, so sync uploads it.
        assert!(
            db.last_modified().unwrap() > before,
            "repair bumps last_modified"
        );
        // Even when the file's stamp is ahead of this device's clock.
        drop(db);
        let ahead = now_ms() + 3_600_000;
        {
            let c = Connection::open(&path).unwrap();
            c.execute(
                "UPDATE meta SET value=?1 WHERE key='last_modified'",
                [ahead.to_string()],
            )
            .unwrap();
            c.execute(
                "UPDATE work_logs SET parent_id=?1 WHERE id=?2",
                [log, child],
            )
            .unwrap();
        }
        let db = Db::open(path.clone()).unwrap();
        assert!(db.with(|c| get(c, "work_logs", child)).unwrap().unwrap()["parent_id"].is_null());
        assert!(
            db.last_modified().unwrap() > ahead,
            "stamp passes a clock-ahead source"
        );
        drop(db);
        // A valid file is opened untouched.
        let lm = validate_db_file(&path).unwrap();
        let db = Db::open(path).unwrap();
        assert_eq!(db.last_modified().unwrap(), lm);
    }

    #[test]
    fn absurd_stamps_are_refused_and_never_freeze() {
        let dir = test_dir("test", "stamp");
        let path = dir.join("live.db");
        drop(Db::open(path.clone()).unwrap());
        let set = |v: &str| {
            Connection::open(&path)
                .unwrap()
                .execute("UPDATE meta SET value=?1 WHERE key='last_modified'", [v])
                .unwrap()
        };
        // Refused: beyond the limit, not an i64, not a number, negative, padded.
        for bad in [
            i64::MAX.to_string(),
            "253402300800000".into(),
            "9223372036854775808".into(),
            "abc".into(),
            "-5".into(),
            format!(" {}", now_ms()),
            format!("{}\n", now_ms()),
            "+5".into(),
        ] {
            set(&bad);
            assert!(validate_db_file(&path).is_err(), "{bad:?} must be refused");
        }
        // A device whose clock once ran years fast keeps counting from there:
        // its own files stay valid and every edit still moves the stamp.
        let ahead = now_ms() + 2 * 365 * 86_400_000;
        set(&ahead.to_string());
        assert_eq!(validate_db_file(&path).unwrap(), ahead);
        let db = Db::open(path.clone()).unwrap();
        db.write(|tx| upsert(tx, "memos", &row(serde_json::json!({"title": "x"}))))
            .unwrap();
        let after = db.last_modified().unwrap();
        assert!(after > ahead, "the edit is visible to sync");
        let snap = dir.join("snap.db");
        db.snapshot_to(&snap).unwrap();
        assert_eq!(
            validate_db_file(&snap).unwrap(),
            after,
            "what gets uploaded is valid"
        );
        drop(db);
        // At the limit (only reachable by hand): the stamp is accepted, but saving
        // fails loudly instead of silently keeping the same stamp.
        set(&MAX_STAMP.to_string());
        assert_eq!(validate_db_file(&path).unwrap(), MAX_STAMP);
        let db = Db::open(path.clone()).unwrap();
        assert!(db
            .write(|tx| upsert(tx, "memos", &row(serde_json::json!({"title": "z"}))))
            .is_err());
        assert_eq!(db.last_modified().unwrap(), MAX_STAMP);
        drop(db);
        // A live file that already holds an impossible stamp restarts at the clock and keeps moving.
        set(&i64::MAX.to_string());
        let db = Db::open(path).unwrap();
        let a = db.last_modified().unwrap();
        assert!(a <= now_ms() && a > 0);
        db.write(|tx| upsert(tx, "memos", &row(serde_json::json!({"title": "y"}))))
            .unwrap();
        assert!(db.last_modified().unwrap() > a);
    }

    #[test]
    fn a_restore_that_cannot_open_keeps_the_previous_db() {
        let dir = test_dir("test", "restore");
        let db = Db::open(dir.join("live.db")).unwrap();
        let mine = db
            .write(|tx| upsert(tx, "memos", &row(serde_json::json!({"title": "mine"}))))
            .unwrap()["id"]
            .as_i64()
            .unwrap();
        // A backup that passes validation but can't be opened as live: stamp at
        // the limit plus a work tree that needs repair (the repair can't stamp).
        let bad = dir.join("bad.db");
        {
            let other = Db::open(bad.clone()).unwrap();
            let a = other
                .write(|tx| {
                    upsert(
                        tx,
                        "work_logs",
                        &row(serde_json::json!({"kind": "log", "date": "2026-11-01"})),
                    )
                })
                .unwrap()["id"]
                .as_i64()
                .unwrap();
            let b = other
                .write(|tx| {
                    upsert(
                        tx,
                        "work_logs",
                        &row(serde_json::json!({"kind": "log", "date": "2026-11-02"})),
                    )
                })
                .unwrap()["id"]
                .as_i64()
                .unwrap();
            drop(other);
            let c = Connection::open(&bad).unwrap();
            c.execute("UPDATE work_logs SET parent_id=?1 WHERE id=?2", [a, b])
                .unwrap();
            c.execute(
                "UPDATE meta SET value=?1 WHERE key='last_modified'",
                [MAX_STAMP.to_string()],
            )
            .unwrap();
        }
        assert!(validate_db_file(&bad).is_ok());
        let live_before = std::fs::read(dir.join("live.db")).unwrap();
        assert!(db.replace_with(&bad).is_err());
        // The live file was never touched, and no staging file is left behind.
        assert_eq!(std::fs::read(dir.join("live.db")).unwrap(), live_before);
        assert!(!dir.join("live.db.incoming").exists());
        // Still connected, still the previous content, still writable.
        assert_eq!(
            db.with(|c| get(c, "memos", mine)).unwrap().unwrap()["title"],
            "mine"
        );
        db.write(|tx| {
            upsert(
                tx,
                "memos",
                &row(serde_json::json!({"id": mine, "title": "still mine"})),
            )
        })
        .unwrap();

        // A good backup replaces it (repaired on the way in), keeping a copy of the old one.
        let good = dir.join("good.db");
        {
            let other = Db::open(good.clone()).unwrap();
            other
                .write(|tx| upsert(tx, "memos", &row(serde_json::json!({"title": "restored"}))))
                .unwrap();
        }
        db.replace_with(&good).unwrap();
        let titles: Vec<String> = db
            .with(|c| {
                Ok(c.prepare("SELECT title FROM memos")?
                    .query_map([], |r| r.get(0))?
                    .collect::<std::result::Result<_, _>>()?)
            })
            .unwrap();
        assert_eq!(titles, vec!["restored".to_string()]);
        assert!(dir.join("live.db.before-load").exists());
        assert!(!dir.join("live.db.incoming").exists());
    }

    #[test]
    fn a_restore_is_safe_with_other_connections_on_the_file() {
        let dir = test_dir("test", "ckpt");
        let live = dir.join("live.db");
        let db = Db::open(live.clone()).unwrap();
        let mine = db
            .write(|tx| upsert(tx, "memos", &row(serde_json::json!({"title": "before"}))))
            .unwrap()["id"]
            .as_i64()
            .unwrap();
        let good = dir.join("good.db");
        {
            let g = Db::open(good.clone()).unwrap();
            g.write(|tx| upsert(tx, "memos", &row(serde_json::json!({"title": "restored"}))))
                .unwrap();
        }
        let titles = |c: &Connection| -> Vec<String> {
            c.prepare("SELECT title FROM memos ORDER BY title")
                .unwrap()
                .query_map([], |r| r.get(0))
                .unwrap()
                .map(|x| x.unwrap())
                .collect()
        };

        // Another process (e.g. an older build of the app) is writing: the restore
        // waits for SQLite's lock, gives up, and the live content is untouched.
        let other = Connection::open(&live).unwrap();
        other
            .execute_batch("BEGIN IMMEDIATE; UPDATE memos SET title='theirs';")
            .unwrap();
        assert!(
            db.replace_with(&good).is_err(),
            "no restore while another writer holds the lock"
        );
        other.execute_batch("COMMIT;").unwrap();
        assert_eq!(
            db.with(|c| Ok(titles(c))).unwrap(),
            vec!["theirs".to_string()]
        );

        // A reader in the middle of a read keeps seeing the old content; the
        // restore itself goes through, all at once.
        other
            .execute_batch("BEGIN; SELECT COUNT(*) FROM memos;")
            .unwrap();
        db.replace_with(&good).unwrap();
        assert_eq!(
            titles(&other),
            vec!["theirs".to_string()],
            "an open read sees one consistent version"
        );
        other.execute_batch("COMMIT;").unwrap();
        assert_eq!(
            titles(&other),
            vec!["restored".to_string()],
            "and then the new one"
        );
        assert_eq!(
            db.with(|c| Ok(titles(c))).unwrap(),
            vec!["restored".to_string()]
        );
        assert!(db.with(|c| get(c, "memos", mine)).unwrap().is_none());
        // The previous content was kept, and the other connection still works.
        let kept = Connection::open(dir.join("live.db.before-load")).unwrap();
        assert_eq!(titles(&kept), vec!["theirs".to_string()]);
        other
            .execute(
                "INSERT INTO memos(id, title, pinned) VALUES (1, 'after', 0)",
                [],
            )
            .unwrap();
        assert!(!dir.join("live.db.incoming").exists());
    }

    #[test]
    fn restore_rollback_copy_and_concurrent_restores() {
        let dir = test_dir("test", "restore2");
        let live = dir.join("live.db");
        let db = std::sync::Arc::new(Db::open(live.clone()).unwrap());
        db.write(|tx| upsert(tx, "memos", &row(serde_json::json!({"title": "original"}))))
            .unwrap();
        let make = |name: &str, title: &str| {
            let p = dir.join(name);
            let d = Db::open(p.clone()).unwrap();
            for i in 0..50 {
                d.write(|tx| {
                    upsert(
                        tx,
                        "memos",
                        &row(serde_json::json!({"title": format!("{title}-{i}")})),
                    )
                })
                .unwrap();
            }
            p
        };
        let (a, b) = (make("a.db", "A"), make("b.db", "B"));
        let titles = |c: &Connection| -> Vec<String> {
            c.prepare("SELECT title FROM memos ORDER BY title")
                .unwrap()
                .query_map([], |r| r.get(0))
                .unwrap()
                .map(|x| x.unwrap())
                .collect()
        };

        // The rollback copy is a complete, valid DB of what was replaced, and can be restored.
        db.replace_with(&a).unwrap();
        let kept = live.with_extension("db.before-load");
        assert!(validate_db_file(&kept).is_ok());
        assert_eq!(
            titles(&Connection::open(&kept).unwrap()),
            vec!["original".to_string()]
        );
        let v = |p: &Path| {
            Connection::open(p)
                .unwrap()
                .query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
                .unwrap()
        };
        assert_eq!(v(&kept), v(&live));
        db.replace_with(&kept).unwrap();
        assert_eq!(
            db.with(|c| Ok(titles(c))).unwrap(),
            vec!["original".to_string()]
        );

        // A restore skipped because of a newer edit leaves the previous copy alone.
        let before = std::fs::read(&kept).unwrap();
        assert!(!db.replace_if_unchanged(&b, 1).unwrap());
        assert_eq!(std::fs::read(&kept).unwrap(), before);

        // The old copy held open by another program (no sharing): the restore
        // still happens, the old copy is left exactly as it was, and the new copy
        // waits as "pending" until it can be put in place (here: once released).
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            db.write(|tx| upsert(tx, "memos", &row(serde_json::json!({"title": "edited"}))))
                .unwrap();
            let old = std::fs::read(&kept).unwrap();
            let held = std::fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(&kept)
                .unwrap();
            db.replace_with(&b).unwrap();
            assert!(db
                .with(|c| Ok(titles(c)))
                .unwrap()
                .iter()
                .all(|t| t.starts_with("B-")));
            drop(held);
            assert_eq!(
                std::fs::read(&kept).unwrap(),
                old,
                "the old copy was never touched"
            );
            let pending: Option<String> = db.meta_get("before_load_pending").unwrap();
            assert!(pending.is_some(), "the new copy is waiting");
            // While it waits, another restore would replace its marker: refused,
            // nothing changes, the waiting copy stays.
            let held = std::fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(&kept)
                .unwrap();
            assert!(
                db.replace_with(&a).is_err(),
                "no second restore while a copy is pending"
            );
            assert!(
                db.with(|c| Ok(titles(c)))
                    .unwrap()
                    .iter()
                    .all(|t| t.starts_with("B-")),
                "content unchanged"
            );
            let still: Option<String> = db.meta_get("before_load_pending").unwrap();
            assert_eq!(still, pending);
            drop(held);
            db.with(|c| {
                promote_before_load(c, &kept);
                Ok(())
            })
            .unwrap();
            assert_eq!(
                titles(&Connection::open(&kept).unwrap()),
                vec!["edited".to_string(), "original".to_string()],
                "now it holds what that restore replaced"
            );
            let pending: Option<String> = db.meta_get("before_load_pending").unwrap();
            assert!(pending.is_none());
        }

        // Two restores at once: the result is wholly one of them, never a mix.
        let (d1, d2) = (db.clone(), db.clone());
        let (a2, b2) = (a.clone(), b.clone());
        let t1 = std::thread::spawn(move || d1.replace_with(&a2).unwrap());
        let t2 = std::thread::spawn(move || d2.replace_with(&b2).unwrap());
        t1.join().unwrap();
        t2.join().unwrap();
        let now = db.with(|c| Ok(titles(c))).unwrap();
        let all_a = now.iter().all(|t| t.starts_with("A-"));
        let all_b = now.iter().all(|t| t.starts_with("B-"));
        assert!(now.len() == 50 && (all_a || all_b), "{now:?}");
        // No working files are left behind.
        let left: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.contains(".incoming-") || n.contains(".tmp-") || n.contains(".aside-"))
            .collect();
        assert!(left.is_empty(), "{left:?}");
    }

    /// The app stops after a restore committed but before its before-load copy
    /// was put in place: the next start finishes the job.
    #[cfg(windows)]
    #[test]
    fn a_pending_before_load_copy_is_put_in_place_at_the_next_start() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = test_dir("test", "pending");
        let live = dir.join("live.db");
        let kept = live.with_extension("db.before-load");
        let db = Db::open(live.clone()).unwrap();
        db.write(|tx| upsert(tx, "memos", &row(serde_json::json!({"title": "first"}))))
            .unwrap();
        let other = dir.join("other.db");
        drop(Db::open(other.clone()).unwrap());
        db.replace_with(&other).unwrap(); // creates a before-load copy
        db.write(|tx| upsert(tx, "memos", &row(serde_json::json!({"title": "second"}))))
            .unwrap();
        // The old copy is locked, so this restore's copy stays pending; then the app "stops".
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&kept)
            .unwrap();
        db.replace_with(&other).unwrap();
        drop(db);
        drop(held);
        let pending_files = || {
            std::fs::read_dir(&dir)
                .unwrap()
                .flatten()
                .filter(|e| e.file_name().to_string_lossy().contains(".new-"))
                .count()
        };
        assert_eq!(pending_files(), 1);
        let db = Db::open(live).unwrap();
        let titles: Vec<String> = Connection::open(&kept)
            .unwrap()
            .prepare("SELECT title FROM memos")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(|x| x.unwrap())
            .collect();
        assert_eq!(
            titles,
            vec!["second".to_string()],
            "the copy of what the last restore replaced"
        );
        assert_eq!(pending_files(), 0);
        assert!(db.meta_get("before_load_pending").unwrap().is_none());
    }

    /// Settling an old marker never clears a newer one written meanwhile: the
    /// marker is read, another connection (another process) commits a newer
    /// restore's marker, then the old one is settled.
    #[test]
    fn promotion_only_clears_its_own_marker() {
        let dir = test_dir("test", "marker");
        let live = dir.join("live.db");
        let backup = live.with_extension("db.before-load");
        let db = Db::open(live.clone()).unwrap();
        let fresh = |id: &str| PathBuf::from(format!("{}.new-{id}", backup.display()));
        db.with(|c| {
            c.execute(
                "INSERT INTO meta(key,value) VALUES('before_load_pending','aaaa')",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        std::fs::write(fresh("aaaa"), b"copy a").unwrap();
        // 1. This side reads the marker.
        let id = db.with(|c| Ok(pending_before_load(c))).unwrap().unwrap();
        assert_eq!(id, "aaaa");
        // 2. Meanwhile another process commits a newer restore: its own copy and marker.
        std::fs::write(fresh("bbbb"), b"copy b").unwrap();
        Connection::open(&live)
            .unwrap()
            .execute(
                "UPDATE meta SET value='bbbb' WHERE key='before_load_pending'",
                [],
            )
            .unwrap();
        // 3. This side settles what it read.
        db.with(|c| {
            settle_before_load(c, &backup, &id);
            Ok(())
        })
        .unwrap();
        assert_eq!(
            std::fs::read(&backup).unwrap(),
            b"copy a",
            "its own copy went in place"
        );
        assert_eq!(
            db.meta_get("before_load_pending").unwrap().as_deref(),
            Some("bbbb"),
            "the newer marker is kept"
        );
        assert!(fresh("bbbb").exists(), "and so is the newer copy");
        // The newer one is settled in turn by the normal path.
        db.with(|c| {
            promote_before_load(c, &backup);
            Ok(())
        })
        .unwrap();
        assert_eq!(std::fs::read(&backup).unwrap(), b"copy b");
        assert!(db.meta_get("before_load_pending").unwrap().is_none());
    }

    /// Change detection between the two locks doesn't depend on the stamp.
    #[test]
    fn data_version_sees_commits_that_skip_the_stamp() {
        let dir = test_dir("test", "dv");
        let live = dir.join("live.db");
        let db = Db::open(live.clone()).unwrap();
        let before = db.with(|c| data_version(c)).unwrap();
        let lm = db.last_modified().unwrap();
        Connection::open(&live)
            .unwrap()
            .execute(
                "INSERT INTO memos(id, title, pinned) VALUES (7, 'no stamp', 0)",
                [],
            )
            .unwrap();
        assert_eq!(
            db.last_modified().unwrap(),
            lm,
            "the other connection did not touch the stamp"
        );
        assert_ne!(
            db.with(|c| data_version(c)).unwrap(),
            before,
            "but the commit is still seen"
        );
    }

    #[test]
    fn next_stamp_only_moves_forward() {
        let now = 1_795_000_000_000;
        assert_eq!(next_stamp(1, now), Some(now), "normally the clock");
        assert_eq!(
            next_stamp(now + 5_000, now),
            Some(now + 5_001),
            "past a copy from a clock-ahead device"
        );
        assert_eq!(
            next_stamp(now, now),
            Some(now + 1),
            "never equal to the old stamp"
        );
        assert_eq!(next_stamp(MAX_STAMP, now), None, "never past the limit");
        for old in [0, 1, now - 1, now, now * 50, MAX_STAMP - 1] {
            let n = next_stamp(old, now).unwrap();
            assert!(n > old && n <= MAX_STAMP, "old={old} -> {n}");
        }
        assert_eq!(parse_stamp("0"), Some(0));
        assert_eq!(parse_stamp(&MAX_STAMP.to_string()), Some(MAX_STAMP));
        for bad in ["", " 1", "1 ", "+1", "-1", "1e3", "253402300800000"] {
            assert_eq!(parse_stamp(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn crud_filters_and_whitelist() {
        let dir = test_dir("test", "crud");
        let db = Db::open(dir.join("live.db")).unwrap();
        let seeded: i64 = db
            .with(|c| Ok(c.query_row("SELECT COUNT(*) FROM option_items", [], |r| r.get(0))?))
            .unwrap();
        assert!(seeded > 10, "seed options inserted");
        let a = db
            .write(|tx| {
                upsert(
                    tx,
                    "tasks",
                    &row(serde_json::json!({"title": "a", "due_at": "2026-11-12"})),
                )
            })
            .unwrap();
        db.write(|tx| upsert(tx, "tasks", &row(serde_json::json!({"title": "b"}))))
            .unwrap();
        let id = a["id"].as_i64().unwrap();
        db.write(|tx| {
            upsert(
                tx,
                "tasks",
                &row(serde_json::json!({"id": id, "done_at": 1})),
            )
        })
        .unwrap();
        let open = db
            .with(|c| {
                list(
                    c,
                    "tasks",
                    &ListQuery {
                        filters: vec![Filter {
                            col: "done_at".into(),
                            op: "null".into(),
                            value: Value::Null,
                        }],
                        ..Default::default()
                    },
                )
            })
            .unwrap();
        assert_eq!(open.len(), 1);
        assert_eq!(open[0]["title"], "b");
        let found = db
            .with(|c| {
                list(
                    c,
                    "tasks",
                    &ListQuery {
                        search: Some("a".into()),
                        ..Default::default()
                    },
                )
            })
            .unwrap();
        assert_eq!(found.len(), 1);
        // Identifiers outside the whitelist never reach SQL.
        assert!(db
            .write(|tx| upsert(
                tx,
                "tasks",
                &row(serde_json::json!({"title) VALUES(1);--": 1}))
            ))
            .is_err());
        assert!(db
            .with(|c| list(c, "sqlite_master", &ListQuery::default()))
            .is_err());
        assert!(db
            .with(|c| list(
                c,
                "tasks",
                &ListQuery {
                    order: vec![("id; DROP TABLE tasks".into(), "asc".into())],
                    ..Default::default()
                }
            ))
            .is_err());
    }

    #[test]
    fn snapshot_and_replace_roundtrip() {
        let dir = test_dir("test", "snap");
        let db = Db::open(dir.join("live.db")).unwrap();
        db.write(|tx| upsert(tx, "memos", &row(serde_json::json!({"body": "before"}))))
            .unwrap();
        let lm_saved = db.last_modified().unwrap();
        let manual = dir.join("manual.db");
        db.snapshot_to(&manual).unwrap();
        assert_eq!(validate_db_file(&manual).unwrap(), lm_saved);
        std::thread::sleep(std::time::Duration::from_millis(5));
        db.write(|tx| upsert(tx, "memos", &row(serde_json::json!({"body": "after"}))))
            .unwrap();
        assert_ne!(db.last_modified().unwrap(), lm_saved);
        db.replace_with(&manual).unwrap();
        let memos = db
            .with(|c| list(c, "memos", &ListQuery::default()))
            .unwrap();
        assert_eq!(memos.len(), 1);
        assert_eq!(memos[0]["body"], "before");
        assert_eq!(
            db.last_modified().unwrap(),
            lm_saved,
            "auto-save time follows the loaded content"
        );
        // A swap decided at an older stamp must not overwrite a newer edit.
        let lm_seen = db.last_modified().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        db.write(|tx| {
            upsert(
                tx,
                "memos",
                &row(serde_json::json!({"body": "typed during download"})),
            )
        })
        .unwrap();
        assert!(!db.replace_if_unchanged(&manual, lm_seen).unwrap());
        let memos = db
            .with(|c| list(c, "memos", &ListQuery::default()))
            .unwrap();
        assert_eq!(memos.len(), 2, "edit survived");
        assert!(db
            .replace_if_unchanged(&manual, db.last_modified().unwrap())
            .unwrap());
        // Garbage files are rejected before the live DB is touched.
        let junk = dir.join("junk.db");
        std::fs::write(&junk, b"not a database").unwrap();
        assert!(validate_db_file(&junk).is_err());
    }
}
