//! Manual local save/load and Google Drive sync.
//!
//! Copies of the data:
//! - live DB (`live.db`)    : the "auto-save", always equal to what the UI shows
//! - manual DB (`manual.db`): written only by the "수동 저장" button
//! - Drive backup           : `SelfManager/selfmanager-backup.db`
//! - base DB (`base.db`)    : what live and Drive last agreed on; the merge base
//!   (`base.next.db`: an upload's snapshot, the new base once Drive has it)
//! - conversations          : `chat-sync.db` <-> `SelfManager/selfmanager-chat.db`,
//!   a separate file synced by chat_sync.rs at the end of every `reconcile`,
//!   and last (after the files) in the automatic backups (`backup_chat`)
//!   (union merge, never asks); manual save/load and "드라이브 백업 불러오기"
//!   leave it out
//!
//! Every DB stamps `meta.last_modified` on each write, and the Drive file
//! carries that stamp as an appProperty. Comparing those stamps with the one
//! recorded at the last sync tells which side changed, like git:
//! one side changed -> fast-forward; both changed -> three-way merge.
//!
//! Entry points (all called from lib.rs):
//! - [`status`]: what the sync screen shows (`sync_status` command).
//! - [`manual_save`] / [`load_manual`]: the local "수동 저장/불러오기" buttons.
//! - [`drive_load`]: "드라이브 백업 불러오기", a forced overwrite from Drive.
//! - [`reconcile`]: the real sync (buttons, `files_sync`); [`auto_load`] on
//!   start/resume and [`auto_backup`] / [`backup_db`] on close/background call it.
//!
//! The stamp recorded at the last sync is `device.synced_local_modified`
//! (device.json of the profile); `base.db` is the file content at that moment.
//! Drive I/O is in google.rs, the merge itself in merge.rs, the file swap in
//! db.rs (`Db::replace_*`).
//!
//! Rust notes: `async fn` + `.await` work like Python's asyncio (the function
//! pauses at `.await` while network I/O runs). `let _x = lock` keeps a lock
//! held until `_x` goes out of scope at the end of the function.

use std::path::Path;

use rusqlite::{Connection, ErrorCode, OpenFlags};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::chat_sync::{remove_temp_db, TempDb};
use crate::db::{now_ms, validate_db_file};
use crate::device::SeenBackup;
use crate::error::{Error, Result};
use crate::google::{self, DriveFile};
use crate::merge::{lost_formatting, merge_files, Prefer};
use crate::AppState;

/// What the sync settings screen shows (`sync_status` command). Times are ms.
#[derive(Serialize)]
pub struct SyncStatus {
    /// The live DB's `last_modified` (the auto-save time).
    pub auto_saved_at: i64,
    pub manual_saved_at: Option<i64>,
    pub manual_local_modified: Option<i64>,
    /// The Drive backup, when asked for (`with_drive`) and found.
    pub drive: Option<DriveFile>,
    pub drive_error: Option<String>,
    /// The live stamp at the last successful sync (None: never synced).
    pub synced_local_modified: Option<i64>,
    pub last_backup_at: Option<i64>,
    pub last_load_at: Option<i64>,
    pub auto_backup: bool,
    pub auto_load: bool,
    pub logged_in: bool,
    pub email: Option<String>,
    /// The login this status belongs to: a screen keeps Drive info from an
    /// earlier status only while this is the same.
    pub session: u64,
    /// Live DB changed since it last matched Drive.
    pub unsynced: bool,
}

/// A usable Google login: authorized, and (on desktop) with a refresh token.
/// Android asks the system's Google authorization for tokens when needed
/// (mobile.rs), so it keeps no refresh token.
/// Used by: lib.rs (auto settings, backup on switch/close), google.rs.
pub fn logged_in(app: &AppHandle) -> bool {
    app.state::<AppState>().device.get().google.logged_in()
}

/// Builds the [`SyncStatus`]. `with_drive` also asks Drive for the backup's
/// metadata (a network call); a Drive error is reported in the status, not
/// returned as an error.
pub async fn status(app: &AppHandle, with_drive: bool) -> Result<SyncStatus> {
    let state = app.state::<AppState>();
    // Bound to the active profile: no switch while this runs (see profiles.rs).
    let _profile = crate::hold(&state, None)?;
    let auto = state.db.last_modified()?;
    let started = state.device.get().google.session;
    let (mut drive, mut drive_error) = if with_drive && logged_in(app) {
        match google::find_backup(app).await {
            Ok(f) => (f, None),
            Err(e) if google::is_stale_session_error(app, &e) => (None, None),
            Err(e) => (None, Some(e.to_string())),
        }
    } else {
        (None, None)
    };
    // Read after the Drive query: it may have found the login expired and ended it.
    let cfg = state.device.get();
    let li = logged_in(app);
    // A login or logout during the query: what it found was another session's.
    if cfg.google.session != started {
        drive = None;
        drive_error = None;
    }
    Ok(SyncStatus {
        auto_saved_at: auto,
        manual_saved_at: cfg.manual_saved_at.filter(|_| state.manual_path().exists()),
        manual_local_modified: cfg.manual_local_modified,
        drive,
        drive_error,
        synced_local_modified: cfg.synced_local_modified,
        last_backup_at: cfg.last_backup_at,
        last_load_at: cfg.last_load_at,
        auto_backup: cfg.auto_backup,
        auto_load: cfg.auto_load,
        logged_in: li,
        email: cfg.google.email,
        session: cfg.google.session,
        unsynced: cfg.synced_local_modified != Some(auto),
    })
}

