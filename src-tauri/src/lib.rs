//! The Tauri app: shared state, every command the frontend can call, and the
//! app lifecycle (start, window close, Android pause/resume).
//!
//! How a call flows: the frontend calls `invoke("db_list", {...})`; Tauri
//! deserializes the JSON arguments into the Rust parameters of the matching
//! `#[tauri::command]` function below, runs it, and sends its `Result` back
//! (`Ok` -> resolved value as JSON, `Err` -> rejected with the error message).
//! All commands must be listed in `generate_handler!` at the end of `run`.
//!
//! Most commands are thin: take the profile guard ([`hold`]), then hand off to
//! a module (db, queries, sync, chat, attachments, ...). Shared state lives in
//! [`AppState`], which Tauri keeps for the app's lifetime; a command gets it
//! as `State<'_, AppState>` or via `app.state::<AppState>()`.
//!
//! Rust notes for this file:
//! - `async fn` commands run on Tauri's async runtime; heavy CPU work (audio,
//!   AI) is moved to a worker thread with `spawn_blocking` so it does not
//!   block other commands.
//! - `'a` / `'_` are lifetimes: they tell the compiler a returned guard or
//!   reference may not outlive the value it borrows from.
//! - `Arc<AtomicBool>` is a thread-safe shared flag (used to cancel AI jobs).
//! - `#[cfg(desktop)]` / `#[cfg(mobile)]` compile a line only for that platform.
//
// The backend's modules (one file each, see the README module table).
mod attachments;
mod calendar;
mod chat;
mod chat_sync;
mod db;
mod device;
mod embed;
mod error;
mod google;
mod llm;
mod merge;
mod mobile;
mod models;
mod notif;
mod profiles;
mod queries;
mod reset;
mod schema;
mod stt;
mod sync;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::Deserialize;
use serde_json::{json, Map, Value};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::error::{Error, Result};

/// `lock()` that keeps the data when another thread panicked while holding it.
/// The mutexes here guard maps of running jobs, uploads and open recordings;
/// they stay consistent after such a panic, and refusing them would only make
/// every later call of that feature panic too.
pub(crate) trait LockExt<T> {
    fn locked(&self) -> std::sync::MutexGuard<'_, T>;
}

impl<T> LockExt<T> for Mutex<T> {
    fn locked(&self) -> std::sync::MutexGuard<'_, T> {
        self.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// The regex written as `pattern`, a string literal in this crate; compiled
/// at its first use and kept, so it may be asked for in a loop.
// A literal pattern compiles on every run or on none, so a broken one fails
// the first time its code path runs (in tests or in development), never
// depending on user data. Only `&'static str` is accepted to keep it that way.
#[allow(clippy::expect_used)] // reason: see above
pub(crate) fn literal_regex(pattern: &'static str) -> &'static regex::Regex {
    type Made = Mutex<HashMap<&'static str, &'static regex::Regex>>;
    static MADE: std::sync::OnceLock<Made> = std::sync::OnceLock::new();
    let made = MADE.get_or_init(Default::default);
    if let Some(re) = made.locked().get(pattern).copied() {
        return re;
    }
    // Compiled outside the lock; if two threads do it, the first one stays.
    let re = regex::Regex::new(pattern).expect("built-in regex pattern");
    // Leaked on purpose: one per literal in the program.
    made.locked()
        .entry(pattern)
        .or_insert_with(|| Box::leak(Box::new(re)))
}

/// Everything the commands share, created once in `run` (`app.manage`). The
/// fields that change are behind locks or atomics, so many commands can use
/// it at the same time from different threads.
pub struct AppState {
    /// The active profile's live database.
    pub db: db::Db,
    /// The active profile's device.json (Google session, sync points, AI settings).
    pub device: device::Device,
    /// One HTTP client for all network calls (Google, model downloads, web search).
    pub http: reqwest::Client,
    /// App data folder: shared files (AI models, profiles.json); also the
    /// default profile's folder.
    pub data_dir: PathBuf,
    /// Temp files (sync downloads/uploads, merge copies, opened attachments).
    pub cache_dir: PathBuf,
    /// Profiles and the active one's folder (see profiles.rs).
    pub profiles: Mutex<profiles::Registry>,
    pub profile_root: std::sync::RwLock<PathBuf>,
    /// Read-held by work bound to the active profile; a switch takes it.
    /// (A read-write lock guarding no data, `()`: many readers at once, or
    /// one writer alone. Only the locking itself matters.)
    pub profile_lock: tokio::sync::RwLock<()>,
    /// The meeting recording in progress, if any.
    pub recorder: stt::Recorder,
    /// AI model downloads in progress.
    pub downloads: models::Downloads,
    /// Attachment uploads from the screen in progress (att_begin .. att_finish).
    pub uploads: attachments::Uploads,
    /// Attachment file sync with Drive in progress.
    pub file_sync: attachments::FileSync,
    /// One Drive sync at a time (resume, close, buttons can overlap; they share temp files).
    pub sync_lock: tokio::sync::Mutex<()>,
    /// Cancel flags of running transcribe/summarize jobs, by meeting id.
    /// Also holds recording saves, imports and deletes of a meeting (see
    /// `job_start_inner`): an entry means "someone is working on this meeting".
    ai_jobs: Mutex<HashMap<i64, Arc<AtomicBool>>>,
    /// The window was closed and the app is saving and backing up before it exits.
    closing: AtomicBool,
    /// Counts how often the app was opened again while closing: a close that
    /// began before that must not end the app, even when it is closing anew.
    close_round: AtomicU64,
    /// Where the screen's answer to "save-before-close" goes (`close_ready`).
    close_reply: Mutex<Option<tokio::sync::oneshot::Sender<bool>>>,
}

impl AppState {
    /// The close that began in `round` still goes on (see `close_round`).
    fn still_closing(&self, round: u64) -> bool {
        self.closing.load(Ordering::SeqCst) && self.close_round.load(Ordering::SeqCst) == round
    }

    /// The active profile's data folder (DB, files, recordings, device.json).
    pub fn profile_dir(&self) -> PathBuf {
        self.profile_root
            .read()
            .map(|p| p.clone())
            .unwrap_or_else(|_| self.data_dir.clone())
    }

    /// The "수동 저장" copy of the active profile.
    pub fn manual_path(&self) -> PathBuf {
        self.profile_dir().join("manual.db")
    }
}

/// Holds the active profile for as long as the caller runs: a profile switch
/// waits for it (briefly) or is refused, and while a switch is under way this
/// fails at once instead of running against the profile being swapped in.
///
/// `screen` is the profile the calling screen shows: every command a screen
/// calls requires it (the frontend sends it with every call), only the app's
/// own background work passes None. Checked under the lock: a call from a screen whose profile
/// was switched away - sent just before the switch, run just after - is
/// refused instead of writing into the other account.
///
/// Usage: `let _profile = hold(&state, Some(&profile_token))?;` at the top of
/// a command. The returned guard keeps the read lock until `_profile` goes out
/// of scope (end of the command). `'a` says the guard borrows from `state`.
/// Used by: almost every command here, sync.rs, attachments.rs, calendar.rs, google.rs.
pub fn hold<'a>(
    state: &'a AppState,
    screen: Option<&str>,
) -> Result<tokio::sync::RwLockReadGuard<'a, ()>> {
    let guard = state
        .profile_lock
        .try_read()
        .map_err(|_| Error::msg(profiles::BUSY))?;
    if let Some(s) = screen {
        // Unlike `profiles::active_id`, a poisoned lock is an error here.
        let active = profiles::registry(state)?.active.clone();
        if active != s {
            return Err(Error::msg(profiles::SCREEN_STALE));
        }
    }
    Ok(guard)
}

/// Runs `f` - replacing the whole DB (a load or merge) - only while no
/// recording, meeting job or upload is in flight, and keeps them from starting
/// until it is done (they register under the same jobs lock). The new content
/// may lack the meeting or record they would save into, leaving an attachment
/// that belongs to nothing.
/// (The jobs lock is held while `f` runs: `jobs` lives until the function ends.)
/// Used by: sync.rs (every DB swap).
pub fn without_record_work<T>(app: &AppHandle, f: impl FnOnce() -> Result<T>) -> Result<T> {
    let state = app.state::<AppState>();
    let jobs = state
        .ai_jobs
        .lock()
        .map_err(|_| Error::msg("jobs lock poisoned"))?;
    if !jobs.is_empty() || state.recorder.busy() || state.uploads.busy() {
        return Err(Error::msg("녹음·받아쓰기·요약·파일 업로드 중에는 DB를 불러오거나 합치지 않습니다. 끝난 뒤 다시 동기화해 주세요."));
    }
    f()
}

/// A transcription or summary still running (it writes into the active profile).
/// A poisoned lock counts as running (the safe answer). Used by: profiles.rs.
pub fn ai_jobs_running(app: &AppHandle) -> bool {
    app.state::<AppState>()
        .ai_jobs
        .lock()
        .map(|j| !j.is_empty())
        .unwrap_or(true)
}

// ---------------- Profiles ----------------
// These take no `profile_token`: they are about choosing the profile itself.

#[tauri::command]
async fn profile_list(app: AppHandle) -> Result<Value> {
    profiles::list(&app)
}

/// After a switch: tidy the new profile's files, then sync it like at start.
fn after_switch(app: &AppHandle) {
    let _ = attachments::gc_local(app);
    spawn_auto_load(app);
}

