//! Google OAuth + Drive (backup file) + Calendar REST calls.
//! Desktop uses the loopback-redirect PKCE flow; Android asks the native
//! plugin (Google Identity AuthorizationClient) for an access token.
//!
//! Sections:
//! - Login / logout: `login_desktop`, `login_mobile`, `logout` (the
//!   `google_login` / `google_logout` commands in lib.rs). A login starts a
//!   new *session* (`GoogleConfig::session`); a login as a different account
//!   also forgets the old account's Drive state (`start_session`).
//! - Tokens: `access_token` returns a cached token or gets a new one
//!   (desktop: refresh token; Android: silent re-authorization). Every REST
//!   call below starts with it.
//! - Drive backup (sync.rs): `find_backup`, `upload_backup`, `download_backup`.
//! - Calendar (calendar.rs): `calendar_list`, `calendar_put`, `calendar_delete`.
//! - Attachment files (attachments.rs): `list_files`, `upload_file`,
//!   `download_file`, `delete_file`, under `SelfManager/files/<sha256>`.
//!
//! Two counters guard against stale work. Long-running work (a sync, a token
//! refresh) may finish after the user logged out or switched accounts:
//! - `session` changes on every login/logout/forced end; a refresh stores its
//!   token only if the session is unchanged.
//! - `drive_epoch` changes when the Drive state is reset for another
//!   account and on logout (`forget_drive_ids`); Drive work started earlier
//!   records nothing (`record_drive`) and stops (`drive_state`, `session_at`)
//!   with `ACCOUNT_SWITCHED`.
//! Such errors are `Error::Session`; `is_stale_session_error` tells callers
//! when one is not worth showing.
//!
//! Rust notes: `#[cfg(desktop)]` / `#[cfg(mobile)]` compile a block only for
//! that platform. `async fn` + `.await` is like Python's asyncio: the call
//! yields while waiting on the network. `check(...).await?` turns a non-2xx
//! response into an `Err` and returns it from the function (`?`).

use base64::Engine;
use rand::Rng;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Manager};

use crate::error::{Error, Result};
use crate::AppState;

/// OAuth scopes, space-separated: only files this app created on Drive,
/// calendar events, and the account's email / picture. Used by: mobile.rs.
pub const SCOPES: &str = "https://www.googleapis.com/auth/drive.file https://www.googleapis.com/auth/calendar.events https://www.googleapis.com/auth/userinfo.email https://www.googleapis.com/auth/userinfo.profile";
const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const BACKUP_NAME: &str = "selfmanager-backup.db";
const FOLDER_NAME: &str = "SelfManager";
/// Drive files endpoint (search, create, delete, `/<id>?alt=media` download).
const DRIVE_FILES: &str = "https://www.googleapis.com/drive/v3/files";
/// Events of the primary calendar.
const EVENTS_URL: &str = "https://www.googleapis.com/calendar/v3/calendars/primary/events";

/// The token endpoint's JSON reply. `expires_in` is in seconds;
/// `refresh_token` comes only with the first (authorization-code) exchange.
#[derive(Deserialize)]
struct TokenResp {
    access_token: String,
    expires_in: Option<i64>,
    refresh_token: Option<String>,
}

/// `g` with the OAuth client baked in from .env at build time (users never enter one).
fn built_in(g: &crate::device::GoogleConfig) -> crate::device::GoogleConfig {
    let mut g = g.clone();
    g.client_id = option_env!("SM_GOOGLE_CLIENT_ID").unwrap_or("").to_string();
    g.client_secret = option_env!("SM_GOOGLE_CLIENT_SECRET").unwrap_or("").to_string();
    g
}

/// The client for the current session. A refresh token only works with the
/// client that issued it: a session started by an older version with a client
/// typed into its settings keeps that client until logout or the next login.
pub fn client(g: &crate::device::GoogleConfig) -> crate::device::GoogleConfig {
    if !g.client_id.trim().is_empty() && g.refresh_token.is_some() {
        return g.clone();
    }
    built_in(g)
}

/// Base64url without padding (the encoding PKCE requires).
fn b64url(bytes: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// Adds `client_secret` to a token-request form only if there is one.
/// (`'a` ties the borrowed strings' lifetimes together; no copies are made.)
fn with_secret<'a>(mut form: Vec<(&'a str, &'a str)>, secret: &'a str) -> Vec<(&'a str, &'a str)> {
    if !secret.trim().is_empty() {
        form.push(("client_secret", secret.trim()));
    }
    form
}

/// Unix time in seconds (token expiry is kept in seconds, unlike the
/// millisecond `db::now_ms`).
fn now_s() -> i64 {
    chrono::Utc::now().timestamp()
}

/// When a token from the token endpoint stops being used: its reported
/// lifetime (`expires_in`, one hour if missing) minus a minute of margin.
/// Used by: `login_desktop`, `access_token` (desktop refresh).
#[cfg_attr(mobile, allow(dead_code))]
fn token_expiry(expires_in: Option<i64>) -> i64 {
    now_s() + expires_in.unwrap_or(3600) - 60
}

/// Android does not report a token's lifetime; Google tokens last an hour,
/// so one is treated as valid for 50 minutes (seconds).
#[cfg_attr(desktop, allow(dead_code))]
const ANDROID_TOKEN_SECS: i64 = 50 * 60;

/// Expiry for a token from the Android plugin (see `ANDROID_TOKEN_SECS`).
/// Used by: `login_mobile`, `access_token` (Android re-authorization).
#[cfg_attr(desktop, allow(dead_code))]
fn android_token_expiry() -> i64 {
    now_s() + ANDROID_TOKEN_SECS
}

/// The error for a failed Google call: the status and the first 400
/// characters of the body. Callers match on the text "Google API 4..." to
/// detect 4xx errors. Used by: `check`, `access_token` (desktop refresh,
/// which reads the body itself first).
fn api_error(status: reqwest::StatusCode, body: &str) -> Error {
    Error::msg(format!("Google API {status}: {}", body.chars().take(400).collect::<String>()))
}