/// "수동 저장": copies the live DB to `manual.db` (via a temp file and rename, so
/// a crash never leaves half a file). Returns the save time. Not a sync: Drive
/// and the sync stamps are untouched.
pub fn manual_save(app: &AppHandle) -> Result<i64> {
    let state = app.state::<AppState>();
    // Bound to the active profile: no switch while this runs (see profiles.rs).
    let _profile = crate::hold(&state, None)?;
    let manual = state.manual_path();
    let tmp = manual.with_extension("db.tmp");
    state.db.snapshot_to(&tmp)?;
    // Under the DB lock: the attachment cleanup reads manual.db under it, and
    // Windows can't replace a file that is open.
    state.db.with(|_| Ok(std::fs::rename(&tmp, &manual)?))?;
    let lm = state.db.last_modified()?;
    let now = now_ms();
    state.device.update(|d| {
        d.manual_saved_at = Some(now);
        d.manual_local_modified = Some(lm);
    })?;
    // Files only the old save listed are free to go now.
    let _ = crate::attachments::gc_local(app);
    Ok(now)
}

/// "수동 저장 불러오기": replaces the live DB with `manual.db`. The replaced
/// content is kept as `live.db.before-load`; the screens reload on the
/// `db-replaced` event.
pub fn load_manual(app: &AppHandle) -> Result<()> {
    let state = app.state::<AppState>();
    // Bound to the active profile: no switch while this runs (see profiles.rs).
    let _profile = crate::hold(&state, None)?;
    if !state.manual_path().exists() {
        return Err(Error::msg("수동 저장된 DB가 없습니다"));
    }
    let manual = state.manual_path();
    validate_db_file(&manual)?;
    crate::without_record_work(app, || state.db.replace_with(&manual))?;
    let _ = app.emit("db-replaced", "manual");
    Ok(())
}

/// The merge base of the active profile: the content live and Drive last agreed on.
fn base_path(app: &AppHandle) -> std::path::PathBuf {
    app.state::<AppState>().profile_dir().join("base.db")
}

/// The snapshot being uploaded, in the profile folder. It becomes `base.db`
/// when the upload is known to be done, and stays when that is unknown.
/// Used by: this module, google.rs (`start_session` removes it with `base.db`).
pub const NEXT_BASE: &str = "base.next.db";

fn next_base_path(app: &AppHandle) -> std::path::PathBuf {
    app.state::<AppState>().profile_dir().join(NEXT_BASE)
}

/// Puts everything written to `path` on the disk itself, so a power cut after
/// the rename that follows can't leave an empty file under the final name.
fn flush_file(path: &Path) -> std::io::Result<()> {
    std::fs::OpenOptions::new()
        .write(true)
        .open(path)?
        .sync_all()
}

/// Makes a copy of `src` the merge base `base`. The old base stays until the
/// whole copy can take its place: a missing base brings deleted rows back.
fn put_base(src: &Path, base: &Path) -> Result<()> {
    let tmp = base.with_extension("new.db");
    let put = std::fs::copy(src, &tmp)
        .and_then(|_| flush_file(&tmp))
        .and_then(|_| std::fs::rename(&tmp, base));
    if put.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    Ok(put?)
}

/// Whether the merge can use `base`. False when there is none, or when its
/// content is damaged for good (it would fail every later sync): then the merge
/// goes without one, which may bring deleted rows back and ask more. A file
/// that only can't be read right now is an error instead, to try again later.
fn usable_base(base: &Path) -> Result<bool> {
    if !base.try_exists()? {
        return Ok(false);
    }
    let check = || -> rusqlite::Result<bool> {
        let c = Connection::open_with_flags(base, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let state: String = c.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
        // An empty file opens as a DB without tables.
        let has_meta =
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='meta')";
        Ok(state == "ok" && c.query_row(has_meta, [], |r| r.get(0))?)
    };
    let damaged = |e: &rusqlite::Error| {
        matches!(
            e.sqlite_error_code(),
            Some(ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt)
        )
    };
    match check() {
        Ok(true) => return Ok(true),
        Err(e) if !damaged(&e) => return Err(e.into()),
        _ => {}
    }
    eprintln!("sync: base.db is damaged, merging without it");
    Ok(false)
}

/// Uploads the live DB as-is and records it as the new merge base.
/// The uploaded snapshot itself becomes `base.db`, and its stamp the new
/// `synced_local_modified`. `remote`: the backup this pass compared with, to be
/// overwritten. Returns false when Drive turned out to hold something else,
/// which the next pass has to look at first.
async fn upload_live(app: &AppHandle, remote: Option<&DriveFile>) -> Result<bool> {
    let state = app.state::<AppState>();
    let next = next_base_path(app);
    remove_temp_db(&next);
    state.db.snapshot_to(&next)?;
    // Stamp from the snapshot itself, so content and stamp always match even if
    // the user edits while we upload.
    let lm = validate_db_file(&next)?;
    // Another device may have uploaded the first backup in the meantime.
    if remote.is_none() && google::find_backup(app).await?.is_some() {
        return Ok(false);
    }
    // Kept in the file too: the app may be killed before `finish_upload`.
    let seen = remote.and_then(DriveFile::seen);
    state.device.update(|d| d.upload_over = seen)?;
    // After an error the snapshot stays: Drive may have taken the upload all the
    // same (see `lost_upload`).
    let f = google::upload_backup(app, &next, lm, remote.map(|r| r.id.as_str())).await?;
    finish_upload(app, &f, lm).await
}

/// Drive holds the snapshot `base.next.db` (stamp `lm`) as `f`: records it as
/// the state both sides agree on. An error leaves the snapshot in place, and
/// the next pass finishes this (see `lost_upload`). Returns false when the
/// upload was undone for another device's: nothing is recorded, so the next
/// pass sees both sides changed and merges with the old base, asking as usual.
async fn finish_upload(app: &AppHandle, f: &DriveFile, lm: i64) -> Result<bool> {
    let state = app.state::<AppState>();
    let next = next_base_path(app);
    if let Some(seen) = state.device.get().upload_over {
        if put_back_overwritten(app, f, seen).await? {
            remove_temp_db(&next);
            return Ok(false);
        }
    }
    flush_file(&next)?;
    std::fs::rename(&next, base_path(app))?;
    let now = now_ms();
    state.device.update(|d| {
        // Not `remember_backup`: the folder it may just have been created in
        // is the right one.
        d.drive_file_id = Some(f.id.clone());
        d.synced_local_modified = Some(lm);
        d.last_backup_at = Some(now);
    })?;
    Ok(true)
}

