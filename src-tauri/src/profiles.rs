//! Profiles: one per Google account (personal, work, ...), each with its own
//! data folder - live DB, merge base, manual save, attachments, recordings and
//! the device.json holding its Google session, Drive state and sync points.
//!
//! The first profile ("default") is the app data folder itself, so the data
//! from before profiles stays where it is; the others live in
//! `profiles/<id>/`. AI model files stay shared in the app data folder.
//!
//! Switching swaps the open DB and settings in place. Work of a profile that
//! must not cross into another (Drive sync, file sync, calendar sync, a Drive
//! query, a login) holds `AppState::profile_lock` for reading; a switch only
//! happens when it can take that lock at once and nothing else is in flight
//! (recording, transcription, an upload), so it never waits on them and they
//! never finish into the wrong profile.
//!
//! The registry (`profiles.json` in the app data folder) lists the profiles
//! and which one is active. Commands in lib.rs (`profile_list`, `profile_switch`,
//! `profile_add`, `profile_remove`) call [`list`], [`switch`], [`add`] and
//! [`remove`]; lib.rs `hold` uses `BUSY` / `SCREEN_STALE` and [`registry`]; google.rs uses
//! [`active_id`] and [`profile_with_email`].
//!
//! Rust note: `AppState::profiles` is a `Mutex<Registry>`; `.lock()` returns a
//! guard that gives access until it goes out of scope (the `{ ... }` blocks
//! below exist to release it early). A "poisoned" lock means a thread panicked
//! while holding it; it is reported as an error here.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use crate::error::{Error, Result};
use crate::AppState;

/// Id of the first profile, whose folder is the app data folder itself.
pub const DEFAULT_ID: &str = "default";
/// Error for a call sent by a screen of a profile that is no longer active
/// (see lib.rs `hold`).
pub const SCREEN_STALE: &str = "다른 계정으로 바뀌어 이 화면의 요청은 처리하지 않았습니다.";
/// Error for a switch refused because work is in flight, and for profile work
/// refused because a switch is under way (see lib.rs `hold`).
pub const BUSY: &str = "동기화·녹음·받아쓰기·업로드가 진행 중입니다. 끝난 뒤 다시 바꿔 주세요.";

/// One entry of `profiles.json`. The account (email, login) is not stored
/// here but in the profile's own device.json.
#[derive(Serialize, Deserialize, Clone)]
pub struct Profile {
    pub id: String,
    pub created_at: i64,
}

/// The contents of `profiles.json`: all profiles and the active one's id.
/// `#[serde(default)]`: fields missing from the file get their default value.
#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct Registry {
    pub active: String,
    pub profiles: Vec<Profile>,
}

fn registry_path(data_dir: &Path) -> PathBuf {
    data_dir.join("profiles.json")
}

