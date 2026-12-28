//! Chatbot conversations: their storage and their Google Drive sync.
//!
//! Conversations are kept per profile in `chat-sync.db`, a file of their own
//! next to `live.db`, and go to Drive as `SelfManager/selfmanager-chat.db`.
//! They stay out of `live.db` on purpose: older versions (0.4.4) rewrite the
//! main DB with the tables they know, and would drop conversations from it.
//! An older version never looks at this file.
//!
//! Merging is a union of rows, with no questions asked:
//! - A row missing on one side is never a deletion. Messages are only ever
//!   added; ids come from `db::new_id`, so two devices never make the same one.
//! - Deleting a conversation leaves a tombstone (`chat_sessions.deleted_at`,
//!   title cleared, messages removed). The tombstone always wins: a message
//!   another device added to it meanwhile is dropped at the merge. Only an
//!   answer that finishes in a conversation deleted elsewhere is kept, moved
//!   to a new conversation with its question (`store_answer`).
//! - A title is the one with the later `title_at` (then the larger text).
//!
//! Sync (`run`, called by sync.rs `reconcile` after the main DB, or by its
//! `backup_chat` after an automatic backup's files, under the same locks):
//! download and merge every Drive copy when Drive changed (or the account
//! did), then upload when this device has something Drive lacks.
//! The `meta` table holds this device's own bookkeeping (`last_modified`,
//! `synced_local`, `synced_remote`, `synced_epoch`, `legacy_sig`,
//! `blocked_remote`/`blocked_msg`); a remote copy's `meta` is never read.
//!
//! The old per-profile `chat.db` (0.4.4 and earlier) is only read: imported
//! with ids derived from its rows (`legacy_id`), so copies of the same file
//! on two devices land on the same rows, and imported again (new rows only)
//! when it changed, e.g. after a downgrade. It is never written, renamed or
//! deleted, so a downgrade still finds it - with the conversations deleted
//! here still in it.
//!
//! Used by: chat.rs (storage), sync.rs (`run`), lib.rs (`unsynced`).

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rusqlite::{
    params, Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior,
};
use tauri::{AppHandle, Emitter, Manager};

use crate::db;
use crate::error::{Error, Result};
use crate::google::{self, DriveFile};
use crate::sync::Mode;
use crate::AppState;

/// The conversations file in the profile folder.
const LOCAL_NAME: &str = "chat-sync.db";
/// The old, device-only conversations file (only read, to import).
const LEGACY_NAME: &str = "chat.db";
/// The file format this app writes (`PRAGMA user_version`). A newer file is
/// neither opened nor overwritten.
const FORMAT: i64 = 1;

/// Format 1. Every write goes through `write_tx` and stamps `last_modified`.
const SCHEMA: &str = "
CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT);
CREATE TABLE chat_sessions(
  id INTEGER PRIMARY KEY, title TEXT NOT NULL DEFAULT '새 대화',
  title_at INTEGER NOT NULL, created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL, deleted_at INTEGER);
CREATE TABLE chat_messages(
  id INTEGER PRIMARY KEY, session_id INTEGER NOT NULL,
  role TEXT NOT NULL, content TEXT NOT NULL, tools_json TEXT,
  created_at INTEGER NOT NULL);
CREATE INDEX idx_chat_msg ON chat_messages(session_id, created_at, id);
PRAGMA user_version = 1;";

/// A Drive copy written by a newer app.
const TOO_NEW: &str = "대화 동기화는 앱을 업데이트해야 합니다";
/// A Drive copy that is not a conversations file (damaged).
const BAD_REMOTE: &str = "드라이브의 대화 파일이 올바르지 않습니다";
/// Shown when the newest Drive copy is `BAD_REMOTE`.
const BAD_REMOTE_STOPPED: &str = "드라이브의 대화 파일을 읽을 수 없어 대화 동기화를 멈췄습니다. 드라이브에서 SelfManager/selfmanager-chat.db를 지우면 이 기기의 대화로 다시 올립니다";

/// Profile folders whose `chat.db` was already checked in this process.
static CHECKED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// A stopped conversations sync is told once per run of the app, not on
/// every sync: once per profile folder, Drive copy state (`blocked_key`) and
/// message.
static BLOCK_SHOWN: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Extra Drive copies that can't be merged (`blocked_key`), left alone for
/// the rest of this run instead of being downloaded on every sync.
static SKIPPED: Mutex<Vec<String>> = Mutex::new(Vec::new());

// ---------------- Opening ----------------

/// Opens (creating if needed) the conversations file of the profile folder
/// `dir`. The first open of a folder in this process also imports its old
/// `chat.db`; a failed import is logged and retried on the next start.
pub fn open(dir: &Path) -> Result<Connection> {
    let mut c = open_file(&dir.join(LOCAL_NAME))?;
    // Held through the import: an open made meanwhile (the chat screen during
    // the start-up sync) waits for it instead of reading the file without the
    // old conversations.
    let Ok(mut seen) = CHECKED.lock() else {
        return Ok(c);
    };
    if !seen.iter().any(|d| d == dir) {
        seen.push(dir.to_path_buf());
        if let Err(e) = import_legacy(&mut c, dir) {
            eprintln!("chat import: {e}");
        }
    }
    drop(seen);
    Ok(c)
}

/// Opens one conversations file: settings, then the schema for a new file.
/// A file of a newer format is refused.
fn open_file(path: &Path) -> Result<Connection> {
    let mut c = Connection::open(path)?;
    // busy_timeout first: switching the journal mode may have to wait too.
    c.execute_batch(
        "PRAGMA busy_timeout=3000;
         PRAGMA journal_mode=WAL;
         PRAGMA synchronous=NORMAL;",
    )?;
    let version = user_version(&c)?;
    if version > FORMAT {
        return Err(Error::msg("앱을 업데이트해야 대화를 열 수 있습니다"));
    }
    if version == 0 {
        let tx = write_tx(&mut c)?;
        // Checked again under the write lock: another connection may have
        // created the tables meanwhile.
        if user_version(&tx)? == 0 {
            tx.execute_batch(SCHEMA)?;
            db::set_meta(&tx, "last_modified", &db::now_ms().to_string())?;
        }
        tx.commit()?;
    }
    Ok(c)
}

fn user_version(c: &Connection) -> Result<i64> {
    Ok(c.query_row("PRAGMA user_version", [], |r| r.get(0))?)
}

/// Every write: an IMMEDIATE transaction takes the write lock at the start.
/// (In WAL mode a read that later turns into a write fails at once with
/// "database is locked" instead of waiting `busy_timeout`.)
fn write_tx(c: &mut Connection) -> Result<Transaction<'_>> {
    Ok(c.transaction_with_behavior(TransactionBehavior::Immediate)?)
}

/// Moves `last_modified` on: this device has a change Drive may lack.
fn touch(c: &Connection) -> Result<()> {
    let next = db::next_stamp(db::read_stamp(c)?, db::now_ms())
        .ok_or_else(|| Error::msg("대화 파일의 변경 시각이 한계에 닿았습니다"))?;
    db::set_meta(c, "last_modified", &next.to_string())?;
    Ok(())
}

/// A number kept in `meta` (None when missing or not a number).
fn meta_num<T: std::str::FromStr>(c: &Connection, key: &str) -> Result<Option<T>> {
    Ok(db::meta_value(c, key)?.and_then(|v| v.parse().ok()))
}

/// Sets or (None) removes a `meta` key.
fn set_meta_opt(c: &Connection, key: &str, value: Option<String>) -> Result<()> {
    match value {
        Some(v) => db::set_meta(c, key, &v)?,
        None => {
            c.execute("DELETE FROM meta WHERE key=?1", [key])?;
        }
    }
    Ok(())
}

// ---------------- Storing (chat.rs) ----------------

/// Whether conversation `sid` exists and is not deleted.
fn alive(c: &Connection, sid: i64) -> Result<bool> {
    Ok(c.query_row(
        "SELECT 1 FROM chat_sessions WHERE id=?1 AND deleted_at IS NULL",
        [sid],
        |_| Ok(()),
    )
    .optional()?
    .is_some())
}

/// A new conversation titled after `question`; returns its id.
fn new_session(c: &Connection, question: &str, now: i64) -> Result<i64> {
    let id = db::new_id();
    c.execute(
        "INSERT INTO chat_sessions(id, title, title_at, created_at, updated_at) VALUES (?1, ?2, ?3, ?3, ?3)",
        params![id, crate::chat::title_of(question), now],
    )?;
    Ok(id)
}

/// The time for a new message of `sid`: `at`, or just after its newest
/// message if that is later (a device whose clock runs ahead wrote it), so
/// the new message always sorts last.
fn next_created(c: &Connection, sid: i64, at: i64) -> Result<i64> {
    let newest: Option<i64> = c.query_row(
        "SELECT MAX(created_at) FROM chat_messages WHERE session_id=?1",
        [sid],
        |r| r.get(0),
    )?;
    Ok(newest.map_or(at, |n| at.max(n.saturating_add(1))))
}