/// Our upload `f` was meant for the state `seen`. If it overwrote another
/// device's upload instead, that one is put back on Drive, with its own stamp:
/// ours is still here in full, while the other device takes its edits for
/// synced and would drop them for whatever is on Drive. Returns whether it did.
async fn put_back_overwritten(app: &AppHandle, f: &DriveFile, seen: SeenBackup) -> Result<bool> {
    let epoch = app.state::<AppState>().device.get().drive_epoch;
    let (mut head, mut seen) = (f.clone(), seen);
    let mut undone = false;
    // Again after putting one back, which may have overwritten the next one.
    for _ in 0..3 {
        let put = async {
            let Some(lost) = google::overwritten(app, epoch, &head, &seen).await? else {
                return Ok(None);
            };
            eprintln!("sync: this upload replaced another device's, putting that one back");
            let tmp = TempDb::new(app.state::<AppState>().cache_dir.join(OVERWRITTEN));
            google::download_revision(app, epoch, &head.id, &lost, &tmp.0).await?;
            let lm = match validate_db_file(&tmp.0) {
                Ok(lm) => lm,
                // Received whole and still no DB of ours: nothing to put back.
                Err(e) => {
                    eprintln!("sync: the overwritten upload can't be used: {e}");
                    return Ok(None);
                }
            };
            google::upload_backup(app, &tmp.0, lm, Some(&head.id))
                .await
                .map(Some)
        }
        .await;
        match put {
            Ok(Some(back)) => {
                undone = true;
                let ours = std::mem::replace(&mut head, back).seen();
                let Some(ours) = ours else { break };
                seen = ours;
            }
            Ok(None) => break,
            // Not finished: the next pass finds the snapshot and asks again.
            Err(e) if google::is_passing(&e) => return Err(e),
            // Never possible (Drive won't list or give the revision): the upload
            // counts, or no sync would ever finish.
            Err(e) => {
                eprintln!("sync: check for an overwritten upload: {e}");
                break;
            }
        }
    }
    Ok(undone)
}

/// The stamp of the snapshot at `next` when `remote` is that very file: an
/// upload that reached Drive while its reply never came (the app was killed, the
/// network changed). Taken for another device's change, it would set the user's
/// own older text against what was written since.
fn lost_upload(next: &Path, remote: &DriveFile) -> Result<Option<i64>> {
    let Some(want) = &remote.sha256 else {
        return Ok(None);
    };
    if !next.try_exists()? || crate::attachments::hash_file(next)?.0 != *want {
        return Ok(None);
    }
    validate_db_file(next).map(Some)
}

/// Downloads the Drive backup to a temp file and checks it is a valid DB.
/// The file is removed when the returned guard goes out of scope.
async fn download_remote(app: &AppHandle, epoch: u64, f: &DriveFile) -> Result<TempDb> {
    let tmp = TempDb::new(app.state::<AppState>().cache_dir.join(DOWNLOAD));
    google::download_to(app, epoch, &f.id, &tmp.0, None).await?;
    google::check_size(&tmp.0, f.size.as_deref())?;
    validate_db_file(&tmp.0)?;
    Ok(tmp)
}

/// Working copies of the DB in the cache folder (`TempDb`), each in use only
/// under the sync lock.
const DOWNLOAD: &str = "download.db";
const OVERWRITTEN: &str = "overwritten.db";
const MERGE_LOCAL: &str = "merge-local.db";
const MERGE_REMOTE: &str = "merge-remote.db";
const MERGE_BASE: &str = "merge-base.db";
const MERGE_OUT: &str = "merge-out.db";

/// Removes working copies left behind by a killed app, and by 0.6.1 and older,
/// which never removed the merge's: each is a whole copy of the user's data.
/// Only at start, before any sync: a merge must never lose its files.
/// Used by: lib.rs (`run`).
pub fn clear_stale_copies(cache_dir: &Path) {
    let names = [
        DOWNLOAD,
        OVERWRITTEN,
        MERGE_LOCAL,
        MERGE_REMOTE,
        MERGE_BASE,
        MERGE_OUT,
        // 0.6.1 and older made the upload's snapshot here.
        "upload.db",
    ];
    for name in names {
        remove_temp_db(&cache_dir.join(name));
    }
}

/// What to record as the stamp both sides agree on after a swap (see `adopt`).
enum SyncPoint {
    /// The swapped-in file *is* Drive's content (download): use its own stamp.
    Swapped,
    /// Drive's stamp as reported, possibly unknown. Used after a merge, where the
    /// live DB holds local changes Drive does not have yet.
    Drive(Option<i64>),
}