/// Passes a successful response through; otherwise `api_error`.
async fn check(resp: reqwest::Response) -> Result<reqwest::Response> {
    if resp.status().is_success() {
        return Ok(resp);
    }
    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();
    Err(api_error(status, &body))
}

/// Sends a DELETE; success, or a status in `gone` ("already deleted"),
/// counts as done, anything else is a `check` error.
/// Used by: `calendar_delete` (404/410), `delete_file` (404).
async fn delete_gone_ok(http: &reqwest::Client, url: &str, token: &str, gone: &[u16]) -> Result<()> {
    let resp = http.delete(url).bearer_auth(token).send().await?;
    if resp.status().is_success() || gone.contains(&resp.status().as_u16()) {
        Ok(())
    } else {
        check(resp).await.map(|_| ())
    }
}

/// GETs `url` with `query` page by page (following `nextPageToken`) and
/// hands every page's JSON to `each`.
/// Used by: `calendar_list`, `list_files`.
async fn each_page(http: &reqwest::Client, url: &str, token: &str, query: Vec<(&str, String)>, mut each: impl FnMut(&Value)) -> Result<()> {
    let mut page: Option<String> = None;
    loop {
        let mut q = query.clone();
        if let Some(p) = &page {
            q.push(("pageToken", p.clone()));
        }
        let v: Value = check(http.get(url).bearer_auth(token).query(&q).send().await?).await?.json().await?;
        each(&v);
        match v["nextPageToken"].as_str() {
            Some(p) => page = Some(p.to_string()),
            None => break,
        }
    }
    Ok(())
}

// ---------------- Desktop OAuth ----------------

/// Desktop login (OAuth "installed app" flow with PKCE):
/// 1. Make a random `verifier` and send only its SHA-256 (`challenge`) to
///    Google, plus a random `csrf` state.
/// 2. Listen on a random localhost port and open the consent page in the
///    browser; Google redirects back to `http://127.0.0.1:<port>?code=...`.
/// 3. Exchange the code + verifier for tokens, fetch the email/picture, and
///    store them as a new session.
/// Returns the account's email (empty if it could not be read).
#[cfg(desktop)]
pub async fn login_desktop(app: &AppHandle) -> Result<String> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let state = app.state::<AppState>();
    let profile = crate::profiles::active_id(app);
    // A new login always uses the built-in client.
    let cfg = built_in(&state.device.get().google);
    if cfg.client_id.trim().is_empty() {
        return Err(Error::msg("이 빌드에는 구글 OAuth 클라이언트 ID가 없습니다 (.env의 GOOGLE_CLIENT_ID)"));
    }
    let verifier: String = rand::thread_rng().sample_iter(&rand::distributions::Alphanumeric).take(64).map(char::from).collect();
    let challenge = b64url(&Sha256::digest(verifier.as_bytes()));
    let csrf: String = rand::thread_rng().sample_iter(&rand::distributions::Alphanumeric).take(24).map(char::from).collect();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let redirect = format!("http://127.0.0.1:{port}");
    let url = format!(
        "https://accounts.google.com/o/oauth2/v2/auth?client_id={}&redirect_uri={}&response_type=code&scope={}&code_challenge={}&code_challenge_method=S256&access_type=offline&prompt=select_account%20consent&state={}",
        urlencoding::encode(cfg.client_id.trim()),
        urlencoding::encode(&redirect),
        urlencoding::encode(SCOPES),
        challenge,
        csrf
    );
    tauri_plugin_opener::open_url(url, None::<&str>).map_err(|e| Error::msg(e.to_string()))?;

    // Wait (max 5 min) for the browser to hit the loopback redirect.
    // A minimal HTTP server: read one request, parse the query string,
    // answer with a small HTML page. The `??` below unwraps two layers: the
    // timeout's result, then the login's own result.
    let code = tokio::time::timeout(std::time::Duration::from_secs(300), async {
        loop {
            let (mut sock, _) = listener.accept().await?;
            let mut buf = vec![0u8; 8192];
            let n = sock.read(&mut buf).await?;
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let path = req.split_whitespace().nth(1).unwrap_or("").to_string();
            let query = path.split_once('?').map(|x| x.1).unwrap_or("");
            let mut code = None;
            let mut st = None;
            let mut err = None;
            for kv in query.split('&') {
                if let Some((k, v)) = kv.split_once('=') {
                    let v = urlencoding::decode(v).map(|c| c.into_owned()).unwrap_or_default();
                    match k {
                        "code" => code = Some(v),
                        "state" => st = Some(v),
                        "error" => err = Some(v),
                        _ => {}
                    }
                }
            }
            if code.is_none() && err.is_none() {
                // favicon or similar; ignore
                let _ = sock.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n").await;
                continue;
            }
            let ok = err.is_none() && st.as_deref() == Some(csrf.as_str());
            let html = if ok { "로그인 완료. 이 창을 닫고 앱으로 돌아가세요." } else { "로그인 실패. 앱에서 다시 시도하세요." };
            let body = format!("<html><meta charset='utf-8'><body style='font-family:sans-serif;padding:40px'>{html}</body></html>");
            let resp = format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            let _ = sock.write_all(resp.as_bytes()).await;
            if let Some(e) = err {
                return Err(Error::msg(format!("구글 로그인 거부: {e}")));
            }
            if !ok {
                return Err(Error::msg("OAuth state 불일치"));
            }
            return Ok::<String, Error>(code.unwrap());
        }
    })
    .await
    .map_err(|_| Error::msg("로그인 시간이 초과됐습니다 (5분)"))??;

    let tok: TokenResp = check(
        state
            .http
            .post(TOKEN_URL)
            .form(&with_secret(
                vec![
                    ("code", code.as_str()),
                    ("client_id", cfg.client_id.trim()),
                    ("redirect_uri", redirect.as_str()),
                    ("grant_type", "authorization_code"),
                    ("code_verifier", verifier.as_str()),
                ],
                &cfg.client_secret,
            ))
            .send()
            .await?,
    )
    .await?
    .json()
    .await?;
    let user = fetch_user(&state.http, &tok.access_token).await.ok();
    let email = user.as_ref().map(|u| u.0.clone());
    let picture = user.and_then(|u| u.1);
    start_session(app, &profile, email.as_deref(), |d| {
        d.google.picture = picture.clone();
        d.google.access_token = Some(tok.access_token.clone());
        d.google.expires_at = token_expiry(tok.expires_in);
        // This session belongs to the built-in client now.
        d.google.client_id.clear();
        d.google.client_secret.clear();
        d.google.refresh_token = tok.refresh_token.clone();
        d.google.email = email.clone();
        d.google.authorized = true;
    })
    .await?;
    Ok(email.unwrap_or_default())
}