/// Adds one message to `sid` and moves the conversation's `updated_at`.
/// Returns (message id, its `created_at`).
fn add_message(
    c: &Connection,
    sid: i64,
    role: &str,
    content: &str,
    tools_json: Option<&str>,
    at: i64,
) -> Result<(i64, i64)> {
    let id = db::new_id();
    let at = next_created(c, sid, at)?;
    c.execute(
        "INSERT INTO chat_messages(id, session_id, role, content, tools_json, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![id, sid, role, content, tools_json, at],
    )?;
    c.execute(
        "UPDATE chat_sessions SET updated_at=max(updated_at, ?2) WHERE id=?1",
        params![sid, at],
    )?;
    Ok((id, at))
}

/// A conversation's messages as (role, content), oldest first.
fn history(c: &Connection, sid: i64) -> Result<Vec<(String, String)>> {
    let mut st = c.prepare(
        "SELECT role, content FROM chat_messages WHERE session_id=?1 ORDER BY created_at, id",
    )?;
    let rows = st
        .query_map([sid], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<std::result::Result<_, _>>()?;
    Ok(rows)
}

/// Saves a question in `session` (a new conversation when None, gone or
/// deleted). Returns the conversation id and its history before the question.
pub fn store_question(
    c: &mut Connection,
    session: Option<i64>,
    text: &str,
    now: i64,
) -> Result<(i64, Vec<(String, String)>)> {
    let tx = write_tx(c)?;
    let sid = match session {
        Some(id) if alive(&tx, id)? => id,
        _ => new_session(&tx, text, now)?,
    };
    let past = history(&tx, sid)?;
    add_message(&tx, sid, "user", text, None, now)?;
    touch(&tx)?;
    tx.commit()?;
    Ok((sid, past))
}

/// A saved answer: the conversation it went to, its id and time.
pub struct Stored {
    pub session: i64,
    pub id: i64,
    pub at: i64,
}

/// Saves an answer in `sid`. If the conversation was deleted on another
/// device while the answer was being made (a sync brought the deletion in),
/// the question and the answer go to a new conversation instead, so neither
/// is lost and no message is left without its conversation.
pub fn store_answer(
    c: &mut Connection,
    sid: i64,
    question: &str,
    content: &str,
    tools_json: &str,
    at: i64,
) -> Result<Stored> {
    let tx = write_tx(c)?;
    let sid = if alive(&tx, sid)? {
        sid
    } else {
        let s = new_session(&tx, question, at)?;
        add_message(&tx, s, "user", question, None, at)?;
        s
    };
    let (id, at) = add_message(&tx, sid, "assistant", content, Some(tools_json), at)?;
    touch(&tx)?;
    tx.commit()?;
    Ok(Stored {
        session: sid,
        id,
        at,
    })
}

/// Renames a conversation (not a deleted one). `title_at` always moves
/// forward, so this rename wins over the one it replaced on every device.
pub fn rename(c: &mut Connection, sid: i64, title: &str, now: i64) -> Result<()> {
    let tx = write_tx(c)?;
    let n = tx.execute(
        "UPDATE chat_sessions SET title=?1, title_at=max(title_at + 1, ?3), updated_at=max(updated_at, ?3)
         WHERE id=?2 AND deleted_at IS NULL",
        params![title, sid, now],
    )?;
    if n > 0 {
        touch(&tx)?;
    }
    tx.commit()?;
    Ok(())
}

/// Deletes a conversation: its messages go, the row stays as a tombstone
/// (no title) so every device deletes it too and nothing brings it back.
pub fn delete(c: &mut Connection, sid: i64, now: i64) -> Result<()> {
    let tx = write_tx(c)?;
    let n = tx.execute("DELETE FROM chat_messages WHERE session_id=?1", [sid])?
        + tx.execute(
            "UPDATE chat_sessions SET deleted_at=COALESCE(deleted_at, ?2), title='', updated_at=max(updated_at, ?2)
             WHERE id=?1 AND (deleted_at IS NULL OR title<>'')",
            params![sid, now],
        )?;
    if n > 0 {
        touch(&tx)?;
    }
    tx.commit()?;
    Ok(())
}

// ---------------- Importing the old chat.db ----------------

/// The id an old row gets: the form of `db::new_id` (ms * 1000 + 0..999),
/// made from the row itself so every device importing a copy of the same
/// file makes the same id.
fn legacy_id(created_at: i64, old_id: i64) -> i64 {
    created_at.clamp(1, db::MAX_STAMP) * 1000 + old_id.rem_euclid(1000)
}

/// What the old file looked like when last imported: size and time of
/// `chat.db`, and size of its WAL (recent writes of an older app that were
/// not moved into the main file yet). A read-only open may create an empty
/// WAL, which does not change this.
fn legacy_sig(path: &Path) -> String {
    let stat = |p: &Path| {
        std::fs::metadata(p)
            .map(|m| {
                let t = m
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_nanos());
                (m.len(), t)
            })
            .unwrap_or((0, 0))
    };
    let (len, at) = stat(path);
    let mut wal = path.as_os_str().to_owned();
    wal.push("-wal");
    let (wal_len, _) = stat(Path::new(&wal));
    format!("{len}:{at}:{wal_len}")
}

/// An old conversation: (id, title, created_at, updated_at).
type OldSession = (i64, String, i64, i64);
/// An old message: (id, session_id, role, content, tools_json, created_at).
type OldMessage = (i64, i64, String, String, Option<String>, i64);

/// Reads the old file into memory, read-only (no table is created in it).
/// A file without the tables reads as empty.
fn read_legacy(path: &Path) -> Result<(Vec<OldSession>, Vec<OldMessage>)> {
    let c = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let has = |t: &str| -> Result<bool> {
        Ok(c.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
            [t],
            |r| r.get(0),
        )?)
    };
    let mut sessions = Vec::new();
    let mut messages = Vec::new();
    if has("chat_sessions")? {
        let mut st =
            c.prepare("SELECT id, title, created_at, updated_at FROM chat_sessions ORDER BY id")?;
        sessions = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<std::result::Result<_, _>>()?;
    }
    if has("chat_messages")? {
        let mut st = c.prepare(
            "SELECT id, session_id, role, content, tools_json, created_at FROM chat_messages ORDER BY id",
        )?;
        messages = st
            .query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            })?
            .collect::<std::result::Result<_, _>>()?;
    }
    Ok((sessions, messages))
}

/// Imports the old `chat.db` of profile folder `dir`, if any, unless it is
/// unchanged since the last import. Only adds rows; a conversation deleted
/// here stays deleted. Safe to repeat: the same old row always maps to the
/// same id. Returns how many rows it added or updated.
fn import_legacy(c: &mut Connection, dir: &Path) -> Result<usize> {
    let legacy = dir.join(LEGACY_NAME);
    if !legacy.exists() {
        return Ok(0);
    }
    if db::meta_value(c, "legacy_sig")?.as_deref() == Some(legacy_sig(&legacy).as_str()) {
        return Ok(0);
    }
    let (sessions, messages) = read_legacy(&legacy)?;
    let tx = write_tx(c)?;
    let mut n = 0;
    // Old conversation id -> new id.
    let mut map = std::collections::HashMap::new();
    for (old, title, created, updated) in sessions {
        let mut id = legacy_id(created, old);
        let taken: Option<i64> = tx
            .query_row(
                "SELECT created_at FROM chat_sessions WHERE id=?1",
                [id],
                |r| r.get(0),
            )
            .optional()?;
        // The id is another conversation's (not one imported before).
        if taken.is_some_and(|at| at != created) {
            id = db::new_id();
        }
        n += tx.execute(
            "INSERT INTO chat_sessions(id, title, title_at, created_at, updated_at) VALUES (?1, ?2, ?3, ?3, ?4)
             ON CONFLICT(id) DO UPDATE SET updated_at=excluded.updated_at
             WHERE excluded.updated_at > chat_sessions.updated_at",
            params![id, title, created, updated],
        )?;
        map.insert(old, id);
    }
    // Times strictly increasing within a conversation, in the old id order
    // (the order the old app showed), whatever the clock did back then.
    let mut last_at = std::collections::HashMap::new();
    for (old, old_sid, role, content, tools, created) in messages {
        // A message whose conversation is gone is left out.
        let Some(&sid) = map.get(&old_sid) else {
            continue;
        };
        let at = match last_at.get(&sid) {
            Some(&prev) if created <= prev => prev + 1,
            _ => created,
        };
        last_at.insert(sid, at);
        let mut id = legacy_id(created, old);
        let taken: Option<(i64, i64, String)> = tx
            .query_row(
                "SELECT session_id, created_at, role FROM chat_messages WHERE id=?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        if taken.is_some_and(|(s, a, r)| s != sid || a != at || r != role) {
            id = db::new_id();
        }
        n += tx.execute(
            "INSERT OR IGNORE INTO chat_messages(id, session_id, role, content, tools_json, created_at)
             SELECT ?1, ?2, ?3, ?4, ?5, ?6
             WHERE NOT EXISTS(SELECT 1 FROM chat_sessions WHERE id=?2 AND deleted_at IS NOT NULL)",
            params![id, sid, role, content, tools, at],
        )?;
    }
    if n > 0 {
        touch(&tx)?;
    }
    tx.commit()?;
    // Taken after the read connection closed (it may leave an empty WAL).
    // A crash before this line only means the import runs again, adding nothing.
    db::set_meta(c, "legacy_sig", &legacy_sig(&legacy))?;
    Ok(n)
}