/// Makes `file` the live DB.
/// - `expected_lm`: swap only if the live DB is still at this stamp (None = force,
///   for the explicit "불러오기" button). Returns false when the user edited meanwhile.
/// - `base_src` / `synced`: the state now known to be identical to Drive. After a
///   merge that is the *remote* file, not the merged one, until the merged result
///   is uploaded; otherwise a failed upload would make the next sync think only
///   Drive changed and overwrite the merged local changes.
/// - `remote`: the backup on Drive that state is about.
/// - `why`: sent with the `db-replaced` event ("drive", "merge"), so the
///   frontend knows to reload.
fn adopt(
    app: &AppHandle,
    file: &Path,
    why: &str,
    expected_lm: Option<i64>,
    base_src: &Path,
    synced: SyncPoint,
    remote: &DriveFile,
) -> Result<bool> {
    let state = app.state::<AppState>();
    // The agreed state is the file as received. Opening it may still repair it
    // (and bump the live stamp); that repair then counts as a local change.
    let source_lm = validate_db_file(file)?;
    let swapped = crate::without_record_work(app, || match expected_lm {
        Some(lm) => state.db.replace_if_unchanged(file, lm),
        None => state.db.replace_with(file).map(|_| true),
    })?;
    if !swapped {
        return Ok(false);
    }
    // First of all: a screen left open would save its old text over the new
    // rows, also when a step below fails.
    let _ = app.emit("db-replaced", why);
    put_base(base_src, &base_path(app))?;
    // Never let an unknown Drive stamp become the merged stamp: that would mark
    // un-uploaded local changes as synced, and a failed upload would then lose them.
    let synced = match synced {
        SyncPoint::Swapped => Some(source_lm),
        SyncPoint::Drive(stamp) => stamp,
    };
    let now = now_ms();
    state.device.update(|d| {
        google::remember_backup(d, &remote.id);
        d.synced_local_modified = synced;
        d.last_load_at = Some(now);
    })?;
    // From an earlier upload; the live DB went on from another state.
    remove_temp_db(&next_base_path(app));
    Ok(true)
}

/// "드라이브 백업 불러오기" button: explicit overwrite of the live DB.
pub async fn drive_load(app: &AppHandle) -> Result<()> {
    let state = app.state::<AppState>();
    // Bound to the active profile: no switch while this runs (see profiles.rs).
    let _profile = crate::hold(&state, None)?;
    let _one_at_a_time = state.sync_lock.lock().await;
    let epoch = state.device.get().drive_epoch;
    let f = google::find_backup(app)
        .await?
        .ok_or_else(|| Error::msg("드라이브에 백업이 없습니다"))?;
    let tmp = download_remote(app, epoch, &f).await?;
    adopt(app, &tmp.0, "drive", None, &tmp.0, SyncPoint::Swapped, &f)?;
    Ok(())
}

/// Why a sync runs, which limits what it may do.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Start / resume (auto-load): bring remote changes in.
    Load,
    /// Window close / app to background / "드라이브에 백업": push local changes out.
    Backup,
    /// Conflict resolution or manual sync: whatever is needed.
    Full,
}

/// The result of a sync, sent to the frontend as `{ "kind": "uploaded", ... }`
/// (`#[serde(tag = "kind")]` puts the variant name in a `kind` field). A Rust
/// enum variant can carry its own fields, like `Merged { ... }` below.
#[derive(Serialize, Debug)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Outcome {
    Nothing,
    Uploaded,
    Downloaded,
    Merged {
        from_local: usize,
        from_remote: usize,
        conflicts: usize,
    },
    /// Local unchanged, Drive newer, but this run was only allowed to upload.
    RemoteNewer,
    /// Same data changed differently on both sides; the user must pick a side.
    NeedsChoice {
        local_saved_at: i64,
        drive_saved_at: Option<i64>,
        conflicts: usize,
    },
}

/// Decides from the saved timestamps what to do:
/// only one side changed since the last sync -> download or upload;
/// both changed -> three-way merge; real conflicts -> ask (or skip when not interactive).
/// - `interactive`: on a conflict, emit `sync-conflict` and return
///   `NeedsChoice` so the UI asks; otherwise return `Nothing` quietly.
/// - `prefer`: the side the user picked for a conflict (then it is resolved).
///
/// After a DB sync (not in Backup mode) the attachments follow in the background.
/// Then the conversations sync (chat_sync.rs), whatever the DB's result was:
/// they are a file of their own, and their errors are only logged. (The
/// automatic backups leave them out here and run [`backup_chat`] after their
/// files instead.)
/// Used by: lib.rs commands (`sync_now`, `sync_drive_backup`, `files_sync`),
/// `auto_load`.
pub async fn reconcile(
    app: &AppHandle,
    mode: Mode,
    interactive: bool,
    prefer: Option<Prefer>,
) -> Result<Outcome> {
    reconcile_inner(app, mode, interactive, prefer, true).await
}

/// `reconcile`; `chat`: whether the conversations sync follows the DB.
async fn reconcile_inner(
    app: &AppHandle,
    mode: Mode,
    interactive: bool,
    prefer: Option<Prefer>,
    chat: bool,
) -> Result<Outcome> {
    // Overlapping syncs would share upload/merge temp files; run them in turn
    // (the second one then simply sees the first one's result).
    let state = app.state::<AppState>();
    // Bound to the active profile: no switch while this runs (see profiles.rs).
    let _profile = crate::hold(&state, None)?;
    let _one_at_a_time = state.sync_lock.lock().await;
    let r: Result<Outcome> = async {
        // A pass returns None when the user edited during it; the next pass then
        // sees the edit and takes the merge path instead of overwriting it.
        for _ in 0..3 {
            if let Some(o) = reconcile_once(app, mode, interactive, prefer).await? {
                // Files follow the DB: move only the attachments that differ, in the
                // background so the UI never waits for large files.
                if !matches!(o, Outcome::NeedsChoice { .. }) && mode != Mode::Backup {
                    let app2 = app.clone();
                    tauri::async_runtime::spawn(async move {
                        if let Err(e) = crate::attachments::sync_files(&app2).await {
                            eprintln!("file sync: {e}");
                        }
                    });
                }
                return Ok(o);
            }
        }
        Err(Error::msg(
            "편집 중이라 동기화를 마치지 못했습니다. 잠시 후 다시 시도하세요",
        ))
    }
    .await;
    if chat && logged_in(app) {
        if let Err(e) = crate::chat_sync::run(app, mode).await {
            eprintln!("chat sync: {e}");
        }
    }
    r
}