/// Whether a login as `email` continues the account the stored Drive state
/// belongs to. Only a known, identical address counts: if either side is
/// unknown (never fetched, logged out, lookup failed) it may be another account.
fn same_account(d: &crate::device::DeviceConfig, email: Option<&str>) -> bool {
    matches!((d.google.email.as_deref(), email), (Some(a), Some(b)) if a == b)
}

/// Drops the Drive state of the previous account (in device.json): its file
/// ids and the sync point. Without the sync point the next sync merges both
/// sides instead of taking the other account's backup as "only Drive changed".
fn forget_drive_state(d: &mut crate::device::DeviceConfig) {
    forget_drive_ids(d);
    d.synced_local_modified = None;
}

/// Forgets the remembered Drive file ids and bumps `drive_epoch`, so Drive
/// work already running records nothing more (`record_drive`) and stops at
/// its next check (`drive_state`, `session_at`).
/// Used by: `forget_drive_state` (account switch), `logout`.
fn forget_drive_ids(d: &mut crate::device::DeviceConfig) {
    d.drive_epoch += 1;
    d.drive_file_id = None;
    d.drive_folder_id = None;
    d.drive_files_folder_id = None;
}

/// Ends the stored session: no token, not signed in, and a new `session`
/// number so refreshes of the old one still running cannot put a token back.
/// Keeps the email (and Drive state), so signing in again as the same
/// account continues it.
/// Used by: `access_token` (Android: the session can no longer be renewed),
/// `forget_login`.
fn clear_session(g: &mut crate::device::GoogleConfig) {
    g.session += 1;
    g.access_token = None;
    g.expires_at = 0;
    g.authorized = false;
}

/// `clear_session` plus the refresh token and the client that issued it
/// (the next login starts from the built-in client).
/// Used by: `access_token` (desktop: refresh token rejected), `logout`.
fn forget_login(g: &mut crate::device::GoogleConfig) {
    clear_session(g);
    g.refresh_token = None;
    g.client_id.clear();
    g.client_secret.clear();
}

