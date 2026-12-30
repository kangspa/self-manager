//! Per-device settings that must never travel with the DB backup
//! (tokens, API keys, sync bookkeeping). Stored as `device.json`.
//!
//! Flow: `Device::load` reads the file once at startup into memory; every
//! change goes through `Device::update(|cfg| ...)`, which edits the in-memory
//! copy under a lock and immediately rewrites the file. `Device::get` hands
//! out a copy (a snapshot), so callers never hold the lock while they work.
//! Profile switches (`profiles.rs`) call `switch_to` to point at another
//! profile's `device.json`.
//!
//! Used by: google.rs (tokens, session), sync.rs (Drive ids, sync points),
//! calendar.rs, stt.rs / llm.rs / chat.rs (AI model settings), attachments.rs,
//! profiles.rs, lib.rs (`AppState.device`).
//!
//! Rust notes: `#[serde(default)]` means a missing JSON key gets the
//! `Default` value instead of failing, so older files keep loading after new
//! fields are added. `Mutex<T>` is a lock that owns the value it protects;
//! `.lock()` returns a guard that unlocks when it goes out of scope.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

/// The Google sign-in state of this profile: OAuth client, tokens, and who is
/// signed in. Read and written by `google.rs`.
#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct GoogleConfig {
    /// OAuth client of type "Desktop app" (desktop only; Android uses the
    /// Android client registered with the APK signing SHA-1).
    pub client_id: String,
    pub client_secret: String,
    /// Desktop only: long-lived token used to get new access tokens.
    pub refresh_token: Option<String>,
    pub access_token: Option<String>,
    /// When `access_token` expires (unix seconds).
    pub expires_at: i64,
    pub email: Option<String>,
    /// The account's profile picture (shown in the account menu).
    pub picture: Option<String>,
    /// Android: whether the user completed the authorization flow once.
    pub authorized: bool,
    /// Bumped by every login. Work that began in one session changes the
    /// session (stores a token, ends it) only while this is unchanged, so it
    /// never undoes a newer login - not even one as the same account.
    pub session: u64,
}

impl GoogleConfig {
    /// A usable login: authorized, and (on desktop) with a refresh token.
    /// Android asks the system's Google authorization for tokens when needed,
    /// so it keeps no refresh token.
    /// Used by: sync.rs (`logged_in`), profiles.rs (profile list).
    pub fn logged_in(&self) -> bool {
        self.authorized && (self.refresh_token.is_some() || cfg!(mobile))
    }
}

/// On-device summary model (GGUF file name in models/llm). Empty = none chosen.
#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct LlmConfig {
    pub model: String,
}

/// Speech-to-text (whisper.cpp) settings. `threads` is shared with the
/// summary model. No `#[derive(Default)]` here: the default is written by hand
/// below because it depends on the CPU core count.
#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct SttConfig {
    /// whisper.cpp ggml file name in models/stt, e.g. "ggml-small.bin"
    pub model: String,
    pub language: String,
    /// CPU threads for both speech recognition and summarization.
    pub threads: i32,
}

impl Default for SttConfig {
    fn default() -> Self {
        let cores = std::thread::available_parallelism()
            .map(|n| n.get() as i32)
            .unwrap_or(4);
        SttConfig {
            model: String::new(),
            language: "ko".into(),
            threads: cores.clamp(2, 8),
        }
    }
}

impl SttConfig {
    /// Accepts the pre-0.2 short names ("small") as well as file names.
    pub fn model_file(&self) -> String {
        if self.model.is_empty() || self.model.ends_with(".bin") {
            self.model.clone()
        } else {
            format!("ggml-{}.bin", self.model)
        }
    }
}

/// A state of the Drive backup: its revision id, and when Drive got it (ms, by
/// Drive's clock).
#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
#[serde(default)]
pub struct SeenBackup {
    pub revision: String,
    pub at: i64,
}

/// Everything stored in one profile's `device.json`. All timestamps are
/// unix milliseconds unless noted.
#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
pub struct DeviceConfig {
    pub auto_backup: bool,
    pub auto_load: bool,
    pub google: GoogleConfig,
    pub drive_folder_id: Option<String>,
    /// SelfManager/files: attachment bytes, one Drive file per sha256.
    pub drive_files_folder_id: Option<String>,
    /// The Drive backup file (`selfmanager-backup.db`) that
    /// `synced_local_modified` and `base.db` are about.
    pub drive_file_id: Option<String>,
    /// What Drive held when the last upload began. A newer revision under that
    /// upload is another device's, overwritten unseen (sync.rs `finish_upload`).
    pub upload_over: Option<SeenBackup>,
    /// Bumped whenever the Drive state above is reset: for another account,
    /// and on logout (google.rs `forget_drive_ids`).
    /// Work that started before (a status check, a file sync) records what it
    /// found only while this is unchanged, so it never brings back the old
    /// account's ids.
    pub drive_epoch: u64,
    /// Local `last_modified` value at the moment local and Drive were last identical.
    /// If the live DB has changed since, an auto-load would discard those edits.
    pub synced_local_modified: Option<i64>,
    pub last_backup_at: Option<i64>,
    pub last_load_at: Option<i64>,
    pub manual_saved_at: Option<i64>,
    /// `last_modified` of the DB contents captured by the manual save.
    pub manual_local_modified: Option<i64>,
    pub llm: LlmConfig,
    pub stt: SttConfig,
    /// When the Google Calendar sync last finished (see calendar.rs).
    pub gcal_last_sync: Option<i64>,
}