/// Ids are made here (hex) and only ever looked up in the registry, so they
/// can't point outside the profiles folder.
fn valid_id(id: &str) -> bool {
    id == DEFAULT_ID || (id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// The data folder of profile `id`: the app data folder for the default
/// profile, `profiles/<id>/` under it for the others.
/// Used by: lib.rs (`run`, at start), this module.
pub fn dir_of(data_dir: &Path, id: &str) -> PathBuf {
    if id == DEFAULT_ID {
        data_dir.to_path_buf()
    } else {
        data_dir.join("profiles").join(id)
    }
}

/// Reads `profiles.json`. Invalid ids are dropped, the default profile is always
/// there, and an unknown active id falls back to the default. Without a
/// readable list the profiles are taken from their folders (`found_folders`);
/// a list that only can't be read right now is an error.
/// Used by: lib.rs (`run`, at start).
pub fn load(data_dir: &Path) -> Result<Registry> {
    let mut r: Registry = match crate::device::read_json(&registry_path(data_dir))? {
        Some(r) => r,
        None => Registry {
            active: DEFAULT_ID.into(),
            profiles: found_folders(data_dir)?,
        },
    };
    r.profiles.retain(|p| valid_id(&p.id));
    if !r.profiles.iter().any(|p| p.id == DEFAULT_ID) {
        r.profiles.insert(
            0,
            Profile {
                id: DEFAULT_ID.into(),
                created_at: 0,
            },
        );
    }
    if !r.profiles.iter().any(|p| p.id == r.active) {
        r.active = DEFAULT_ID.into();
    }
    Ok(r)
}

/// The profiles that have a folder with data, for when the list of them is
/// lost: an account not listed could not be reached from the app any more. Only
/// then, as a folder may also be left from a removal that failed.
fn found_folders(data_dir: &Path) -> Result<Vec<Profile>> {
    let dir = data_dir.join("profiles");
    if !dir.try_exists()? {
        return Ok(Vec::new());
    }
    let mut ids = Vec::new();
    for e in std::fs::read_dir(&dir)? {
        let id = e?.file_name().to_string_lossy().into_owned();
        if valid_id(&id) && dir.join(&id).join("live.db").exists() {
            ids.push(id);
        }
    }
    ids.sort();
    Ok(ids
        .into_iter()
        .map(|id| Profile { id, created_at: 0 })
        .collect())
}

/// Writes `profiles.json` via a temp file and rename, so a crash never leaves
/// half a file.
fn save(data_dir: &Path, r: &Registry) -> Result<()> {
    crate::device::write_json(&registry_path(data_dir), r)
}

/// The registry in memory (`AppState::profiles`), locked; a poisoned lock is
/// an error. The guard keeps it locked until it goes out of scope.
/// Used by: `active_id`, `profile_with_email`, `list`, `switch`, `add`,
/// `remove`, lib.rs (`hold`).
pub fn registry(state: &AppState) -> Result<std::sync::MutexGuard<'_, Registry>> {
    state
        .profiles
        .lock()
        .map_err(|_| Error::msg("profiles lock poisoned"))
}

/// The id of the active profile (the default one if the lock is poisoned).
/// Used by: lib.rs (`profile_switch`), google.rs, this module.
pub fn active_id(app: &AppHandle) -> String {
    registry(app.state::<AppState>().inner())
        .map(|r| r.active.clone())
        .unwrap_or_else(|_| DEFAULT_ID.into())
}

/// The Google account a profile's data belongs to (kept when the login expires:
/// the data is still that account's; a logout clears it).
/// The active profile's comes from memory; another's is read from its
/// device.json (defaults when unreadable).
/// Used by: this module, reset.rs.
pub fn account_of(app: &AppHandle, id: &str) -> crate::device::GoogleConfig {
    let state = app.state::<AppState>();
    if id == active_id(app) {
        return state.device.get().google;
    }
    let path = dir_of(&state.data_dir, id).join("device.json");
    crate::device::peek_json::<crate::device::DeviceConfig>(&path).google
}

/// Another profile already holding `email`, if any: one account per profile,
/// or two profiles would sync the same Drive backup. `except` is the profile
/// asking (it may hold the email itself). Compared case-insensitively.
/// Used by: google.rs (login).
pub fn profile_with_email(app: &AppHandle, email: &str, except: &str) -> Option<String> {
    let ids: Vec<String> = registry(app.state::<AppState>().inner())
        .map(|r| r.profiles.iter().map(|p| p.id.clone()).collect())
        .unwrap_or_default();
    ids.into_iter().filter(|id| id != except).find(|id| {
        account_of(app, id)
            .email
            .is_some_and(|e| e.eq_ignore_ascii_case(email))
    })
}

/// The profile menu's data (`profile_list` command): `{ active, profiles: [{
/// id, email, picture, logged_in, active, default }] }`.
pub fn list(app: &AppHandle) -> Result<Value> {
    let r = registry(app.state::<AppState>().inner())?.clone();
    let items: Vec<Value> = r
        .profiles
        .iter()
        .map(|p| {
            // Same rule as sync.rs `logged_in`, applied to any profile's account.
            let g = account_of(app, &p.id);
            let logged_in = g.logged_in();
            json!({ "id": p.id, "email": g.email, "picture": g.picture, "logged_in": logged_in, "active": p.id == r.active, "default": p.id == DEFAULT_ID })
        })
        .collect();
    Ok(json!({ "active": r.active, "profiles": items }))
}

/// Nothing of the current profile is in flight, so the switch can't race it.
/// Used by: `alone`, reset.rs.
pub fn idle(app: &AppHandle) -> bool {
    let state = app.state::<AppState>();
    !state.recorder.busy() && !state.uploads.busy() && !crate::ai_jobs_running(app)
}

/// The profile lock for writing: no profile work runs, and none starts while the
/// guard is held. Refused with `BUSY` while work is in flight.
/// Used by: `switch`, reset.rs.
pub async fn alone<'a>(
    app: &AppHandle,
    state: &'a AppState,
) -> Result<tokio::sync::RwLockWriteGuard<'a, ()>> {
    // Refused before waiting: a waiting switch makes new calls fail, which
    // would drop the chunks of a running recording or upload.
    if !idle(app) {
        return Err(Error::msg(BUSY));
    }
    // Every command touching profile data holds the lock for reading: quick
    // ones (a query) finish within moments; long ones (a sync, a login) make
    // this give up. It only tries (never waits in line), so calls keep running
    // normally until the moment the lock is actually free.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    // `loop { ... break g; }` yields `g` as the loop's value.
    let guard = loop {
        if let Ok(g) = state.profile_lock.try_write() {
            break g;
        }
        if std::time::Instant::now() >= deadline {
            return Err(Error::msg(BUSY));
        }
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    };
    // Checked again now that nothing can start: a recording or upload begun
    // after the check above.
    if !idle(app) {
        return Err(Error::msg(BUSY));
    }
    Ok(guard)
}