/// Payment notifications captured so far belong to the profile in use: take
/// them in before it goes, or they would land in the next one's ledger.
fn before_switch(app: &AppHandle) {
    if let Err(e) = notif_sync_inner(app) {
        eprintln!("notif sync before switch: {e}");
    }
}

/// Switches to profile `id`: take in notifications, back up unsynced edits of
/// the profile being left, swap (profiles.rs `switch`), then tidy and sync.
#[tauri::command]
async fn profile_switch(app: AppHandle, id: String) -> Result<()> {
    before_switch(&app);
    if profiles::active_id(&app) != id {
        backup_before_leaving(&app).await?;
    }
    profiles::switch(&app, &id).await?;
    after_switch(&app);
    Ok(())
}

/// Creates a new profile and switches to it (same steps as `profile_switch`).
#[tauri::command]
async fn profile_add(app: AppHandle) -> Result<String> {
    before_switch(&app);
    backup_before_leaving(&app).await?;
    let id = profiles::add(&app).await?;
    after_switch(&app);
    Ok(id)
}

#[tauri::command]
async fn profile_remove(app: AppHandle, id: String) -> Result<()> {
    profiles::remove(&app, &id)
}

/// What "초기화" would do to each account here (see reset.rs).
#[tauri::command]
async fn reset_preview(app: AppHandle) -> Result<reset::Preview> {
    reset::preview(&app)
}

/// "초기화": backs up and logs out every account, deletes this device's data
/// and starts the app anew. `backed_up`: the profiles the screen promised to
/// back up first. An error means nothing was deleted.
#[tauri::command]
async fn app_reset(app: AppHandle, backed_up: Vec<String>) -> Result<()> {
    reset::run(&app, backed_up).await
}

/// The screen's answer to "save-before-close": `saved` = everything typed is
/// stored and the window may go; false keeps it open (the screen asks what to
/// do). True when nothing waits for an answer: the user chose to close without
/// saving, so it closes now.
/// No `profile_token`: it is about the window, not a profile's data.
#[tauri::command]
async fn close_ready(window: tauri::Window, state: State<'_, AppState>, saved: bool) -> Result<()> {
    let waiting = state.close_reply.locked().take();
    match waiting {
        Some(reply) => {
            let _ = reply.send(saved);
        }
        None if saved && !state.closing.swap(true, Ordering::SeqCst) => {
            let round = state.close_round.load(Ordering::SeqCst);
            tauri::async_runtime::spawn(finish_close(window, round));
        }
        None => {}
    }
    Ok(())
}

/// Asks the screen to store what is still being typed (text is saved half a
/// second after the last key) and waits for its answer: Some(true) = the
/// window may close, Some(false) = it stays, None = no longer closing (the app
/// was opened again). A save that takes long, or a screen that does not
/// answer, never closes the window by itself: every 10 seconds the user is
/// asked. A file being added gets longer (its text is saved after it).
async fn save_before_close(window: &tauri::Window, round: u64) -> Option<bool> {
    let app = window.app_handle();
    let state = app.state::<AppState>();
    let (tx, mut rx) = tokio::sync::oneshot::channel();
    *state.close_reply.locked() = Some(tx);
    let mut quiet = 0;
    let mut uploading = 0;
    loop {
        // Again every second: a screen still loading misses the first ones,
        // and one already saving ignores them.
        let _ = app.emit("save-before-close", ());
        match tokio::time::timeout(std::time::Duration::from_secs(1), &mut rx).await {
            Ok(Ok(saved)) => return Some(saved),
            Ok(Err(_)) => return None,
            Err(_) => {}
        }
        if !state.still_closing(round) {
            return None;
        }
        if state.uploads.busy() && uploading < 120 {
            uploading += 1;
            continue;
        }
        quiet += 1;
        if quiet >= 10 {
            quiet = 0;
            if ask_close_unsaved(window).await {
                return Some(true);
            }
        }
    }
}

/// The system's own question box (the screen may be the part that hangs):
/// close although the save has not finished? True = close.
async fn ask_close_unsaved(window: &tauri::Window) -> bool {
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
    let (tx, rx) = tokio::sync::oneshot::channel();
    let question = window
        .dialog()
        .message("저장이 아직 끝나지 않았습니다. 지금 닫으면 방금 입력한 내용이 사라질 수 있습니다.\n\n확인: 저장하지 않고 닫기\n취소: 저장이 끝날 때까지 기다리기")
        .title("Self Manager")
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancel);
    #[cfg(desktop)]
    let question = question.parent(window);
    question.show(move |close| {
        let _ = tx.send(close);
    });
    rx.await.unwrap_or(false)
}

// ---------------- Generic data commands ----------------
// The UI reads and writes every table through these (see db.rs for the
// rules). `profile_token` is the profile id the calling screen shows.

/// Rows of a table matching `query` (filters, search, order, paging).
#[tauri::command]
async fn db_list(
    state: State<'_, AppState>,
    table: String,
    query: Option<db::ListQuery>,
    profile_token: String,
) -> Result<Vec<Value>> {
    let _profile = hold(&state, Some(&profile_token))?;
    let q = query.unwrap_or_default();
    state.db.with(|c| db::list(c, &table, &q))
}

/// Totals over everything a list query matches (not only the rows it returns).
#[tauri::command]
async fn db_stats(
    state: State<'_, AppState>,
    table: String,
    query: Option<db::ListQuery>,
    sum: String,
    span: String,
    profile_token: String,
) -> Result<Value> {
    let _profile = hold(&state, Some(&profile_token))?;
    let q = query.unwrap_or_default();
    state.db.with(|c| db::stats(c, &table, &q, &sum, &span))
}

/// One row by id (null if none).
#[tauri::command]
async fn db_get(
    state: State<'_, AppState>,
    table: String,
    id: i64,
    profile_token: String,
) -> Result<Option<Value>> {
    let _profile = hold(&state, Some(&profile_token))?;
    state.db.with(|c| db::get(c, &table, id))
}

/// Insert (no `id` in `row`) or update; returns the stored row.
#[tauri::command]
async fn db_upsert(
    state: State<'_, AppState>,
    table: String,
    row: Map<String, Value>,
    profile_token: String,
) -> Result<Value> {
    let _profile = hold(&state, Some(&profile_token))?;
    state.db.write(|tx| db::upsert(tx, &table, &row))
}

/// Deletes a row with its dependent rows and attachments.
#[tauri::command]
async fn db_delete(
    state: State<'_, AppState>,
    table: String,
    id: i64,
    profile_token: String,
) -> Result<()> {
    let _profile = hold(&state, Some(&profile_token))?;
    state.db.write(|tx| db::delete(tx, &table, id))
}

/// One step of `db_bulk`: `{table, delete: id}` deletes, `{table, row}` upserts.
/// `expect` (column -> value): the step runs only if the row (`delete` id or
/// `row.id`) still holds these values; otherwise the whole bulk fails with
/// `db::ROW_CHANGED`, so a value computed from an earlier read never
/// overwrites a newer edit.
#[derive(Deserialize)]
struct BulkOp {
    table: String,
    #[serde(default)]
    row: Option<Map<String, Value>>,
    #[serde(default)]
    delete: Option<i64>,
    #[serde(default)]
    expect: Option<Map<String, Value>>,
}

/// Several writes in one transaction (reordering, template saves, ...).
/// All or nothing: one failing step rolls back the others. Returns one result
/// per step (null for a delete).
#[tauri::command]
async fn db_bulk(
    state: State<'_, AppState>,
    ops: Vec<BulkOp>,
    profile_token: String,
) -> Result<Vec<Value>> {
    let _profile = hold(&state, Some(&profile_token))?;
    state.db.write(|tx| bulk(tx, &ops))
}

fn bulk(tx: &rusqlite::Connection, ops: &[BulkOp]) -> Result<Vec<Value>> {
    let mut out = Vec::new();
    for op in ops {
        if let Some(expect) = &op.expect {
            let id = op.delete.or_else(|| {
                op.row
                    .as_ref()
                    .and_then(|r| r.get("id"))
                    .and_then(Value::as_i64)
            });
            db::check_unchanged(tx, &op.table, id, expect)?;
        }
        if let Some(id) = op.delete {
            db::delete(tx, &op.table, id)?;
            out.push(Value::Null);
        } else if let Some(row) = &op.row {
            out.push(db::upsert(tx, &op.table, row)?);
        }
    }
    Ok(out)
}

/// Move a work item (with its sub-items and AI notes) to another project, atomically.
#[tauri::command]
async fn work_move(
    state: State<'_, AppState>,
    id: i64,
    project_id: Option<i64>,
    profile_token: String,
) -> Result<()> {
    let _profile = hold(&state, Some(&profile_token))?;
    state.db.write(|tx| db::move_work_item(tx, id, project_id))
}

// Read-only reports (this and the next two), see queries.rs.
#[tauri::command]
async fn expense_dashboard(
    state: State<'_, AppState>,
    from: String,
    to: String,
    by_paid: Option<bool>,
    profile_token: String,
) -> Result<Value> {
    let _profile = hold(&state, Some(&profile_token))?;
    state
        .db
        .with(|c| queries::expense_dashboard(c, &from, &to, by_paid.unwrap_or(false)))
}

#[tauri::command]
async fn subscription_schedule(
    state: State<'_, AppState>,
    from: String,
    to: String,
    profile_token: String,
) -> Result<Vec<Value>> {
    let _profile = hold(&state, Some(&profile_token))?;
    state
        .db
        .with(|c| queries::subscription_schedule(c, &from, &to))
}