/// Whether the backup `found` on Drive is the one the sync point and `base.db`
/// are about (`known`). Another one appears when two devices upload their first
/// backup at once, or when the old one went to the trash: "only Drive changed"
/// would then replace edits that file never had. Unknown (a new login) counts
/// as the same, as there is no sync point either.
fn same_backup(known: Option<&str>, found: Option<&str>) -> bool {
    known.is_none() || known == found
}

/// One sync attempt. `Ok(None)` = the user edited during it, or another device
/// uploaded: try again.
/// Decision table on (local changed, Drive changed):
/// (no, no) nothing; (yes, no) upload; (no, yes) download; (yes, yes) merge.
async fn reconcile_once(
    app: &AppHandle,
    mode: Mode,
    interactive: bool,
    prefer: Option<Prefer>,
) -> Result<Option<Outcome>> {
    let state = app.state::<AppState>();
    if !logged_in(app) {
        return Err(Error::msg("구글 로그인이 필요합니다"));
    }
    let mut cfg = state.device.get();
    let remote = google::find_backup(app).await?;
    if let Some(r) = &remote {
        if r.local_modified != cfg.synced_local_modified {
            if let Some(lm) = lost_upload(&next_base_path(app), r)? {
                if !finish_upload(app, r, lm).await? {
                    return Ok(None);
                }
                cfg = state.device.get();
            }
        }
    }
    let local_lm = state.db.last_modified()?;
    // Another file is compared from scratch: without a sync point and a base,
    // rows on one side are kept and real differences are asked. It stays so
    // until a pass is finished and remembers the new file.
    let same_file = same_backup(
        cfg.drive_file_id.as_deref(),
        remote.as_ref().map(|f| f.id.as_str()),
    );
    let synced = cfg.synced_local_modified.filter(|_| same_file);
    // A brand-new DB nobody has edited yet counts as unchanged.
    let untouched = state
        .db
        .meta_get("created_at")?
        .and_then(|v| v.parse::<i64>().ok())
        == Some(local_lm);
    let local_changed = synced != Some(local_lm) && !(synced.is_none() && untouched);
    // Whether this run may upload: any run but auto-load, which uploads only
    // with auto-backup on - local changes alone, a merged result, or a first
    // upload alike. Without it the changes simply wait (they count as local
    // changes) until a backup or a manual sync sends them.
    let may_upload = mode != Mode::Load || cfg.auto_backup;

    let Some(remote) = remote else {
        if may_upload {
            let up = upload_live(app, None).await?;
            return Ok(up.then_some(Outcome::Uploaded));
        }
        return Ok(Some(Outcome::Nothing));
    };
    // Equal stamps alone don't prove equal content (two devices can edit the
    // same copy and land on the same stamp), so there is no shortcut here: only
    // "nothing changed since the last sync on either side" skips work. Anything
    // ambiguous goes through the merge below, which is harmless when both sides
    // really are the same.
    // `remote.local_modified` is the stamp the uploader stored on the Drive file.
    let remote_changed = remote.local_modified.is_none() || remote.local_modified != synced;

    // A copy last written by an older app lacks what it can't hold (withdrawal
    // days, timetable bookings, the formatting of a description that came back
    // from Google): taking it as is would erase those made here, so it is merged
    // instead, which keeps them (see merge_files).
    let mut fetched = None;
    let mut keep_local = false;
    if !local_changed && remote_changed && mode != Mode::Backup {
        let tmp = download_remote(app, cfg.drive_epoch, &remote).await?;
        let has = |sql: &'static str| {
            state
                .db
                .with(|c| Ok(c.query_row(sql, [], |r| r.get::<_, bool>(0))?))
        };
        keep_local = (crate::db::schema_version(&tmp.0)? < crate::schema::EXPENSE_PAID_SINCE
            && has("SELECT EXISTS(SELECT 1 FROM expenses WHERE paid_at IS NOT NULL)")?)
            || (!crate::db::writer_knows_bookings(&tmp.0)?
                && has("SELECT EXISTS(SELECT 1 FROM bookings)")?)
            || state.db.with(|c| lost_formatting(c, &tmp.0))?;
        fetched = Some(tmp);
    }

    match (local_changed || keep_local, remote_changed) {
        (false, false) => Ok(Some(Outcome::Nothing)),
        (true, false) => {
            // Only this device changed. Auto-load also retries a backup that failed
            // earlier (e.g. the phone was offline) when auto-backup is on.
            if may_upload {
                let up = upload_live(app, Some(&remote)).await?;
                Ok(up.then_some(Outcome::Uploaded))
            } else {
                Ok(Some(Outcome::Nothing))
            }
        }
        (false, true) => {
            if mode == Mode::Backup {
                return Ok(Some(Outcome::RemoteNewer));
            }
            let tmp = match fetched {
                Some(t) => t,
                None => download_remote(app, cfg.drive_epoch, &remote).await?,
            };
            // Swap only if nothing was typed while downloading.
            let swapped = adopt(
                app,
                &tmp.0,
                "drive",
                Some(local_lm),
                &tmp.0,
                SyncPoint::Swapped,
                &remote,
            )?;
            Ok(swapped.then_some(Outcome::Downloaded))
        }
        (true, true) => {
            // Both changed: merge throwaway copies in the cache folder (the
            // merge migrates its inputs in place), then swap the result in.
            let remote_file = match fetched {
                Some(t) => t,
                None => download_remote(app, cfg.drive_epoch, &remote).await?,
            };
            let base = base_path(app);
            // They live until `adopt` below has read the result.
            let c = |n: &str| TempDb::new(state.cache_dir.join(n));
            let (local_snap, remote_copy, base_copy, out) =
                (c(MERGE_LOCAL), c(MERGE_REMOTE), c(MERGE_BASE), c(MERGE_OUT));
            let lm_before = state.db.last_modified()?;
            state.db.snapshot_to(&local_snap.0)?;
            std::fs::copy(&remote_file.0, &remote_copy.0)?;
            // Merged only for what an older app's copy lacks (`keep_local`): the
            // live DB is the last agreed state itself, whatever became of the base
            // file. Not once something was typed during the download.
            let agreed = !local_changed && lm_before == local_lm;
            let has_base = agreed || (same_file && usable_base(&base)?);
            if has_base {
                let from = if agreed { &local_snap.0 } else { &base };
                std::fs::copy(from, &base_copy.0)?;
            }
            let rep = merge_files(
                has_base.then_some(base_copy.0.as_path()),
                &local_snap.0,
                &remote_copy.0,
                &out.0,
                prefer,
            )?;
            if !rep.applied {
                let o = Outcome::NeedsChoice {
                    local_saved_at: local_lm,
                    drive_saved_at: remote.modified_ms(),
                    conflicts: rep.conflicts,
                };
                if interactive {
                    let _ = app.emit("sync-conflict", &o);
                    return Ok(Some(o));
                }
                return Ok(Some(Outcome::Nothing));
            }
            // The merge result now equals "remote + local changes": record the remote
            // file as the agreed state until the upload below succeeds.
            let swapped = adopt(
                app,
                &out.0,
                "merge",
                Some(lm_before),
                &remote_file.0,
                SyncPoint::Drive(remote.local_modified),
                &remote,
            )?;
            if !swapped {
                return Ok(None); // edited during the merge: redo with the new edit
            }
            if may_upload && !upload_live(app, Some(&remote)).await? {
                return Ok(None);
            }
            Ok(Some(Outcome::Merged {
                from_local: rep.from_local,
                from_remote: rep.from_remote,
                conflicts: rep.conflicts,
            }))
        }
    }
}