/// Makes profile `id` the active one: swaps the live DB and device.json to
/// its folder, saves the registry and points `profile_root` there. Refused
/// with `BUSY` while work of the current profile is in flight. lib.rs wraps it
/// (`profile_switch`): notifications are taken in and edits backed up before,
/// auto-load runs after.
pub async fn switch(app: &AppHandle, id: &str) -> Result<()> {
    switch_with(app, id, true).await
}

/// `switch` for a moment: the registry file keeps the profile in use, so the
/// next start opens that one even if the app ends before it is switched back.
/// Used by: reset.rs (backing up one account after the other).
pub async fn visit(app: &AppHandle, id: &str) -> Result<()> {
    switch_with(app, id, false).await
}

/// `remember`: save `id` as the one to open at the next start.
async fn switch_with(app: &AppHandle, id: &str, remember: bool) -> Result<()> {
    let state = app.state::<AppState>();
    // A chatbot answer only reads this profile: stopped rather than waited for.
    crate::chat::cancel();
    // Held until the end of the function so no profile work starts meanwhile.
    let _no_profile_work = alone(app, &state).await?;
    let mut reg = registry(&state)?;
    if !reg.profiles.iter().any(|p| p.id == id) {
        return Err(Error::msg("없는 프로필입니다"));
    }
    if reg.active == id {
        return Ok(());
    }
    let old_dir = dir_of(&state.data_dir, &reg.active);
    let dir = dir_of(&state.data_dir, id);
    std::fs::create_dir_all(&dir)?;
    // Each step is undone if a later one fails, so a failed switch leaves the
    // old profile fully in place.
    state.db.switch_to(dir.join("live.db"))?;
    if let Err(e) = state.device.switch_to(dir.join("device.json")) {
        let _ = state.db.switch_to(old_dir.join("live.db"));
        return Err(e);
    }
    let previous = reg.active.clone();
    reg.active = id.to_string();
    let saved = if remember {
        save(&state.data_dir, &reg)
    } else {
        Ok(())
    };
    if let Err(e) = saved {
        reg.active = previous;
        let _ = state.device.switch_to(old_dir.join("device.json"));
        let _ = state.db.switch_to(old_dir.join("live.db"));
        return Err(e);
    }
    *state
        .profile_root
        .write()
        .map_err(|_| Error::msg("profile lock poisoned"))? = dir;
    Ok(())
}