#[tauri::command]
async fn daily_view(
    state: State<'_, AppState>,
    from: String,
    to: String,
    profile_token: String,
) -> Result<Value> {
    let _profile = hold(&state, Some(&profile_token))?;
    state.db.with(|c| queries::daily_view(c, &from, &to))
}

// ---------------- Notifications → ledger ----------------
// Android withdrawal notifications become expense suggestions (see notif.rs).

/// Once per database: moves stored notifications that are not withdrawal
/// alerts (card approvals, deposits, ads) to 무시함; returns how many moved (see notif::resort).
#[tauri::command]
async fn notif_resort(state: State<'_, AppState>, profile_token: String) -> Result<usize> {
    let _profile = hold(&state, Some(&profile_token))?;
    state.db.write(|tx| notif::resort(tx))
}

/// "문구로 추가": stores one typed notification; true = waits in "확인 필요",
/// false = went to 무시함, an error when it was not stored.
#[tauri::command]
async fn notif_add_typed(
    state: State<'_, AppState>,
    item: notif::RawNotification,
    profile_token: String,
) -> Result<bool> {
    let _profile = hold(&state, Some(&profile_token))?;
    state.db.write(|tx| notif::add_typed(tx, &item))
}

/// What the inbox notifications read as, to fill the expense editor.
#[tauri::command]
async fn notif_suggest(
    state: State<'_, AppState>,
    items: Vec<notif::RawNotification>,
    profile_token: String,
) -> Result<Vec<Option<notif::Parsed>>> {
    let _profile = hold(&state, Some(&profile_token))?;
    Ok(notif::suggest(&items))
}

/// The user confirmed an inbox notification as this expense.
#[tauri::command]
async fn notif_register(
    state: State<'_, AppState>,
    inbox_id: i64,
    expense: Map<String, Value>,
    profile_token: String,
) -> Result<Value> {
    let _profile = hold(&state, Some(&profile_token))?;
    state.db.write(|tx| notif::register(tx, inbox_id, &expense))
}

/// Android package names of the enabled notification sources.
fn watched_packages(app: &AppHandle) -> Result<Vec<String>> {
    let rows = app
        .state::<AppState>()
        .db
        .with(|c| db::query_json(c, "SELECT package FROM notif_apps WHERE enabled=1", &[]))?;
    Ok(rows
        .iter()
        .filter_map(|r| r["package"].as_str().map(String::from))
        .collect())
}

/// Android: push the watched list to the listener and import its queue.
/// A no-op on desktop. Emits `notif-imported` with the count when any came in.
/// Used by: `notif_sync`, `before_switch`, `spawn_auto_load`.
fn notif_sync_inner(app: &AppHandle) -> Result<usize> {
    if !cfg!(target_os = "android") {
        return Ok(0);
    }
    let _profile = hold(app.state::<AppState>().inner(), None)?;
    mobile::set_watched(app, watched_packages(app)?)?;
    let items = mobile::drain_notifications(app)?;
    if items.is_empty() {
        return Ok(0);
    }
    let n = app
        .state::<AppState>()
        .db
        .write(|tx| notif::ingest(tx, &items))?;
    let _ = app.emit("notif-imported", n);
    Ok(n)
}

#[tauri::command]
async fn notif_sync(app: AppHandle, profile_token: String) -> Result<usize> {
    let _profile = hold(app.state::<AppState>().inner(), Some(&profile_token))?;
    notif_sync_inner(&app)
}

/// Passes a command straight to the Android plugin (permissions, settings
/// screens, ...); see mobile.rs.
#[tauri::command]
async fn native_call(app: AppHandle, cmd: String) -> Result<Value> {
    mobile::passthrough(&app, &cmd)
}

// ---------------- Backup / sync ----------------
// Thin wrappers over sync.rs.

#[tauri::command]
async fn sync_status(
    app: AppHandle,
    with_drive: bool,
    profile_token: String,
) -> Result<sync::SyncStatus> {
    let _profile = hold(app.state::<AppState>().inner(), Some(&profile_token))?;
    sync::status(&app, with_drive).await
}

#[tauri::command]
async fn sync_manual_save(app: AppHandle, profile_token: String) -> Result<i64> {
    let _profile = hold(app.state::<AppState>().inner(), Some(&profile_token))?;
    sync::manual_save(&app)
}

#[tauri::command]
async fn sync_load_manual(app: AppHandle, profile_token: String) -> Result<()> {
    let _profile = hold(app.state::<AppState>().inner(), Some(&profile_token))?;
    sync::load_manual(&app)
}

#[tauri::command]
async fn sync_drive_backup(app: AppHandle, profile_token: String) -> Result<sync::Outcome> {
    let _profile = hold(app.state::<AppState>().inner(), Some(&profile_token))?;
    // Merges first when Drive changed too, so the other device's work is kept.
    sync::reconcile(&app, sync::Mode::Backup, true, None).await
}

/// Full sync; `prefer` resolves conflicts ("local" = this device's auto-saved DB).
#[tauri::command]
async fn sync_now(
    app: AppHandle,
    prefer: Option<merge::Prefer>,
    profile_token: String,
) -> Result<sync::Outcome> {
    let _profile = hold(app.state::<AppState>().inner(), Some(&profile_token))?;
    sync::reconcile(&app, sync::Mode::Full, true, prefer).await
}

#[tauri::command]
async fn sync_drive_load(app: AppHandle, profile_token: String) -> Result<()> {
    let _profile = hold(app.state::<AppState>().inner(), Some(&profile_token))?;
    sync::drive_load(&app).await
}

/// Turns auto backup (on close/background) and auto load (on start/resume)
/// on or off; turning either on needs a Google login.
#[tauri::command]
async fn sync_set_auto(
    app: AppHandle,
    auto_backup: bool,
    auto_load: bool,
    profile_token: String,
) -> Result<()> {
    let _profile = hold(app.state::<AppState>().inner(), Some(&profile_token))?;
    if (auto_backup || auto_load) && !sync::logged_in(&app) {
        return Err(Error::msg("구글 로그인 후 켤 수 있습니다"));
    }
    let state = app.state::<AppState>();
    state.device.update(|d| {
        d.auto_backup = auto_backup;
        d.auto_load = auto_load;
    })?;
    Ok(())
}

/// Google login (desktop: browser + loopback; Android: system account picker).
/// Returns the account's email. Only one of the two `return`s is compiled in.
#[tauri::command]
async fn google_login(app: AppHandle, profile_token: String) -> Result<String> {
    let _profile = hold(app.state::<AppState>().inner(), Some(&profile_token))?;
    #[cfg(desktop)]
    return google::login_desktop(&app).await;
    #[cfg(mobile)]
    return google::login_mobile(&app).await;
}

#[tauri::command]
async fn google_logout(app: AppHandle, profile_token: String) -> Result<()> {
    let _profile = hold(app.state::<AppState>().inner(), Some(&profile_token))?;
    google::logout(&app).await
}

#[tauri::command]
async fn gcal_sync(app: AppHandle, profile_token: String) -> Result<calendar::SyncReport> {
    let _profile = hold(app.state::<AppState>().inner(), Some(&profile_token))?;
    calendar::sync(&app).await
}

/// Deletes a calendar event; one linked to Google is remembered (tombstone)
/// so the next calendar sync deletes it there too.
#[tauri::command]
async fn event_delete(app: AppHandle, id: i64, profile_token: String) -> Result<()> {
    let _profile = hold(app.state::<AppState>().inner(), Some(&profile_token))?;
    let state = app.state::<AppState>();
    state.db.write(|tx| calendar::delete_event(tx, id))
}

// ---------------- Device settings (AI / STT) ----------------

/// The settings screen's device info: AI/STT choices, Google account, model
/// sizes, RAM, platform, data folder. Per device, not synced.
#[tauri::command]
async fn device_settings(app: AppHandle) -> Result<Value> {
    let cfg = app.state::<AppState>().device.get();
    Ok(json!({
        "llm": cfg.llm, "stt": { "model": cfg.stt.model_file(), "language": cfg.stt.language, "threads": cfg.stt.threads },
        "google": {
            "email": cfg.google.email,
            "env_client": option_env!("SM_GOOGLE_CLIENT_ID").is_some_and(|v| !v.trim().is_empty()),
        },
        "models_size": models::total_size(&app),
        "total_ram": models::total_ram(),
        "gcal_last_sync": cfg.gcal_last_sync,
        "platform": if cfg!(target_os = "android") { "android" } else { "desktop" },
        "ai_enabled": cfg!(feature = "ai"),
        "data_dir": app.state::<AppState>().profile_dir(),
    }))
}

#[tauri::command]
async fn device_set_llm(state: State<'_, AppState>, llm: device::LlmConfig) -> Result<()> {
    state.device.update(|d| d.llm = llm)?;
    Ok(())
}

#[tauri::command]
async fn device_set_stt(state: State<'_, AppState>, stt: device::SttConfig) -> Result<()> {
    state.device.update(|d| d.stt = stt)?;
    Ok(())
}

// ---------------- Meetings ----------------
// A meeting's audio goes: recording (or import) -> attachment -> transcript
// (whisper, stt.rs) -> summary (llama, llm.rs). `meetings.status` follows:
// recording / importing / recorded / transcribing / transcribed /
// summarizing / done / error. Work on one meeting is registered in
// `AppState::ai_jobs` so two jobs never touch the same meeting at once.

