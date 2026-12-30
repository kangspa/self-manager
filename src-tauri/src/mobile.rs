#![cfg_attr(not(target_os = "android"), allow(dead_code))]
//! Bridge to the Android-only Kotlin plugin (`NativePlugin.kt`): Google
//! authorization, notification-listener queue, installed app list.
//!
//! Flow: `init` registers a Tauri plugin named "native"; on Android its setup
//! loads the Kotlin class and stores the handle as app state. Every wrapper
//! below goes through `run`, which sends a command name plus JSON-serialized
//! arguments to Kotlin and parses the JSON reply. On desktop `run` always
//! returns an error, so callers only reach it on Android (they check
//! `cfg!(target_os = "android")` or the UI only offers the feature there).
//!
//! Used by: google.rs (`google_authorize_bg`, `google_clear_token_bg`, `NEEDS_CONSENT`), lib.rs
//! (`init`, notification sync, `native_call` passthrough, save to Downloads).
//!
//! Rust notes: `#[cfg(target_os = "android")]` removes the item from desktop
//! builds entirely (like `#ifdef` in C++); the `allow(dead_code)` at the top
//! silences "unused" warnings that this causes on desktop. `<R: Runtime>` is
//! a generic parameter required by Tauri's plugin API.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;
use std::sync::Mutex;
use tauri::plugin::{Builder, TauriPlugin};
use tauri::{AppHandle, Manager, Runtime};

use crate::error::{Error, Result};

/// Handle to the registered Kotlin plugin, kept in Tauri's app state.
#[cfg(target_os = "android")]
pub struct Native<R: Runtime>(tauri::plugin::PluginHandle<R>);

/// Builds the "native" plugin; lib.rs adds it to the Tauri builder. On
/// desktop the setup does nothing.
pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("native")
        .setup(|_app, _api| {
            #[cfg(target_os = "android")]
            {
                let handle = _api.register_android_plugin("com.selfmanager.app", "NativePlugin")?;
                _app.manage(Native(handle));
            }
            Ok(())
        })
        .build()
}

/// Reply of `googleAuthorize`: an access token (about an hour) and, after an
/// interactive login, the chosen account's email.
#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct GoogleAuth {
    pub access_token: String,
    #[serde(default)]
    pub email: Option<String>,
    /// The phone account the token was asked for (the one picked at login),
    /// so a stale token can be asked for again for the same account.
    #[serde(default)]
    pub account: Option<String>,
}

/// Arguments for `googleAuthorize`, sent to Kotlin as camelCase JSON.
/// `interactive = false` means "silent": fail instead of showing any UI.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AuthArgs {
    interactive: bool,
    scopes: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    account: Option<String>,
    /// Show the phone's account chooser first (login; profiles hold different accounts).
    pick_account: bool,
}

/// Calls the Kotlin method `cmd` with `args` serialized to JSON and parses
/// the reply into `T` (the caller picks `T`, e.g. a struct or plain `Value`).
/// On desktop the Android block is compiled out and only the error remains.
#[allow(unused_variables)]
fn run<T: serde::de::DeserializeOwned, A: Serialize>(
    app: &AppHandle,
    cmd: &str,
    args: A,
) -> Result<T> {
    #[cfg(target_os = "android")]
    {
        let n = app.state::<Native<tauri::Wry>>();
        return n
            .0
            .run_mobile_plugin(cmd, args)
            .map_err(|e| Error::msg(e.to_string()));
    }
    #[allow(unreachable_code)]
    Err(Error::msg("Android에서만 사용할 수 있는 기능입니다"))
}

/// NativePlugin.kt rejects a silent authorization with exactly this text when
/// Google wants the user to consent again (e.g. the grant expired).
pub const NEEDS_CONSENT: &str = "구글 재로그인이 필요합니다";

/// Asks Android's Google authorization API for an access token with the
/// app's `google::SCOPES`.
/// `account`: ask for that account only (silent refresh of the signed-in one);
/// None lets the user pick (login).
/// A silent call that needs consent fails with `NEEDS_CONSENT`.
pub fn google_authorize(
    app: &AppHandle,
    interactive: bool,
    account: Option<&str>,
    pick_account: bool,
) -> Result<GoogleAuth> {
    let scopes = crate::google::SCOPES.split(' ').map(String::from).collect();
    run(
        app,
        "googleAuthorize",
        AuthArgs {
            interactive,
            scopes,
            account: account.map(String::from),
            pick_account,
        },
    )
}

