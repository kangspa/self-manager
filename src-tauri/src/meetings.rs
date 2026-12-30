//! The meeting (AI note) commands: record, import, transcribe, summarize, delete.
//!
//! A meeting's audio goes: recording (or import) -> attachment -> transcript
//! (whisper, stt.rs) -> summary (llama, llm.rs). `meetings.status` follows:
//! recording / importing / recorded / transcribing / transcribed /
//! summarizing / done / error. Work on one meeting is registered in
//! `AppState::ai_jobs` so two jobs never touch the same meeting at once.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serde_json::{json, Map, Value};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::error::{Error, Result};
use crate::{
    attachments, blocking, body_bytes, db, hold, llm, mobile, models, opened, stt, AppState,
    LockExt,
};

/// The meeting is still there. Its audio is only ever stored onto an existing
/// meeting, or the attachment would belong to nothing.
fn meeting_exists(app: &AppHandle, id: i64) -> Result<bool> {
    app.state::<AppState>()
        .db
        .with(|c| Ok(db::get(c, "meetings", id)?.is_some()))
}

const NO_MEETING: &str = "이 회의는 이미 지워졌습니다";

/// The row of meeting `id`; an error when it was deleted.
fn meeting_row(app: &AppHandle, id: i64) -> Result<Value> {
    app.state::<AppState>()
        .db
        .with(|c| db::get(c, "meetings", id))?
        .ok_or_else(|| Error::msg(NO_MEETING))
}

/// The states that say work on a meeting is under way.
fn is_working(m: &Value) -> bool {
    matches!(
        m["status"].as_str(),
        Some("transcribing" | "summarizing" | "importing")
    )
}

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

/// Starts recording into a staged file of meeting `id`; the audio itself
/// arrives through `meeting_rec_append`. Returns the recording's token; the
/// chunks of this recording must carry it.
#[tauri::command]
pub(crate) async fn meeting_rec_start(
    app: AppHandle,
    id: i64,
    profile_token: String,
) -> Result<String> {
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

/// Raw body: little-endian i16 PCM at 16 kHz. Header `x-meeting-id`.
/// Header `x-rec-token`: the token from `meeting_rec_start`. Not async, so the
/// chunks are handled one after another in the order sent (see `chat_set_web`).
#[tauri::command]
pub(crate) fn meeting_rec_append(
    request: tauri::ipc::Request<'_>,
    state: State<'_, AppState>,
) -> Result<()> {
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
pub(crate) async fn meeting_rec_stop(
    app: AppHandle,
    id: i64,
    profile_token: String,
) -> Result<Value> {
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
            json!({ "status": status_without_recording(&m, stopped.before.as_deref()), "audio_path": null }),
        );
    }
    store_recording(&app, id, &staged, stopped.seconds, chrono::Local::now())
}

/// Makes a finished recording the audio attachment of meeting `id` (status
/// "recorded"), named after the time it was made, `at`. The caller holds the
/// meeting's job. If it can't be stored, the file stays for `meeting_rec_recover`.
fn store_recording(
    app: &AppHandle,
    id: i64,
    file: &std::path::Path,
    seconds: f64,
    at: chrono::DateTime<chrono::Local>,
) -> Result<Value> {
    if !meeting_exists(app, id)? {
        let _ = std::fs::remove_file(file);
        return Err(Error::msg(NO_MEETING));
    }
    let name = format!("녹음 {}.wav", at.format("%Y-%m-%d %H%M"));
    attachments::adopt_file(app, file, "meetings", id, "audio", &name, "audio/wav")?;
    set_meeting(
        app,
        id,
        json!({ "status": "recorded", "duration_sec": seconds, "audio_path": null }),
    )
}

/// What only this device knows about meeting `id`: `running` = work on it goes
/// on here (a status that says so may be left from a crash, or be another
/// device's), `leftover_sec` = length of a recording that was cut off and can
/// be brought back (null: none). Changes nothing.
#[tauri::command]
pub(crate) async fn meeting_here(app: AppHandle, id: i64, profile_token: String) -> Result<Value> {
    let state = app.state::<AppState>();
    let _profile = hold(&state, Some(&profile_token))?;
    let running = state.ai_jobs.locked().contains_key(&id);
    let leftover = (!running && !state.recorder.is_recording(id))
        .then(|| stt::leftovers(&app, id).into_iter().next())
        .flatten();
    Ok(json!({ "running": running, "leftover_sec": leftover.map(|p| stt::seconds_in(&p)) }))
}

/// Brings back a recording that was cut off (the app was killed, or it could
/// not be stored): it becomes the meeting's audio, in place of what it has.
#[tauri::command]
pub(crate) async fn meeting_rec_recover(
    app: AppHandle,
    id: i64,
    profile_token: String,
) -> Result<Value> {
    let _profile = hold(app.state::<AppState>().inner(), Some(&profile_token))?;
    // Refused while this meeting records: that file is not a leftover.
    let _flag = job_start(&app, id)?;
    let _job = JobGuard(&app, id);
    let file = stt::leftovers(&app, id)
        .into_iter()
        .next()
        .ok_or_else(|| Error::msg("되살릴 녹음이 이 기기에 없습니다"))?;
    // Before the header is repaired, which changes the file's time.
    let at = std::fs::metadata(&file)?.modified()?;
    let seconds = stt::repair_header(&file)?;
    store_recording(&app, id, &file, seconds, at.into())
}