/// Removes a file of the old account's Drive state; "already gone" is fine.
fn remove_if_present(p: &std::path::Path) -> std::io::Result<()> {
    match std::fs::remove_file(p) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Starts the session of a fresh login as `email`. On an account switch the old
/// account's Drive state goes first: with the DB-sync lock held (no sync is
/// mid-way, none starts) the merge base is removed - a login that cannot remove
/// it fails rather than merge against the other account's data - and then, in
/// one config update with the new session, the ids, sync point and file list.
async fn start_session(app: &AppHandle, profile: &str, email: Option<&str>, set: impl FnOnce(&mut crate::device::DeviceConfig)) -> Result<()> {
    let state = app.state::<AppState>();
    // The login belongs to the profile it was started in: never store it into
    // another one the user switched to meanwhile.
    let _profile = crate::hold(&state, None)?;
    if crate::profiles::active_id(app) != profile {
        return Err(Error::session("로그인하는 동안 프로필이 바뀌어 로그인을 중단했습니다. 다시 로그인해 주세요."));
    }
    // One account per profile: its data and Drive backup live in that profile.
    if let Some(e) = email {
        if crate::profiles::profile_with_email(app, e, profile).is_some() {
            return Err(Error::msg(format!("{e} 계정은 이미 다른 프로필에 있습니다. 계정 목록에서 그 프로필을 고르세요.")));
        }
    }
    let _no_sync = state.sync_lock.lock().await;
    let switched = !same_account(&state.device.get(), email);
    if switched {
        remove_if_present(&state.profile_dir().join("base.db")).map_err(|e| Error::msg(format!("이전 계정의 동기화 기준 파일(base.db)을 지우지 못해 로그인을 중단했습니다: {e}")))?;
    }
    let cache = crate::attachments::remote_cache_path(app);
    state.device.update(|d| {
        if switched {
            forget_drive_state(d);
            // Display-only cache; the next file sync rebuilds it.
            let _ = std::fs::remove_file(&cache);
        }
        set(d);
        // Unique across profiles too (time-based), so work of one profile's
        // session can never pass the session check of another.
        d.google.session = (d.google.session + 1).max(crate::db::now_ms() as u64);
    })?;
    Ok(())
}

/// A session error from work of an old session while a newer login is already
/// in place: the user just signed in, so it is not worth showing.
pub fn is_stale_session_error(app: &AppHandle, e: &Error) -> bool {
    matches!(e, Error::Session(_)) && crate::sync::logged_in(app)
}

/// Tells the screens a session ended on its own (expired, revoked, another
/// account's token), so a settings screen that is open shows 구글 로그인 now.
fn session_ended(app: &AppHandle) {
    use tauri::Emitter;
    let _ = app.emit("google-session-ended", ());
}

/// Drive access for one operation: a token and the Drive-state epoch it
/// belongs to (see `DeviceConfig::drive_epoch`).
/// Used by the backup calls; the file-sync calls use `session_at` instead.
async fn drive_session(app: &AppHandle) -> Result<(String, u64)> {
    let epoch = app.state::<AppState>().device.get().drive_epoch;
    let token = access_token(app).await?;
    // A login in between may have handed out the new account's token.
    drive_state(app, epoch)?;
    Ok((token, epoch))
}

/// A token for work that belongs to `epoch`'s account (a whole file-sync
/// pass): fails once the account has changed, so nothing listed with one
/// account is ever acted on with another's token.
async fn session_at(app: &AppHandle, epoch: u64) -> Result<String> {
    let (token, now) = drive_session(app).await?;
    if now != epoch {
        return Err(Error::session(ACCOUNT_SWITCHED));
    }
    Ok(token)
}

/// Error text for Drive work that outlived its account (see the module header).
pub const ACCOUNT_SWITCHED: &str = "구글 계정이 바뀌어 이전 계정의 작업을 중단했습니다";

/// The device state, as long as it still belongs to `epoch`'s account.
/// Also used as a plain check ("still the same account?") by attachments.rs.
pub fn drive_state(app: &AppHandle, epoch: u64) -> Result<crate::device::DeviceConfig> {
    let cfg = app.state::<AppState>().device.get();
    if cfg.drive_epoch != epoch {
        return Err(Error::session(ACCOUNT_SWITCHED));
    }
    Ok(cfg)
}

/// Records Drive state found by work of `epoch`'s account, unless the account
/// changed meanwhile. The check and the write happen under one config lock,
/// so a reset cannot slip in between. Used by: attachments.rs.
pub fn record_drive(app: &AppHandle, epoch: u64, f: impl FnOnce(&mut crate::device::DeviceConfig)) -> Result<()> {
    app.state::<AppState>().device.update(|d| {
        if d.drive_epoch == epoch {
            f(d);
        }
    })?;
    Ok(())
}

/// Android handed out a token for an account other than the signed-in one.
#[cfg_attr(desktop, allow(dead_code))]
pub const WRONG_ACCOUNT: &str = "폰에서 다른 구글 계정의 권한이 와서 사용하지 않았습니다. 설정 › 백업·동기화에서 다시 로그인해 주세요.";

/// Whether the stored session is still the one a refresh started from (`g`,
/// using `refresh`): same login, still signed in, same refresh token.
#[cfg_attr(mobile, allow(dead_code))]
fn same_session(d: &crate::device::DeviceConfig, g: &crate::device::GoogleConfig, refresh: &str) -> bool {
    d.google.session == g.session && d.google.authorized && d.google.refresh_token.as_deref() == Some(refresh)
}

/// A token arrived for a session that ended or was replaced meanwhile.
pub const SESSION_CHANGED: &str = "구글 로그인 상태가 바뀌어 이 작업을 중단했습니다. 다시 시도해 주세요.";

/// The login can no longer be refreshed; the user has to sign in again.
pub const LOGIN_EXPIRED: &str = "구글 로그인이 만료됐습니다. 설정 › 백업·동기화에서 다시 로그인해 주세요.";

/// Google Play services reports a missing connection as status 7 (NETWORK_ERROR).
#[cfg_attr(desktop, allow(dead_code))]
fn is_network_failure(msg: &str) -> bool {
    msg.contains("NETWORK_ERROR") || msg.trim_start().starts_with("7:") || msg.contains(": 7:")
}

/// Google no longer accepts the stored refresh token (expired - 7 days while
/// the OAuth app is in "Testing" - or revoked): end the session so the app
/// shows "logged out" and asks for a new login instead of failing every sync.
/// Only HTTP 400 with `invalid_grant` counts; other errors (network, 5xx)
/// keep the session.
#[cfg_attr(mobile, allow(dead_code))]
fn is_dead_grant(status: reqwest::StatusCode, body: &str) -> bool {
    status == reqwest::StatusCode::BAD_REQUEST && body.contains("invalid_grant")
}

// Android checks whose token a silent refresh returned.
#[cfg_attr(desktop, allow(dead_code))]
async fn fetch_email(http: &reqwest::Client, token: &str) -> Result<String> {
    Ok(fetch_user(http, token).await?.0)
}

/// The account's address and, with the profile scope, its picture.
async fn fetch_user(http: &reqwest::Client, token: &str) -> Result<(String, Option<String>)> {
    let v: Value = check(http.get("https://www.googleapis.com/oauth2/v3/userinfo").bearer_auth(token).send().await?).await?.json().await?;
    let picture = v["picture"].as_str().filter(|p| p.starts_with("https://")).map(String::from);
    Ok((v["email"].as_str().unwrap_or("").to_string(), picture))
}

/// Fetches the account picture when the profile has none: accounts signed in
/// before pictures were shown, or whose first fetch failed. No new login is
/// needed; the sign-in scopes already return it. Written only into the same,
/// still signed-in account (a switch or logout meanwhile leaves it alone).
pub async fn refresh_picture(app: &AppHandle) -> Result<bool> {
    let state = app.state::<AppState>();
    let g = state.device.get().google;
    if !g.authorized || g.email.is_none() || g.picture.is_some() {
        return Ok(false);
    }
    let token = access_token(app).await?;
    let (email, picture) = fetch_user(&state.http, &token).await?;
    if picture.is_none() {
        return Ok(false);
    }
    let mut changed = false;
    state.device.update(|d| {
        if d.google.session == g.session && d.google.authorized && d.google.email.as_deref() == Some(email.as_str()) && d.google.picture.is_none() {
            d.google.picture = picture.clone();
            changed = true;
        }
    })?;
    if changed {
        let _ = tauri::Emitter::emit(app, "profile-updated", ());
    }
    Ok(changed)
}

/// Returns a valid access token, refreshing (desktop) or asking the native
/// plugin (Android) when needed.
/// `g` is a snapshot taken at the start; every write afterwards first checks
/// that the stored session is still that one (a login, logout or other
/// refresh may have happened during the network call). Only one of the two
/// platform blocks below is compiled.
pub async fn access_token(app: &AppHandle) -> Result<String> {
    let state = app.state::<AppState>();
    let g = client(&state.device.get().google);
    if let Some(t) = &g.access_token {
        if g.expires_at > now_s() {
            return Ok(t.clone());
        }
    }
    #[cfg(mobile)]
    {
        if !g.authorized {
            return Err(Error::msg("구글 로그인이 필요합니다"));
        }
        // The token must be the signed-in account's: ask for that account, then
        // check whose token came back (the phone may have another account
        // selected). Without a known address there is nothing to check
        // against, so a fresh login is needed.
        // Anything but a passing network problem ends the session (keeping the
        // address and Drive state), so the screen offers 구글 로그인 right away
        // instead of a session that only fails. Re-login on Android is a tap.
        let end = |why: String| -> Result<String> {
            let mut ended = false;
            state.device.update(|d| {
                // Unless a new login happened meanwhile.
                if d.google.session == g.session {
                    ended = true;
                    // Keeps the address and Drive state; other refreshes of
                    // this session still running cannot put a token back.
                    clear_session(&mut d.google);
                }
            })?;
            // A newer login is fine: say nothing about signing in again.
            if !ended {
                return Err(Error::session(SESSION_CHANGED));
            }
            session_ended(app);
            Err(Error::session(why))
        };
        let Some(account) = g.email.clone().filter(|e| !e.is_empty()) else {
            return end(LOGIN_EXPIRED.into());
        };
        // Silent (non-interactive) authorization for the signed-in account.
        let r = match crate::mobile::google_authorize(app, false, Some(&account), false) {
            Ok(r) => r,
            Err(e) if e.to_string().contains(crate::mobile::NEEDS_CONSENT) => return end(LOGIN_EXPIRED.into()),
            Err(e) if is_network_failure(&e.to_string()) => return Err(e),
            // E.g. the signed-in account was removed from the phone.
            Err(e) => return end(format!("구글 권한을 다시 받아야 합니다 ({e}). 설정 › 백업·동기화에서 다시 로그인해 주세요.")),
        };
        let issued_to = match fetch_email(&state.http, &r.access_token).await {
            Ok(v) => v,
            // Google rejected the token it just gave: no use retrying it.
            Err(e) if e.to_string().starts_with("Google API 4") => return end(format!("구글 권한을 확인하지 못했습니다 ({e}). 다시 로그인해 주세요.")),
            Err(e) => return Err(e),
        };
        if !issued_to.eq_ignore_ascii_case(&account) {
            return end(WRONG_ACCOUNT.into());
        }
        let mut kept = false;
        state.device.update(|d| {
            // Only into the same session, and only while it is still signed in:
            // never revive one that ended or was logged out meanwhile.
            if d.google.session == g.session && d.google.authorized && d.google.email == g.email {
                d.google.access_token = Some(r.access_token.clone());
                d.google.expires_at = android_token_expiry();
                kept = true;
            }
        })?;
        if !kept {
            return Err(Error::session(SESSION_CHANGED));
        }
        return Ok(r.access_token);
    }
    #[cfg(desktop)]
    {
        let refresh = g.refresh_token.clone().ok_or_else(|| Error::msg("구글 로그인이 필요합니다"))?;
        let resp = state
            .http
            .post(TOKEN_URL)
            .form(&with_secret(vec![("client_id", g.client_id.trim()), ("refresh_token", refresh.as_str()), ("grant_type", "refresh_token")], &g.client_secret))
            .send()
            .await?;
        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            if is_dead_grant(status, &body) {
                let mut ended = false;
                state.device.update(|d| {
                    // Unless a logout or a new login happened meanwhile.
                    if same_session(d, &g, &refresh) {
                        ended = true;
                        forget_login(&mut d.google);
                    }
                })?;
                // The old token died, but a newer login (or a logout) replaced it:
                // nothing to tell the user about signing in again.
                if !ended {
                    return Err(Error::session(SESSION_CHANGED));
                }
                session_ended(app);
                return Err(Error::session(LOGIN_EXPIRED));
            }
            return Err(api_error(status, &body));
        }
        let tok: TokenResp = resp.json().await?;
        let mut kept = false;
        state.device.update(|d| {
            // Only into the same, still signed-in session: the token is not
            // handed out otherwise.
            if same_session(d, &g, &refresh) {
                d.google.access_token = Some(tok.access_token.clone());
                d.google.expires_at = token_expiry(tok.expires_in);
                kept = true;
            }
        })?;
        if !kept {
            return Err(Error::session(SESSION_CHANGED));
        }
        Ok(tok.access_token)
    }
}