/// Creates a new, empty profile (random 16-hex-digit id), switches to it and
/// returns its id. Its folder and live DB are created by the switch; the user
/// then logs in to tie it to an account.
pub async fn add(app: &AppHandle) -> Result<String> {
    let state = app.state::<AppState>();
    let id = crate::db::hex_id();
    {
        let mut reg = registry(&state)?;
        reg.profiles.push(Profile {
            id: id.clone(),
            created_at: crate::db::now_ms(),
        });
        if let Err(e) = save(&state.data_dir, &reg) {
            reg.profiles.retain(|p| p.id != id);
            return Err(e);
        }
    }
    if let Err(e) = switch(app, &id).await {
        // Leave no empty profile behind when it can't be opened right now.
        let _ = remove(app, &id);
        return Err(e);
    }
    Ok(id)
}

/// Where a removed profile's folder waits to be deleted: a name no profile has.
fn removed_dir(data_dir: &Path, id: &str) -> PathBuf {
    data_dir.join("profiles").join(format!("{id}{REMOVED}"))
}

const REMOVED: &str = ".removed";

/// Moves the folder of profile `id` aside in one step, or fails with nothing
/// changed (Windows refuses while a file in it is open). A profile without a
/// folder is fine.
fn set_aside(data_dir: &Path, id: &str) -> Result<()> {
    let gone_ok = |r: std::io::Result<()>| match r {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        r => r,
    };
    let to = removed_dir(data_dir, id);
    gone_ok(std::fs::remove_dir_all(&to))
        .and_then(|_| gone_ok(std::fs::rename(dir_of(data_dir, id), &to)))
        .map_err(|e| {
            eprintln!("profile remove: {e}");
            Error::msg("이 계정의 파일이 다른 프로그램에 열려 있어 지우지 않았습니다. 그 프로그램을 닫은 뒤 다시 시도해 주세요.")
        })
}

/// Deletes folders of removed profiles that could not be deleted at once.
/// Used by: lib.rs (`run`, at start).
pub fn clear_removed(data_dir: &Path) {
    let Ok(all) = std::fs::read_dir(data_dir.join("profiles")) else {
        return;
    };
    for e in all.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.strip_suffix(REMOVED).is_some_and(valid_id) {
            if let Err(e) = std::fs::remove_dir_all(e.path()) {
                eprintln!("removed profile: {e}");
            }
        }
    }
}