/// Called when the Android app goes to background (closing the desktop window
/// does the same in two steps, see lib.rs). Never prompts: an unresolved
/// conflict waits for the next start.
#[cfg_attr(desktop, allow(dead_code))]
pub async fn auto_backup(app: &AppHandle) -> Result<bool> {
    let r = async {
        let Some(o) = backup_if_on(app).await? else {
            return Ok(false);
        };
        // Closing / going to background: push new files now (the caller bounds the time;
        // an interrupted upload simply happens again next time).
        if files_may_follow(&o) {
            crate::attachments::upload_files(app).await?;
        }
        Ok(matches!(o, Outcome::Uploaded | Outcome::Merged { .. }))
    }
    .await;
    // The conversations last, so a slow transfer of theirs never keeps the
    // DB or its files from going up in the time the app is given.
    if let Err(e) = backup_chat(app).await {
        eprintln!("chat sync: {e}");
    }
    r
}

/// The conversations part of an automatic backup (chat_sync.rs), run after
/// the DB and its files. Does nothing unless auto backup is on and the
/// profile is logged in.
/// Used by: `auto_backup`, lib.rs (window close, `backup_before_leaving`).
pub async fn backup_chat(app: &AppHandle) -> Result<()> {
    let state = app.state::<AppState>();
    if !state.device.get().auto_backup || !logged_in(app) {
        return Ok(());
    }
    // The same locks as `reconcile`, which `chat_sync::run` expects.
    let _profile = crate::hold(&state, None)?;
    let _one_at_a_time = state.sync_lock.lock().await;
    crate::chat_sync::run(app, Mode::Backup).await
}

/// The DB part of an automatic backup; true when its files may be pushed next
/// (no conflict waiting, Drive not newer).
/// Used by: lib.rs (window close, `backup_before_leaving` on a profile switch).
pub async fn backup_db(app: &AppHandle) -> Result<bool> {
    Ok(backup_if_on(app)
        .await?
        .is_some_and(|o| files_may_follow(&o)))
}

/// The DB backup of an automatic backup, never prompting: `None` (nothing
/// done) unless auto backup is on and the profile is logged in. Without the
/// conversations: the callers run `backup_chat` after the files.
/// Used by: `auto_backup`, `backup_db`.
async fn backup_if_on(app: &AppHandle) -> Result<Option<Outcome>> {
    let cfg = app.state::<AppState>().device.get();
    if !cfg.auto_backup || !logged_in(app) {
        return Ok(None);
    }
    Ok(Some(
        reconcile_inner(app, Mode::Backup, false, None, false).await?,
    ))
}

/// Puts everything of the active profile on Drive - the DB, the files meant to
/// sync, the conversations - whether auto backup is on or not, and checks that
/// it is there. An error means something is not: nothing here may be deleted
/// then. Returns the DB stamp that is safe on Drive.
/// Used by: reset.rs.
pub async fn backup_everything(app: &AppHandle) -> Result<i64> {
    let state = app.state::<AppState>();
    let mut saved = None;
    for _ in 0..3 {
        let before = state.db.last_modified()?;
        let o = {
            // The same locks as `reconcile`. A full sync, not a backup: a newer
            // copy on Drive may lack what an older app can't hold, and only
            // taking it in shows (and mends) that.
            let _profile = crate::hold(&state, None)?;
            let _one_at_a_time = state.sync_lock.lock().await;
            reconcile_once(app, Mode::Full, false, None).await?
        };
        let now = state.db.last_modified()?;
        match backed_up(o.as_ref(), before, now, state.device.get().synced_local_modified) {
            Backed::Yes => {
                saved = Some(now);
                break;
            }
            Backed::Conflict => return Err(Error::msg(
                "이 기기와 드라이브에서 같은 내용이 서로 다르게 바뀌어 있습니다. 설정 › 백업·동기화에서 동기화해 한쪽을 고른 뒤 다시 시도해 주세요.",
            )),
            Backed::Again => {}
        }
    }
    let saved = saved.ok_or_else(|| Error::msg("백업하는 동안 내용이 계속 바뀌었습니다"))?;
    let files = crate::attachments::upload_files_before_exit(app).await?;
    if let Some(f) = files["failed"].as_array().and_then(|l| l.first()) {
        return Err(Error::msg(format!(
            "첨부 파일을 올리지 못했습니다: {}",
            f.as_str().unwrap_or_default()
        )));
    }
    {
        // The same locks as `reconcile`, which `chat_sync::run` expects.
        let _profile = crate::hold(&state, None)?;
        let _one_at_a_time = state.sync_lock.lock().await;
        crate::chat_sync::run(app, Mode::Backup).await?;
    }
    crate::chat_sync::check_sent(&state.profile_dir())?;
    // Asked of Drive itself, last: the backup is there and is this content.
    let there = google::find_backup(app).await?;
    if there.and_then(|f| f.local_modified) != Some(saved) {
        return Err(Error::msg(
            "드라이브의 백업이 이 기기의 내용과 같은지 확인하지 못했습니다",
        ));
    }
    Ok(saved)
}