/// Android login: the phone's account chooser and consent screen, then a new
/// session like `login_desktop`. There is no refresh token on Android; later
/// tokens come from silent re-authorization in `access_token`.
/// Returns the account's email.
#[cfg(mobile)]
pub async fn login_mobile(app: &AppHandle) -> Result<String> {
    let state = app.state::<AppState>();
    let profile = crate::profiles::active_id(app);
    // The user picks the account (profiles hold different ones); start_session
    // handles a switch and refuses an account another profile has.
    let r = crate::mobile::google_authorize(app, true, None, true)?;
    let user = fetch_user(&state.http, &r.access_token).await.ok();
    let email = r.email.clone().filter(|e| !e.is_empty()).or_else(|| user.as_ref().map(|u| u.0.clone()));
    let picture = user.and_then(|u| u.1);
    start_session(app, &profile, email.as_deref(), |d| {
        d.google.picture = picture.clone();
        d.google.access_token = Some(r.access_token.clone());
        d.google.expires_at = android_token_expiry();
        d.google.email = email.clone();
        d.google.authorized = true;
    })
    .await?;
    Ok(email.unwrap_or_default())
}

/// Revokes the token at Google (best effort, errors ignored) and clears the
/// session (email included), the Drive file ids and auto backup/load.
/// Because the email is cleared, the next login counts as a new account in
/// `same_account`, and `start_session` then resets the sync point and
/// `base.db` too.
pub async fn logout(app: &AppHandle) -> Result<()> {
    let state = app.state::<AppState>();
    let g = state.device.get().google;
    if let Some(t) = g.refresh_token.or(g.access_token) {
        let _ = state.http.post("https://oauth2.googleapis.com/revoke").form(&[("token", t)]).send().await;
    }
    state.device.update(|d| {
        // Work still running for the old session must not bring it back
        // (new `session`), nor record Drive ids found with the old account
        // (new `drive_epoch`).
        forget_login(&mut d.google);
        d.google.email = None;
        d.google.picture = None;
        forget_drive_ids(d);
        d.auto_backup = false;
        d.auto_load = false;
    })?;
    Ok(())
}

// ---------------- Drive ----------------