/// The meeting is still there. Its audio is only ever stored onto an existing
/// meeting, or the attachment would belong to nothing.
fn meeting_exists(app: &AppHandle, id: i64) -> Result<bool> {
    app.state::<AppState>()
        .db
        .with(|c| Ok(db::get(c, "meetings", id)?.is_some()))
}

const NO_MEETING: &str = "이 회의는 이미 지워졌습니다";

/// Updates the given fields of meeting `id` and tells the screens
/// (`meeting-updated` event with the new row).
fn set_meeting(app: &AppHandle, id: i64, fields: Value) -> Result<Value> {
    let mut row = fields.as_object().cloned().unwrap_or_default();
    row.insert("id".into(), json!(id));
    let v = app
        .state::<AppState>()
        .db
        .write(|tx| db::upsert(tx, "meetings", &row))?;
    let _ = app.emit("meeting-updated", &v);
    Ok(v)
}

#[tauri::command]
/// Returns the recording's token; the chunks of this recording must carry it.
/// Starts recording into a staged file of meeting `id`; the audio itself
/// arrives through `meeting_rec_append`.
async fn meeting_rec_start(app: AppHandle, id: i64, profile_token: String) -> Result<String> {
    let _profile = hold(app.state::<AppState>().inner(), Some(&profile_token))?;
    let state = app.state::<AppState>();
    let path = stt::staged_path(&app, id);
    let before: Option<String> = state.db.with(|c| {
        Ok(db::get(c, "meetings", id)?.and_then(|m| m["status"].as_str().map(String::from)))
    })?;
    let token = {
        // Checked and opened under the jobs lock (job_start checks the other way
        // round under it too): a recording and a transcription / summary /
        // import of the same meeting never run at once, so neither can leave
        // the other's status behind.
        let jobs = state.ai_jobs.locked();
        if jobs.contains_key(&id) {
            return Err(Error::msg("받아쓰기·요약·가져오기가 끝난 뒤 녹음해 주세요"));
        }
        // Under the same lock a delete registers itself: once it is done the
        // row is gone and this refuses; while it runs, the check above does.
        if !meeting_exists(&app, id)? {
            return Err(Error::msg(NO_MEETING));
        }
        state.recorder.start(&path, id, before)?
    };
    set_meeting(
        &app,
        id,
        json!({ "status": "recording", "audio_path": path.to_string_lossy() }),
    )?;
    Ok(token)
}

/// Runs `f` (heavy CPU or file work) on a worker thread and waits for it
/// without blocking other commands. A worker that panicked becomes an error.
/// `f` may itself return a `Result`; the caller then gets one inside another.
/// Used by: `meeting_import`, `meeting_transcribe`, `meeting_summarize`,
/// `att_finish`, `att_export`, `model_import`.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| Error::msg(e.to_string()))
}

/// Bytes of a binary IPC call. Desktop webviews deliver a raw body; Android's
/// WebView has no custom-protocol IPC, so Tauri falls back to postMessage and the
/// body arrives as JSON: `{"b64": "..."}` from our frontend, or a number array.
/// Used by: `meeting_rec_append`, `att_chunk`.
fn body_bytes(request: &tauri::ipc::Request<'_>) -> Result<Vec<u8>> {
    use base64::Engine;
    match request.body() {
        tauri::ipc::InvokeBody::Raw(bytes) => Ok(bytes.clone()),
        tauri::ipc::InvokeBody::Json(Value::Object(o)) if o.get("b64").is_some() => {
            base64::engine::general_purpose::STANDARD
                .decode(o["b64"].as_str().unwrap_or(""))
                .map_err(|e| Error::msg(format!("잘못된 데이터: {e}")))
        }
        tauri::ipc::InvokeBody::Json(Value::Array(a)) => {
            Ok(a.iter().map(|v| v.as_u64().unwrap_or(0) as u8).collect())
        }
        _ => Err(Error::msg("파일 데이터 형식을 알 수 없습니다")),
    }
}

/// Raw body: little-endian i16 PCM at 16 kHz. Header `x-meeting-id`.
/// Header `x-rec-token`: the token from `meeting_rec_start`. Not async, so the
/// chunks are handled one after another in the order sent (see `chat_set_web`).
#[tauri::command]
fn meeting_rec_append(request: tauri::ipc::Request<'_>, state: State<'_, AppState>) -> Result<()> {
    // No profile lock: appends to the recording opened at start (see att_chunk).
    let id: i64 = request
        .headers()
        .get("x-meeting-id")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| Error::msg("x-meeting-id 누락"))?;
    let token = request
        .headers()
        .get("x-rec-token")
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| Error::msg("x-rec-token 누락"))?
        .to_string();
    state.recorder.append(id, &token, &body_bytes(&request)?)
}

/// Stops the recording and stores it as the meeting's audio attachment
/// (status "recorded"). An empty recording leaves the meeting as it was.
#[tauri::command]
async fn meeting_rec_stop(app: AppHandle, id: i64, profile_token: String) -> Result<Value> {
    let _profile = hold(app.state::<AppState>().inner(), Some(&profile_token))?;
    // Saving is work on the meeting until the file is its attachment: no
    // delete, import or new recording slips in once the recorder lets go.
    let _flag = job_start_inner(&app, id, true)?;
    let _job = JobGuard(&app, id);
    let stopped = app.state::<AppState>().recorder.stop(id)?;
    let staged = stopped.path.clone();
    if stopped.seconds <= 0.0 {
        // Nothing was recorded (e.g. the microphone never started): the
        // meeting keeps its previous recording, transcript and status.
        let _ = std::fs::remove_file(&staged);
        let m = app
            .state::<AppState>()
            .db
            .with(|c| db::get(c, "meetings", id))?
            .unwrap_or(Value::Null);
        if m["status"].as_str() != Some("recording") {
            // Changed meanwhile by something else: leave it as it is.
            return set_meeting(&app, id, json!({ "audio_path": null }));
        }
        return set_meeting(
            &app,
            id,
            json!({ "status": status_without_recording(&app, id, &m, stopped.before.as_deref())?, "audio_path": null }),
        );
    }
    if !meeting_exists(&app, id)? {
        let _ = std::fs::remove_file(&staged);
        return Err(Error::msg(NO_MEETING));
    }
    let name = format!("녹음 {}.wav", chrono::Local::now().format("%Y-%m-%d %H%M"));
    attachments::adopt_file(&app, &staged, "meetings", id, "audio", &name, "audio/wav")?;
    set_meeting(
        &app,
        id,
        json!({ "status": "recorded", "duration_sec": stopped.seconds, "audio_path": null }),
    )
}

/// Imports an audio file (any format stt.rs can decode) as the meeting's
/// recording, converted to 16 kHz WAV on a worker thread.
#[tauri::command]
async fn meeting_import(
    app: AppHandle,
    id: i64,
    path: String,
    profile_token: String,
) -> Result<Value> {
    let _profile = hold(app.state::<AppState>().inner(), Some(&profile_token))?;
    let dest = stt::staged_path(&app, id);
    let src = PathBuf::from(path);
    let src_name = src
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "녹음.wav".into());
    let d2 = dest.clone();
    let _flag = job_start(&app, id)?;
    let _job = JobGuard(&app, id);
    // A delete can't run while this job is registered; one done before is caught here.
    if !meeting_exists(&app, id)? {
        return Err(Error::msg(NO_MEETING));
    }
    set_meeting(&app, id, json!({ "status": "importing" }))?;
    let dur = blocking(move || stt::import_audio(&src, &d2)).await?;
    match dur {
        Ok(dur) => {
            let name = std::path::Path::new(&src_name)
                .with_extension("wav")
                .to_string_lossy()
                .to_string();
            attachments::adopt_file(&app, &dest, "meetings", id, "audio", &name, "audio/wav")?;
            set_meeting(
                &app,
                id,
                json!({ "status": "recorded", "duration_sec": dur, "audio_path": null, "error": null }),
            )
        }
        Err(e) => {
            // This import's own file; nothing else uses it.
            let _ = std::fs::remove_file(&dest);
            set_meeting(
                &app,
                id,
                json!({ "status": "error", "error": e.to_string() }),
            )?;
            Err(e)
        }
    }
}

/// The status to go back to after a recording that got no audio. The status
/// from before it is used if it describes a finished state; one that says work
/// is under way (left by a crash, say) is not brought back - the status then
/// follows what the meeting actually has.
fn status_without_recording(
    app: &AppHandle,
    id: i64,
    m: &Value,
    before: Option<&str>,
) -> Result<Option<String>> {
    if let Some(b) = before.filter(|b| matches!(*b, "recorded" | "transcribed" | "done" | "error"))
    {
        return Ok(Some(b.to_string()));
    }
    let has = |k: &str| m[k].as_str().is_some_and(|s| !s.trim().is_empty());
    Ok(if has("summary_md") {
        Some("done".into())
    } else if has("transcript_json") {
        Some("transcribed".into())
    } else if attachments::role_file(app, "meetings", id, "audio")?.is_some() {
        Some("recorded".into())
    } else {
        // Nothing yet: the table's default for a new meeting.
        Some("recording".into())
    })
}

/// Where a note goes back to that says a transcription or summary is under way
/// while no job runs (the app was killed during it), by what it has. `None`: it says something else.
fn status_after_dead_job(m: &Value) -> Option<&'static str> {
    if !matches!(m["status"].as_str(), Some("transcribing" | "summarizing")) {
        return None;
    }
    let has = |k: &str| m[k].as_str().is_some_and(|s| !s.trim().is_empty());
    Some(if has("summary_md") {
        "done"
    } else if has("transcript_json") {
        "transcribed"
    } else {
        "recorded"
    })
}