/// What a non-interactive backup left behind (see `backed_up`).
#[derive(Debug, PartialEq, Eq)]
enum Backed {
    Yes,
    /// Both sides changed the same data: only the user can settle it.
    Conflict,
    /// Edited meanwhile: the edit still has to go up.
    Again,
}

/// Whether the DB is on Drive after a sync that ended in `o` (None: edited
/// during it). `before` / `now`: the live stamp around it, `synced`: the stamp
/// both sides agreed on.
fn backed_up(o: Option<&Outcome>, before: i64, now: i64, synced: Option<i64>) -> Backed {
    match o {
        _ if synced == Some(now) => Backed::Yes,
        // A conflict that may not ask reports `Nothing`.
        Some(Outcome::Nothing | Outcome::NeedsChoice { .. }) if before == now => Backed::Conflict,
        _ => Backed::Again,
    }
}

/// Whether attachments may be uploaded after this outcome: not while a
/// conflict waits or Drive holds newer data (the file list might be stale).
fn files_may_follow(o: &Outcome) -> bool {
    !matches!(o, Outcome::NeedsChoice { .. } | Outcome::RemoteNewer)
}

/// Called on start (both platforms) and on resume (Android).
/// Also after a profile switch (lib.rs `spawn_auto_load`). Does nothing unless
/// auto-load is on and the profile is logged in.
pub async fn auto_load(app: &AppHandle) -> Result<()> {
    let cfg = app.state::<AppState>().device.get();
    if !cfg.auto_load || !logged_in(app) {
        return Ok(());
    }
    reconcile(app, Mode::Load, true, None).await.map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{test_dir, Db};

    /// Every file named like a DB in `dir`.
    fn dbs(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    #[test]
    fn a_sync_point_says_nothing_about_another_file() {
        assert!(same_backup(Some("f1"), Some("f1")));
        assert!(!same_backup(Some("f1"), Some("f2")));
        assert!(!same_backup(Some("f1"), None), "deleted, or in the trash");
        assert!(same_backup(None, Some("f1")), "new login");
        assert!(same_backup(None, None));
    }

    /// v0 synced, v1 uploaded without hearing back, v2 written since: Drive's v1
    /// is this device's own, not another one's edit of the same memo.
    #[test]
    fn an_upload_without_a_reply_is_no_change_of_another_device() {
        let d = test_dir("sync", "lost-reply");
        let live = Db::open(d.join("live.db")).unwrap();
        let mut memo = serde_json::json!({ "title": "v0" });
        let mut save = |title: &str| {
            memo["title"] = title.into();
            memo = live
                .write(|tx| crate::db::upsert(tx, "memos", memo.as_object().unwrap()))
                .unwrap();
        };
        let (base, next) = (d.join("base.db"), d.join(NEXT_BASE));
        save("v0");
        live.snapshot_to(&base).unwrap();
        save("v1");
        live.snapshot_to(&next).unwrap();
        let v1 = live.last_modified().unwrap();
        let on_drive = std::fs::read(&next).unwrap();
        save("v2");

        let conflicts = |base: &Path| {
            let c = |n: &str| TempDb::new(d.join(n));
            let (b, l, r, out) = (c(MERGE_BASE), c(MERGE_LOCAL), c(MERGE_REMOTE), c(MERGE_OUT));
            std::fs::copy(base, &b.0).unwrap();
            live.snapshot_to(&l.0).unwrap();
            std::fs::write(&r.0, &on_drive).unwrap();
            merge_files(Some(&b.0), &l.0, &r.0, &out.0, None)
                .unwrap()
                .conflicts
        };
        assert_eq!(conflicts(&base), 1, "the false question");
        let sha = crate::attachments::hash_file(&next).unwrap().0;
        assert_eq!(
            lost_upload(&next, &drive_file(Some(&sha))).unwrap(),
            Some(v1)
        );
        assert_eq!(conflicts(&next), 0);

        // Anything else on Drive is another device's.
        assert_eq!(lost_upload(&next, &drive_file(Some("00"))).unwrap(), None);
        assert_eq!(lost_upload(&next, &drive_file(None)).unwrap(), None);
        std::fs::remove_file(&next).unwrap();
        assert_eq!(lost_upload(&next, &drive_file(Some(&sha))).unwrap(), None);
    }

    fn drive_file(sha256: Option<&str>) -> DriveFile {
        DriveFile {
            id: "f".into(),
            modified_time: None,
            size: None,
            local_modified: Some(1),
            device: None,
            sha256: sha256.map(String::from),
            head_revision: None,
            merged_as: None,
            retired_at: None,
        }
    }

    #[test]
    fn a_new_base_takes_the_place_of_the_old_one() {
        let d = test_dir("sync", "put-base");
        let (src, base) = (d.join("src.db"), d.join("base.db"));
        std::fs::write(&src, "one").unwrap();
        put_base(&src, &base).unwrap();
        std::fs::write(&src, "two").unwrap();
        put_base(&src, &base).unwrap();
        assert_eq!(std::fs::read(&base).unwrap(), b"two");
        // A copy that can't be made leaves the old base as it was.
        assert!(put_base(&d.join("none.db"), &base).is_err());
        assert_eq!(std::fs::read(&base).unwrap(), b"two");
        assert_eq!(dbs(&d), vec!["base.db", "src.db"]);
    }

    #[test]
    fn a_damaged_base_counts_as_none() {
        let d = test_dir("sync", "bad-base");
        let base = d.join("base.db");
        assert!(!usable_base(&base).unwrap(), "never synced");
        let live = Db::open(d.join("live.db")).unwrap();
        live.snapshot_to(&base).unwrap();
        assert!(usable_base(&base).unwrap());
        let whole = std::fs::read(&base).unwrap();
        std::fs::write(&base, &whole[..whole.len() / 2]).unwrap();
        assert!(!usable_base(&base).unwrap(), "cut off");
        std::fs::write(&base, "").unwrap();
        assert!(!usable_base(&base).unwrap(), "empty");
        std::fs::write(&base, "x".repeat(5000)).unwrap();
        assert!(!usable_base(&base).unwrap(), "something else");
        // Not a damaged content: tried again later, never merged without it.
        std::fs::remove_file(&base).unwrap();
        std::fs::create_dir(&base).unwrap();
        assert!(usable_base(&base).is_err());
    }

    #[test]
    fn the_start_clears_only_working_copies() {
        let d = test_dir("sync", "stale");
        for n in [
            "merge-out.db",
            "merge-out.db-wal",
            "merge-remote.db-shm",
            "merge-local.db",
            "merge-base.db",
            "download.db",
            "download.part",
            "upload.db",
            "other.db",
        ] {
            std::fs::write(d.join(n), "x").unwrap();
        }
        clear_stale_copies(&d);
        assert_eq!(dbs(&d), vec!["other.db"]);
    }

    /// The side file of a merge the app was killed in must not be read into
    /// the next one, and nothing stays behind however a merge ends.
    #[test]
    fn a_merge_starts_clean_and_leaves_no_copies() {
        let (d, cache) = (test_dir("sync", "merge"), test_dir("sync", "merge-cache"));
        let add = |db: &Db, title: &str| {
            let row = serde_json::json!({ "title": title });
            db.write(|tx| crate::db::upsert(tx, "memos", row.as_object().unwrap()))
                .unwrap();
        };
        let (a, b) = (
            Db::open(d.join("a.db")).unwrap(),
            Db::open(d.join("b.db")).unwrap(),
        );
        add(&a, "here");
        add(&b, "there");
        // A result with a commit that only its -wal holds, as after a kill.
        let killed = Db::open(cache.join("k.db")).unwrap();
        add(&killed, "stale");
        std::fs::copy(cache.join("k.db-wal"), cache.join("merge-out.db-wal")).unwrap();
        drop(killed);
        for ends_well in [true, false] {
            let c = |n: &str| TempDb::new(cache.join(n));
            let (l, r, out) = (c(MERGE_LOCAL), c(MERGE_REMOTE), c(MERGE_OUT));
            assert!(!cache.join("merge-out.db-wal").exists());
            a.snapshot_to(&l.0).unwrap();
            if ends_well {
                b.snapshot_to(&r.0).unwrap();
            }
            let rep = merge_files(None, &l.0, &r.0, &out.0, None);
            assert_eq!(rep.is_ok(), ends_well);
            if ends_well {
                let titles: Vec<String> = Db::open(out.0.clone())
                    .unwrap()
                    .with(|c| {
                        let mut s = c.prepare("SELECT title FROM memos ORDER BY id")?;
                        let v = s
                            .query_map([], |r| r.get(0))?
                            .collect::<rusqlite::Result<_>>();
                        Ok(v?)
                    })
                    .unwrap();
                assert_eq!(titles, vec!["here", "there"]);
            }
        }
        let left = dbs(&cache);
        assert!(!left.iter().any(|n| n.starts_with("merge-")), "{left:?}");
    }

    #[test]
    fn only_what_drive_really_holds_counts_as_backed_up() {
        let done = |o: Outcome, before, now, synced| backed_up(Some(&o), before, now, synced);
        assert_eq!(done(Outcome::Uploaded, 5, 5, Some(5)), Backed::Yes);
        assert_eq!(done(Outcome::Nothing, 5, 5, Some(5)), Backed::Yes);
        assert_eq!(done(Outcome::Downloaded, 5, 9, Some(9)), Backed::Yes);
        // An unsolved conflict says "nothing" as well, but the edits are only here.
        assert_eq!(done(Outcome::Nothing, 7, 7, Some(5)), Backed::Conflict);
        assert_eq!(done(Outcome::Nothing, 7, 7, None), Backed::Conflict);
        // Drive being newer is not enough: its copy may lack what is here.
        assert_eq!(done(Outcome::RemoteNewer, 5, 5, Some(4)), Backed::Again);
        // Edited, or mended on opening, while it went up or came down.
        assert_eq!(done(Outcome::Uploaded, 5, 8, Some(5)), Backed::Again);
        assert_eq!(done(Outcome::Downloaded, 5, 10, Some(9)), Backed::Again);
        assert_eq!(done(Outcome::Nothing, 5, 8, Some(5)), Backed::Again);
        assert_eq!(backed_up(None, 5, 8, Some(5)), Backed::Again);
    }
}
