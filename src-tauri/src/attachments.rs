//! Files attached to records (images, video, PDFs, meeting recordings, ...).
//!
//! Bytes are stored content-addressed in `files/<sha256>`; the `attachments`
//! table only holds metadata. Because a file's name *is* its hash, syncing with
//! Drive is a set comparison: upload what Drive lacks, download what this device
//! lacks, never re-transfer a file that is already there.
//!
//! Whether a file syncs: `sync_mode` 'on' / 'off' per attachment, or 'auto' =
//! size <= the shared limit (`app_settings.sync_max_mb`).
//!
//! Main flows:
//! - Adding from the UI: `att_begin` -> `begin` (temp file in the cache's
//!   `uploads/`), `att_chunk` -> `chunk` (append + hash as bytes arrive),
//!   `att_finish` -> `finish` (move into `files/<sha256>` and insert the row).
//! - Adding from Rust: the commands in meetings.rs hand a finished WAV to
//!   `adopt_file`.
//! - Drive sync: `sync_files` (after a DB sync in sync.rs, or `files_sync`)
//!   compares the wanted hashes with Drive's list and moves only the
//!   differences; the REST calls live in google.rs.
//! - Cleanup: `gc_local` deletes store files no row references.
//!
//! The store and its rows belong to the active profile (`profile_dir`; only
//! the upload temp folder is shared), so the profile switch logic
//! (profiles.rs, lib.rs) checks `Uploads::busy` and `FileSync::busy` first.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Manager};

use crate::db::{self, new_id, now_ms, query_json};
use crate::error::{Error, Result};
use crate::{AppState, LockExt};

/// Sync size limit used when `app_settings.sync_max_mb` is not set.
pub const DEFAULT_LIMIT_MB: f64 = 10.0;

/// The active profile's content store: `<profile>/files`.
pub fn files_dir(app: &AppHandle) -> PathBuf {
    app.state::<AppState>().profile_dir().join("files")
}

/// Temp folder for chunked uploads (in the cache dir, wiped at startup by
/// `clear_stale_uploads`).
fn uploads_dir(app: &AppHandle) -> PathBuf {
    app.state::<AppState>().cache_dir.join("uploads")
}

/// Where the content with this hash lives (whether or not it exists here).
/// Used by: lib.rs (`att_export`, `att_open`).
pub fn local_path(app: &AppHandle, sha: &str) -> PathBuf {
    files_dir(app).join(sha)
}