/// [`job_start_inner`] for any job other than a recording's own save.
fn job_start(app: &AppHandle, id: i64) -> Result<Arc<AtomicBool>> {
    job_start_inner(app, id, false)
}

/// Registers work on meeting `id`. While it is registered no recording starts,
/// no other job runs, the meeting can't be deleted and the profile can't be
/// switched. `while_recording`: the job is the recording's own save.
/// Returns the job's cancel flag (set by `meeting_cancel`, polled by the
/// worker). The caller must end the job with a `JobGuard` (dropped early with
/// `drop(guard)` where the job ends before the command does).
fn job_start_inner(app: &AppHandle, id: i64, while_recording: bool) -> Result<Arc<AtomicBool>> {
    let state = app.state::<AppState>();
    let mut jobs = state.ai_jobs.locked();
    if jobs.contains_key(&id) {
        return Err(Error::msg("이미 처리 중입니다"));
    }
    // See meeting_rec_start: checked under the same lock.
    if !while_recording && state.recorder.is_recording(id) {
        return Err(Error::msg(
            "녹음 중에는 할 수 없습니다. 녹음을 끝낸 뒤 다시 해 주세요.",
        ));
    }
    let flag = Arc::new(AtomicBool::new(false));
    jobs.insert(id, flag.clone());
    Ok(flag)
}

/// Unregisters the job of meeting `id`. Used by: `JobGuard`.
fn job_end(app: &AppHandle, id: i64) {
    app.state::<AppState>().ai_jobs.locked().remove(&id);
}

/// Ends the job of a meeting when dropped (every return path).
/// `Drop` is Rust's destructor: it runs when the value goes out of scope,
/// also on an early `return` or `?` - like a `finally:` block.
struct JobGuard<'a>(&'a AppHandle, i64);
impl Drop for JobGuard<'_> {
    fn drop(&mut self) {
        job_end(self.0, self.1);
    }
}

/// Asks a running transcription / summary of meeting `id` to stop (it checks
/// the flag and ends with an error). With no job running, a status left behind
/// by one is set back, or the note could never be recorded or summarized again.
#[tauri::command]
async fn meeting_cancel(app: AppHandle, id: i64, profile_token: String) -> Result<()> {
    // Only the screen of the profile the job runs in may stop it (ids alone could match).
    let _profile = hold(app.state::<AppState>().inner(), Some(&profile_token))?;
    if let Some(f) = app.state::<AppState>().ai_jobs.locked().get(&id) {
        f.store(true, Ordering::SeqCst);
        return Ok(());
    }
    // Read and written in one transaction: a job storing its result right now is not overwritten.
    let row = app.state::<AppState>().db.write(|tx| {
        let m = db::get(tx, "meetings", id)?.unwrap_or(Value::Null);
        let Some(status) = status_after_dead_job(&m) else {
            return Ok(None);
        };
        let fields = json!({ "id": id, "status": status });
        match fields.as_object() {
            Some(f) => db::upsert(tx, "meetings", f).map(Some),
            None => Ok(None),
        }
    })?;
    if let Some(v) = row {
        let _ = app.emit("meeting-updated", &v);
    }
    Ok(())
}

/// Transcribes the meeting's recording with the chosen whisper model, on a
/// worker thread; stores the segments as `transcript_json`.
#[tauri::command]
async fn meeting_transcribe(app: AppHandle, id: i64, profile_token: String) -> Result<Value> {
    let _profile = hold(app.state::<AppState>().inner(), Some(&profile_token))?;
    let cfg = app.state::<AppState>().device.get().stt;
    // The recording is an attachment; it may live only on another device if it
    // was larger than the sync limit (or excluded from sync).
    let wav = match attachments::role_file(&app, "meetings", id, "audio")? {
        Some(p) => p,
        None if stt::audio_path(&app, id).exists() => stt::audio_path(&app, id),
        None => {
            return Err(Error::msg(
                "녹음 파일이 이 기기에 없습니다 (동기화되지 않음)",
            ))
        }
    };
    let model = models::path_of(&app, models::Kind::Stt, &cfg.model_file()).ok_or_else(|| {
        Error::msg("음성 인식 모델이 없습니다. 설정 › AI 모델에서 내려받고 선택하세요")
    })?;
    // The guard ends the job on every early return (an error from the
    // `set_meeting` below included); on the normal path it is dropped as soon
    // as the work is done, before the result is stored, as before.
    let cancel = job_start(&app, id)?;
    let job = JobGuard(&app, id);
    set_meeting(&app, id, json!({ "status": "transcribing", "error": null }))?;
    let app2 = app.clone();
    let lang = if cfg.language == "auto" {
        "auto".to_string()
    } else {
        cfg.language.clone()
    };
    let res = blocking(move || {
        free_chat_models();
        stt::transcribe(&app2, id, &wav, &model, &lang, cfg.threads, &cancel)
    })
    .await;
    drop(job);
    match res.and_then(|r| r) {
        Ok(segs) => set_meeting(
            &app,
            id,
            json!({ "status": "transcribed", "transcript_json": serde_json::to_string(&segs)? }),
        ),
        Err(e) => {
            set_meeting(
                &app,
                id,
                json!({ "status": "recorded", "error": e.to_string() }),
            )?;
            Err(e)
        }
    }
}

/// Lets go of the models the chatbot keeps loaded after an answer, before
/// other work that needs the memory (on a phone the app is killed when both
/// do not fit). May wait for one that is loading: on a worker thread only.
fn free_chat_models() {
    #[cfg(feature = "ai")]
    {
        chat::release_unused();
        embed::release(std::time::Duration::ZERO);
    }
}

/// Summarizes the transcript with the chosen local LLM, on a worker thread;
/// stores Markdown as `summary_md`. On failure the status goes back.
#[tauri::command]
async fn meeting_summarize(app: AppHandle, id: i64, profile_token: String) -> Result<Value> {
    let _profile = hold(app.state::<AppState>().inner(), Some(&profile_token))?;
    let state = app.state::<AppState>();
    let m = state
        .db
        .with(|c| db::get(c, "meetings", id))?
        .ok_or_else(|| Error::msg("회의가 없습니다"))?;
    let segs: Vec<stt::Segment> = m["transcript_json"]
        .as_str()
        .and_then(|s| serde_json::from_str::<Vec<Value>>(s).ok())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|v| {
            Some(stt::Segment {
                start: v["start"].as_f64()?,
                end: v["end"].as_f64().unwrap_or(0.0),
                text: v["text"].as_str()?.to_string(),
            })
        })
        .collect();
    let cfg = state.device.get();
    let model = models::path_of(&app, models::Kind::Llm, &cfg.llm.model).ok_or_else(|| {
        Error::msg("요약 모델이 없습니다. 설정 › AI 모델에서 내려받고 선택하세요")
    })?;
    let prev_status = m["status"].as_str().unwrap_or("transcribed").to_string();
    // Ended by the guard on every path, as in `meeting_transcribe`.
    let cancel = job_start(&app, id)?;
    let job = JobGuard(&app, id);
    set_meeting(&app, id, json!({ "status": "summarizing", "error": null }))?;
    let title = m["title"].as_str().unwrap_or("회의").to_string();
    let app2 = app.clone();
    let threads = cfg.stt.threads;
    let res = blocking(move || {
        free_chat_models();
        llm::summarize(&app2, id, &model, threads, &title, &segs, &cancel)
    })
    .await;
    drop(job);
    match res.and_then(|r| r) {
        Ok(md) => set_meeting(&app, id, json!({ "status": "done", "summary_md": md })),
        Err(e) => {
            let back = if prev_status == "done" {
                "done"
            } else {
                "transcribed"
            };
            set_meeting(&app, id, json!({ "status": back, "error": e.to_string() }))?;
            Err(e)
        }
    }
}

// ---------------- Chatbot ----------------
// The assistant (chat.rs): conversations are stored per profile.

#[tauri::command]
async fn chat_sessions(app: AppHandle, profile_token: String) -> Result<Value> {
    let _profile = hold(app.state::<AppState>().inner(), Some(&profile_token))?;
    chat::sessions(&app)
}

#[tauri::command]
async fn chat_messages(app: AppHandle, session: i64, profile_token: String) -> Result<Value> {
    let _profile = hold(app.state::<AppState>().inner(), Some(&profile_token))?;
    chat::messages(&app, session)
}

/// Sends a user message (to `session`, or a new one) and returns the answer;
/// `web` allows web search. `client_now` (RFC 3339 with the UTC offset) and
/// `client_tz` (IANA zone name) are the device's local time and zone, for
/// "today" and "now" in the answer; an older frontend sends neither.
#[tauri::command]
async fn chat_send(
    app: AppHandle,
    session: Option<i64>,
    text: String,
    web: bool,
    profile_token: String,
    client_now: Option<String>,
    client_tz: Option<String>,
) -> Result<Value> {
    // Held for the whole answer: it reads this profile's records and saves
    // into its conversations. A profile switch stops the answer first.
    let _profile = hold(app.state::<AppState>().inner(), Some(&profile_token))?;
    let clock = chat::Clock::from_client(client_now.as_deref(), client_tz.as_deref());
    chat::send(&app, session, text, web, clock).await
}

/// The 🌐 switch, also for an answer already being made.
/// Not async: commands like this run one after another in the order they
/// were sent, so fast clicks end in the state of the last click.
#[tauri::command]
fn chat_set_web(on: bool) -> bool {
    chat::set_web(on);
    on
}