// ---------------- Merging ----------------

/// What a merge found.
#[derive(Debug, PartialEq, Eq)]
pub struct MergeReport {
    /// The remote copy brought something in (the screens reload).
    pub changed_local: bool,
    /// This device has something the remote copy lacks (upload it).
    pub local_ahead: bool,
}

/// Sessions: new ones are added; for known ones the later title, the latest
/// activity, the earliest creation and the earliest deletion win. Only rows
/// that really change are written (`changes` counts them).
const MERGE_SESSIONS: &str = "
INSERT INTO main.chat_sessions(id, title, title_at, created_at, updated_at, deleted_at)
  SELECT id, title, title_at, created_at, updated_at, deleted_at FROM r.chat_sessions WHERE true
ON CONFLICT(id) DO UPDATE SET
  title = CASE WHEN deleted_at IS NOT NULL OR excluded.deleted_at IS NOT NULL THEN ''
               WHEN (excluded.title_at, excluded.title) > (title_at, title) THEN excluded.title
               ELSE title END,
  title_at = max(title_at, excluded.title_at),
  updated_at = max(updated_at, excluded.updated_at),
  created_at = min(created_at, excluded.created_at),
  deleted_at = CASE WHEN deleted_at IS NULL THEN excluded.deleted_at
                    WHEN excluded.deleted_at IS NULL THEN deleted_at
                    ELSE min(deleted_at, excluded.deleted_at) END
WHERE excluded.title_at > title_at
   OR (deleted_at IS NULL AND excluded.deleted_at IS NULL AND (excluded.title_at, excluded.title) > (title_at, title))
   OR excluded.updated_at > updated_at
   OR excluded.created_at < created_at
   OR (excluded.deleted_at IS NOT NULL AND (deleted_at IS NULL OR excluded.deleted_at < deleted_at))";

/// Messages: added unless their conversation is missing or deleted; then
/// whatever a deletion left behind is cleared.
const MERGE_MESSAGES: &str = "
INSERT OR IGNORE INTO main.chat_messages(id, session_id, role, content, tools_json, created_at)
  SELECT m.id, m.session_id, m.role, m.content, m.tools_json, m.created_at FROM r.chat_messages m
  WHERE EXISTS(SELECT 1 FROM main.chat_sessions s WHERE s.id=m.session_id AND s.deleted_at IS NULL);
DELETE FROM main.chat_messages
  WHERE session_id IN (SELECT id FROM main.chat_sessions WHERE deleted_at IS NOT NULL);
UPDATE main.chat_sessions SET title='' WHERE deleted_at IS NOT NULL AND title<>'';";

/// After the merge: does this device hold anything the remote copy does not
/// (or the other way round, rows the merge dropped, like messages of a
/// conversation deleted here)? Then the remote copy needs replacing.
const LOCAL_AHEAD: &str = "
SELECT EXISTS(SELECT 1 FROM main.chat_sessions l LEFT JOIN r.chat_sessions x ON x.id=l.id
              WHERE x.id IS NULL OR l.title<>x.title OR l.title_at<>x.title_at
                 OR l.updated_at<>x.updated_at OR l.created_at<>x.created_at
                 OR l.deleted_at IS NOT x.deleted_at)
    OR EXISTS(SELECT 1 FROM main.chat_messages l
              WHERE NOT EXISTS(SELECT 1 FROM r.chat_messages x WHERE x.id=l.id))
    OR EXISTS(SELECT 1 FROM r.chat_messages x
              WHERE NOT EXISTS(SELECT 1 FROM main.chat_messages l WHERE l.id=x.id))";

/// Merges the conversations file at `remote` into this one (union, delete
/// wins). A remote file of a newer format is refused (`TOO_NEW`) and nothing
/// changes; so is one that is not a conversations file.
#[cfg(test)]
fn merge_from(c: &mut Connection, remote: &Path) -> Result<MergeReport> {
    merge_with(c, remote, |_, _| Ok(()))
}

/// `merge_from`, plus `finish`, run in the merge's own transaction just
/// before it commits (sync records what it agreed on there, so no edit can
/// slip in between).
fn merge_with(
    c: &mut Connection,
    remote: &Path,
    finish: impl FnOnce(&Connection, &MergeReport) -> Result<()>,
) -> Result<MergeReport> {
    // Not even a database file: as damaged as one without the tables.
    let version = db::schema_version(remote).map_err(|e| match e {
        Error::Db(rusqlite::Error::SqliteFailure(f, _))
            if matches!(
                f.code,
                rusqlite::ErrorCode::NotADatabase | rusqlite::ErrorCode::DatabaseCorrupt
            ) =>
        {
            Error::msg(BAD_REMOTE)
        }
        e => e,
    })?;
    if version > FORMAT {
        return Err(Error::msg(TOO_NEW));
    }
    if version < 1 {
        return Err(Error::msg(BAD_REMOTE));
    }
    // ATTACH cannot run inside a transaction.
    c.execute(
        "ATTACH DATABASE ?1 AS r",
        [remote.to_string_lossy().to_string()],
    )?;
    let res = merge_attached(c, finish);
    let _ = c.execute("DETACH DATABASE r", []);
    res
}

fn merge_attached(
    c: &mut Connection,
    finish: impl FnOnce(&Connection, &MergeReport) -> Result<()>,
) -> Result<MergeReport> {
    let tables: i64 = c.query_row(
        "SELECT count(*) FROM r.sqlite_master WHERE type='table' AND name IN ('chat_sessions', 'chat_messages')",
        [],
        |r| r.get(0),
    )?;
    if tables != 2 {
        return Err(Error::msg(BAD_REMOTE));
    }
    let tx = write_tx(c)?;
    let changes = |tx: &Connection| -> Result<i64> {
        Ok(tx.query_row("SELECT total_changes()", [], |r| r.get(0))?)
    };
    let before = changes(&tx)?;
    tx.execute(MERGE_SESSIONS, [])?;
    tx.execute_batch(MERGE_MESSAGES)?;
    let changed_local = changes(&tx)? > before;
    let local_ahead: bool = tx.query_row(LOCAL_AHEAD, [], |r| r.get(0))?;
    if changed_local {
        touch(&tx)?;
    }
    let rep = MergeReport {
        changed_local,
        local_ahead,
    };
    finish(&tx, &rep)?;
    tx.commit()?;
    Ok(rep)
}

// ---------------- Sync ----------------

/// Whether this profile has conversation changes not on Drive yet (a window
/// close or profile switch then backs up). False when there is no file or it
/// can't be read, and while Drive's copy blocks the sync (`blocked_remote`):
/// a backup could not send them anyway.
pub fn unsynced(dir: &Path) -> bool {
    let path = dir.join(LOCAL_NAME);
    if !path.exists() {
        return false;
    }
    let Ok(c) = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY) else {
        return false;
    };
    match (
        db::read_stamp(&c),
        meta_num::<i64>(&c, "synced_local"),
        db::meta_value(&c, "blocked_remote"),
    ) {
        (Ok(lm), Ok(synced), Ok(None)) => synced != Some(lm),
        _ => false,
    }
}