/// A 64-character hex string, i.e. a well-formed sha256 name. Guards against
/// rows or files whose name could be a path.
/// Used by: lib.rs (before a file is handed out).
pub(crate) fn valid_sha(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The sync size limit in bytes, from `app_settings.sync_max_mb`. That table
/// is part of the synced DB, so all devices share the limit.
pub fn limit_bytes(app: &AppHandle) -> Result<u64> {
    app.state::<AppState>().db.with(|c| limit_in(c))
}

/// `limit_bytes` of an open DB (any profile's).
fn limit_in(c: &rusqlite::Connection) -> Result<u64> {
    let v: Option<String> = c
        .query_row(
            "SELECT value FROM app_settings WHERE key='sync_max_mb'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    let mb = v
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(DEFAULT_LIMIT_MB)
        .max(0.0);
    Ok((mb * 1024.0 * 1024.0) as u64)
}

/// Whether a file syncs: the per-file `sync_mode` wins ("on"/"off");
/// anything else ("auto") means "if it is within the size limit".
pub fn effective_sync(mode: &str, size: u64, limit: u64) -> bool {
    match mode {
        "on" => true,
        "off" => false,
        _ => size <= limit,
    }
}

/// `effective_sync` for an `attachments` row as JSON (missing `sync_mode`
/// counts as "auto", missing `size` as 0).
/// Used by: `list`, `summary`, `wanted_files`.
fn row_syncs(r: &Value, limit: u64) -> bool {
    effective_sync(
        r["sync_mode"].as_str().unwrap_or("auto"),
        r["size"].as_u64().unwrap_or(0),
        limit,
    )
}

/// A guard object that runs `f` when it is dropped: Rust runs `drop` when
/// the guard goes out of scope, on success and on every early `?` return
/// alike (like a C++ destructor, or Python's `finally`), and also when an
/// async task holding it is dropped mid-way.
/// Used by: `finish` (the `finishing` counter), `sync_files_with` (the
/// "downloading" mark).
struct OnDrop<F: FnMut()>(F);

impl<F: FnMut()> Drop for OnDrop<F> {
    fn drop(&mut self) {
        (self.0)();
    }
}

// ---------------- Adding files ----------------

/// In-progress uploads from the webview (`<input type=file>` works the same on
/// PC and Android, so files arrive as chunks instead of paths).
impl Uploads {
    /// A file being sent in chunks, or one whose record is still being written
    /// (it lands in the active profile's store and DB).
    pub fn busy(&self) -> bool {
        // Read in this order: `finish` counts itself in before it leaves `open`
        // (under the same lock), so an upload is never seen in neither.
        let open = self.open.lock().map(|m| !m.is_empty()).unwrap_or(true);
        open || self.finishing.load(std::sync::atomic::Ordering::SeqCst) > 0
    }
}

/// Upload bookkeeping, one instance in `AppState.uploads` (lib.rs).
#[derive(Default)]
pub struct Uploads {
    /// Uploads receiving chunks, by the token `begin` handed out.
    open: Mutex<HashMap<String, PendingUpload>>,
    /// Uploads past their last chunk whose file and record are being stored.
    finishing: std::sync::atomic::AtomicUsize,
    /// Held while a file is moved into the store and its row inserted, and
    /// while garbage is collected, so gc never sees a stored-but-unlisted file.
    store_lock: Mutex<()>,
}

/// One upload in progress: its temp file, the record it will attach to, and
/// a running sha256 / size so `finish` does not have to re-read the file.
struct PendingUpload {
    path: PathBuf,
    owner_table: String,
    owner_id: i64,
    name: String,
    mime: Option<String>,
    hasher: Sha256,
    size: u64,
}

/// Starts an upload for a record (`owner_table` must be a known table) and
/// returns the token later chunks must carry. The name is cut to 200
/// characters. Called by the `att_begin` command.
pub fn begin(
    app: &AppHandle,
    owner_table: &str,
    owner_id: i64,
    name: &str,
    mime: Option<String>,
) -> Result<String> {
    crate::schema::table(owner_table).ok_or_else(|| Error::msg("알 수 없는 문서 종류"))?;
    let dir = uploads_dir(app);
    std::fs::create_dir_all(&dir)?;
    let token = format!("{}", new_id());
    let path = dir.join(&token);
    std::fs::File::create(&path)?;
    app.state::<AppState>().uploads.open.locked().insert(
        token.clone(),
        PendingUpload {
            path,
            owner_table: owner_table.into(),
            owner_id,
            name: name.chars().take(200).collect(),
            mime,
            hasher: Sha256::new(),
            size: 0,
        },
    );
    Ok(token)
}

/// Appends the next piece of an upload to its temp file and to the hash.
/// Chunks must arrive in order (the UI sends them one after another).
pub fn chunk(app: &AppHandle, token: &str, bytes: &[u8]) -> Result<()> {
    let state = app.state::<AppState>();
    let mut map = state.uploads.open.locked();
    let up = map
        .get_mut(token)
        .ok_or_else(|| Error::msg("업로드가 시작되지 않았습니다"))?;
    let mut f = std::fs::OpenOptions::new().append(true).open(&up.path)?;
    f.write_all(bytes)?;
    up.hasher.update(bytes);
    up.size += bytes.len() as u64;
    Ok(())
}

/// Completes an upload: moves the temp file into the store under its hash
/// and inserts the `attachments` row; returns that row. Fails with
/// `NO_OWNER` if the record was deleted meanwhile.
pub fn finish(app: &AppHandle, token: &str) -> Result<Value> {
    let st = app.state::<AppState>();
    let up = {
        let mut open = st.uploads.open.locked();
        let up = open
            .remove(token)
            .ok_or_else(|| Error::msg("업로드가 시작되지 않았습니다"))?;
        // Still busy until the record is in the DB (a backup on closing waits for it).
        st.uploads
            .finishing
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        up
    };
    // However this ends (`?` included), the counter comes back down.
    let _done = OnDrop(|| {
        st.uploads
            .finishing
            .fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    });
    let sha = format!("{:x}", up.hasher.finalize());
    let _g = st.uploads.store_lock.locked();
    store(&up.path, &local_path(app, &sha))?;
    insert_row(
        app,
        &up.owner_table,
        up.owner_id,
        None,
        &up.name,
        up.mime.as_deref(),
        up.size,
        &sha,
    )
}

/// Temp files of uploads that never finished (app closed mid-upload).
pub fn clear_stale_uploads(app: &AppHandle) {
    let _ = std::fs::remove_dir_all(uploads_dir(app));
}

/// Abandons an upload and deletes its temp file (no-op for unknown tokens).
pub fn cancel(app: &AppHandle, token: &str) {
    if let Some(up) = app.state::<AppState>().uploads.open.locked().remove(token) {
        let _ = std::fs::remove_file(up.path);
    }
}

/// Moves `src` into the content store at `dest` (or drops it if that content
/// exists: then false). Falls back to copy + delete when a rename is not
/// possible (e.g. the temp file is on another drive). Callers hold `store_lock`.
fn store(src: &Path, dest: &Path) -> Result<bool> {
    if let Some(dir) = dest.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // Another length under the same hash is a copy that was cut off: replaced.
    let size = std::fs::metadata(src)?.len();
    if std::fs::metadata(dest).is_ok_and(|m| m.len() == size) {
        std::fs::remove_file(src)?;
        return Ok(false);
    }
    // On disk before its row is: after a power cut the row would else point at
    // a file of zeros. Best effort, an odd file system must not block saving.
    let _ = std::fs::OpenOptions::new()
        .write(true)
        .open(src)
        .and_then(|f| f.sync_all());
    if std::fs::rename(src, dest).is_err() {
        let tmp = dest.with_extension(COPYING);
        let copied = std::fs::copy(src, &tmp)
            .and_then(|_| std::fs::OpenOptions::new().write(true).open(&tmp))
            .and_then(|f| f.sync_all())
            .and_then(|_| std::fs::rename(&tmp, dest));
        if let Err(e) = copied {
            let _ = std::fs::remove_file(&tmp);
            return Err(e.into());
        }
        std::fs::remove_file(src)?;
    }
    Ok(true)
}

/// Extension of a store file still being copied in (`<sha256>.copy`; google.rs
/// downloads to `.part`).
const COPYING: &str = "copy";

/// (sha256 hex, size in bytes) of a file, read in 1 MB blocks.
/// Used by: this file, models.rs (a downloaded model), sync.rs, opened.rs.
pub(crate) fn hash_file(path: &Path) -> Result<(String, u64)> {
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut size = 0u64;
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        size += n as u64;
    }
    Ok((format!("{:x}", h.finalize()), size))
}

/// An attachment is only ever added to a record that exists - checked in the
/// same transaction as the insert. The live DB may have been replaced (a load
/// or merge) or the record deleted since the upload or recording began; the
/// stored file is then simply left for gc_local.
pub const NO_OWNER: &str = "첨부할 기록이 이미 지워져 첨부하지 않았습니다";

/// Errors with `NO_OWNER` unless the owning record exists. The table name
/// is checked against the schema whitelist before it goes into the SQL
/// (attachments cannot own attachments).
fn ensure_owner(tx: &rusqlite::Transaction, owner_table: &str, owner_id: i64) -> Result<()> {
    let t = crate::schema::table(owner_table)
        .filter(|t| t.name != "attachments")
        .ok_or_else(|| Error::msg(format!("unknown table {owner_table}")))?;
    let found = tx
        .query_row(
            &format!("SELECT 1 FROM {} WHERE id=?1", t.name),
            [owner_id],
            |_| Ok(()),
        )
        .optional()?
        .is_some();
    if !found {
        return Err(Error::msg(NO_OWNER));
    }
    Ok(())
}

/// Inserts the `attachments` row (sync mode "auto") in one transaction with
/// the owner check; returns the saved row.
#[allow(clippy::too_many_arguments)] // reason: one call site, each value is one column of the row
fn insert_row(
    app: &AppHandle,
    owner_table: &str,
    owner_id: i64,
    role: Option<&str>,
    name: &str,
    mime: Option<&str>,
    size: u64,
    sha: &str,
) -> Result<Value> {
    let state = app.state::<AppState>();
    let mut row = serde_json::Map::new();
    row.insert("owner_table".into(), json!(owner_table));
    row.insert("owner_id".into(), json!(owner_id));
    row.insert("role".into(), json!(role));
    row.insert("name".into(), json!(name));
    row.insert("mime".into(), json!(mime));
    row.insert("size".into(), json!(size));
    row.insert("sha256".into(), json!(sha));
    row.insert("sync_mode".into(), json!("auto"));
    state.db.write(|tx| {
        ensure_owner(tx, owner_table, owner_id)?;
        // A file with a role (a meeting's recording) replaces the previous one -
        // in this same transaction, so the old one is never dropped without the new.
        if let Some(r) = role {
            tx.execute(
                "DELETE FROM attachments WHERE owner_table=?1 AND owner_id=?2 AND role=?3",
                params![owner_table, owner_id, r],
            )?;
        }
        db::upsert(tx, "attachments", &row)
    })
}

/// Takes ownership of a finished file (meeting recording / imported audio) and
/// attaches it with `role`, replacing any previous attachment with that role.
/// `src` is moved into the store (it no longer exists afterwards); when the row
/// can't be written it goes back to `src`, or gc_local would delete the only
/// copy of a recording. Then runs `gc_local`, which deletes the replaced
/// recording's file if nothing else uses it.
/// Used by: meetings.rs (`store_recording`, `meeting_import`).
pub fn adopt_file(
    app: &AppHandle,
    src: &Path,
    owner_table: &str,
    owner_id: i64,
    role: &str,
    name: &str,
    mime: &str,
) -> Result<Value> {
    let (sha, size) = hash_file(src)?;
    let v = {
        let st = app.state::<AppState>();
        let _g = st.uploads.store_lock.locked();
        let dest = local_path(app, &sha);
        keep_unless(src, &dest, || {
            insert_row(
                app,
                owner_table,
                owner_id,
                Some(role),
                name,
                Some(mime),
                size,
                &sha,
            )
        })?
    };
    // Only tidying: the recording is stored, so its failure is not one of saving.
    let _ = gc_local(app);
    Ok(v)
}

/// Stores `src` at `dest`, then runs `write_row`; if that fails, `src` is put
/// back where it was.
fn keep_unless<T>(src: &Path, dest: &Path, write_row: impl FnOnce() -> Result<T>) -> Result<T> {
    let moved = store(src, dest)?;
    write_row().inspect_err(|_| {
        if moved {
            let _ = std::fs::rename(dest, src);
        }
    })
}

/// Local file of the attachment with `role` on a record, if this device has it.
/// None also when the row exists but the file was not synced here.
/// Used by: meetings.rs (meeting status, `meeting_transcribe`).
pub fn role_file(
    app: &AppHandle,
    owner_table: &str,
    owner_id: i64,
    role: &str,
) -> Result<Option<PathBuf>> {
    let sha: Option<String> = app.state::<AppState>().db.with(|c| {
        Ok(c.query_row("SELECT sha256 FROM attachments WHERE owner_table=?1 AND owner_id=?2 AND role=?3 ORDER BY id DESC LIMIT 1", params![owner_table, owner_id, role], |r| r.get(0)).optional()?)
    })?;
    Ok(sha
        .filter(|s| valid_sha(s))
        .map(|s| local_path(app, &s))
        .filter(|p| p.exists()))
}

/// Ids of the attachments in an open DB: those of record `owner` (table, id), or all.
/// Used by: lib.rs (deleting the copies opened in other programs, opened.rs).
pub fn ids_of(c: &rusqlite::Connection, owner: Option<(&str, i64)>) -> Result<Vec<i64>> {
    let (table, id) = owner.unzip();
    let mut s = c.prepare(
        "SELECT id FROM attachments WHERE ?1 IS NULL OR (owner_table=?1 AND owner_id=?2)",
    )?;
    let ids = s
        .query_map(params![table, id], |r| r.get(0))?
        .collect::<std::result::Result<Vec<i64>, _>>()?;
    Ok(ids)
}

/// `ids_of` everything in the profile folder `dir`, which need not be in use.
/// Empty when its DB can't be read. Used by: lib.rs (`profile_remove`).
pub fn ids_in(dir: &Path) -> Vec<i64> {
    rusqlite::Connection::open_with_flags(
        dir.join("live.db"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .map_err(Error::from)
    .and_then(|c| ids_of(&c, None))
    .unwrap_or_default()
}

// ---------------- Status ----------------

/// Drive's file names (hashes) as of the last file sync, cached per device so
/// views can show "동기화됨 / 업로드 대기" without a network call.
/// Used by: google.rs (removes it when the Drive state is reset).
pub fn remote_cache_path(app: &AppHandle) -> PathBuf {
    app.state::<AppState>()
        .profile_dir()
        .join("remote_files.json")
}

/// The cached set of hashes on Drive; empty if there is no cache yet.
pub fn remote_cache(app: &AppHandle) -> HashSet<String> {
    std::fs::read_to_string(remote_cache_path(app))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// An attachment row plus its state on this device, for the UI.
/// `#[serde(flatten)]` puts the row's columns at the top level of the JSON
/// next to the extra fields.
#[derive(Serialize)]
pub struct AttachmentView {
    #[serde(flatten)]
    pub row: Value,
    /// The file is in this device's store.
    pub local: bool,
    /// Its local path, when `local`.
    pub path: Option<String>,
    /// It is meant to sync (see `effective_sync`).
    pub sync: bool,
    /// Drive had it at the last file sync (cached, no network call).
    pub on_drive: bool,
    pub downloading: bool,
}

/// The attachments of one record, oldest first (`att_list` command).
pub fn list(app: &AppHandle, owner_table: &str, owner_id: i64) -> Result<Vec<AttachmentView>> {
    let rows = app.state::<AppState>().db.with(|c| {
        query_json(c, "SELECT * FROM attachments WHERE owner_table=?1 AND owner_id=?2 ORDER BY created_at, id", &[owner_table.to_string().into(), owner_id.into()])
    })?;
    let limit = limit_bytes(app)?;
    let remote = remote_cache(app);
    let busy = app
        .state::<AppState>()
        .file_sync
        .downloading
        .locked()
        .clone();
    Ok(rows
        .into_iter()
        .map(|r| {
            let sha = r["sha256"].as_str().unwrap_or("").to_string();
            let p = local_path(app, &sha);
            let local = valid_sha(&sha) && p.exists();
            let sync = row_syncs(&r, limit);
            AttachmentView {
                local,
                path: local.then(|| p.to_string_lossy().to_string()),
                sync,
                on_drive: remote.contains(&sha),
                downloading: busy.contains(&sha),
                row: r,
            }
        })
        .collect())
}

/// Totals for the settings screen. Counted per distinct content (hash), so
/// the same file attached twice counts once.
pub fn summary(app: &AppHandle) -> Result<Value> {
    let rows = app
        .state::<AppState>()
        .db
        .with(|c| query_json(c, "SELECT sha256, size, sync_mode FROM attachments", &[]))?;
    let limit = limit_bytes(app)?;
    let (mut n, mut synced, mut synced_bytes, mut local_only, mut missing) = (0, 0, 0u64, 0, 0);
    let mut seen = HashSet::new();
    for r in rows {
        let sha = r["sha256"].as_str().unwrap_or("").to_string();
        if !seen.insert(sha.clone()) {
            continue;
        }
        n += 1;
        let size = r["size"].as_u64().unwrap_or(0);
        let local = local_path(app, &sha).exists();
        if row_syncs(&r, limit) {
            synced += 1;
            synced_bytes += size;
        } else if local {
            local_only += 1;
        }
        if !local {
            missing += 1;
        }
    }
    Ok(
        json!({ "files": n, "synced": synced, "synced_bytes": synced_bytes, "local_only": local_only, "not_here": missing, "limit_mb": limit as f64 / 1024.0 / 1024.0 }),
    )
}

/// How many files in profile folder `dir` never go to Drive: contents no
/// attachment wants synced, and recordings from before recordings became
/// attachments. Read from the files, so it works for a profile not in use.
/// Used by: reset.rs (what a reset would lose).
pub fn local_only_in(dir: &Path) -> Result<usize> {
    let live = dir.join("live.db");
    if !live.exists() {
        return Ok(0);
    }
    let c =
        rusqlite::Connection::open_with_flags(&live, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let limit = limit_in(&c)?;
    let mut syncs: HashMap<String, bool> = HashMap::new();
    for r in query_json(&c, "SELECT sha256, size, sync_mode FROM attachments", &[])? {
        let sha = r["sha256"].as_str().unwrap_or("").to_string();
        *syncs.entry(sha).or_default() |= row_syncs(&r, limit);
    }
    let files = dir.join("files");
    let stay = syncs
        .iter()
        .filter(|(sha, sync)| !**sync && valid_sha(sha) && files.join(sha).exists())
        .count();
    let recordings = std::fs::read_dir(dir.join("audio"))
        .map(|d| d.flatten().filter(|e| e.path().is_file()).count())
        .unwrap_or(0);
    Ok(stay + recordings)
}

/// Saves the shared sync size limit (0 to 100000 MB) in `app_settings`.
pub fn set_limit_mb(app: &AppHandle, mb: f64) -> Result<()> {
    if !(0.0..=100_000.0).contains(&mb) {
        return Err(Error::msg("0 ~ 100000 MB 사이로 입력하세요"));
    }
    app.state::<AppState>().db.write(|tx| {
        tx.execute(
            "INSERT INTO app_settings(id, key, value, updated_at) VALUES(1, 'sync_max_mb', ?1, ?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value, updated_at=excluded.updated_at",
            params![mb.to_string(), now_ms()],
        )?;
        Ok(())
    })
}

/// The hashes the attachments of an open DB name.
fn listed(c: &rusqlite::Connection) -> Result<HashSet<String>> {
    let mut s = c.prepare("SELECT DISTINCT sha256 FROM attachments")?;
    let v = s
        .query_map([], |r| r.get::<_, Option<String>>(0))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(v.into_iter().flatten().collect())
}

/// `listed` of the DB copies in `dir` that the user can go back to: the manual
/// save and what the last load replaced. Restoring one brings its rows back,
/// and a file that never went to Drive would then exist nowhere.
fn listed_in_copies(dir: &Path) -> Result<HashSet<String>> {
    let mut used = HashSet::new();
    for e in std::fs::read_dir(dir)?.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        // Also `live.db.before-load.new-<id>`, not in its place yet (db.rs).
        let copy = name == "manual.db" || name.starts_with("live.db.before-load");
        if !copy
            || ["-journal", "-wal", "-shm"]
                .iter()
                .any(|s| name.ends_with(s))
        {
            continue;
        }
        let c = rusqlite::Connection::open_with_flags(
            e.path(),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        // A copy from before attachments existed lists none.
        let has_table = c
            .query_row(
                "SELECT 1 FROM sqlite_master WHERE type='table' AND name='attachments'",
                [],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        if has_table {
            used.extend(listed(&c)?);
        }
    }
    Ok(used)
}

/// Deletes the files in the store folder `files` that `used` does not name.
fn drop_unused(files: &Path, used: &HashSet<String>) -> usize {
    let mut removed = 0;
    for e in std::fs::read_dir(files).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let unused = match name.split_once('.') {
            // Left by a copy that was cut off (`store`, same lock).
            Some((sha, COPYING)) => valid_sha(sha),
            Some(_) => false,
            None => valid_sha(&name) && !used.contains(&name),
        };
        if unused && std::fs::remove_file(e.path()).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// Deletes content-store files no attachment row references (any more), in the
/// live DB or in a copy the user can go back to (`listed_in_copies`).
/// Returns how many were removed. Run after deletes, loads/merges, manual
/// saves, file syncs and at startup (lib.rs, `adopt_file`, `sync_files_with`).
pub fn gc_local(app: &AppHandle) -> Result<usize> {
    let st = app.state::<AppState>();
    // The rows and the files must be the same profile's, or this deletes files
    // another profile still uses: skip it while a switch is under way.
    let Ok(_profile) = crate::hold(&st, None) else {
        return Ok(0);
    };
    let _g = st.uploads.store_lock.locked();
    // The copies are read under the DB lock too: they are put in place under it
    // (db.rs, sync.rs `manual_save`), and Windows can't replace a file that is open.
    let used = st.db.with(|c| {
        let live = listed(c)?;
        Ok(match listed_in_copies(&st.profile_dir()) {
            Ok(copies) => Some(&live | &copies),
            Err(e) => {
                eprintln!("attachments: a DB copy can't be read, nothing deleted: {e}");
                None
            }
        })
    })?;
    Ok(used.map_or(0, |used| drop_unused(&files_dir(app), &used)))
}

// ---------------- Drive file sync ----------------

/// Drive file sync state, one instance in `AppState.file_sync` (lib.rs).
/// `pass` is a tokio (async) mutex: waiting for it does not block a thread.
#[derive(Default)]
pub struct FileSync {
    /// Passes run one after another: a request that arrives during a pass waits
    /// and then runs its own full pass, so no change is ever skipped.
    pass: tokio::sync::Mutex<()>,
    /// Hashes being downloaded right now (shown as "downloading" in `list`).
    pub downloading: Mutex<HashSet<String>>,
}

impl FileSync {
    /// A file sync pass is moving files right now.
    pub fn busy(&self) -> bool {
        self.pass.try_lock().is_err()
    }
}

/// sha256 -> (size, a name) of every content some attachment wants synced.
fn wanted_files(app: &AppHandle) -> Result<HashMap<String, (u64, String)>> {
    let limit = limit_bytes(app)?;
    let rows = app.state::<AppState>().db.with(|c| {
        query_json(
            c,
            "SELECT sha256, size, sync_mode, name FROM attachments",
            &[],
        )
    })?;
    let mut wanted = HashMap::new();
    for r in &rows {
        let sha = r["sha256"].as_str().unwrap_or("").to_string();
        let size = r["size"].as_u64().unwrap_or(0);
        if valid_sha(&sha) && row_syncs(r, limit) {
            wanted.insert(sha, (size, r["name"].as_str().unwrap_or("").to_string()));
        }
    }
    Ok(wanted)
}

/// Brings Drive's file store in line with the (already merged) DB:
/// upload synced files Drive lacks, download synced files this device lacks,
/// delete Drive files nothing wants synced any more. Only differences move.
/// Full pass (uploads, downloads, prune), waiting for a pass already running.
/// Used by: sync.rs (after a DB sync), lib.rs (`files_sync`).
pub async fn sync_files(app: &AppHandle) -> Result<Value> {
    sync_files_with(app, true, true).await
}

/// Only pushes this device's new files, without waiting for a pass already
/// running (Android going to background: the app keeps running).
/// Used by: sync.rs.
#[cfg_attr(desktop, allow(dead_code))]
pub async fn upload_files(app: &AppHandle) -> Result<Value> {
    sync_files_with(app, false, false).await
}

/// Only pushes this device's new files, after a pass already running (its
/// uploads must not be cut off): leaving a profile or closing the app, where
/// downloads would only make the wait longer (they happen next time).
/// Used by: lib.rs (`backup_before_leaving`, window close).
pub async fn upload_files_before_exit(app: &AppHandle) -> Result<Value> {
    sync_files_with(app, false, true).await
}

/// The shared body of the three entry points above.
/// `downloads`: also fetch missing files and prune Drive (else upload only).
/// `wait`: wait for a running pass; otherwise return `{"skipped": "busy"}`.
/// Returns `{uploaded, downloaded, removed_from_drive, failed}` and emits
/// "files-progress" per file and "files-synced" at the end.
async fn sync_files_with(app: &AppHandle, downloads: bool, wait: bool) -> Result<Value> {
    use tauri::Emitter;
    let state = app.state::<AppState>();
    // Bound to the active profile: no switch while this runs (see profiles.rs).
    let _profile = crate::hold(&state, None)?;
    // A switch doesn't wait for a pass already running (perhaps a long
    // download): that pass uploads too, and the switch is refused while it
    // holds the profile anyway.
    let _pass = if wait {
        state.file_sync.pass.lock().await
    } else {
        match state.file_sync.pass.try_lock() {
            Ok(p) => p,
            Err(_) => return Ok(json!({ "skipped": "busy" })),
        }
    };
    // Everything this pass learns about Drive belongs to the account it started
    // with; after a switch it neither prunes nor records anything.
    let epoch = state.device.get().drive_epoch;
    // Inner async block so the cleanup after it (gc, "files-synced") runs
    // whether the body succeeds or returns early with `?`.
    let result = async {
        // A file syncs if *any* attachment using that content wants it.
        let wanted = wanted_files(app)?;
        let remote = crate::google::list_files(app, epoch).await?;
        let (mut up, mut down, mut removed) = (0, 0, 0);
        // One bad file (network drop, corrupt download) must not block the rest;
        // it is retried on the next pass.
        let mut failed: Vec<String> = Vec::new();
        let total = wanted.len();
        let mut now_remote: HashSet<String> = remote.keys().cloned().collect();
        for (done, (sha, (size, name))) in wanted.iter().enumerate() {
            // Another account now: `remote` is the old one's list; stop the pass.
            crate::google::drive_state(app, epoch)?;
            let local = local_path(app, sha);
            if local.exists() && !remote.contains_key(sha) {
                let _ = app.emit("files-progress", json!({ "stage": "upload", "name": name, "done": done, "total": total }));
                match crate::google::upload_file(app, epoch, sha, &local, *size).await {
                    Ok(()) => {
                        up += 1;
                        now_remote.insert(sha.clone());
                    }
                    Err(e) => failed.push(format!("{name}: {e}")),
                }
            } else if downloads && !local.exists() && remote.contains_key(sha) {
                let _ = app.emit("files-progress", json!({ "stage": "download", "name": name, "done": done, "total": total }));
                state.file_sync.downloading.locked().insert(sha.clone());
                // Unmarked however this ends, also when the pass is dropped mid-download.
                // Same lock handling as the insert above, so a mark is never left behind.
                let _unmark = OnDrop(|| {
                    state.file_sync.downloading.locked().remove(sha);
                });
                let r = crate::google::download_file(app, epoch, &remote[sha], &local, sha).await;
                match r {
                    Ok(()) => down += 1,
                    Err(e) => failed.push(format!("{name}: {e}")),
                }
            }
        }
        // Prune Drive only when this DB is exactly what Drive holds right now
        // (our DB unchanged since the last sync AND Drive's DB at that same
        // stamp), and judge "unused" from the attachment list read *now*, under
        // the DB-sync lock so no merge can swap the DB in while we decide.
        // The list read at the start of this pass may be stale by now.
        // Upload-only passes (leaving a profile, closing) never prune.
        if downloads {
            let _no_db_sync = state.sync_lock.lock().await;
            // `remote` was listed with this account; a login (which resets the
            // state under this same lock) may have switched it since.
            crate::google::drive_state(app, epoch)?;
            let local_lm = state.db.last_modified()?;
            let synced = state.device.get().synced_local_modified;
            let drive_lm = crate::google::find_backup(app).await?.and_then(|f| f.local_modified);
            if synced == Some(local_lm) && drive_lm == Some(local_lm) {
                let wanted_now = wanted_files(app)?;
                // An edit between the stamp check and the read changes the stamp.
                if state.db.last_modified()? == local_lm {
                    for (sha, id) in &remote {
                        if wanted_now.contains_key(sha) {
                            continue;
                        }
                        match crate::google::delete_file(app, epoch, id).await {
                            Ok(()) => {
                                now_remote.remove(sha);
                                removed += 1;
                            }
                            Err(e) => failed.push(format!("drive cleanup: {e}")),
                        }
                    }
                }
            }
        }
        // Under the config lock, like the reset that removes it on a switch.
        let bytes = serde_json::to_vec(&now_remote)?;
        let cache = remote_cache_path(app);
        let mut wrote = Ok(());
        crate::google::record_drive(app, epoch, |_| wrote = std::fs::write(&cache, &bytes))?;
        wrote?;
        Ok::<Value, Error>(json!({ "uploaded": up, "downloaded": down, "removed_from_drive": removed, "failed": failed }))
    }
    .await;
    // Records deleted since (with their attachment rows) leave unreferenced files.
    let _ = gc_local(app);
    let _ = app.emit("files-synced", &result.as_ref().ok());
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    const B: &str = "aa7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    #[test]
    fn only_a_hash_names_a_stored_file() {
        assert!(valid_sha(A));
        for s in ["../device.json", "", &A[1..], "C:\\device.json"] {
            assert!(!valid_sha(s), "{s}");
        }
    }

    #[test]
    fn a_cut_off_file_under_the_hash_is_replaced() {
        let dir = crate::db::test_dir("att", "store");
        let (src, dest) = (dir.join("up"), dir.join("files").join(A));
        std::fs::write(&src, b"abc").unwrap();
        assert!(store(&src, &dest).unwrap());
        std::fs::write(&dest, b"a").unwrap();
        std::fs::write(&src, b"abc").unwrap();
        assert!(store(&src, &dest).unwrap());
        assert_eq!(std::fs::read(&dest).unwrap(), b"abc");
        // The same content again is dropped.
        std::fs::write(&src, b"abc").unwrap();
        assert!(!store(&src, &dest).unwrap());
        assert!(!src.exists());
    }

    #[test]
    fn a_recording_whose_row_fails_stays_where_it_was() {
        let dir = crate::db::test_dir("att", "adopt");
        let (src, dest) = (dir.join("meeting-1-a.wav"), dir.join("files").join(A));
        std::fs::write(&src, b"abc").unwrap();
        let r: Result<()> = keep_unless(&src, &dest, || Err(Error::msg("disk full")));
        assert!(r.is_err());
        assert!(!dest.exists());
        assert_eq!(std::fs::read(&src).unwrap(), b"abc");
    }

    #[test]
    fn files_a_db_copy_still_lists_are_kept() {
        let dir = crate::db::test_dir("att", "gc");
        let files = dir.join("files");
        std::fs::create_dir_all(&files).unwrap();
        for f in [A, B] {
            std::fs::write(files.join(f), b"x").unwrap();
        }
        std::fs::write(files.join(format!("{A}.copy")), b"x").unwrap();
        std::fs::write(files.join(format!("{A}.part")), b"x").unwrap();
        let open = |n: &str| rusqlite::Connection::open(dir.join(n)).unwrap();
        // One from before attachments existed does not stop the cleanup.
        open("live.db.before-load")
            .execute_batch("CREATE TABLE memos(id INTEGER)")
            .unwrap();
        open("manual.db")
            .execute_batch(&format!(
                "CREATE TABLE attachments(sha256 TEXT); INSERT INTO attachments VALUES('{A}'),(NULL)"
            ))
            .unwrap();
        let used = listed_in_copies(&dir).unwrap();
        assert_eq!(drop_unused(&files, &used), 2, "B and the cut-off copy");
        assert!(files.join(A).exists());
        assert!(!files.join(B).exists());
        assert!(files.join(format!("{A}.part")).exists(), "a download");
        // One that can't be read: the caller then deletes nothing.
        std::fs::write(dir.join("manual.db"), [7u8; 4096]).unwrap();
        assert!(listed_in_copies(&dir).is_err());
    }

    /// An attachment can only join a record that is there (checked in the insert's transaction).
    #[test]
    fn attachments_only_join_existing_records() {
        let dir = std::env::temp_dir().join(format!("sm-att-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = crate::db::Db::open(dir.join("live.db")).unwrap();
        let memo = db
            .write(|tx| {
                crate::db::upsert(
                    tx,
                    "memos",
                    serde_json::json!({ "title": "m" }).as_object().unwrap(),
                )
            })
            .unwrap();
        let id = memo["id"].as_i64().unwrap();
        db.write(|tx| super::ensure_owner(tx, "memos", id)).unwrap();
        let gone = db
            .write(|tx| super::ensure_owner(tx, "memos", id + 1))
            .unwrap_err()
            .to_string();
        assert_eq!(gone, super::NO_OWNER);
        assert!(db
            .write(|tx| super::ensure_owner(tx, "no_such_table", id))
            .is_err());
        assert!(
            db.write(|tx| super::ensure_owner(tx, "attachments", id))
                .is_err(),
            "attachments don't own attachments"
        );
    }

    #[test]
    fn per_file_override_beats_size_limit() {
        let mb = 1024 * 1024;
        assert!(
            effective_sync("auto", 10 * mb, 10 * mb),
            "exactly at the limit syncs"
        );
        assert!(!effective_sync("auto", 10 * mb + 1, 10 * mb));
        assert!(effective_sync("on", 500 * mb, 10 * mb), "important big PDF");
        assert!(
            !effective_sync("off", 1000, 10 * mb),
            "small image the user excluded"
        );
    }
}