/// The Drive backup file's metadata. `size` is a string because the Drive
/// API sends it that way. `device`: "android" or "desktop", whichever
/// uploaded it.
#[derive(Debug, Clone, serde::Serialize)]
pub struct DriveFile {
    pub id: String,
    pub modified_time: Option<String>,
    pub size: Option<String>,
    /// `last_modified` of the uploaded DB contents (ms), stored as appProperty.
    pub local_modified: Option<i64>,
    pub device: Option<String>,
}

/// Drive API file JSON -> `DriveFile` (missing fields become None / "").
fn parse_drive_file(v: &Value) -> DriveFile {
    DriveFile {
        id: v["id"].as_str().unwrap_or("").to_string(),
        modified_time: v["modifiedTime"].as_str().map(String::from),
        size: v["size"].as_str().map(String::from),
        local_modified: v["appProperties"]["localModified"].as_str().and_then(|s| s.parse().ok()),
        device: v["appProperties"]["device"].as_str().map(String::from),
    }
}

/// drive.file scope only sees files this OAuth project created, so a name
/// query finds exactly our backup (shared by the desktop and Android clients
/// as long as both belong to the same Google Cloud project).
/// Returns the newest match (None if there is no backup yet) and remembers
/// its id. Used by: sync.rs, attachments.rs.
pub async fn find_backup(app: &AppHandle) -> Result<Option<DriveFile>> {
    let state = app.state::<AppState>();
    let (token, epoch) = drive_session(app).await?;
    let q = format!("name='{BACKUP_NAME}' and trashed=false");
    let v: Value = check(
        state
            .http
            .get(DRIVE_FILES)
            .bearer_auth(&token)
            .query(&[("q", q.as_str()), ("spaces", "drive"), ("fields", "files(id,name,modifiedTime,size,appProperties)"), ("orderBy", "modifiedTime desc")])
            .send()
            .await?,
    )
    .await?
    .json()
    .await?;
    let file = v["files"].as_array().and_then(|a| a.first()).map(parse_drive_file);
    if let Some(f) = &file {
        record_drive(app, epoch, |d| d.drive_file_id = Some(f.id.clone()))?;
    }
    Ok(file)
}

/// Id of the `SelfManager` folder on Drive: the remembered id, else found
/// by name, else created. The id is remembered for next time.
async fn ensure_folder(app: &AppHandle, token: &str, epoch: u64) -> Result<String> {
    if let Some(id) = drive_state(app, epoch)?.drive_folder_id {
        return Ok(id);
    }
    let id = find_or_create_folder(app, token, FOLDER_NAME, None).await?;
    record_drive(app, epoch, |d| d.drive_folder_id = Some(id.clone()))?;
    Ok(id)
}

/// Id of the Drive folder `name` (inside `parent` if given, else anywhere
/// the app can see): the first one found, else a newly created one.
/// Remembering the id is left to the caller.
/// Used by: `ensure_folder`, `ensure_files_folder`.
async fn find_or_create_folder(app: &AppHandle, token: &str, name: &str, parent: Option<&str>) -> Result<String> {
    const FOLDER_MIME: &str = "application/vnd.google-apps.folder";
    let state = app.state::<AppState>();
    let in_parent = parent.map(|p| format!("'{p}' in parents and ")).unwrap_or_default();
    let q = format!("name='{name}' and {in_parent}mimeType='{FOLDER_MIME}' and trashed=false");
    let v: Value = check(state.http.get(DRIVE_FILES).bearer_auth(token).query(&[("q", q.as_str()), ("fields", "files(id)")]).send().await?).await?.json().await?;
    if let Some(id) = v["files"].as_array().and_then(|a| a.first()).and_then(|f| f["id"].as_str()) {
        return Ok(id.to_string());
    }
    let mut meta = json!({"name": name, "mimeType": FOLDER_MIME});
    if let Some(p) = parent {
        meta["parents"] = json!([p]);
    }
    let created: Value = check(state.http.post(DRIVE_FILES).bearer_auth(token).json(&meta).send().await?).await?.json().await?;
    Ok(created["id"].as_str().unwrap_or("").to_string())
}

/// Uploads the DB snapshot at `path` (streamed, resumable: no 5MB multipart limit).
/// Overwrites the existing backup file if there is one (keeping its Drive
/// id), else creates it in the `SelfManager` folder. `local_modified` is
/// stored with it as an appProperty so other devices can compare versions
/// without downloading.
pub async fn upload_backup(app: &AppHandle, path: &std::path::Path, local_modified: i64) -> Result<DriveFile> {
    let (token, epoch) = drive_session(app).await?;
    let size = tokio::fs::metadata(path).await?.len();
    let existing = match drive_state(app, epoch)?.drive_file_id {
        Some(id) => Some(id),
        None => find_backup(app).await?.map(|f| f.id),
    };
    let device = if cfg!(target_os = "android") { "android" } else { "desktop" };
    let mut meta = json!({ "appProperties": { "localModified": local_modified.to_string(), "device": device } });
    if existing.is_none() {
        let folder = ensure_folder(app, &token, epoch).await?;
        meta["name"] = json!(BACKUP_NAME);
        meta["parents"] = json!([folder]);
    }
    let v = match resumable_upload(app, &token, path, size, meta, existing.as_deref()).await {
        Err(Error::Msg(m)) if m == "drive-file-missing" => {
            // The file was deleted from Drive; forget the id and create a new one.
            record_drive(app, epoch, |d| d.drive_file_id = None)?;
            // An async fn calling itself must box the future (its size would
            // otherwise be infinite); `Box::pin` does that.
            return Box::pin(upload_backup(app, path, local_modified)).await;
        }
        r => r?,
    };
    let f = parse_drive_file(&v);
    record_drive(app, epoch, |d| d.drive_file_id = Some(f.id.clone()))?;
    Ok(f)
}

/// The whole backup file's bytes, in memory (the DB is small; attachments
/// use the streaming `download_file`).
pub async fn download_backup(app: &AppHandle, id: &str) -> Result<Vec<u8>> {
    let state = app.state::<AppState>();
    let token = access_token(app).await?;
    let resp = check(state.http.get(format!("{DRIVE_FILES}/{id}?alt=media")).bearer_auth(&token).send().await?).await?;
    Ok(resp.bytes().await?.to_vec())
}

