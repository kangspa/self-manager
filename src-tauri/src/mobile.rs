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
//! Used by: google.rs (`google_authorize`, `NEEDS_CONSENT`), lib.rs
//! (`init`, notification sync, `native_call` passthrough, save to Downloads).
//!
//! Rust notes: `#[cfg(target_os = "android")]` removes the item from desktop
//! builds entirely (like `#ifdef` in C++); the `allow(dead_code)` at the top
//! silences "unused" warnings that this causes on desktop. `<R: Runtime>` is
//! a generic parameter required by Tauri's plugin API.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::plugin::{Builder, TauriPlugin};
use tauri::{AppHandle, Runtime};
#[cfg(target_os = "android")]
use tauri::Manager;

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
fn run<T: serde::de::DeserializeOwned, A: Serialize>(app: &AppHandle, cmd: &str, args: A) -> Result<T> {
    #[cfg(target_os = "android")]
    {
        let n = app.state::<Native<tauri::Wry>>();
        return n.0.run_mobile_plugin(cmd, args).map_err(|e| Error::msg(e.to_string()));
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
pub fn google_authorize(app: &AppHandle, interactive: bool, account: Option<&str>, pick_account: bool) -> Result<GoogleAuth> {
    let scopes = crate::google::SCOPES.split(' ').map(String::from).collect();
    run(app, "googleAuthorize", AuthArgs { interactive, scopes, account: account.map(String::from), pick_account })
}

/// No arguments (serializes to `{}`).
#[derive(Deserialize, Serialize, Default)]
pub struct Empty {}

/// Pulls queued notifications captured by the listener service (and clears the queue).
pub fn drain_notifications(app: &AppHandle) -> Result<Vec<crate::notif::RawNotification>> {
    #[derive(Deserialize)]
    struct R {
        items: Vec<crate::notif::RawNotification>,
    }
    let r: R = run(app, "drainNotifications", Empty {})?;
    Ok(r.items)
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

/// Copies `path` into the phone's Download folder under `name` (Android 10+),
/// or where the user picks (older). Returns where it went, for the message.
pub fn save_to_downloads(app: &AppHandle, path: &std::path::Path, name: &str, mime: &str) -> Result<String> {
    #[derive(Serialize)]
    struct A<'a> {
        path: String,
        name: &'a str,
        mime: &'a str,
    }
    let r: Value = run(app, "saveToDownloads", A { path: path.to_string_lossy().into_owned(), name, mime })?;
    Ok(r["place"].as_str().unwrap_or(name).to_string())
}

/// For the `native_call` command: forwards a few argument-free Kotlin
/// methods straight from the UI and returns their raw JSON. Only the names
/// listed here are allowed, so the UI cannot call arbitrary plugin methods.
pub fn passthrough(app: &AppHandle, cmd: &str) -> Result<Value> {
    match cmd {
        "listApps" | "notificationAccess" | "openNotificationSettings" | "recentPackages" => run(app, cmd, Empty {}),
        _ => Err(Error::msg("unknown native command")),
    }
}