/// Stops the answer being made.
#[tauri::command]
async fn chat_cancel() {
    chat::cancel();
}

#[tauri::command]
async fn chat_rename(
    app: AppHandle,
    session: i64,
    title: String,
    profile_token: String,
) -> Result<()> {
    let _profile = hold(app.state::<AppState>().inner(), Some(&profile_token))?;
    chat::rename(&app, session, &title)
}

#[tauri::command]
async fn chat_delete(app: AppHandle, session: i64, profile_token: String) -> Result<()> {
    let _profile = hold(app.state::<AppState>().inner(), Some(&profile_token))?;
    chat::delete(&app, session)
}

/// Deletes a meeting with its recording and attachments.
#[tauri::command]
async fn meeting_delete(app: AppHandle, id: i64, profile_token: String) -> Result<()> {
    let _profile = hold(app.state::<AppState>().inner(), Some(&profile_token))?;
    // Not while it records or other work runs on it, and nothing starts on it
    // while it is being deleted: they would write into a meeting that is gone.
    let _flag = job_start(&app, id)
        .map_err(|_| Error::msg("녹음·받아쓰기·요약·가져오기가 끝난 뒤 지워 주세요"))?;
    let _job = JobGuard(&app, id);
    let _ = std::fs::remove_file(stt::audio_path(&app, id));
    app.state::<AppState>()
        .db
        .write(|tx| db::delete(tx, "meetings", id))?;
    attachments::gc_local(&app)?;
    Ok(())
}

// ---------------- Attachments ----------------
// Files attached to records (attachments.rs). The bytes are stored once per
// content hash in the profile's `files/` folder; an upload from the screen is
// att_begin -> att_chunk (repeated) -> att_finish.

#[tauri::command]
async fn att_list(
    app: AppHandle,
    owner_table: String,
    owner_id: i64,
    profile_token: String,
) -> Result<Vec<attachments::AttachmentView>> {
    let _profile = hold(app.state::<AppState>().inner(), Some(&profile_token))?;
    attachments::list(&app, &owner_table, owner_id)
}

/// Opens an upload for a new attachment of (`owner_table`, `owner_id`);
/// returns its token.
#[tauri::command]
async fn att_begin(
    app: AppHandle,
    owner_table: String,
    owner_id: i64,
    name: String,
    mime: Option<String>,
    profile_token: String,
) -> Result<String> {
    let _profile = hold(app.state::<AppState>().inner(), Some(&profile_token))?;
    attachments::begin(&app, &owner_table, owner_id, &name, mime)
}

/// Raw body = next chunk of the file. Header `x-upload` = token from att_begin.
#[tauri::command]
fn att_chunk(app: AppHandle, request: tauri::ipc::Request<'_>) -> Result<()> {
    // No profile lock: a chunk only adds to the upload opened by att_begin, and a
    // switch is refused while one is open - so a tried switch never drops one.
    let token = request
        .headers()
        .get("x-upload")
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| Error::msg("x-upload 누락"))?
        .to_string();
    attachments::chunk(&app, &token, &body_bytes(&request)?)
}

/// Completes the upload (hashing and storing the file, on a worker thread)
/// and returns the new attachment row.
#[tauri::command]
async fn att_finish(app: AppHandle, token: String, profile_token: String) -> Result<Value> {
    let _profile = hold(app.state::<AppState>().inner(), Some(&profile_token))?;
    let app2 = app.clone();
    blocking(move || attachments::finish(&app2, &token)).await?
}

#[tauri::command]
async fn att_cancel(app: AppHandle, token: String) {
    attachments::cancel(&app, &token)
}

/// Deletes an attachment row; its file goes once nothing else references it.
#[tauri::command]
async fn att_delete(app: AppHandle, id: i64, profile_token: String) -> Result<()> {
    let _profile = hold(app.state::<AppState>().inner(), Some(&profile_token))?;
    app.state::<AppState>()
        .db
        .write(|tx| db::delete(tx, "attachments", id))?;
    attachments::gc_local(&app)?;
    Ok(())
}

/// The attachment row `id`, its stored file on this device, and its name as a
/// file name (characters Windows forbids in names become `_`). Errors when the
/// row is gone or its file is not on this device.
/// Used by: `att_export`, `att_open`.
fn attachment_source(app: &AppHandle, id: i64) -> Result<(Value, PathBuf, String)> {
    let row = app
        .state::<AppState>()
        .db
        .with(|c| db::get(c, "attachments", id))?
        .ok_or_else(|| Error::msg("첨부 파일이 없습니다"))?;
    let src = attachments::local_path(app, row["sha256"].as_str().unwrap_or(""));
    if !src.exists() {
        return Err(Error::msg("이 기기에 파일이 없습니다 (동기화되지 않음)"));
    }
    let name: String = row["name"]
        .as_str()
        .unwrap_or("file")
        .chars()
        .map(|c| if r#"/\:*?"<>|"#.contains(c) { '_' } else { c })
        .collect();
    Ok((row, src, name))
}

/// Saves a copy of an attachment where the user can find it: to `dest` (the
/// path picked in the save dialog, desktop) or to the phone's Download folder.
/// With `open` the saved copy is then opened in the system's default app (a
/// phone without a default asks which one). Returns where it was saved.
#[tauri::command]
async fn att_export(
    app: AppHandle,
    id: i64,
    dest: Option<String>,
    open: bool,
    profile_token: String,
) -> Result<String> {
    // The profile is held only while the file is looked up: the phone may ask
    // for a permission or a place, and a profile switch must not wait for that.
    let (row, src, name) = {
        let _profile = hold(app.state::<AppState>().inner(), Some(&profile_token))?;
        attachment_source(&app, id)?
    };
    blocking(move || match dest {
        Some(d) => {
            std::fs::copy(&src, &d)?;
            if open {
                tauri_plugin_opener::open_path(&d, None::<&str>)
                    .map_err(|e| Error::msg(format!("저장했지만 열지 못했습니다 ({d}): {e}")))?;
            }
            Ok(d)
        }
        None => mobile::save_to_downloads(
            &app,
            &src,
            &name,
            row["mime"].as_str().unwrap_or("application/octet-stream"),
            open,
        ),
    })
    .await?
}

/// Opens an attachment with the system's default app. Stored files are named by
/// hash, so a copy with the real name (and extension) is opened instead
/// (in the cache folder; characters Windows forbids in names become `_`).
#[tauri::command]
async fn att_open(app: AppHandle, id: i64, profile_token: String) -> Result<()> {
    let _profile = hold(app.state::<AppState>().inner(), Some(&profile_token))?;
    let (_, src, name) = attachment_source(&app, id)?;
    let dir = app
        .state::<AppState>()
        .cache_dir
        .join("open")
        .join(id.to_string());
    std::fs::create_dir_all(&dir)?;
    let dest = dir.join(name);
    std::fs::copy(&src, &dest)?;
    tauri_plugin_opener::open_path(dest, None::<&str>).map_err(|e| Error::msg(e.to_string()))
}

/// Totals for the storage settings (counts and sizes of attachments).
#[tauri::command]
async fn att_summary(app: AppHandle, profile_token: String) -> Result<Value> {
    let _profile = hold(app.state::<AppState>().inner(), Some(&profile_token))?;
    attachments::summary(&app)
}

/// Sets the size limit (MB) above which attachments are not synced by default.
#[tauri::command]
async fn att_set_limit(app: AppHandle, mb: f64, profile_token: String) -> Result<()> {
    let _profile = hold(app.state::<AppState>().inner(), Some(&profile_token))?;
    attachments::set_limit_mb(&app, mb)
}

/// Syncs the DB first (so the file list is current), then only the files that differ.
#[tauri::command]
async fn files_sync(app: AppHandle, profile_token: String) -> Result<Value> {
    let _profile = hold(app.state::<AppState>().inner(), Some(&profile_token))?;
    if let sync::Outcome::NeedsChoice { .. } =
        sync::reconcile(&app, sync::Mode::Full, true, None).await?
    {
        return Err(Error::msg("먼저 동기화 충돌에서 우선할 쪽을 골라 주세요"));
    }
    attachments::sync_files(&app).await
}

// ---------------- AI models ----------------
// Model files (whisper / llama) are shared by all profiles; see models.rs.
// These take no profile token for that reason.
#[tauri::command]
async fn models_list(app: AppHandle) -> Vec<models::ModelInfo> {
    models::list(&app)
}

/// Downloads (or resumes) a model: a catalogue `file`, or a custom `url`.
#[tauri::command]
async fn model_download(
    app: AppHandle,
    kind: models::Kind,
    file: Option<String>,
    url: Option<String>,
) -> Result<String> {
    models::download(&app, kind, file, url).await
}

#[tauri::command]
async fn model_cancel(app: AppHandle, file: String) {
    models::cancel_download(&app, &file)
}

#[tauri::command]
async fn model_delete(app: AppHandle, kind: models::Kind, file: String) -> Result<()> {
    let (app2, name) = (app.clone(), file.clone());
    blocking(move || {
        let_go_of_model(&app2, kind, &name)?;
        models::delete(&app2, kind, &name)
    })
    .await??;
    // Forget the selection if the chosen model was removed.
    app.state::<AppState>().device.update(|d| match kind {
        models::Kind::Stt if d.stt.model_file() == file => d.stt.model.clear(),
        models::Kind::Llm if d.llm.model == file => d.llm.model.clear(),
        _ => {}
    })?;
    Ok(())
}

/// A loaded model holds its file open: lets it go before the file is
/// deleted or replaced.
fn let_go_of_model(app: &AppHandle, kind: models::Kind, file: &str) -> Result<()> {
    #[cfg(feature = "ai")]
    match kind {
        models::Kind::Embed => embed::release(std::time::Duration::ZERO),
        models::Kind::Llm => {
            if let Some(p) = models::path_of(app, kind, file) {
                chat::release_model(app, &p)?;
            }
        }
        models::Kind::Stt => {}
    }
    #[cfg(not(feature = "ai"))]
    let _ = (app, kind, file);
    Ok(())
}

/// Copies a model file the user picked into the models folder (worker thread).
#[tauri::command]
async fn model_import(app: AppHandle, kind: models::Kind, path: String) -> Result<String> {
    let app2 = app.clone();
    blocking(move || {
        let src = std::path::Path::new(&path);
        if let Some(name) = src.file_name() {
            let_go_of_model(&app2, kind, &name.to_string_lossy())?;
        }
        models::import(&app2, kind, src)
    })
    .await?
}

// ---------------- App lifecycle ----------------

/// In the background (the caller does not wait): auto-load from Drive, import
/// Android notifications, refresh the Google profile picture. Errors are
/// reported (`sync-error` event) or logged, never returned.
/// Used by: `run` (start), `after_switch`, Android resume.
fn spawn_auto_load(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(e) = sync::auto_load(&app).await {
            if !google::is_stale_session_error(&app, &e) {
                let _ = app.emit("sync-error", format!("자동 로드 실패: {e}"));
            }
        }
        if let Err(e) = notif_sync_inner(&app) {
            eprintln!("notif sync: {e}");
        }
        if let Err(e) = google::refresh_picture(&app).await {
            eprintln!("profile picture: {e}");
        }
    });
}