/// Fails, saying why, unless Drive holds every conversation of the profile in
/// `dir`. Unlike `unsynced`, whatever keeps them from going up (a blocked copy,
/// a file that can't be read) is an error: while Drive's copy is damaged, this
/// device's may be the only good one.
/// Used by: sync.rs (`backup_everything`), reset.rs, before this copy is deleted.
pub fn check_sent(dir: &Path) -> Result<()> {
    let path = dir.join(LOCAL_NAME);
    let c = if path.exists() {
        Some(Connection::open_with_flags(
            &path,
            OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?)
    } else {
        None
    };
    let sent = match &c {
        Some(c) => {
            if db::meta_value(c, "blocked_remote")?.is_some() {
                let why = db::meta_value(c, "blocked_msg")?;
                return Err(Error::msg(why.unwrap_or_else(|| TOO_NEW.to_string())));
            }
            meta_num(c, "synced_local")? == Some(db::read_stamp(c)?)
        }
        // Conversations of an older app version, not taken over yet.
        None => !dir.join(LEGACY_NAME).exists(),
    };
    if !sent {
        return Err(Error::msg("챗봇 대화를 모두 올리지 못했습니다"));
    }
    Ok(())
}

/// Whether the profile in `dir` has any conversation (also when that can't be
/// told). Used by: reset.rs.
pub fn has_chats(dir: &Path) -> bool {
    let path = dir.join(LOCAL_NAME);
    if !path.exists() {
        return dir.join(LEGACY_NAME).exists();
    }
    Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .and_then(|c| {
            c.query_row("SELECT EXISTS(SELECT 1 FROM chat_sessions)", [], |r| {
                r.get(0)
            })
        })
        .unwrap_or(true)
}

/// What identifies one state of a Drive copy for `blocked_remote` and
/// `SKIPPED`: its id and stamp, and this app's format (an updated app tries
/// again).
fn blocked_key(f: &DriveFile) -> String {
    let stamp = f.local_modified.map_or("-".to_string(), |s| s.to_string());
    format!("{FORMAT}:{}:{stamp}", f.id)
}

/// Whether conversations copy `f`, moved to the trash by a device that had
/// merged it (`mergedAs`), was written onto since: the first 0.4.5 build
/// (replaced in its release; call it "an older build") writes its upload
/// onto the copy it listed, also one moved to the trash meanwhile.
/// Then it holds rows Drive's other copies may lack, and is merged again.
/// (Should such a write be missed - the copy removed for good meanwhile,
/// see `merged_before` - the older build's device still holds what it sent,
/// and its own next sync finds a newest copy it did not agree on, merges
/// it, holds more than it and uploads again.)
fn written_since_merged(f: &DriveFile) -> bool {
    f.merged_as
        .as_deref()
        .is_some_and(|m| m != google::chat_mark(f.local_modified))
}

/// Whether conversations copy `f` was moved to the trash, merged, before
/// `before` (ms) and not written onto since: safe to remove for good.
fn merged_before(f: &DriveFile, before: i64) -> bool {
    f.merged_as.is_some() && !written_since_merged(f) && f.retired_at.is_some_and(|t| t < before)
}

/// Tells the user that the conversations sync stopped, once per run of the
/// app for each profile folder `dir`, Drive copy `key` and message. A backup
/// (maybe with the app in the background, on Android) tells without counting
/// it as told: the next load, with the app in view, tells again.
fn tell_blocked(app: &AppHandle, mode: Mode, dir: &Path, key: &str, msg: &str) {
    let shown = format!("{}|{key}|{msg}", dir.display());
    let Ok(mut told) = BLOCK_SHOWN.lock() else {
        let _ = app.emit("sync-error", msg);
        return;
    };
    if told.contains(&shown) {
        return;
    }
    if mode != Mode::Backup {
        told.push(shown);
    }
    drop(told);
    let _ = app.emit("sync-error", msg);
}

/// Sets or (None) clears the newest Drive copy this app can't merge, with
/// the message that tells the user. Bookkeeping only: no `touch`.
fn set_blocked(c: &mut Connection, blocked: Option<(&str, &str)>) -> Result<()> {
    let tx = write_tx(c)?;
    set_meta_opt(&tx, "blocked_remote", blocked.map(|(k, _)| k.to_string()))?;
    set_meta_opt(&tx, "blocked_msg", blocked.map(|(_, m)| m.to_string()))?;
    tx.commit()?;
    Ok(())
}

/// What a sync should do, from the stamps alone: (download, upload).
/// - Download (and merge) when Drive has a file and it is not the one last
///   agreed on, or the agreement belongs to another account (`epoch`).
/// - Upload when this device changed since, the account changed, or the
///   file agreed on is gone from Drive.
fn plan(
    local_lm: i64,
    synced_local: Option<i64>,
    synced_remote: Option<i64>,
    synced_epoch: Option<u64>,
    epoch: u64,
    newest_stamp: Option<i64>,
    file_exists: bool,
) -> (bool, bool) {
    let epoch_ok = synced_epoch == Some(epoch);
    let download =
        file_exists && (!epoch_ok || newest_stamp.is_none() || newest_stamp != synced_remote);
    let upload =
        !epoch_ok || synced_local != Some(local_lm) || (!file_exists && synced_remote.is_some());
    (download, upload)
}

/// Fails (as a passing network error, not as a damaged copy) when the file
/// at `path` is not `expected` bytes long, as Drive listed it: a download cut
/// short must not block the sync until Drive's copy changes.
fn check_size(path: &Path, expected: Option<&str>) -> Result<()> {
    let Some(want) = expected.and_then(|s| s.parse::<u64>().ok()) else {
        return Ok(());
    };
    if std::fs::metadata(path)?.len() != want {
        return Err(Error::msg("대화 파일을 끝까지 받지 못했습니다"));
    }
    Ok(())
}

/// Removes a temp DB file with its side files (`-wal`, `-shm`): a side file
/// left behind could be read as part of the next file of the same name.
/// Also the `.part` file a cut-off download leaves (google.rs `download_to`).
fn remove_temp_db(path: &Path) {
    for suffix in ["", "-wal", "-shm"] {
        let mut p = path.as_os_str().to_owned();
        p.push(suffix);
        let _ = std::fs::remove_file(PathBuf::from(p));
    }
    let _ = std::fs::remove_file(path.with_extension("part"));
}

/// A temp DB file, cleared when made and removed when this goes out of
/// scope - also when a caller's timeout drops the sync half way.
struct TempDb(PathBuf);

impl TempDb {
    fn new(path: PathBuf) -> Self {
        remove_temp_db(&path);
        Self(path)
    }
}

impl Drop for TempDb {
    fn drop(&mut self) {
        remove_temp_db(&self.0);
    }
}

/// Records the point this device and Drive agree on: this device at stamp
/// `local`, Drive's file at `remote`, for the account of `epoch`. (A plain
/// function: a transaction must not be held across an `.await`, it can't
/// move between threads.)
fn record_sync(c: &mut Connection, local: i64, remote: i64, epoch: u64) -> Result<()> {
    let tx = write_tx(c)?;
    db::set_meta(&tx, "synced_local", &local.to_string())?;
    db::set_meta(&tx, "synced_remote", &remote.to_string())?;
    db::set_meta(&tx, "synced_epoch", &epoch.to_string())?;
    tx.commit()?;
    Ok(())
}

/// Nothing to sync on either side (no Drive file, no conversation): notes
/// that, so closing the app or switching profiles does not wait for
/// conversations. Checked and noted in one transaction: a question saved
/// meanwhile is not taken as synced, and the next sync sends it.
/// Returns whether it noted it.
fn record_empty(c: &mut Connection, epoch: u64) -> Result<bool> {
    let tx = write_tx(c)?;
    let has_rows: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM chat_sessions)", [], |r| {
        r.get(0)
    })?;
    if has_rows {
        return Ok(false);
    }
    db::set_meta(&tx, "synced_local", &db::read_stamp(&tx)?.to_string())?;
    set_meta_opt(&tx, "synced_remote", None)?;
    db::set_meta(&tx, "synced_epoch", &epoch.to_string())?;
    tx.commit()?;
    Ok(true)
}