// ---------------- Calendar ----------------

/// All primary-calendar events between the two RFC 3339 times, following
/// page tokens. Recurring events come expanded into single instances, and
/// deleted ones are included (status "cancelled") so the sync can delete them.
pub async fn calendar_list(app: &AppHandle, time_min: &str, time_max: &str) -> Result<Vec<Value>> {
    let state = app.state::<AppState>();
    let token = access_token(app).await?;
    let q: Vec<(&str, String)> = vec![
        ("timeMin", time_min.to_string()),
        ("timeMax", time_max.to_string()),
        ("singleEvents", "true".into()),
        ("showDeleted", "true".into()),
        ("maxResults", "2500".into()),
    ];
    let mut out = Vec::new();
    each_page(&state.http, EVENTS_URL, &token, q, |v| {
        if let Some(items) = v["items"].as_array() {
            out.extend(items.iter().cloned());
        }
    })
    .await?;
    Ok(out)
}

/// Insert (id = None) or update a primary-calendar event. Returns the API object.
pub async fn calendar_put(app: &AppHandle, gcal_id: Option<&str>, body: &Value) -> Result<Value> {
    let state = app.state::<AppState>();
    let token = access_token(app).await?;
    let base = EVENTS_URL;
    let req = match gcal_id {
        Some(id) => state.http.put(format!("{base}/{}", urlencoding::encode(id))),
        None => state.http.post(base),
    };
    Ok(check(req.bearer_auth(&token).json(body).send().await?).await?.json().await?)
}

/// Deletes a primary-calendar event; one already gone counts as success.
pub async fn calendar_delete(app: &AppHandle, gcal_id: &str) -> Result<()> {
    let state = app.state::<AppState>();
    let token = access_token(app).await?;
    let url = format!("{EVENTS_URL}/{}", urlencoding::encode(gcal_id));
    // 404/410 = already gone, which is what we wanted.
    delete_gone_ok(&state.http, &url, &token, &[404, 410]).await
}

// ---------------- Attachment files (SelfManager/files/<sha256>) ----------------

/// Id of `SelfManager/files` (remembered, found, or created), like
/// `ensure_folder` one level down.
async fn ensure_files_folder(app: &AppHandle, token: &str, epoch: u64) -> Result<String> {
    if let Some(id) = drive_state(app, epoch)?.drive_files_folder_id {
        return Ok(id);
    }
    let parent = ensure_folder(app, token, epoch).await?;
    let id = find_or_create_folder(app, token, "files", Some(&parent)).await?;
    record_drive(app, epoch, |d| d.drive_files_folder_id = Some(id.clone()))?;
    Ok(id)
}

/// sha256 -> Drive file id of every stored attachment.
pub async fn list_files(app: &AppHandle, epoch: u64) -> Result<std::collections::HashMap<String, String>> {
    let state = app.state::<AppState>();
    let token = session_at(app, epoch).await?;
    let folder = ensure_files_folder(app, &token, epoch).await?;
    let q: Vec<(&str, String)> = vec![("q", format!("'{folder}' in parents and trashed=false")), ("fields", "nextPageToken,files(id,name)".into()), ("pageSize", "1000".into())];
    let mut out = std::collections::HashMap::new();
    each_page(&state.http, DRIVE_FILES, &token, q, |v| {
        for f in v["files"].as_array().into_iter().flatten() {
            if let (Some(name), Some(id)) = (f["name"].as_str(), f["id"].as_str()) {
                out.insert(name.to_string(), id.to_string());
            }
        }
    })
    .await?;
    Ok(out)
}

/// Streams a file to Drive through a resumable session (no size limit, never
/// held in memory). `existing` = Drive id to overwrite, else a new file.
/// Two requests: the first sends the metadata and gets an upload URL (the
/// `location` header); the second streams the bytes there in 1 MB pieces.
/// Returns the Drive file JSON. Fails with the special message
/// "drive-file-missing" when `existing` no longer exists (handled by
/// `upload_backup`).
pub async fn resumable_upload(app: &AppHandle, token: &str, path: &std::path::Path, size: u64, meta: Value, existing: Option<&str>) -> Result<Value> {
    use futures_util::stream;
    use tokio::io::AsyncReadExt;
    let state = app.state::<AppState>();
    let fields = "fields=id,modifiedTime,size,appProperties";
    let url = match existing {
        Some(id) => format!("https://www.googleapis.com/upload/drive/v3/files/{id}?uploadType=resumable&{fields}"),
        None => format!("https://www.googleapis.com/upload/drive/v3/files?uploadType=resumable&{fields}"),
    };
    let req = if existing.is_some() { state.http.patch(url) } else { state.http.post(url) };
    let init = req.bearer_auth(token).header("X-Upload-Content-Length", size.to_string()).json(&meta).send().await?;
    if init.status().as_u16() == 404 && existing.is_some() {
        return Err(Error::msg("drive-file-missing"));
    }
    let init = check(init).await?;
    let session = init.headers().get("location").and_then(|v| v.to_str().ok()).ok_or_else(|| Error::msg("업로드 세션을 열지 못했습니다"))?.to_string();
    let file = tokio::fs::File::open(path).await?;
    // `unfold` builds a lazy stream (like a Python generator): each step
    // reads the next 1 MB and passes the file on to the following step.
    let body = stream::unfold(file, |mut f| async move {
        let mut buf = vec![0u8; 1 << 20];
        match f.read(&mut buf).await {
            Ok(0) => None,
            Ok(n) => {
                buf.truncate(n);
                Some((Ok::<Vec<u8>, std::io::Error>(buf), f))
            }
            Err(e) => Some((Err(e), f)),
        }
    });
    let resp = state
        .http
        .put(session)
        .timeout(std::time::Duration::from_secs(6 * 3600))
        .header("Content-Length", size.to_string())
        .body(reqwest::Body::wrap_stream(body))
        .send()
        .await?;
    Ok(check(resp).await?.json().await?)
}