/// Deletes a profile that is not in use, with its data folder, and revokes its
/// Google access (best effort; it can also be revoked in the Google account
/// settings). Refused, with nothing changed, while a file of it is open in
/// another program. The default profile is the app folder and stays.
pub fn remove(app: &AppHandle, id: &str) -> Result<()> {
    let state = app.state::<AppState>();
    if id == DEFAULT_ID {
        return Err(Error::msg("기본 프로필은 지울 수 없습니다"));
    }
    let in_use =
        Error::msg("사용 중인 프로필은 지울 수 없습니다. 다른 프로필로 바꾼 뒤 지워 주세요.");
    if active_id(app) == id {
        return Err(in_use);
    }
    // Read before taking the registry lock (account_of takes it too).
    let g = account_of(app, id);
    {
        let mut reg = registry(&state)?;
        // Checked again under the lock: a switch to it may have happened since.
        if reg.active == id {
            return Err(in_use);
        }
        if !reg.profiles.iter().any(|p| p.id == id) {
            return Ok(());
        }
        set_aside(&state.data_dir, id)?;
        let before = reg.profiles.clone();
        reg.profiles.retain(|p| p.id != id);
        if let Err(e) = save(&state.data_dir, &reg) {
            reg.profiles = before;
            let _ = std::fs::rename(
                removed_dir(&state.data_dir, id),
                dir_of(&state.data_dir, id),
            );
            return Err(e);
        }
    }
    let http = state.http.clone();
    tauri::async_runtime::spawn(async move { crate::google::revoke(&http, g).await });
    // What can't be deleted now goes at the next start (`clear_removed`).
    match std::fs::remove_dir_all(removed_dir(&state.data_dir, id)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => eprintln!("profile remove: {e}"),
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_registry_always_has_the_default_profile_and_a_valid_active_one() {
        let dir = crate::db::test_dir("prof", "reg");
        // No file yet (data from before profiles): the default profile, active.
        let r = load(&dir).unwrap();
        assert_eq!(r.active, DEFAULT_ID);
        assert_eq!(r.profiles.len(), 1);
        assert_eq!(
            dir_of(&dir, DEFAULT_ID),
            dir,
            "the default profile is the app folder itself"
        );
        // Ids that could leave the profiles folder are dropped; a missing active falls back.
        std::fs::write(
            registry_path(&dir),
            r#"{"active":"../x","profiles":[{"id":"../x","created_at":1},{"id":"00112233aabbccdd","created_at":2}]}"#,
        )
        .unwrap();
        let r = load(&dir).unwrap();
        assert_eq!(r.active, DEFAULT_ID);
        let ids: Vec<&str> = r.profiles.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, vec![DEFAULT_ID, "00112233aabbccdd"]);
        assert_eq!(
            dir_of(&dir, "00112233aabbccdd"),
            dir.join("profiles").join("00112233aabbccdd")
        );
        // A broken file reads as the default profile.
        std::fs::write(registry_path(&dir), "{oops").unwrap();
        assert_eq!(load(&dir).unwrap().active, DEFAULT_ID);
    }

    const A: &str = "00112233aabbccdd";
    const B: &str = "ffeeddccbbaa0011";

    fn with_data(dir: &Path, name: &str) {
        let d = dir.join("profiles").join(name);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("live.db"), "x").unwrap();
    }

    fn ids(dir: &Path) -> Vec<String> {
        let all = load(dir).unwrap().profiles;
        all.into_iter().map(|p| p.id).collect()
    }

    #[test]
    fn a_lost_list_is_made_again_from_the_folders() {
        let dir = crate::db::test_dir("prof", "lost");
        with_data(&dir, A);
        with_data(&dir, &format!("{B}{REMOVED}"));
        std::fs::create_dir_all(dir.join("profiles").join(B)).unwrap();
        assert_eq!(ids(&dir), vec![DEFAULT_ID, A], "missing");
        std::fs::write(registry_path(&dir), "\0\0\0\0").unwrap();
        assert_eq!(ids(&dir), vec![DEFAULT_ID, A], "zero-filled by a power cut");
        assert!(dir.join("profiles.json.bad").exists());
        // A list in order is believed: this folder is left from a removal.
        let r = r#"{"active":"default","profiles":[{"id":"default","created_at":0}]}"#;
        std::fs::write(registry_path(&dir), r).unwrap();
        assert_eq!(ids(&dir), vec![DEFAULT_ID]);
    }

    #[test]
    fn a_removed_profile_goes_in_one_step_or_not_at_all() {
        let dir = crate::db::test_dir("prof", "remove");
        with_data(&dir, A);
        with_data(&dir, B);
        // Left from before: does not get in the way.
        with_data(&dir, &format!("{A}{REMOVED}"));
        let live = dir_of(&dir, A).join("live.db");
        #[cfg(windows)]
        {
            let open = std::fs::File::open(&live).unwrap();
            assert!(set_aside(&dir, A).is_err());
            assert!(live.exists());
            drop(open);
        }
        set_aside(&dir, A).unwrap();
        assert!(!live.exists() && removed_dir(&dir, A).join("live.db").exists());
        set_aside(&dir, "0000000000000000").unwrap();
        std::fs::create_dir_all(dir.join("profiles/mine.removed")).unwrap();
        clear_removed(&dir);
        assert!(!removed_dir(&dir, A).exists());
        assert!(dir_of(&dir, B).exists() && dir.join("profiles/mine.removed").exists());
    }
}