/// Deletes the cut-off recording `meeting_here` tells of. Only that one: the
/// next, if there are more, is told of afterwards. The meeting keeps what it has.
#[tauri::command]
pub(crate) async fn meeting_rec_discard(
    app: AppHandle,
    id: i64,
    profile_token: String,
) -> Result<()> {
    let _profile = hold(app.state::<AppState>().inner(), Some(&profile_token))?;
    // Refused while this meeting records: that file is not a leftover.
    let _flag = job_start(&app, id)?;
    let _job = JobGuard(&app, id);
    let m = meeting_row(&app, id)?;
    if let Some(file) = stt::leftovers(&app, id).into_iter().next() {
        std::fs::remove_file(file)?;
    }
    // Left so by the app that was killed.
    if m["status"].as_str() == Some("recording") {
        let back = status_without_recording(&m, None);
        set_meeting(&app, id, json!({ "status": back }))?;
    }
    Ok(())
}

/// Decodes the audio the user picked into `dest`; returns its length and the
/// file's name. Android hands out a content:// address instead of a path: the
/// plugin copies that file into the cache first. Blocking.
fn import_picked(
    app: &AppHandle,
    picked: &str,
    dest: &std::path::Path,
    cancel: &AtomicBool,
) -> Result<(f64, String)> {
    let copied = picked
        .starts_with("content://")
        .then(|| mobile::copy_picked(app, picked))
        .transpose()?;
    let (src, name) = match &copied {
        Some((path, name)) => (path.clone(), name.clone()),
        None => (PathBuf::from(picked), picked.to_string()),
    };
    // Only ever a name: on a phone another app chose it.
    let name = std::path::Path::new(&name)
        .file_name()
        .map(PathBuf::from)
        .unwrap_or_else(|| "녹음.wav".into());
    let ext = name.extension().and_then(|e| e.to_str());
    let done = stt::import_audio(&src, ext, dest, cancel);
    if let Some((path, _)) = copied {
        let _ = std::fs::remove_file(path);
    }
    Ok((
        done?,
        name.with_extension("wav").to_string_lossy().to_string(),
    ))
}

/// Imports an audio file (any format stt.rs can decode) as the meeting's
/// recording, converted to 16 kHz WAV on a worker thread. When it fails or is
/// cancelled the meeting keeps what it had; only `error` says why.
#[tauri::command]
pub(crate) async fn meeting_import(
    app: AppHandle,
    id: i64,
    path: String,
    profile_token: String,
) -> Result<Value> {
    let _profile = hold(app.state::<AppState>().inner(), Some(&profile_token))?;
    let dest = stt::import_path(&app);
    let cancel = job_start(&app, id)?;
    let _job = JobGuard(&app, id);
    // A delete can't run while this job is registered; one done before is caught here.
    let before = meeting_row(&app, id)?;
    set_meeting(&app, id, json!({ "status": "importing", "error": null }))?;
    let (app2, d2) = (app.clone(), dest.clone());
    // A panic in a decoder (a damaged file) is an error like any other.
    let imported = blocking(move || import_picked(&app2, &path, &d2, &cancel))
        .await
        .and_then(|r| r)
        .and_then(|(seconds, name)| {
            attachments::adopt_file(&app, &dest, "meetings", id, "audio", &name, "audio/wav")?;
            Ok(seconds)
        });
    match imported {
        Ok(seconds) => set_meeting(
            &app,
            id,
            json!({ "status": "recorded", "duration_sec": seconds, "audio_path": null, "error": null }),
        ),
        Err(e) => {
            // This import's own file; nothing else uses it.
            let _ = std::fs::remove_file(&dest);
            let back = status_without_recording(&before, before["status"].as_str());
            set_meeting(&app, id, json!({ "status": back, "error": e.to_string() }))?;
            Err(e)
        }
    }
}

/// The status to go back to after work that brought nothing (a recording
/// without audio, a failed import or transcription). The status
/// from before it is used if it describes a finished state; one that says work
/// is under way (left by a crash, say) is not brought back - the status then
/// follows what the meeting actually has, or is that of a new note
/// ("recorded", see WorkItem.tsx addAiNote).
fn status_without_recording(m: &Value, before: Option<&str>) -> String {
    if let Some(b) = before.filter(|b| matches!(*b, "recorded" | "transcribed" | "done" | "error"))
    {
        return b.to_string();
    }
    status_by_content(m).unwrap_or("recorded").to_string()
}

/// How far a meeting is, by what its row holds (`None`: nothing yet).
fn status_by_content(m: &Value) -> Option<&'static str> {
    let has = |k: &str| m[k].as_str().is_some_and(|s| !s.trim().is_empty());
    if has("summary_md") {
        Some("done")
    } else if has("transcript_json") {
        Some("transcribed")
    } else if m["duration_sec"].as_f64().is_some_and(|s| s > 0.0) {
        // The length is enough: the audio may be on another device only.
        Some("recorded")
    } else {
        None
    }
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