/// Removes `token` from Play services' token cache. `google_authorize` hands
/// out that cached token for as long as Play services believes in it, even
/// after Google stopped accepting it; cleared, the next call gets a new one.
/// Used by: google.rs (a token Google refused or that is about to expire).
pub fn google_clear_token(app: &AppHandle, token: &str) -> Result<()> {
    #[derive(Serialize)]
    struct A<'a> {
        token: &'a str,
    }
    let _: Value = run(app, "googleClearToken", A { token })?;
    Ok(())
}

/// `google_authorize` on a blocking thread. The plugin call blocks until Play
/// services answers; awaited this way, a timeout or a dropped future frees
/// the caller (and the profile lock it holds) even if that answer never comes.
/// Bounded: a silent call (no screen shown) gets `SILENT_AUTH_SECS`, one that
/// shows the account chooser or consent screen `INTERACTIVE_AUTH_SECS` (the
/// user is picking; same as the desktop login). On timeout the blocking
/// thread is left to finish on its own and its answer is dropped.
/// Used by: google.rs (`access_token`, `login_mobile`).
/// Silent calls are retried on their own (every sync), so while an earlier
/// one for the same account is still stuck in Play services no new thread is
/// started (see `Busy`) and the call fails at once with `AUTH_TIMEOUT` (the
/// session is kept). Interactive ones start only from a tap, so are not held.
pub async fn google_authorize_bg(
    app: &AppHandle,
    interactive: bool,
    account: Option<String>,
    pick_account: bool,
) -> Result<GoogleAuth> {
    let app = app.clone();
    let secs = if interactive {
        INTERACTIVE_AUTH_SECS
    } else {
        SILENT_AUTH_SECS
    };
    // Per account, so one profile's stuck call does not hold up another's.
    let busy = if interactive {
        None
    } else {
        match Busy::claim(format!("silent:{}", account.as_deref().unwrap_or(""))) {
            Some(b) => Some(b),
            None => return Err(Error::msg(crate::google::AUTH_TIMEOUT)),
        }
    };
    let job = tauri::async_runtime::spawn_blocking(move || {
        let _busy = busy;
        google_authorize(&app, interactive, account.as_deref(), pick_account)
    });
    match tokio::time::timeout(std::time::Duration::from_secs(secs), job).await {
        Ok(joined) => joined.map_err(|e| Error::msg(format!("google authorize: {e}")))?,
        // Worded as a network failure, so callers keep the session and retry later.
        Err(_) => Err(Error::msg(crate::google::AUTH_TIMEOUT)),
    }
}

/// `google_clear_token` on a blocking thread, for the same reason, bounded
/// by `CLEAR_TOKEN_SECS`, and skipped while an earlier clear of the same
/// token is still stuck (other tokens, so other profiles, are not held up).
/// Used by: google.rs.
pub async fn google_clear_token_bg(app: &AppHandle, token: &str) -> Result<()> {
    let (app, token) = (app.clone(), token.to_string());
    let Some(busy) = Busy::claim(format!("clear:{token}")) else {
        return Err(Error::msg(
            "clear google token: an earlier call is still running",
        ));
    };
    let job = tauri::async_runtime::spawn_blocking(move || {
        let _busy = busy;
        google_clear_token(&app, &token)
    });
    match tokio::time::timeout(std::time::Duration::from_secs(CLEAR_TOKEN_SECS), job).await {
        Ok(joined) => joined.map_err(|e| Error::msg(format!("clear google token: {e}")))?,
        Err(_) => Err(Error::msg("clear google token: timed out")),
    }
}

/// Longest waits for the Play services calls above, in seconds.
const SILENT_AUTH_SECS: u64 = 30;
const INTERACTIVE_AUTH_SECS: u64 = 300;
const CLEAR_TOKEN_SECS: u64 = 15;
/// Targets (an account's silent call, a token's clear) with a
/// blocking Play services call still running. A call that timed out keeps its
/// thread until Play services answers; retries for the same target must not
/// pile up more such threads, while other targets go ahead.
static BUSY: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// One claimed entry of `BUSY`; released when the blocking call ends
/// (dropped inside the thread, so a timed-out caller does not release it early).
struct Busy(String);

impl Busy {
    /// None while that target is already claimed.
    fn claim(key: String) -> Option<Busy> {
        let mut set = BUSY.lock().unwrap_or_else(|p| p.into_inner());
        set.insert(key.clone()).then(|| Busy(key))
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        BUSY.lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&self.0);
    }
}