/// Syncs the active profile's conversations with Drive. Called by sync.rs
/// `reconcile` or `backup_chat` (which hold the profile and the sync lock)
/// whatever the main DB's sync ended in; its errors are only logged there.
/// - Every Drive copy (normally one; two devices may have created one each)
///   is downloaded and merged when Drive changed - also in Backup mode: the
///   merge loses nothing, and uploading without it would drop Drive's rows.
/// - Then this device's file goes up if it holds anything Drive lacks, as a
///   new copy; the copies it holds, already merged, are removed after it.
///   (Drive has no conditional update: writing onto a copy could replace
///   another device's upload unmerged.)
/// - Load mode uploads only with auto-backup on, like the main DB.
/// - A newest copy this app can't merge (newer format, or damaged) is never
///   overwritten: the sync stops, the user is told once per run, and it is
///   not downloaded again until it changes on Drive (`blocked_remote`).
pub async fn run(app: &AppHandle, mode: Mode) -> Result<()> {
    if !crate::sync::logged_in(app) {
        return Ok(());
    }
    let state = app.state::<AppState>();
    let dir = state.profile_dir();
    let cfg = state.device.get();
    let epoch = cfg.drive_epoch;
    let mut c = open(&dir)?;
    let listed = google::find_chat(app, epoch).await?;
    let newest = listed.first().cloned();
    let blocked = db::meta_value(&c, "blocked_remote")?;
    if let Some(key) = &blocked {
        if Some(key) == newest.as_ref().map(blocked_key).as_ref() {
            let msg = db::meta_value(&c, "blocked_msg")?.unwrap_or_else(|| TOO_NEW.to_string());
            tell_blocked(app, mode, &dir, key, &msg);
            return Ok(());
        }
        // Drive's copy changed (or the app was updated): try again.
        set_blocked(&mut c, None)?;
    }
    // Load mode without auto-backup never uploads, so it never marks a copy
    // in the trash as merged: it would fetch the same ones on every start.
    let may_upload = mode != Mode::Load || cfg.auto_backup;
    let trashed = if may_upload {
        google::find_chat_trashed(app, epoch).await?
    } else {
        Vec::new()
    };
    // Extra copies found unmergeable earlier in this run are left out.
    let skipped = SKIPPED.lock().map(|s| s.clone()).unwrap_or_default();
    let keep = |f: &&DriveFile| !skipped.contains(&blocked_key(f));
    // In merge order, with whether each is the newest copy: copies in the
    // trash written onto since they were merged, the extra copies, and the
    // newest last (its merge records what this device agrees on).
    let mut files: Vec<(DriveFile, bool)> = trashed
        .iter()
        .filter(|f| written_since_merged(f))
        .filter(keep)
        .chain(listed.iter().skip(1).filter(keep))
        .map(|f| (f.clone(), false))
        .collect();
    files.extend(newest.clone().map(|f| (f, true)));
    let (mut download, mut upload) = plan(
        db::read_stamp(&c)?,
        meta_num(&c, "synced_local")?,
        meta_num(&c, "synced_remote")?,
        meta_num(&c, "synced_epoch")?,
        epoch,
        newest.as_ref().and_then(|f| f.local_modified),
        newest.is_some(),
    );
    if files.iter().any(|(_, is_newest)| !is_newest) {
        // Copies made by two devices at once, or written onto after they
        // were merged: fold them into one (uploaded below once one did
        // merge, so it can be removed).
        download = true;
    }
    let mut merged_extra: Vec<DriveFile> = Vec::new();
    if download {
        let mut changed = false;
        for (i, (f, is_newest)) in files.iter().enumerate() {
            let tmp = TempDb::new(state.cache_dir.join(format!("chat-download-{i}.db")));
            let got = google::download_to(app, epoch, &f.id, &tmp.0, None)
                .await
                .and_then(|_| check_size(&tmp.0, f.size.as_deref()));
            let merged = got.and_then(|_| {
                if !is_newest {
                    return merge_with(&mut c, &tmp.0, |_, _| Ok(()));
                }
                merge_with(&mut c, &tmp.0, |tx, rep| {
                    set_meta_opt(tx, "synced_remote", f.local_modified.map(|s| s.to_string()))?;
                    db::set_meta(tx, "synced_epoch", &epoch.to_string())?;
                    if !rep.local_ahead {
                        db::set_meta(tx, "synced_local", &db::read_stamp(tx)?.to_string())?;
                    }
                    Ok(())
                })
            });
            drop(tmp);
            match merged {
                Ok(rep) => {
                    changed |= rep.changed_local;
                    if *is_newest {
                        upload |= rep.local_ahead;
                    } else {
                        merged_extra.push(f.clone());
                    }
                }
                // A newer app wrote it, or it is damaged: never overwritten
                // nor removed, and not downloaded again while it stays so.
                Err(Error::Msg(m)) if m == TOO_NEW || m == BAD_REMOTE => {
                    let msg = if m == TOO_NEW {
                        TOO_NEW
                    } else {
                        BAD_REMOTE_STOPPED
                    };
                    let key = blocked_key(f);
                    if *is_newest {
                        set_blocked(&mut c, Some((&key, msg)))?;
                        tell_blocked(app, mode, &dir, &key, msg);
                        if changed {
                            let _ = app.emit("chat-synced", ());
                        }
                        return Ok(());
                    }
                    // An extra copy: left on Drive, skipped for the rest of this run.
                    eprintln!("chat sync: extra copy: {m}");
                    if m == TOO_NEW {
                        tell_blocked(app, mode, &dir, &key, TOO_NEW);
                    }
                    if let Ok(mut s) = SKIPPED.lock() {
                        s.push(key);
                    }
                }
                // The newest copy could not be fetched or merged this time:
                // never overwrite it; the next sync tries again.
                Err(e) if *is_newest => {
                    if changed {
                        let _ = app.emit("chat-synced", ());
                    }
                    return Err(e);
                }
                // An older extra copy: kept on Drive, tried again next time.
                Err(e) => eprintln!("chat sync: extra copy: {e}"),
            }
        }
        if changed {
            let _ = app.emit("chat-synced", ());
        }
        // Merged extra copies go away only once the upload holds them.
        upload |= !merged_extra.is_empty();
    }
    if !upload {
        return Ok(());
    }
    if newest.is_none() && record_empty(&mut c, epoch)? {
        return Ok(());
    }
    if !may_upload {
        return Ok(());
    }
    let snap = TempDb::new(state.cache_dir.join("chat-upload.db"));
    c.execute("VACUUM INTO ?1", [snap.0.to_string_lossy().to_string()])?;
    // The stamp of the snapshot itself: an edit made during the upload stays
    // a change to send next time.
    let lm = db::read_stamp(&Connection::open_with_flags(
        &snap.0,
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?)?;
    // Unique per upload: equal stamps mean the very same upload. Always a
    // new copy: another device uploading at the same time makes its own,
    // and the next sync merges the two.
    let stamp = db::new_id();
    let up = google::upload_chat(app, epoch, &snap.0, stamp).await?;
    drop(snap);
    // Still the account the file went to.
    google::drive_state(app, epoch)?;
    record_sync(&mut c, lm, stamp, epoch)?;
    // Only now, the new copy holding them: the copies this device merged
    // (the newest one, merged now or agreed on before, and the extra ones)
    // go to the trash, marked with what was merged from them. A failed one
    // stays an extra copy, merged and removed by the next sync.
    let mut held = merged_extra;
    held.extend(newest);
    for f in held.iter().filter(|f| f.id != up.id) {
        if let Err(e) = google::retire_chat_copy(app, epoch, &f.id, f.local_modified).await {
            eprintln!("chat sync: move old copy to the trash: {e}");
        }
    }
    // Copies a day in the trash and not written onto since they were merged:
    // removed for good, so they don't fill the account's storage for 30
    // days. Listed again just before, to keep a late write from an older
    // build out of the way (one still landing meanwhile stays with its
    // device, whose next sync sends it again; one onto a copy already
    // removed makes a new copy).
    let day_ago = db::now_ms().saturating_sub(24 * 3600 * 1000);
    let trashed = match google::find_chat_trashed(app, epoch).await {
        Ok(t) => t,
        Err(e) => {
            eprintln!("chat sync: list the trash: {e}");
            return Ok(());
        }
    };
    for f in trashed.iter().filter(|f| merged_before(f, day_ago)) {
        if let Err(e) = google::delete_file(app, epoch, &f.id).await {
            eprintln!("chat sync: remove old copy: {e}");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The old app's tables (chat.rs before the sync), to make old files.
    const LEGACY_SCHEMA: &str = "
        PRAGMA journal_mode=WAL;
        CREATE TABLE IF NOT EXISTS chat_sessions (
          id INTEGER PRIMARY KEY, title TEXT NOT NULL DEFAULT '새 대화',
          created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS chat_messages (
          id INTEGER PRIMARY KEY, session_id INTEGER NOT NULL,
          role TEXT NOT NULL, content TEXT NOT NULL, tools_json TEXT,
          created_at INTEGER NOT NULL);
        CREATE INDEX IF NOT EXISTS idx_chat_msg ON chat_messages(session_id, id);";

    type Sessions = Vec<(i64, String, i64, i64, i64, Option<i64>)>;
    type Messages = Vec<(i64, i64, String, String, Option<String>, i64)>;

    /// A device: its own profile folder under the test's folder.
    fn device(root: &Path, name: &str) -> (PathBuf, Connection) {
        let dir = root.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        let c = open(&dir).unwrap();
        (dir, c)
    }

    /// The file another device would upload: a snapshot of `c`.
    fn upload(c: &Connection, root: &Path, name: &str) -> PathBuf {
        let p = root.join(format!("{name}.db"));
        let _ = std::fs::remove_file(&p);
        c.execute("VACUUM INTO ?1", [p.to_string_lossy().to_string()])
            .unwrap();
        p
    }

    /// A separate copy of `c` that can be changed on its own.
    fn fork(c: &Connection, root: &Path, name: &str) -> Connection {
        open_file(&upload(c, root, name)).unwrap()
    }

    fn dump(c: &Connection) -> (Sessions, Messages) {
        let mut st = c
            .prepare("SELECT id, title, title_at, created_at, updated_at, deleted_at FROM chat_sessions ORDER BY id")
            .unwrap();
        let s = st
            .query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            })
            .unwrap()
            .collect::<std::result::Result<_, _>>()
            .unwrap();
        let mut st = c
            .prepare("SELECT id, session_id, role, content, tools_json, created_at FROM chat_messages ORDER BY id")
            .unwrap();
        let m = st
            .query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            })
            .unwrap()
            .collect::<std::result::Result<_, _>>()
            .unwrap();
        (s, m)
    }

    /// The contents of a conversation as the screen shows them, in order.
    fn contents(c: &Connection, sid: i64) -> Vec<String> {
        history(c, sid)
            .unwrap()
            .into_iter()
            .map(|(_, t)| t)
            .collect()
    }

    fn count(c: &Connection, sql: &str) -> i64 {
        c.query_row(sql, [], |r| r.get(0)).unwrap()
    }

    /// One question and its answer in `session`; returns the conversation.
    fn turn(c: &mut Connection, session: Option<i64>, q: &str, a: &str) -> i64 {
        let (sid, _) = store_question(c, session, q, db::now_ms()).unwrap();
        store_answer(c, sid, q, a, "[]", db::now_ms())
            .unwrap()
            .session
    }

    fn orphans(c: &Connection) -> i64 {
        count(
            c,
            "SELECT count(*) FROM chat_messages m WHERE NOT EXISTS(SELECT 1 FROM chat_sessions s WHERE s.id=m.session_id AND s.deleted_at IS NULL)",
        )
    }

    #[test]
    fn merge_is_commutative_and_idempotent() {
        let root = db::test_dir("chatsync", "commutative");
        let (_, mut a) = device(&root, "a");
        let s = turn(&mut a, None, "공유 질문", "공유 답");
        let gone = turn(&mut a, None, "지울 대화", "답");
        let mut b = fork(&a, &root, "b");
        // A: continues the shared one, deletes one, starts another.
        turn(&mut a, Some(s), "A의 질문", "A의 답");
        delete(&mut a, gone, db::now_ms()).unwrap();
        turn(&mut a, None, "A 새 대화", "답");
        // B: renames the shared one, adds to the one A deleted, starts another.
        rename(&mut b, s, "B가 바꾼 이름", db::now_ms()).unwrap();
        turn(&mut b, Some(gone), "B가 덧붙임", "답");
        turn(&mut b, None, "B 새 대화", "답");

        let (fa, fb) = (upload(&a, &root, "fa"), upload(&b, &root, "fb"));
        let mut ab = fork(&a, &root, "ab");
        let mut ba = fork(&b, &root, "ba");
        assert!(merge_from(&mut ab, &fb).unwrap().changed_local);
        assert!(merge_from(&mut ba, &fa).unwrap().changed_local);
        assert_eq!(dump(&ab), dump(&ba), "the same result in both directions");
        assert_eq!(orphans(&ab), 0);
        assert_eq!(
            count(
                &ab,
                "SELECT count(*) FROM chat_sessions WHERE deleted_at IS NULL"
            ),
            3
        );
        // Merging the same file again changes nothing.
        let lm = db::read_stamp(&ab).unwrap();
        assert!(!merge_from(&mut ab, &fb).unwrap().changed_local);
        assert_eq!(db::read_stamp(&ab).unwrap(), lm, "no change, no new stamp");
        // A merged result uploaded is what the other side already has.
        let fab = upload(&ab, &root, "fab");
        let rep = merge_from(&mut ba, &fab).unwrap();
        assert_eq!(
            rep,
            MergeReport {
                changed_local: false,
                local_ahead: false
            }
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn rename_both_sides_title_at_wins() {
        let root = db::test_dir("chatsync", "rename");
        let (_, mut a) = device(&root, "a");
        let s = turn(&mut a, None, "질문", "답");
        let b = fork(&a, &root, "b");
        let set = |c: &Connection, t: &str, at: i64| {
            c.execute(
                "UPDATE chat_sessions SET title=?1, title_at=?2 WHERE id=?3",
                params![t, at, s],
            )
            .unwrap();
        };
        // Same moment: the larger text wins, from either side.
        set(&a, "가", 5_000_000);
        set(&b, "나", 5_000_000);
        let (fa, fb) = (upload(&a, &root, "fa"), upload(&b, &root, "fb"));
        let mut ab = fork(&a, &root, "ab");
        let mut ba = fork(&b, &root, "ba");
        merge_from(&mut ab, &fb).unwrap();
        merge_from(&mut ba, &fa).unwrap();
        let title = |c: &Connection| -> String {
            c.query_row("SELECT title FROM chat_sessions WHERE id=?1", [s], |r| {
                r.get(0)
            })
            .unwrap()
        };
        assert_eq!((title(&ab), title(&ba)), ("나".into(), "나".into()));
        // A later rename wins over a larger text.
        set(&a, "가", 6_000_000);
        let fa = upload(&a, &root, "fa2");
        merge_from(&mut ab, &fa).unwrap();
        merge_from(&mut ba, &fa).unwrap();
        assert_eq!((title(&ab), title(&ba)), ("가".into(), "가".into()));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn delete_beats_rename() {
        let root = db::test_dir("chatsync", "delrename");
        let (_, mut a) = device(&root, "a");
        let s = turn(&mut a, None, "질문", "답");
        let mut b = fork(&a, &root, "b");
        delete(&mut a, s, db::now_ms()).unwrap();
        rename(&mut b, s, "나중 이름", db::now_ms() + 60_000).unwrap();
        let (fa, fb) = (upload(&a, &root, "fa"), upload(&b, &root, "fb"));
        merge_from(&mut a, &fb).unwrap();
        merge_from(&mut b, &fa).unwrap();
        for c in [&a, &b] {
            let (title, deleted): (String, Option<i64>) = c
                .query_row(
                    "SELECT title, deleted_at FROM chat_sessions WHERE id=?1",
                    [s],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .unwrap();
            assert!(deleted.is_some() && title.is_empty());
        }
        assert_eq!(dump(&a), dump(&b));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn delete_beats_concurrent_message() {
        let root = db::test_dir("chatsync", "delmsg");
        let (_, mut a) = device(&root, "a");
        let s = turn(&mut a, None, "질문", "답");
        let mut b = fork(&a, &root, "b");
        delete(&mut a, s, db::now_ms()).unwrap();
        turn(&mut b, Some(s), "그새 덧붙인 질문", "답");
        let (fa, fb) = (upload(&a, &root, "fa"), upload(&b, &root, "fb"));
        merge_from(&mut a, &fb).unwrap();
        merge_from(&mut b, &fa).unwrap();
        for c in [&a, &b] {
            assert_eq!(count(c, "SELECT count(*) FROM chat_messages"), 0);
            assert_eq!(orphans(c), 0);
        }
        assert_eq!(dump(&a), dump(&b));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn stale_remote_never_shrinks_local() {
        let root = db::test_dir("chatsync", "stale");
        let (_, mut a) = device(&root, "a");
        turn(&mut a, None, "첫 대화", "답");
        let old = upload(&a, &root, "old");
        turn(&mut a, None, "둘째 대화", "답");
        let before = dump(&a);
        let rep = merge_from(&mut a, &old).unwrap();
        assert!(rep.local_ahead && !rep.changed_local);
        assert_eq!(dump(&a), before, "a missing row is never a deletion");
        // An empty remote file too.
        let (_, empty) = device(&root, "empty");
        let e = upload(&empty, &root, "e");
        assert!(merge_from(&mut a, &e).unwrap().local_ahead);
        assert_eq!(dump(&a), before);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn too_new_remote_rejected_local_untouched() {
        let root = db::test_dir("chatsync", "toonew");
        let (_, mut a) = device(&root, "a");
        turn(&mut a, None, "질문", "답");
        let mut b = fork(&a, &root, "b");
        turn(&mut b, None, "새 앱의 대화", "답");
        b.execute_batch("PRAGMA user_version = 2").unwrap();
        let fb = upload(&b, &root, "fb");
        let (before, lm) = (dump(&a), db::read_stamp(&a).unwrap());
        let e = merge_from(&mut a, &fb).unwrap_err();
        assert!(matches!(e, Error::Msg(ref m) if m == TOO_NEW));
        assert_eq!((dump(&a), db::read_stamp(&a).unwrap()), (before, lm));
        // A file that is not a conversations file is refused too.
        let junk = root.join("junk.db");
        Connection::open(&junk)
            .unwrap()
            .execute_batch("CREATE TABLE t(x); PRAGMA user_version = 1;")
            .unwrap();
        let bad = |e: Error| matches!(e, Error::Msg(ref m) if m == BAD_REMOTE);
        assert!(bad(merge_from(&mut a, &junk).unwrap_err()));
        // So is one that is not a database at all.
        let noise = root.join("noise.db");
        std::fs::write(&noise, vec![7u8; 4096]).unwrap();
        assert!(bad(merge_from(&mut a, &noise).unwrap_err()));
        assert_eq!(dump(&a).0.len(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn local_ahead_when_remote_has_messages_of_local_tombstone() {
        let root = db::test_dir("chatsync", "tombahead");
        let (_, mut a) = device(&root, "a");
        let s = turn(&mut a, None, "질문", "답");
        let fb = upload(&a, &root, "fb");
        delete(&mut a, s, db::now_ms()).unwrap();
        let rep = merge_from(&mut a, &fb).unwrap();
        assert!(rep.local_ahead, "Drive still has the deleted conversation");
        assert!(!rep.changed_local);
        assert_eq!(count(&a, "SELECT count(*) FROM chat_messages"), 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn store_answer_after_remote_delete_moves_to_new_session() {
        let root = db::test_dir("chatsync", "moved");
        let (_, mut a) = device(&root, "a");
        let (sid, _) = store_question(&mut a, None, "답을 기다리는 질문", db::now_ms()).unwrap();
        // Meanwhile another device deletes it, and a sync brings that in.
        let mut b = fork(&a, &root, "b");
        delete(&mut b, sid, db::now_ms()).unwrap();
        merge_from(&mut a, &upload(&b, &root, "fb")).unwrap();
        let s = store_answer(&mut a, sid, "답을 기다리는 질문", "답", "[]", db::now_ms()).unwrap();
        assert_ne!(s.session, sid);
        assert_eq!(contents(&a, s.session), vec!["답을 기다리는 질문", "답"]);
        let deleted: Option<i64> = a
            .query_row(
                "SELECT deleted_at FROM chat_sessions WHERE id=?1",
                [sid],
                |r| r.get(0),
            )
            .unwrap();
        assert!(deleted.is_some());
        assert_eq!(orphans(&a), 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn created_at_monotonic_against_future_remote_rows() {
        let root = db::test_dir("chatsync", "future");
        let (_, mut a) = device(&root, "a");
        let s = turn(&mut a, None, "질문", "답");
        // A device whose clock runs an hour ahead answered in it.
        let b = fork(&a, &root, "b");
        let future = db::now_ms() + 3_600_000;
        b.execute(
            "INSERT INTO chat_messages(id, session_id, role, content, created_at) VALUES (1, ?1, 'user', '미래 기기의 질문', ?2)",
            params![s, future],
        )
        .unwrap();
        merge_from(&mut a, &upload(&b, &root, "fb")).unwrap();
        turn(&mut a, Some(s), "지금 질문", "지금 답");
        assert_eq!(
            contents(&a, s),
            vec!["질문", "답", "미래 기기의 질문", "지금 질문", "지금 답"]
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Writes an old `chat.db` in `dir`: sessions (id, title, created_at),
    /// messages (id, session_id, role, content, created_at).
    fn legacy(dir: &Path, sessions: &[(i64, &str, i64)], msgs: &[(i64, i64, &str, &str, i64)]) {
        std::fs::create_dir_all(dir).unwrap();
        let c = Connection::open(dir.join(LEGACY_NAME)).unwrap();
        c.execute_batch(LEGACY_SCHEMA).unwrap();
        for (id, title, at) in sessions {
            c.execute(
                "INSERT INTO chat_sessions(id, title, created_at, updated_at) VALUES (?1, ?2, ?3, ?3)",
                params![id, title, at],
            )
            .unwrap();
        }
        for (id, sid, role, content, at) in msgs {
            c.execute(
                "INSERT INTO chat_messages(id, session_id, role, content, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![id, sid, role, content, at],
            )
            .unwrap();
        }
    }

    /// Three conversations of two messages, old ids 1..3 and 1..6, from `t`.
    fn legacy_three(dir: &Path, t: i64, tag: &str) {
        let titles: Vec<String> = (1..=3).map(|i| format!("{tag}{i}")).collect();
        let sessions: Vec<(i64, &str, i64)> = (1..=3)
            .map(|i| (i, titles[i as usize - 1].as_str(), t + i * 10))
            .collect();
        let q: Vec<String> = (1..=3).map(|i| format!("{tag} 질문 {i}")).collect();
        let a: Vec<String> = (1..=3).map(|i| format!("{tag} 답 {i}")).collect();
        let mut msgs = Vec::new();
        for i in 1..=3i64 {
            let k = i as usize - 1;
            msgs.push((i * 2 - 1, i, "user", q[k].as_str(), t + i * 10));
            msgs.push((i * 2, i, "assistant", a[k].as_str(), t + i * 10 + 5));
        }
        legacy(dir, &sessions, &msgs);
    }

    fn alive_sessions(c: &Connection) -> Vec<i64> {
        let mut st = c
            .prepare(
                "SELECT id FROM chat_sessions WHERE deleted_at IS NULL ORDER BY created_at, id",
            )
            .unwrap();
        st.query_map([], |r| r.get(0))
            .unwrap()
            .collect::<std::result::Result<_, _>>()
            .unwrap()
    }

    #[test]
    fn two_devices_same_old_ids_no_collision() {
        let root = db::test_dir("chatsync", "twolegacy");
        legacy_three(&root.join("a"), 1_700_000_000_000, "PC");
        legacy_three(&root.join("b"), 1_700_000_100_000, "폰");
        let (_, mut a) = device(&root, "a");
        let (_, b) = device(&root, "b");
        merge_from(&mut a, &upload(&b, &root, "fb")).unwrap();
        let ids = alive_sessions(&a);
        assert_eq!(ids.len(), 6);
        assert_eq!(count(&a, "SELECT count(*) FROM chat_messages"), 12);
        let shown: Vec<Vec<String>> = ids.iter().map(|&s| contents(&a, s)).collect();
        assert_eq!(shown[0], vec!["PC 질문 1", "PC 답 1"]);
        assert_eq!(shown[5], vec!["폰 질문 3", "폰 답 3"]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn copied_chat_db_dedupes() {
        let root = db::test_dir("chatsync", "copied");
        legacy_three(&root.join("a"), 1_700_000_000_000, "PC");
        std::fs::create_dir_all(root.join("b")).unwrap();
        std::fs::copy(
            root.join("a").join(LEGACY_NAME),
            root.join("b").join(LEGACY_NAME),
        )
        .unwrap();
        let (_, mut a) = device(&root, "a");
        let (_, b) = device(&root, "b");
        assert_eq!(dump(&a), dump(&b), "a copy imports to the same rows");
        merge_from(&mut a, &upload(&b, &root, "fb")).unwrap();
        assert_eq!(alive_sessions(&a).len(), 3);
        assert_eq!(count(&a, "SELECT count(*) FROM chat_messages"), 6);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn reimport_idempotent() {
        let root = db::test_dir("chatsync", "reimport");
        legacy_three(&root.join("a"), 1_700_000_000_000, "PC");
        let (dir, mut a) = device(&root, "a");
        let before = dump(&a);
        assert_eq!(before.0.len(), 3);
        // Unchanged file: skipped (reading it read-only did not change what
        // it looks like, e.g. by leaving an empty WAL).
        assert_eq!(
            db::meta_value(&a, "legacy_sig").unwrap(),
            Some(legacy_sig(&dir.join(LEGACY_NAME)))
        );
        assert_eq!(import_legacy(&mut a, &dir).unwrap(), 0);
        // Forgotten that it was imported: runs again, adds nothing.
        a.execute("DELETE FROM meta WHERE key='legacy_sig'", [])
            .unwrap();
        assert_eq!(import_legacy(&mut a, &dir).unwrap(), 0);
        assert_eq!(dump(&a), before);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn reimport_does_not_resurrect_deleted() {
        let root = db::test_dir("chatsync", "resurrect");
        legacy_three(&root.join("a"), 1_700_000_000_000, "PC");
        let (dir, mut a) = device(&root, "a");
        let first = alive_sessions(&a)[0];
        delete(&mut a, first, db::now_ms()).unwrap();
        a.execute("DELETE FROM meta WHERE key='legacy_sig'", [])
            .unwrap();
        import_legacy(&mut a, &dir).unwrap();
        assert_eq!(alive_sessions(&a).len(), 2);
        assert_eq!(
            count(
                &a,
                &format!("SELECT count(*) FROM chat_messages WHERE session_id={first}")
            ),
            0
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn import_does_not_write_legacy_file() {
        let root = db::test_dir("chatsync", "readonly");
        let dir = root.join("a");
        legacy_three(&dir, 1_700_000_000_000, "PC");
        let file = dir.join(LEGACY_NAME);
        let bytes = std::fs::read(&file).unwrap();
        let mtime = std::fs::metadata(&file).unwrap().modified().unwrap();
        let (_, a) = device(&root, "a");
        assert_eq!(alive_sessions(&a).len(), 3);
        drop(a);
        assert_eq!(std::fs::read(&file).unwrap(), bytes);
        assert_eq!(std::fs::metadata(&file).unwrap().modified().unwrap(), mtime);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn id_collision_falls_back_to_new_id() {
        let root = db::test_dir("chatsync", "collide");
        let t = 1_700_000_000_000;
        legacy(
            &root.join("a"),
            &[(1, "옛 대화", t)],
            &[(1, 1, "user", "옛 질문", t + 1)],
        );
        // The new file already has other rows on those ids.
        let dir = root.join("a");
        let mut c = open_file(&dir.join(LOCAL_NAME)).unwrap();
        c.execute(
            "INSERT INTO chat_sessions(id, title, title_at, created_at, updated_at) VALUES (?1, '다른 대화', ?2, ?2, ?2)",
            params![legacy_id(t, 1), t + 7],
        )
        .unwrap();
        c.execute(
            "INSERT INTO chat_messages(id, session_id, role, content, created_at) VALUES (?1, ?2, 'user', '다른 질문', ?3)",
            params![legacy_id(t + 1, 1), legacy_id(t, 1), t + 1],
        )
        .unwrap();
        assert!(import_legacy(&mut c, &dir).unwrap() > 0);
        let imported: i64 = c
            .query_row(
                "SELECT id FROM chat_sessions WHERE title='옛 대화'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_ne!(imported, legacy_id(t, 1));
        assert_eq!(contents(&c, imported), vec!["옛 질문"]);
        assert_eq!(contents(&c, legacy_id(t, 1)), vec!["다른 질문"]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn plan_decision_table() {
        // (local_lm, synced_local, synced_remote, synced_epoch, epoch, newest, exists) -> (down, up)
        let cases = [
            // In sync.
            (
                (5, Some(5), Some(9), Some(1), 1, Some(9), true),
                (false, false),
            ),
            // Drive changed.
            (
                (5, Some(5), Some(9), Some(1), 1, Some(10), true),
                (true, false),
            ),
            // Drive file without a stamp: merge to be safe.
            ((5, Some(5), Some(9), Some(1), 1, None, true), (true, false)),
            // This device changed.
            (
                (6, Some(5), Some(9), Some(1), 1, Some(9), true),
                (false, true),
            ),
            // Both changed.
            (
                (6, Some(5), Some(9), Some(1), 1, Some(10), true),
                (true, true),
            ),
            // Another account since: merge, then upload.
            (
                (5, Some(5), Some(9), Some(0), 1, Some(9), true),
                (true, true),
            ),
            // Never synced, Drive has a file.
            ((5, None, None, None, 1, Some(9), true), (true, true)),
            // Never synced, no file.
            ((5, None, None, None, 1, None, false), (false, true)),
            // In sync and no file ever: nothing.
            ((5, Some(5), None, Some(1), 1, None, false), (false, false)),
            // The file agreed on is gone from Drive.
            (
                (5, Some(5), Some(9), Some(1), 1, None, false),
                (false, true),
            ),
        ];
        for ((lm, sl, sr, se, e, n, ex), want) in cases {
            assert_eq!(
                plan(lm, sl, sr, se, e, n, ex),
                want,
                "{lm} {sl:?} {sr:?} {se:?} {e} {n:?} {ex}"
            );
        }
    }

    #[test]
    fn unsynced_follows_the_stamps() {
        let root = db::test_dir("chatsync", "unsynced");
        assert!(!unsynced(&root), "no file yet");
        let (dir, mut a) = device(&root, "a");
        assert!(unsynced(&dir), "never synced");
        let lm = db::read_stamp(&a).unwrap();
        db::set_meta(&a, "synced_local", &lm.to_string()).unwrap();
        assert!(!unsynced(&dir));
        turn(&mut a, None, "질문", "답");
        assert!(unsynced(&dir));
        // A Drive copy that blocks the sync: nothing to back up meanwhile.
        set_blocked(&mut a, Some(("1:x:5", TOO_NEW))).unwrap();
        assert!(!unsynced(&dir));
        set_blocked(&mut a, None).unwrap();
        assert!(unsynced(&dir));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn record_empty_only_while_still_empty() {
        let root = db::test_dir("chatsync", "empty");
        let (dir, mut a) = device(&root, "a");
        assert!(record_empty(&mut a, 3).unwrap());
        assert!(!unsynced(&dir));
        assert_eq!(meta_num::<u64>(&a, "synced_epoch").unwrap(), Some(3));
        // A question saved since: not taken as synced.
        let before = meta_num::<i64>(&a, "synced_local").unwrap();
        store_question(&mut a, None, "질문", db::now_ms()).unwrap();
        assert!(!record_empty(&mut a, 3).unwrap());
        assert_eq!(meta_num::<i64>(&a, "synced_local").unwrap(), before);
        assert!(unsynced(&dir));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn rename_moves_title_at_past_a_fast_clock() {
        let root = db::test_dir("chatsync", "renamefast");
        let (_, mut a) = device(&root, "a");
        let s = turn(&mut a, None, "질문", "답");
        // A device whose clock runs an hour ahead renamed it, and that came in.
        let ahead = db::now_ms() + 3_600_000;
        a.execute(
            "UPDATE chat_sessions SET title='빠른 기기 이름', title_at=?1 WHERE id=?2",
            params![ahead, s],
        )
        .unwrap();
        let mut b = fork(&a, &root, "b");
        rename(&mut a, s, "새 이름", db::now_ms()).unwrap();
        let title = |c: &Connection| -> (String, i64) {
            c.query_row(
                "SELECT title, title_at FROM chat_sessions WHERE id=?1",
                [s],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap()
        };
        assert!(title(&a).1 > ahead);
        // The new name wins on both sides.
        merge_from(&mut b, &upload(&a, &root, "fa")).unwrap();
        merge_from(&mut a, &upload(&b, &root, "fb")).unwrap();
        assert_eq!(title(&a).0, "새 이름");
        assert_eq!(title(&b).0, "새 이름");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn legacy_same_ms_keeps_old_order() {
        let root = db::test_dir("chatsync", "samems");
        let t = 1_700_000_000_000;
        // Old ids 999 and 1000 at the same ms: their derived ids sort the
        // other way round (...999 > ...000).
        legacy(
            &root.join("a"),
            &[(1, "옛 대화", t)],
            &[
                (999, 1, "user", "첫째", t + 1),
                (1000, 1, "assistant", "둘째", t + 1),
            ],
        );
        let (_, a) = device(&root, "a");
        let s = alive_sessions(&a)[0];
        assert_eq!(contents(&a, s), vec!["첫째", "둘째"]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn trashed_copies_written_onto_are_merged_again() {
        let f = |lm: Option<i64>, mark: Option<&str>| DriveFile {
            id: "x".into(),
            modified_time: None,
            size: None,
            local_modified: lm,
            device: None,
            merged_as: mark.map(String::from),
            retired_at: Some(100),
        };
        // Merged and untouched since.
        assert!(!written_since_merged(&f(Some(5), Some("5"))));
        assert!(!written_since_merged(&f(None, Some("-"))));
        // An older build's upload landed on it after it was merged: merged again.
        assert!(written_since_merged(&f(Some(9), Some("5"))));
        assert!(written_since_merged(&f(None, Some("5"))));
        // Trashed by someone else (no mark): left alone.
        assert!(!written_since_merged(&f(Some(5), None)));
        // Removed for good only when merged, untouched since and a day old.
        assert!(merged_before(&f(Some(5), Some("5")), 101));
        assert!(!merged_before(&f(Some(5), Some("5")), 100));
        assert!(!merged_before(&f(Some(9), Some("5")), 101));
        assert!(!merged_before(&f(Some(5), None), 101));
        let unknown = DriveFile {
            retired_at: None,
            ..f(Some(5), Some("5"))
        };
        assert!(!merged_before(&unknown, 101));
    }

    #[test]
    fn a_short_download_is_a_passing_error_not_a_damaged_copy() {
        let root = db::test_dir("chatsync", "size");
        let p = root.join("got.db");
        std::fs::write(&p, b"12345").unwrap();
        assert!(check_size(&p, Some("5")).is_ok());
        assert!(check_size(&p, None).is_ok());
        assert!(check_size(&p, Some("not a number")).is_ok());
        match check_size(&p, Some("4096")) {
            Err(Error::Msg(m)) => assert!(m != BAD_REMOTE && m != TOO_NEW),
            other => panic!("expected a passing error, got {other:?}"),
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn temp_db_removes_side_files() {
        let root = db::test_dir("chatsync", "tempdb");
        let path = root.join("chat-download-0.db");
        let side = |s: &str| root.join(format!("chat-download-0{s}"));
        for s in [".db", ".db-wal", ".db-shm", ".part"] {
            std::fs::write(side(s), b"x").unwrap();
        }
        drop(TempDb::new(path.clone()));
        std::fs::write(&path, b"x").unwrap();
        std::fs::write(side(".part"), b"x").unwrap();
        drop(TempDb(path));
        for s in [".db", ".db-wal", ".db-shm", ".part"] {
            assert!(!side(s).exists(), "{s}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}