/// The active profile's settings file (device.json in the profile folder).
/// Each profile keeps its own Google session, Drive state and sync points;
/// the AI model settings belong to the device and follow every switch.
pub struct Device {
    path: Mutex<PathBuf>,
    pub cfg: Mutex<DeviceConfig>,
}

/// Reads a small JSON file (`device.json`, `profiles.json`); a missing,
/// unreadable or unparsable file yields the type's defaults (first run, or a
/// new profile) instead of an error. `T` is the type the file holds.
/// Used by: `Device::load`, `Device::switch_to`, profiles.rs (`load`, `account_of`).
pub fn read_json<T: serde::de::DeserializeOwned + Default>(path: &Path) -> T {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// Writes a small JSON file (pretty-printed) via a temp file
/// (`<name>.json.tmp`) and a rename, so a crash mid-write never leaves half a
/// file. Used by: `Device::switch_to`, `Device::update`, profiles.rs (`save`).
pub fn write_json(path: &Path, value: &impl Serialize) -> Result<()> {
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(value)?)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

impl Device {
    /// Opens the settings file at `path` (defaults if it does not exist yet).
    pub fn load(path: PathBuf) -> Self {
        let cfg: DeviceConfig = read_json(&path);
        Device {
            path: Mutex::new(path),
            cfg: Mutex::new(cfg),
        }
    }

    /// The in-memory settings, locked (a poisoned lock is an error).
    /// Used by: `switch_to`, `update`.
    fn lock_cfg(&self) -> Result<std::sync::MutexGuard<'_, DeviceConfig>> {
        self.cfg
            .lock()
            .map_err(|_| Error::msg("config lock poisoned"))
    }

    /// Continues with another profile's settings file, carrying over the
    /// device-wide AI settings. Saved before it takes effect.
    pub fn switch_to(&self, path: PathBuf) -> Result<()> {
        let mut guard = self.lock_cfg()?;
        let mut next: DeviceConfig = read_json(&path);
        next.llm = guard.llm.clone();
        next.stt = guard.stt.clone();
        write_json(&path, &next)?;
        *guard = next;
        *self
            .path
            .lock()
            .map_err(|_| Error::msg("config path lock poisoned"))? = path;
        Ok(())
    }

    /// A copy of the current settings. Later changes do not affect the copy;
    /// call `get` again for fresh values.
    pub fn get(&self) -> DeviceConfig {
        self.cfg.lock().map(|c| c.clone()).unwrap_or_default()
    }

    /// Changes the settings with the closure `f` and saves the file right
    /// away; returns the new settings. The lock is held for the whole edit, so
    /// two updates never interleave. Keep `f` quick (no network, no waiting).
    pub fn update(&self, f: impl FnOnce(&mut DeviceConfig)) -> Result<DeviceConfig> {
        let mut guard = self.lock_cfg()?;
        f(&mut guard);
        let path = self
            .path
            .lock()
            .map_err(|_| Error::msg("config path lock poisoned"))?
            .clone();
        write_json(&path, &*guard)?;
        Ok(guard.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each profile keeps its own Google session and sync state; the AI
    /// settings belong to the device and follow the switch.
    #[test]
    fn switching_keeps_sessions_apart_and_carries_the_ai_settings() {
        let dir = crate::db::test_dir("dev", "switch");
        let (a, b) = (dir.join("a.json"), dir.join("b.json"));
        let dev = Device::load(a.clone());
        dev.update(|d| {
            d.google.email = Some("work@example.com".into());
            d.synced_local_modified = Some(7);
            d.stt.language = "ko".into();
        })
        .unwrap();
        dev.switch_to(b.clone()).unwrap();
        let now = dev.get();
        assert_eq!(now.google.email, None, "B has no session yet");
        assert_eq!(now.synced_local_modified, None);
        assert_eq!(now.stt.language, "ko", "AI settings follow the device");
        dev.update(|d| d.google.email = Some("me@example.com".into()))
            .unwrap();
        dev.switch_to(a.clone()).unwrap();
        assert_eq!(dev.get().google.email.as_deref(), Some("work@example.com"));
        assert_eq!(dev.get().synced_local_modified, Some(7));
        // Both files hold their own account.
        let read = |p: &PathBuf| {
            serde_json::from_str::<DeviceConfig>(&std::fs::read_to_string(p).unwrap())
                .unwrap()
                .google
                .email
        };
        assert_eq!(read(&b).as_deref(), Some("me@example.com"));
        assert_eq!(read(&a).as_deref(), Some("work@example.com"));
    }
}