/// The profile being left has edits not on Drive yet: back them up first
/// (auto backup on), or they would wait until the next time that profile is
/// opened. Bounded: offline or slow, the switch goes ahead and the edits stay
/// on this device for the next backup.
async fn backup_before_leaving(app: &AppHandle) -> Result<()> {
    let state = app.state::<AppState>();
    let cfg = state.device.get();
    if !(cfg.auto_backup && sync::logged_in(app)) {
        return Ok(());
    }
    // A file sync moving files right now: its files must not be left behind
    // half way (and the switch would be refused once it holds the profile).
    if state.file_sync.busy() {
        return Err(Error::msg(
            "첨부 파일을 드라이브와 주고받는 중입니다. 끝난 뒤 다시 계정을 바꿔 주세요.",
        ));
    }
    // Nothing new in the DB nor in the conversations (their own file).
    let db_new = cfg.synced_local_modified != state.db.last_modified().ok();
    let chat_new = chat_sync::unsynced(&state.profile_dir());
    if !db_new && !chat_new {
        return Ok(());
    }
    let _ = app.emit("switch-backup", ());
    if db_new && !db_and_files_before_leaving(app).await {
        // The DB backup timed out (a stuck network): the conversations wait
        // for the next backup too. After a DB error they are still tried
        // below, as their own file may go up when the DB's could not.
        return Ok(());
    }
    // The conversations last, on a clock of their own: a slow transfer of
    // theirs never cuts the DB backup or the files above short.
    if chat_new {
        match tokio::time::timeout(std::time::Duration::from_secs(20), sync::backup_chat(app)).await
        {
            Ok(Ok(())) => {}
            Ok(Err(e)) => eprintln!("chats before switch: {e}"),
            Err(_) => eprintln!("chats before switch: timed out"),
        }
    }
    Ok(())
}

/// The DB part of `backup_before_leaving`, then the profile's new files.
/// False only when the DB backup timed out.
async fn db_and_files_before_leaving(app: &AppHandle) -> bool {
    match tokio::time::timeout(std::time::Duration::from_secs(20), sync::backup_db(app)).await {
        Ok(Ok(true)) => {}
        Ok(Ok(false)) => return true,
        Ok(Err(e)) => {
            eprintln!("backup before switch: {e}");
            return true;
        }
        Err(_) => {
            eprintln!("backup before switch: timed out");
            return false;
        }
    }
    // The profile's new files: nothing uploads them once it is no longer in
    // use, so the switch waits for them (a failed file is retried when the
    // profile is used again; the limit only guards against a stuck network).
    match tokio::time::timeout(
        std::time::Duration::from_secs(30 * 60),
        attachments::upload_files_before_exit(app),
    )
    .await
    {
        Ok(Ok(_)) => {}
        Ok(Err(e)) => eprintln!("files before switch: {e}"),
        Err(_) => eprintln!("files before switch: timed out"),
    }
    true
}

/// Everything is stored (or the user gave it up): backs up to Drive when
/// something changed, then ends the app. The window goes away at once and the
/// backup finishes out of sight. Opened again meanwhile (`closing` is false,
/// see single_instance), the app stays.
async fn finish_close(window: tauri::Window, round: u64) {
    let app = window.app_handle().clone();
    let state = app.state::<AppState>();
    // A file still being added from the screen finishes first, so its record
    // is in the DB (bounded: a stalled one is dropped like any cut-off upload).
    if state.uploads.busy() {
        let _ = window.hide();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(120);
        while state.uploads.busy() && std::time::Instant::now() < until {
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
    }
    if !state.still_closing(round) {
        return;
    }
    let cfg = state.device.get();
    // Also when nothing changed but a file sync is moving files right
    // now: quitting would cut its upload off.
    // Or a file being added from the screen: its record is written
    // when it finishes, after which the DB must still go up.
    // Or only the conversations changed (their own file, chat_sync.rs).
    let syncing_files = state.file_sync.busy() || state.uploads.busy();
    let needs = cfg.auto_backup
        && sync::logged_in(&app)
        && (cfg.synced_local_modified != state.db.last_modified().ok()
            || syncing_files
            || chat_sync::unsynced(&state.profile_dir()));
    if !needs {
        app.exit(0);
        return;
    }
    let _ = window.hide();
    // The window is gone already: large files get time to finish,
    // and a file sync already running is let finish before exit.
    let r = tokio::time::timeout(std::time::Duration::from_secs(30 * 60), async {
        // Files only when the DB went up cleanly (no conflict
        // waiting, Drive not newer), as in every backup.
        let r = async {
            let files_ok = sync::backup_db(&app).await?;
            if files_ok {
                attachments::upload_files_before_exit(&app).await?;
            }
            Ok::<bool, Error>(files_ok)
        }
        .await;
        // The conversations last, whatever the DB's result was.
        if let Err(e) = sync::backup_chat(&app).await {
            eprintln!("chat backup on close: {e}");
        }
        r
    })
    .await;
    if !matches!(r, Ok(Ok(_))) {
        eprintln!(
            "auto backup on close failed: {:?}",
            r.map(|x| x.map_err(|e| e.to_string()))
        );
    }
    // Unless the app was opened again meanwhile (see single_instance).
    if state.still_closing(round) {
        app.exit(0);
    }
}

/// Whether the window may show `url`: the app's own page, or the dev server in
/// `npm run dev` (`dev_url`, whose port and host differ from run to run).
fn own_page(url: &tauri::Url, dev_url: Option<&tauri::Url>) -> bool {
    // Windows and Android serve the app from http://tauri.localhost.
    matches!(url.scheme(), "tauri" | "about")
        || url.host_str() == Some("tauri.localhost")
        || dev_url.is_some_and(|d| d.origin() == url.origin())
}

/// Keeps the window on the app: on Android a link that opens a new window would
/// replace the app with that site, along with everything not saved yet.
fn nav_guard<R: tauri::Runtime>() -> tauri::plugin::TauriPlugin<R> {
    tauri::plugin::Builder::new("nav-guard")
        .on_navigation(|webview, url| {
            let dev_url = webview.config().build.dev_url.as_ref();
            own_page(url, dev_url.filter(|_| tauri::is_dev()))
        })
        .build()
}

/// The data in `dir` could not be opened: says so and ends the app. Without
/// this the app just would not appear (a release build has no console), and
/// deleting the folder would look like the way out.
/// Called in `setup`, before anything else runs (like the box of `reset::finish`).
#[cfg(desktop)]
fn quit_unopened(app: &AppHandle, dir: &std::path::Path, why: &str) -> ! {
    use tauri_plugin_dialog::{DialogExt, MessageDialogKind};
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.hide();
    }
    app.dialog()
        .message(format!(
            "저장된 내용을 열지 못해 앱을 시작할 수 없습니다.\n\n{why}\n\n폴더: {}\n\n이 폴더를 지우지 마세요. 드라이브 백업이나 폴더 안의 live.db.before-load에 이전 내용이 남아 있을 수 있습니다. 다른 프로그램이 파일을 쓰고 있거나 저장 공간이 부족하지 않은지 확인한 뒤 앱을 다시 열어 주세요.",
            dir.display()
        ))
        .title("Self Manager")
        .kind(MessageDialogKind::Error)
        .blocking_show();
    std::process::exit(1)
}

/// What was opened at start, or the end of the app (`quit_unopened`; on Android
/// the error ends the start by itself).
fn opened_or_quit<T>(
    app: &AppHandle,
    dir: &std::path::Path,
    opened: Result<T>,
) -> std::result::Result<T, Box<dyn std::error::Error>> {
    match opened {
        Ok(t) => Ok(t),
        #[cfg(desktop)]
        Err(e) => quit_unopened(app, dir, &e.to_string()),
        #[cfg(not(desktop))]
        Err(e) => {
            let _ = (app, dir);
            Err(e.to_string().into())
        }
    }
}