/// Uploads one attachment as `SelfManager/files/<sha>`. Refused if the
/// account changed since `epoch`.
pub async fn upload_file(app: &AppHandle, epoch: u64, sha: &str, path: &std::path::Path, size: u64) -> Result<()> {
    let token = session_at(app, epoch).await?;
    let folder = ensure_files_folder(app, &token, epoch).await?;
    resumable_upload(app, &token, path, size, json!({ "name": sha, "parents": [folder] }), None).await?;
    Ok(())
}

/// Downloads to `<dest>.part`, checks the hash, then moves into place.
/// `id` is the Drive file id; `sha` the expected content hash (= its name).
pub async fn download_file(app: &AppHandle, epoch: u64, id: &str, dest: &std::path::Path, sha: &str) -> Result<()> {
    use futures_util::StreamExt;
    use tokio::io::AsyncWriteExt;
    let state = app.state::<AppState>();
    let token = session_at(app, epoch).await?;
    let resp = check(state.http.get(format!("{DRIVE_FILES}/{id}?alt=media")).timeout(std::time::Duration::from_secs(6 * 3600)).bearer_auth(&token).send().await?).await?;
    tokio::fs::create_dir_all(dest.parent().unwrap()).await?;
    let part = dest.with_extension("part");
    let mut f = tokio::fs::File::create(&part).await?;
    let mut h = Sha256::new();
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        h.update(&chunk);
        f.write_all(&chunk).await?;
    }
    f.flush().await?;
    drop(f);
    if format!("{:x}", h.finalize()) != sha {
        let _ = tokio::fs::remove_file(&part).await;
        return Err(Error::msg("받은 파일이 손상됐습니다 (해시 불일치)"));
    }
    tokio::fs::rename(&part, dest).await?;
    Ok(())
}

/// Deletes one attachment file on Drive; already gone (404) counts as success.
pub async fn delete_file(app: &AppHandle, epoch: u64, id: &str) -> Result<()> {
    let state = app.state::<AppState>();
    let token = session_at(app, epoch).await?;
    delete_gone_ok(&state.http, &format!("{DRIVE_FILES}/{id}"), &token, &[404]).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::GoogleConfig;

    #[test]
    fn a_session_keeps_the_client_that_issued_its_token() {
        let legacy = GoogleConfig { client_id: "old-client".into(), client_secret: "old-secret".into(), refresh_token: Some("r".into()), ..Default::default() };
        let c = client(&legacy);
        assert_eq!((c.client_id.as_str(), c.client_secret.as_str()), ("old-client", "old-secret"), "refresh needs the issuing client");

        // No session: a stored client from an older version is not used.
        let stale = GoogleConfig { refresh_token: None, ..legacy.clone() };
        assert_eq!(client(&stale).client_id, option_env!("SM_GOOGLE_CLIENT_ID").unwrap_or(""));
        // A session from the built-in client (nothing stored) uses the built-in one.
        let fresh = GoogleConfig { refresh_token: Some("r".into()), ..Default::default() };
        assert_eq!(client(&fresh).client_id, option_env!("SM_GOOGLE_CLIENT_ID").unwrap_or(""));
        // A new login always starts from the built-in client.
        assert_eq!(built_in(&legacy).client_id, option_env!("SM_GOOGLE_CLIENT_ID").unwrap_or(""));
    }

    #[test]
    fn a_refresh_only_touches_the_session_it_started_from() {
        let mut d = crate::device::DeviceConfig::default();
        d.google.session = 3;
        d.google.authorized = true;
        d.google.refresh_token = Some("r".into());
        let started = d.google.clone();
        assert!(same_session(&d, &started, "r"));
        // A new login, even one that got the same refresh token back.
        d.google.session = 4;
        assert!(!same_session(&d, &started, "r"));
        // Logged out (or ended) meanwhile.
        d.google.session = 3;
        d.google.authorized = false;
        assert!(!same_session(&d, &started, "r"));
        d.google.authorized = true;
        d.google.refresh_token = Some("other".into());
        assert!(!same_session(&d, &started, "r"));
    }

    #[test]
    fn only_a_network_problem_keeps_an_android_session() {
        assert!(is_network_failure("7: NETWORK_ERROR"));
        assert!(is_network_failure("com.google.android.gms.common.api.ApiException: 7: "));
        assert!(!is_network_failure("구글 재로그인이 필요합니다"));
        assert!(!is_network_failure("4: SIGN_IN_REQUIRED"));
    }

    #[test]
    fn only_a_rejected_refresh_token_ends_the_session() {
        let body = r#"{ "error": "invalid_grant", "error_description": "Token has been expired or revoked." }"#;
        assert!(is_dead_grant(reqwest::StatusCode::BAD_REQUEST, body));
        // A network hiccup or server error must not log the user out.
        assert!(!is_dead_grant(reqwest::StatusCode::INTERNAL_SERVER_ERROR, body));
        assert!(!is_dead_grant(reqwest::StatusCode::BAD_REQUEST, r#"{ "error": "invalid_request" }"#));
    }

    #[test]
    fn drive_state_is_kept_only_for_the_same_known_account() {
        let mut d = crate::device::DeviceConfig::default();
        d.google.email = Some("a@example.com".into());
        // Same account again (e.g. after the login expired): keep it.
        assert!(same_account(&d, Some("a@example.com")));
        // Another account, or one whose address is unknown on either side: drop it.
        assert!(!same_account(&d, Some("b@example.com")));
        assert!(!same_account(&d, None));
        d.google.email = None;
        assert!(!same_account(&d, Some("a@example.com")));

        d.drive_file_id = Some("f".into());
        d.drive_folder_id = Some("d".into());
        d.drive_files_folder_id = Some("x".into());
        d.synced_local_modified = Some(5);
        forget_drive_state(&mut d);
        assert!(d.drive_file_id.is_none() && d.drive_folder_id.is_none() && d.drive_files_folder_id.is_none());
        assert!(d.synced_local_modified.is_none(), "the next sync must not trust the old account's sync point");
        assert_eq!(d.drive_epoch, 1, "work started before the reset can no longer record anything");
    }
}