/// Asks a running import / transcription / summary of meeting `id` to stop (it
/// checks the flag and ends with an error). When none runs here, a status that
/// says so (left by a crash) goes back to what the meeting has.
#[tauri::command]
pub(crate) async fn meeting_cancel(app: AppHandle, id: i64, profile_token: String) -> Result<()> {
    // Only the screen of the profile the job runs in may stop it (ids alone could match).
    let state = app.state::<AppState>();
    let _profile = hold(&state, Some(&profile_token))?;
    // Held to the end: no job starts between the check and the write.
    let jobs = state.ai_jobs.locked();
    if let Some(f) = jobs.get(&id) {
        f.store(true, Ordering::SeqCst);
        return Ok(());
    }
    let m = meeting_row(&app, id)?;
    if !is_working(&m) {
        return Ok(());
    }
    let back = status_without_recording(&m, None);
    let row = state.db.write(|tx| {
        // A job that ended just now may have stored its result since.
        if !db::get(tx, "meetings", id)?.is_some_and(|m| is_working(&m)) {
            return Ok(None);
        }
        let mut row = Map::new();
        row.insert("id".into(), json!(id));
        row.insert("status".into(), json!(back));
        db::upsert(tx, "meetings", &row).map(Some)
    })?;
    if let Some(row) = row {
        let _ = app.emit("meeting-updated", &row);
    }
    Ok(())
}

/// Transcribes the meeting's recording with the chosen whisper model, on a
/// worker thread; stores the segments as `transcript_json`.
#[tauri::command]
pub(crate) async fn meeting_transcribe(
    app: AppHandle,
    id: i64,
    profile_token: String,
) -> Result<Value> {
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
    let before = meeting_row(&app, id)?;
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
            // An earlier transcript or summary is still there.
            let back = status_without_recording(&before, before["status"].as_str());
            set_meeting(&app, id, json!({ "status": back, "error": e.to_string() }))?;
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
        crate::chat::release_unused();
        crate::embed::release(std::time::Duration::ZERO);
    }
}

/// Summarizes the transcript with the chosen local LLM, on a worker thread;
/// stores Markdown as `summary_md`. On failure the status goes back.
#[tauri::command]
pub(crate) async fn meeting_summarize(
    app: AppHandle,
    id: i64,
    profile_token: String,
) -> Result<Value> {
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
            let back = status_without_recording(&m, m["status"].as_str());
            set_meeting(&app, id, json!({ "status": back, "error": e.to_string() }))?;
            Err(e)
        }
    }
}

/// Deletes a meeting with its recording and attachments.
#[tauri::command]
pub(crate) async fn meeting_delete(app: AppHandle, id: i64, profile_token: String) -> Result<()> {
    let _profile = hold(app.state::<AppState>().inner(), Some(&profile_token))?;
    // Not while it records or other work runs on it, and nothing starts on it
    // while it is being deleted: they would write into a meeting that is gone.
    let _flag = job_start(&app, id)
        .map_err(|_| Error::msg("녹음·받아쓰기·요약·가져오기가 끝난 뒤 지워 주세요"))?;
    let _job = JobGuard(&app, id);
    let state = app.state::<AppState>();
    let files = state
        .db
        .with(|c| attachments::ids_of(c, Some(("meetings", id))))?;
    state.db.write(|tx| db::delete(tx, "meetings", id))?;
    let _ = std::fs::remove_file(stt::audio_path(&app, id));
    for leftover in stt::leftovers(&app, id) {
        let _ = std::fs::remove_file(leftover);
    }
    for a in files {
        opened::forget(&state.cache_dir, a);
    }
    attachments::gc_local(&app)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_left_by_a_killed_job_goes_back_to_what_it_has() {
        let at = |transcript: &str, summary: &str, sec: f64| {
            status_by_content(
                &json!({ "transcript_json": transcript, "summary_md": summary, "duration_sec": sec }),
            )
        };
        assert_eq!(at("[1]", "", 60.0), Some("transcribed"));
        assert_eq!(at("[1]", "회의록", 60.0), Some("done"));
        assert_eq!(at("", " ", 60.0), Some("recorded"));
        assert_eq!(at("", "", 0.0), None);
        assert_eq!(status_by_content(&Value::Null), None);
        // A first recording cut off and thrown away: a new note again, not one
        // that goes on recording.
        let new = json!({ "status": "recording" });
        assert_eq!(status_without_recording(&new, None), "recorded");
        assert_eq!(
            status_without_recording(&new, Some("recording")),
            "recorded"
        );
        assert_eq!(status_without_recording(&new, Some("error")), "error");
    }

    #[test]
    fn only_a_job_under_way_counts_as_working() {
        for s in ["transcribing", "summarizing", "importing"] {
            assert!(is_working(&json!({ "status": s })), "{s}");
        }
        for s in ["recording", "recorded", "transcribed", "done", "error"] {
            assert!(!is_working(&json!({ "status": s })), "{s}");
        }
        assert!(!is_working(&Value::Null));
    }
}