/// Builds and runs the app (main.rs on desktop; the Android entry point on
/// mobile). Registers plugins, opens the active profile in `setup`, hooks the
/// window events, lists every command, then runs until the app exits.
/// Tauri's builder is chained: each `.plugin(..)` / `.setup(..)` returns the
/// builder again.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default();
    // Must be the first plugin: a second launch hands over to the running app
    // (its window comes to the front) and exits before touching any data.
    #[cfg(desktop)]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
        // Opened again while the closed window was still backing up: stay open.
        if let Some(state) = app.try_state::<AppState>() {
            state.closing.store(false, Ordering::SeqCst);
            state.close_round.fetch_add(1, Ordering::SeqCst);
        }
        // The screen is covered while it closes: usable again.
        let _ = app.emit("close-cancelled", ());
        if let Some(w) = app.get_webview_window("main") {
            let _ = w.unminimize();
            let _ = w.show();
            let _ = w.set_focus();
        }
    }));
    let app = builder
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(mobile::init())
        .plugin(nav_guard())
        // Runs once at start, before the window loads the frontend.
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            let cache_dir = app.path().app_cache_dir()?;
            std::fs::create_dir_all(&data_dir)?;
            std::fs::create_dir_all(&cache_dir)?;
            // The profile used last; a profile folder that can't be opened falls
            // back to the default one rather than not starting at all.
            let mut registry = opened_or_quit(
                app.handle(),
                &data_dir,
                device::patiently(|| profiles::load(&data_dir)),
            )?;
            let mut profile_dir = profiles::dir_of(&data_dir, &registry.active);
            let opened = match std::fs::create_dir_all(&profile_dir)
                .map_err(error::Error::from)
                .and_then(|_| db::Db::open(profile_dir.join("live.db")))
            {
                Err(_) if registry.active != profiles::DEFAULT_ID => {
                    registry.active = profiles::DEFAULT_ID.into();
                    profile_dir = data_dir.clone();
                    db::Db::open(profile_dir.join("live.db"))
                }
                opened => opened,
            };
            let db = opened_or_quit(app.handle(), &profile_dir, opened)?;
            let device = opened_or_quit(
                app.handle(),
                &profile_dir,
                device::patiently(|| device::Device::load(profile_dir.join("device.json"))),
            )?;
            // Long overall timeout for big downloads (models, files); short connect timeout.
            let http = reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(600))
                .connect_timeout(std::time::Duration::from_secs(15))
                .build()?;
            app.manage(AppState {
                db,
                device,
                http,
                profiles: Mutex::new(registry),
                profile_root: std::sync::RwLock::new(profile_dir),
                profile_lock: tokio::sync::RwLock::new(()),
                data_dir,
                cache_dir,
                recorder: stt::Recorder::default(),
                downloads: models::Downloads::default(),
                uploads: attachments::Uploads::default(),
                file_sync: attachments::FileSync::default(),
                sync_lock: tokio::sync::Mutex::new(()),
                ai_jobs: Mutex::new(HashMap::new()),
                closing: AtomicBool::new(false),
                close_round: AtomicU64::new(0),
                close_reply: Mutex::new(None),
            });
            #[cfg(desktop)]
            calendar::spawn_reminder_loop(app.handle().clone());
            // Files left behind by records deleted while offline / not logged in.
            attachments::clear_stale_uploads(app.handle());
            profiles::clear_removed(&app.state::<AppState>().data_dir);
            sync::clear_stale_copies(&app.state::<AppState>().cache_dir);
            let _ = attachments::gc_local(app.handle());
            spawn_auto_load(app.handle());
            Ok(())
        })
        .on_window_event(|window, event| match event {
            // Desktop: when the window's X is pressed, the screen first saves what
            // is still being typed, then changes are backed up to Drive. The
            // window goes away at once and the backup finishes out of sight.
            tauri::WindowEvent::CloseRequested { api, .. } => {
                // Always: closing at once would cut off the save or the backup.
                // The app exits by itself (see finish_close).
                api.prevent_close();
                if window
                    .state::<AppState>()
                    .closing
                    .swap(true, Ordering::SeqCst)
                {
                    return;
                }
                let window = window.clone();
                tauri::async_runtime::spawn(async move {
                    let round = window
                        .state::<AppState>()
                        .close_round
                        .load(Ordering::SeqCst);
                    match save_before_close(&window, round).await {
                        Some(true) => finish_close(window, round).await,
                        Some(false) => {
                            let state = window.state::<AppState>();
                            if state.still_closing(round) {
                                state.closing.store(false, Ordering::SeqCst);
                            }
                        }
                        None => {}
                    }
                });
            }
            // Android: onPause → back up; onResume → load + import notifications.
            #[cfg(mobile)]
            tauri::WindowEvent::Suspended => {
                let app = window.app_handle().clone();
                tauri::async_runtime::spawn(async move {
                    if let Err(e) = sync::auto_backup(&app).await {
                        eprintln!("auto backup on suspend failed: {e}");
                    }
                });
            }
            #[cfg(mobile)]
            tauri::WindowEvent::Resumed => spawn_auto_load(window.app_handle()),
            _ => {}
        })
        // Every command the frontend may `invoke`; one missing here is unknown to it.
        .invoke_handler(tauri::generate_handler![
            db_list,
            db_get,
            db_upsert,
            work_move,
            db_delete,
            db_bulk,
            expense_dashboard,
            subscription_schedule,
            daily_view,
            notif_add_typed,
            db_stats,
            notif_suggest,
            notif_register,
            notif_resort,
            notif_sync,
            native_call,
            sync_status,
            sync_manual_save,
            sync_load_manual,
            sync_drive_backup,
            sync_drive_load,
            sync_set_auto,
            profile_list,
            profile_switch,
            close_ready,
            profile_add,
            profile_remove,
            reset_preview,
            app_reset,
            google_login,
            google_logout,
            gcal_sync,
            event_delete,
            device_settings,
            device_set_llm,
            device_set_stt,
            meeting_rec_start,
            meeting_rec_append,
            meeting_rec_stop,
            meeting_import,
            meeting_transcribe,
            meeting_summarize,
            chat_sessions,
            chat_messages,
            chat_send,
            chat_cancel,
            chat_set_web,
            chat_rename,
            chat_delete,
            meeting_delete,
            meeting_cancel,
            sync_now,
            models_list,
            model_download,
            model_cancel,
            model_delete,
            model_import,
            att_list,
            att_begin,
            att_chunk,
            att_finish,
            att_cancel,
            att_delete,
            att_open,
            att_export,
            att_summary,
            att_set_limit,
            files_sync,
        ])
        .build(tauri::generate_context!())
        .unwrap_or_else(|e| {
            eprintln!("error while building tauri application: {e}");
            std::process::exit(1);
        });
    // A reset the user confirmed: before the window, whose WebView keeps files
    // open, and before `setup` opens the data.
    #[cfg(desktop)]
    if !reset::finish(app.handle()) {
        return;
    }
    app.run(|_, _| {});
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_left_by_a_killed_job_goes_back_to_what_it_has() {
        let at = |status: &str, transcript: &str, summary: &str| {
            status_after_dead_job(
                &json!({ "status": status, "transcript_json": transcript, "summary_md": summary }),
            )
        };
        assert_eq!(at("summarizing", "[1]", ""), Some("transcribed"));
        assert_eq!(at("summarizing", "[1]", "회의록"), Some("done"));
        assert_eq!(at("transcribing", "", ""), Some("recorded"));
        // Any other status is not this job's.
        for s in [
            "recording",
            "importing",
            "recorded",
            "transcribed",
            "done",
            "error",
        ] {
            assert_eq!(at(s, "[1]", "회의록"), None);
        }
        assert_eq!(status_after_dead_job(&Value::Null), None);
    }

    #[test]
    fn window_stays_on_the_app() {
        let url = |s: &str| tauri::Url::parse(s).unwrap();
        let ok = |s: &str| own_page(&url(s), None);
        // The start page, and a reload after a profile switch.
        assert!(ok("http://tauri.localhost/"));
        assert!(ok("http://tauri.localhost/#/settings#sync"));
        assert!(ok("tauri://localhost/"));
        assert!(ok("about:blank"));
        // A site, an attachment's address, a name that only looks like the app's.
        assert!(!ok("https://example.com/"));
        assert!(!ok("http://asset.localhost/C%3A%5Ca.png"));
        assert!(!ok("http://tauri.localhost.example.com/"));
        assert!(!ok("https://example.com/tauri.localhost"));
        assert!(!ok("file:///etc/hosts"));
        assert!(!ok("http://localhost:1420/"));
    }

    #[test]
    fn dev_server_is_the_app_in_dev() {
        let url = |s: &str| tauri::Url::parse(s).unwrap();
        for (dev, page) in [
            ("http://localhost:1422", "http://localhost:1422/#/diary"),
            ("http://192.168.0.5:1420/", "http://192.168.0.5:1420/"),
        ] {
            assert!(own_page(&url(page), Some(&url(dev))));
            assert!(!own_page(&url("https://example.com/"), Some(&url(dev))));
        }
        let dev = url("http://localhost:1420");
        assert!(!own_page(&url("http://localhost:3000/"), Some(&dev)));
    }
}