/// No arguments (serializes to `{}`).
#[derive(Deserialize, Serialize, Default)]
pub struct Empty {}

/// Which profile's taken notifications are meant (see `drain_notifications`).
#[derive(Serialize)]
struct ProfileArgs<'a> {
    profile: &'a str,
}

/// Pulls queued notifications captured by the listener service. They are set
/// aside for `profile` and come again with its next drain until
/// `ack_notifications` says they are stored; never into another profile's ledger.
pub fn drain_notifications(
    app: &AppHandle,
    profile: &str,
) -> Result<Vec<crate::notif::RawNotification>> {
    #[derive(Deserialize)]
    struct R {
        items: Vec<crate::notif::RawNotification>,
    }
    let r: R = run(app, "drainNotifications", ProfileArgs { profile })?;
    Ok(r.items)
}

/// Lets go what `drain_notifications` set aside for `profile` (it is stored, or
/// the profile is removed).
pub fn ack_notifications(app: &AppHandle, profile: &str) -> Result<()> {
    let _: Value = run(app, "ackNotifications", ProfileArgs { profile })?;
    Ok(())
}

/// Copies a file the user picked (a content:// address, which only Android can
/// open) into the cache folder. Returns the copy, which the caller deletes, and
/// the file's name as the other app gives it: never use it as a path. Blocks.
pub fn copy_picked(app: &AppHandle, uri: &str) -> Result<(std::path::PathBuf, String)> {
    #[derive(Serialize)]
    struct A<'a> {
        uri: &'a str,
    }
    #[derive(Deserialize)]
    struct R {
        path: std::path::PathBuf,
        name: String,
    }
    let r: R = run(app, "copyPicked", A { uri })?;
    Ok((r.path, r.name))
}

/// Deletes copies of picked files left by an import the end of the app cut off
/// (`cacheDir/import` in NativePlugin.kt). Used by: lib.rs (start).
pub fn clear_picked(app: &AppHandle) {
    let cache = &app.state::<crate::AppState>().cache_dir;
    let _ = std::fs::remove_dir_all(cache.join("import"));
}

/// Tells the listener which packages to capture.
pub fn set_watched(app: &AppHandle, packages: Vec<String>) -> Result<()> {
    #[derive(Serialize)]
    struct A {
        packages: Vec<String>,
    }
    let _: Value = run(app, "setWatchedPackages", A { packages })?;
    Ok(())
}

/// Copies `path` into the phone's Download folder under `name`, or where the
/// user picks (Android 9 and older, when not opening it or without the storage
/// permission). `open`: then opens the copy in the default app, or asks which
/// app; a copy already in Download is opened again instead of saved twice.
/// Returns where it went, for the message. Blocks while the phone asks.
pub fn save_to_downloads(
    app: &AppHandle,
    path: &std::path::Path,
    name: &str,
    mime: &str,
    open: bool,
) -> Result<String> {
    #[derive(Serialize)]
    struct A<'a> {
        path: String,
        name: &'a str,
        mime: &'a str,
        open: bool,
    }
    let r: Value = run(
        app,
        "saveToDownloads",
        A {
            path: path.to_string_lossy().into_owned(),
            name,
            mime,
            open,
        },
    )?;
    Ok(r["place"].as_str().unwrap_or(name).to_string())
}

/// For the `native_call` command: forwards a few argument-free Kotlin
/// methods straight from the UI and returns their raw JSON. Only the names
/// listed here are allowed, so the UI cannot call arbitrary plugin methods.
pub fn passthrough(app: &AppHandle, cmd: &str) -> Result<Value> {
    match cmd {
        "listApps" | "notificationAccess" | "openNotificationSettings" | "recentPackages" => {
            run(app, cmd, Empty {})
        }
        _ => Err(Error::msg("unknown native command")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_call_waits_until_the_first_one_ends() {
        let first = Busy::claim("test:a".into()).expect("free at start");
        assert!(
            Busy::claim("test:a".into()).is_none(),
            "a stuck call blocks a second thread for the same target"
        );
        let other = Busy::claim("test:b".into());
        assert!(
            other.is_some(),
            "another target (another profile's account or token) is not held up"
        );
        drop(first);
        assert!(
            Busy::claim("test:a".into()).is_some(),
            "free again once the call ends"
        );
    }
}
