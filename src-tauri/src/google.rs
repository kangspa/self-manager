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
//!   (desktop: refresh token; Android: silent re-authorization, checked with
//!   Google's tokeninfo for whose it is and how long it really lasts). Every
//!   REST call below runs through `authed`: a token Google refuses (401) is
//!   dropped - on Android from Play services' cache too - and the call made
//!   once more with a fresh one.
//! - Drive backup (sync.rs): `find_backup`, `upload_backup`, `download_to`.
//! - Conversations (chat_sync.rs): `find_chat`, `find_chat_trashed`,
//!   `upload_chat`, `download_to`, `retire_chat_copy`, `delete_file`, for
//!   `SelfManager/selfmanager-chat.db` (in the folder
//!   itself, never under `files/`, whose unused files are cleaned up).
//! - Calendar (calendar.rs): `calendar_list`, `calendar_get`, `calendar_put`, `calendar_delete`.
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
//!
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

use crate::device::SeenBackup;
use crate::error::{Error, Result};
use crate::AppState;

/// OAuth scopes, space-separated: only files this app created on Drive,
/// calendar events, and the account's email / picture. Used by: mobile.rs.
pub const SCOPES: &str = "https://www.googleapis.com/auth/drive.file https://www.googleapis.com/auth/calendar.events https://www.googleapis.com/auth/userinfo.email https://www.googleapis.com/auth/userinfo.profile";
const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const BACKUP_NAME: &str = "selfmanager-backup.db";
/// The conversations file (chat_sync.rs), next to the backup. Older versions
/// look only for `BACKUP_NAME` and never touch it.
const CHAT_NAME: &str = "selfmanager-chat.db";
const FOLDER_NAME: &str = "SelfManager";
/// Drive files endpoint (search, create, delete, `/<id>?alt=media` download).
const DRIVE_FILES: &str = "https://www.googleapis.com/drive/v3/files";
/// Events of the primary calendar.
const EVENTS_URL: &str = "https://www.googleapis.com/calendar/v3/calendars/primary/events";

/// The token endpoint's JSON reply. `expires_in` is in seconds;
/// `refresh_token` comes only with the first (authorization-code) exchange;
/// `scope` lists what the user allowed.
#[derive(Deserialize)]
struct TokenResp {
    access_token: String,
    expires_in: Option<i64>,
    refresh_token: Option<String>,
    scope: Option<String>,
}

/// Whether the user left the Drive box on Google's consent screen unticked:
/// the login would look fine, but no backup could ever work. Google's list
/// `scope` is separated by spaces; without one nothing is known, and the login
/// goes on. Used by: `login_desktop`, `login_mobile`.
fn lacks_drive(scope: Option<&str>) -> bool {
    let granted = scope.unwrap_or_default();
    !granted.trim().is_empty() && !granted.split_whitespace().any(|s| s == DRIVE_SCOPE)
}

const DRIVE_SCOPE: &str = "https://www.googleapis.com/auth/drive.file";

/// Shown for `lacks_drive`. The token is not revoked: that would end the access
/// of the user's other devices as well.
const TICK_DRIVE: &str =
    "구글 로그인 화면에서 Google 드라이브 항목에 체크한 뒤 다시 로그인해 주세요.";

/// `g` with the OAuth client baked in from .env at build time (users never enter one).
fn built_in(g: &crate::device::GoogleConfig) -> crate::device::GoogleConfig {
    let mut g = g.clone();
    g.client_id = option_env!("SM_GOOGLE_CLIENT_ID").unwrap_or("").to_string();
    g.client_secret = option_env!("SM_GOOGLE_CLIENT_SECRET")
        .unwrap_or("")
        .to_string();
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

/// The longest a token from the Android plugin is used (seconds). Google
/// tokens last an hour from when they were *issued*, and Play services hands
/// out its cached token, which may be much older: the real remaining time
/// comes from Google (`token_info`), this only caps it.
#[cfg_attr(desktop, allow(dead_code))]
const ANDROID_TOKEN_SECS: i64 = 50 * 60;

/// How long a token from the Android plugin is used when Google could not say
/// (tokeninfo unreachable): briefly, so it is checked again soon.
#[cfg_attr(desktop, allow(dead_code))]
const ANDROID_UNKNOWN_SECS: i64 = 5 * 60;

/// A cached token with less time than this left (seconds) is not used: Play
/// services is asked for a new one instead.
#[cfg_attr(desktop, allow(dead_code))]
const MIN_TOKEN_LEFT: i64 = 5 * 60;

/// When a token from the Android plugin stops being used, at `now` (seconds),
/// given what Google reported as its remaining lifetime (`expires_in`): that
/// minus a minute of margin, at most `ANDROID_TOKEN_SECS`; unknown, briefly.
/// The margin never takes the whole rest of the lifetime (up to a minute of
/// it is kept): a nearly expired token that Play services hands back even
/// after being asked for a new one (clearing its cache failed) is then used
/// for what is left, instead of each call repeating the whole renewal. A call
/// it no longer covers gets a 401 and is retried (`retry_unauthorized`).
/// Used by: `login_mobile`, `access_token` (Android re-authorization).
#[cfg_attr(desktop, allow(dead_code))]
fn android_expiry_at(now: i64, expires_in: Option<i64>) -> i64 {
    now + expires_in
        .map(|s| (s - 60).max(s.min(60)).max(0))
        .unwrap_or(ANDROID_UNKNOWN_SECS)
        .min(ANDROID_TOKEN_SECS)
}

/// What Google's tokeninfo endpoint says about an access token.
#[derive(Debug, Default)]
#[cfg_attr(desktop, allow(dead_code))]
struct TokenInfo {
    /// The account it was issued to (present with the email scope).
    email: Option<String>,
    /// Seconds it stays valid.
    expires_in: Option<i64>,
    /// What it may be used for (see `lacks_drive`).
    scope: Option<String>,
}

/// tokeninfo JSON -> `TokenInfo` (it sends numbers as strings).
#[cfg_attr(desktop, allow(dead_code))]
fn parse_token_info(v: &Value) -> TokenInfo {
    let expires_in = v["expires_in"]
        .as_i64()
        .or_else(|| v["expires_in"].as_str().and_then(|s| s.trim().parse().ok()));
    let email = v["email"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);
    TokenInfo {
        email,
        expires_in,
        scope: v["scope"].as_str().map(String::from),
    }
}

/// Asks Google about `token` (who it belongs to, how long it lasts). A token
/// Google no longer accepts fails with a 4xx `api_error` (`is_refused`).
/// Used by: `access_token`, `login_mobile` (Android only).
#[cfg_attr(desktop, allow(dead_code))]
async fn token_info(http: &reqwest::Client, token: &str) -> Result<TokenInfo> {
    let v: Value = check(
        http.get("https://oauth2.googleapis.com/tokeninfo")
            .query(&[("access_token", token)])
            .send()
            .await?,
    )
    .await?
    .json()
    .await?;
    Ok(parse_token_info(&v))
}

/// Whether a token from Play services must be swapped for a fresh one first:
/// Google refused it, or it is about to expire (an old cached copy).
#[cfg_attr(desktop, allow(dead_code))]
fn stale_token(info: &Result<TokenInfo>) -> bool {
    match info {
        Ok(i) => i.expires_in.is_some_and(|s| s < MIN_TOKEN_LEFT),
        Err(e) => is_refused(e),
    }
}

/// The error for a failed Google call: the status and the first 400
/// characters of the body. Used by: `check`, `access_token` (desktop refresh,
/// which reads the body itself first).
fn api_error(status: reqwest::StatusCode, body: &str) -> Error {
    Error::Google {
        status,
        body: body.chars().take(400).collect(),
    }
}

/// The status of a Google reply that was an error; None for any other error.
fn status_of(e: &Error) -> Option<u16> {
    match e {
        Error::Google { status, .. } => Some(status.as_u16()),
        _ => None,
    }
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

/// Google refused the access token itself (HTTP 401): it expired early, was
/// revoked, or is a stale copy handed back from a cache.
fn is_unauthorized(e: &Error) -> bool {
    status_of(e) == Some(401)
}

/// Google refused the token: tokeninfo answers 400 (`invalid_token`) for a
/// dead one, userinfo 401. Other replies (429, 5xx) say nothing about it.
fn is_refused(e: &Error) -> bool {
    matches!(status_of(e), Some(400 | 401))
}

/// The account did not allow this app what the call needs (a box left unticked
/// at the login): Google's reply says so in English only.
fn lacks_permission(e: &Error) -> bool {
    matches!(e, Error::Google { status, body } if status.as_u16() == 403
        && body.contains("insufficient authentication scopes"))
}

/// Shown for `lacks_permission`.
const TICK_ALL: &str = "구글 로그인에서 이 기능의 권한이 빠져 있습니다. 설정 › 백업·동기화에서 로그아웃한 뒤 다시 로그인하면서 권한 항목에 모두 체크해 주세요.";

/// Google refused even a freshly fetched token: shown instead of its raw 401
/// reply, which says nothing to the user.
const REFUSED_AGAIN: &str =
    "구글이 로그인 권한을 받아들이지 않았습니다. 설정 › 백업·동기화에서 다시 로그인해 주세요.";

/// Runs `call` with a token from `get`. A token Google refuses (401) is
/// dropped by `reject`, and `call` runs once more with a fresh one: one dead
/// token must not fail every call until its recorded expiry. Only a 401 is
/// retried; the request was then not carried out, so repeating it is safe.
/// A second 401 drops that token too and fails with `REFUSED_AGAIN`.
/// Used by: `authed` (the real calls), the tests.
async fn retry_unauthorized<T, GF, CF, RF>(
    get: impl Fn() -> GF,
    call: impl Fn(String) -> CF,
    reject: impl Fn(String) -> RF,
    same: impl Fn() -> bool,
) -> Result<T>
where
    GF: std::future::Future<Output = Result<String>>,
    CF: std::future::Future<Output = Result<T>>,
    RF: std::future::Future<Output = ()>,
{
    // `same`: still the session (account) the work started in. A token fetched
    // after a login, logout or profile switch belongs to another account, so
    // the request (e.g. a calendar event) must not be sent with it.
    let token = get().await?;
    if !same() {
        return Err(Error::session(SESSION_CHANGED));
    }
    match call(token.clone()).await {
        Err(e) if is_unauthorized(&e) => {
            reject(token.clone()).await;
            if !same() {
                return Err(Error::session(SESSION_CHANGED));
            }
            let fresh = get().await?;
            if !same() {
                return Err(Error::session(SESSION_CHANGED));
            }
            match call(fresh.clone()).await {
                Err(e) if is_unauthorized(&e) => {
                    eprintln!("google token refused twice: {e}");
                    reject(fresh.clone()).await;
                    Err(Error::msg(REFUSED_AGAIN))
                }
                r => r,
            }
        }
        r => r,
    }
}

/// `retry_unauthorized` with this app's token store (`reject_token`).
/// Every Drive / Calendar call below goes through it.
async fn authed<T, GF, CF>(
    app: &AppHandle,
    get: impl Fn() -> GF,
    call: impl Fn(String) -> CF,
) -> Result<T>
where
    GF: std::future::Future<Output = Result<String>>,
    CF: std::future::Future<Output = Result<T>>,
{
    // Bound to the active profile for the whole call, retry included: a
    // profile switch cannot happen in between (it only try-locks for writing,
    // so this nested try-read never waits on it), so a switch away and back
    // cannot hand this call the other profile's token while the session key
    // below still looks unchanged. During a switch this fails at once (BUSY).
    let state = app.state::<AppState>();
    let _profile = crate::hold(&state, None)?;
    // The account the call belongs to, taken before any token is fetched
    // (a login or logout within the profile still changes it).
    let key = |app: &AppHandle| {
        let d = app.state::<AppState>().device.get();
        (d.google.session, d.google.email.clone(), d.drive_epoch)
    };
    let started = key(app);
    retry_unauthorized(get, call, |t| reject_token(app, t), || key(app) == started)
        .await
        .map_err(|e| {
            if lacks_permission(&e) {
                Error::msg(TICK_ALL)
            } else {
                e
            }
        })
}

/// Forgets an access token Google refused: the stored copy (only while it is
/// still the stored one) so the next `access_token` gets a new one, and on
/// Android also Play services' cached copy, which it would otherwise hand
/// back again on the next request.
async fn reject_token(app: &AppHandle, token: String) {
    let _ = app.state::<AppState>().device.update(|d| {
        if d.google.access_token.as_deref() == Some(token.as_str()) {
            d.google.access_token = None;
            d.google.expires_at = 0;
        }
    });
    #[cfg(mobile)]
    {
        if let Err(e) = crate::mobile::google_clear_token_bg(app, &token).await {
            eprintln!("clear google token: {e}");
        }
    }
}

/// Sends a DELETE; success, or a status in `gone` ("already deleted"),
/// counts as done, anything else is a `check` error.
/// Used by: `calendar_delete` (404/410), `delete_file` (404).
async fn delete_gone_ok(
    http: &reqwest::Client,
    url: &str,
    token: &str,
    gone: &[u16],
) -> Result<()> {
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
async fn each_page(
    http: &reqwest::Client,
    url: &str,
    token: &str,
    query: Vec<(&str, String)>,
    mut each: impl FnMut(&Value),
) -> Result<()> {
    let mut page: Option<String> = None;
    loop {
        let mut q = query.clone();
        if let Some(p) = &page {
            q.push(("pageToken", p.clone()));
        }
        let v: Value = check(http.get(url).bearer_auth(token).query(&q).send().await?)
            .await?
            .json()
            .await?;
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
///
/// Returns the account's email; fails if it could not be read (`known_email`).
#[cfg(desktop)]
pub async fn login_desktop(app: &AppHandle) -> Result<String> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let state = app.state::<AppState>();
    let profile = crate::profiles::active_id(app);
    // A new login always uses the built-in client.
    let cfg = built_in(&state.device.get().google);
    if cfg.client_id.trim().is_empty() {
        return Err(Error::msg(
            "이 빌드에는 구글 OAuth 클라이언트 ID가 없습니다 (.env의 GOOGLE_CLIENT_ID)",
        ));
    }
    let verifier: String = rand::thread_rng()
        .sample_iter(&rand::distributions::Alphanumeric)
        .take(64)
        .map(char::from)
        .collect();
    let challenge = b64url(&Sha256::digest(verifier.as_bytes()));
    let csrf: String = rand::thread_rng()
        .sample_iter(&rand::distributions::Alphanumeric)
        .take(24)
        .map(char::from)
        .collect();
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
            // Browsers open spare connections they send nothing on: the real
            // answer waits behind them.
            let read = tokio::time::timeout(std::time::Duration::from_secs(5), sock.read(&mut buf));
            let n = match read.await {
                Ok(Ok(n)) if n > 0 => n,
                _ => continue,
            };
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let path = req.split_whitespace().nth(1).unwrap_or("").to_string();
            let Some(answer) = redirect_answer(&path, &csrf) else {
                // favicon or similar, or not from this login; ignore
                let _ = sock.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n").await;
                continue;
            };
            let html = if answer.is_ok() { "로그인 완료. 이 창을 닫고 앱으로 돌아가세요." } else { "로그인 실패. 앱에서 다시 시도하세요." };
            let body = format!("<html><meta charset='utf-8'><body style='font-family:sans-serif;padding:40px'>{html}</body></html>");
            let resp = format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            let _ = sock.write_all(resp.as_bytes()).await;
            return answer;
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
    if lacks_drive(tok.scope.as_deref()) {
        return Err(Error::msg(TICK_DRIVE));
    }
    let user = fetch_user(&state.http, &tok.access_token).await.ok();
    let email = known_email(user.as_ref().map(|u| u.0.clone()))?;
    let picture = user.and_then(|u| u.1);
    start_session(app, &profile, Some(&email), |d| {
        d.google.picture = picture.clone();
        d.google.access_token = Some(tok.access_token.clone());
        d.google.expires_at = token_expiry(tok.expires_in);
        // This session belongs to the built-in client now.
        d.google.client_id.clear();
        d.google.client_secret.clear();
        d.google.refresh_token = tok.refresh_token.clone();
        d.google.email = Some(email.clone());
        d.google.authorized = true;
    })
    .await?;
    Ok(email)
}

/// Google's answer in the address `path` the browser was sent to: the code, or
/// the user's refusal. None unless it carries this login's `state` (Google sends
/// it back with a refusal too): any program or web page can call the local port,
/// and must not be able to end the login. Used by: `login_desktop`.
#[cfg(desktop)]
fn redirect_answer(path: &str, state: &str) -> Option<Result<String>> {
    let query = path.split_once('?')?.1;
    let get = |key: &str| {
        query
            .split('&')
            .filter_map(|kv| kv.split_once('='))
            .find(|(k, _)| *k == key)
            .and_then(|(_, v)| urlencoding::decode(v).ok())
            .map(|v| v.into_owned())
    };
    if get("state")? != state {
        return None;
    }
    match get("error") {
        Some(e) => Some(Err(Error::msg(format!("구글 로그인 거부: {e}")))),
        None => get("code").map(Ok),
    }
}

/// A login whose account address could not be read is refused.
/// `start_session` counts an unknown address as another account and drops
/// the sync point and merge base (`base.db`); the next sync would then see
/// every difference as a conflict. Android also needs the address to renew
/// tokens (`access_token`). Used by: `login_desktop`, `login_mobile`.
fn known_email(email: Option<String>) -> Result<String> {
    email
        .map(|e| e.trim().to_string())
        .filter(|e| !e.is_empty())
        .ok_or_else(|| Error::msg(NO_EMAIL))
}

/// The login could not read the account's address (see `known_email`).
const NO_EMAIL: &str = "구글 계정 주소를 확인하지 못해 로그인을 마치지 못했습니다. 네트워크를 확인하고 다시 로그인해 주세요.";

/// Whether a login as `email` continues the account the stored Drive state
/// belongs to. Only a known, identical address counts: if either side is
/// unknown (never fetched, logged out, lookup failed) it may be another account.
fn same_account(d: &crate::device::DeviceConfig, email: Option<&str>) -> bool {
    matches!((d.google.email.as_deref(), email), (Some(a), Some(b)) if a.eq_ignore_ascii_case(b))
}

/// The account whose data this profile holds, when a login as `email` would mix
/// it with another one's: the next sync would merge everything here into that
/// account's Drive. The address is kept when a login expires and cleared by a
/// logout, which therefore stays the way to change the account on purpose.
fn belongs_to_other<'a>(d: &'a crate::device::DeviceConfig, email: &str) -> Option<&'a str> {
    d.google
        .email
        .as_deref()
        .filter(|a| !a.trim().is_empty() && !a.eq_ignore_ascii_case(email))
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
    d.upload_over = None;
}

/// Remembers `id` as the backup this device is now in step with. Set together
/// with the sync point and nowhere else (sync.rs): the two say something about
/// Drive only for one and the same file. The folders remembered with another
/// backup may be gone with it, so they are looked up again.
pub fn remember_backup(d: &mut crate::device::DeviceConfig, id: &str) {
    if d.drive_file_id.as_deref() != Some(id) {
        d.drive_folder_id = None;
        d.drive_files_folder_id = None;
        d.drive_file_id = Some(id.to_string());
    }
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
async fn start_session(
    app: &AppHandle,
    profile: &str,
    email: Option<&str>,
    set: impl FnOnce(&mut crate::device::DeviceConfig),
) -> Result<()> {
    let state = app.state::<AppState>();
    // The login belongs to the profile it was started in: never store it into
    // another one the user switched to meanwhile.
    let _profile = crate::hold(&state, None)?;
    if crate::profiles::active_id(app) != profile {
        return Err(Error::session(
            "로그인하는 동안 프로필이 바뀌어 로그인을 중단했습니다. 다시 로그인해 주세요.",
        ));
    }
    // One account per profile: its data and Drive backup live in that profile.
    if let Some(e) = email {
        if crate::profiles::profile_with_email(app, e, profile).is_some() {
            return Err(Error::msg(format!(
                "{e} 계정은 이미 다른 프로필에 있습니다. 계정 목록에서 그 프로필을 고르세요."
            )));
        }
        if let Some(a) = belongs_to_other(&state.device.get(), e) {
            return Err(Error::msg(format!(
                "여기에는 {a} 계정의 내용이 들어 있어 {e} 계정으로 로그인하지 않았습니다. {a} 계정으로 로그인하거나, 계정 목록의 '다른 계정 추가'로 {e} 계정을 따로 추가해 주세요. 이 내용을 {e} 계정으로 옮기려면 먼저 로그아웃해 주세요."
            )));
        }
    }
    let _no_sync = state.sync_lock.lock().await;
    let switched = !same_account(&state.device.get(), email);
    if switched {
        // Also the one an upload was about to make (sync.rs `finish_upload`).
        for name in ["base.db", crate::sync::NEXT_BASE] {
            remove_if_present(&state.profile_dir().join(name)).map_err(|e| {
                Error::msg(format!(
                    "이전 계정의 동기화 기준 파일({name})을 지우지 못해 로그인을 중단했습니다: {e}"
                ))
            })?;
        }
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
pub fn record_drive(
    app: &AppHandle,
    epoch: u64,
    f: impl FnOnce(&mut crate::device::DeviceConfig),
) -> Result<()> {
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
fn same_session(
    d: &crate::device::DeviceConfig,
    g: &crate::device::GoogleConfig,
    refresh: &str,
) -> bool {
    d.google.session == g.session
        && d.google.authorized
        && d.google.refresh_token.as_deref() == Some(refresh)
}

/// A token arrived for a session that ended or was replaced meanwhile.
pub const SESSION_CHANGED: &str =
    "구글 로그인 상태가 바뀌어 이 작업을 중단했습니다. 다시 시도해 주세요.";

/// The login can no longer be refreshed; the user has to sign in again.
pub const LOGIN_EXPIRED: &str =
    "구글 로그인이 만료됐습니다. 설정 › 백업·동기화에서 다시 로그인해 주세요.";

/// Google Play services reports a missing connection as status 7 (NETWORK_ERROR).
/// A Play services call that timed out (`AUTH_TIMEOUT`) counts too: it says
/// nothing about the login, so the session is kept and retried later.
#[cfg_attr(desktop, allow(dead_code))]
fn is_network_failure(msg: &str) -> bool {
    msg.contains("NETWORK_ERROR")
        || msg.trim_start().starts_with("7:")
        || msg.contains(": 7:")
        || msg.contains(AUTH_TIMEOUT)
}

/// A Play services authorization that did not answer in time.
/// Used by: mobile.rs (`google_authorize_bg`), `is_network_failure`.
#[cfg_attr(desktop, allow(dead_code))]
pub const AUTH_TIMEOUT: &str =
    "구글 인증 응답이 없습니다 (시간 초과). 네트워크 연결을 확인해 주세요.";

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
    let v: Value = check(
        http.get("https://www.googleapis.com/oauth2/v3/userinfo")
            .bearer_auth(token)
            .send()
            .await?,
    )
    .await?
    .json()
    .await?;
    let picture = v["picture"]
        .as_str()
        .filter(|p| p.starts_with("https://"))
        .map(String::from);
    Ok((v["email"].as_str().unwrap_or("").to_string(), picture))
}

/// Longest wait for the background profile-picture fetch (see `refresh_picture`).
const PICTURE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);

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
    // `authed` holds the profile for the whole call, and this background
    // nicety must not keep a profile switch waiting on a stalled request
    // (the shared HTTP client allows minutes for big transfers): 20 s at most.
    let call = authed(
        app,
        || access_token(app),
        |token| async move { fetch_user(&app.state::<AppState>().http, &token).await },
    );
    let (email, picture) = match tokio::time::timeout(PICTURE_TIMEOUT, call).await {
        Ok(r) => r?,
        Err(_) => {
            return Err(Error::msg(
                "프로필 사진을 가져오는 데 시간이 너무 오래 걸립니다",
            ))
        }
    };
    if picture.is_none() {
        return Ok(false);
    }
    let mut changed = false;
    state.device.update(|d| {
        if d.google.session == g.session
            && d.google.authorized
            && d.google.email.as_deref() == Some(email.as_str())
            && d.google.picture.is_none()
        {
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
        // Err holds what this function then returns.
        // On a blocking thread (see `google_authorize_bg`): a Play services
        // call that never answers must not keep the profile lock held.
        let silent = || async {
            crate::mobile::google_authorize_bg(app, false, Some(account.clone()), false).await.map_err(|e| {
                let m = e.to_string();
                if m.contains(crate::mobile::NEEDS_CONSENT) {
                    end(LOGIN_EXPIRED.into())
                } else if is_network_failure(&m) {
                    Err(e)
                } else {
                    // E.g. the signed-in account was removed from the phone.
                    end(format!("구글 권한을 다시 받아야 합니다 ({e}). 설정 › 백업·동기화에서 다시 로그인해 주세요."))
                }
            })
        };
        let mut r = match silent().await {
            Ok(r) => r,
            Err(out) => return out,
        };
        // Play services hands out its cached token for as long as it believes
        // in it, without saying how long it has left: it may be revoked, or
        // minutes from expiry. Google says (tokeninfo); a token it refuses or
        // that is nearly expired is cleared from that cache, and a new one
        // asked for once.
        let mut retried = false;
        let info = loop {
            let info = token_info(&state.http, &r.access_token).await;
            if retried || !stale_token(&info) {
                match info {
                    Ok(i) => break i,
                    // Google rejected even a fresh token: no use retrying it.
                    Err(e) if is_refused(&e) => {
                        return end(format!(
                            "구글 권한을 확인하지 못했습니다 ({e}). 다시 로그인해 주세요."
                        ))
                    }
                    Err(e) => return Err(e),
                }
            }
            retried = true;
            // Not cleared (an earlier clear is still stuck, or it failed):
            // Play services would hand back the same token, and Google's
            // refusal of it would read as a refused fresh one and end this
            // session. Says nothing about the login, so keep the session.
            if let Err(e) = crate::mobile::google_clear_token_bg(app, &r.access_token).await {
                eprintln!("clear google token: {e}");
                return Err(Error::msg(AUTH_TIMEOUT));
            }
            r = match silent().await {
                Ok(r) => r,
                Err(out) => return out,
            };
        };
        let issued_to = match info.email.clone() {
            Some(v) => v,
            None => match fetch_email(&state.http, &r.access_token).await {
                Ok(v) => v,
                Err(e) if is_refused(&e) => {
                    return end(format!(
                        "구글 권한을 확인하지 못했습니다 ({e}). 다시 로그인해 주세요."
                    ))
                }
                Err(e) => return Err(e),
            },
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
                d.google.expires_at = android_expiry_at(now_s(), info.expires_in);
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
        let refresh = g
            .refresh_token
            .clone()
            .ok_or_else(|| Error::msg("구글 로그인이 필요합니다"))?;
        let resp = state
            .http
            .post(TOKEN_URL)
            .form(&with_secret(
                vec![
                    ("client_id", g.client_id.trim()),
                    ("refresh_token", refresh.as_str()),
                    ("grant_type", "refresh_token"),
                ],
                &g.client_secret,
            ))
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
    let mut r = crate::mobile::google_authorize_bg(app, true, None, true).await?;
    // Even a login gets Play services' cached token when consent is still on
    // record. One Google refuses (revoked) or that is about to expire is
    // cleared from that cache and asked for again, for the account just picked.
    let mut info = token_info(&state.http, &r.access_token).await;
    if stale_token(&info) {
        // Not cleared: asking again would return the same stale token, so the
        // login stops here (nothing saved yet) instead of storing it.
        if let Err(e) = crate::mobile::google_clear_token_bg(app, &r.access_token).await {
            eprintln!("clear google token: {e}");
            return Err(Error::msg(AUTH_TIMEOUT));
        }
        r = crate::mobile::google_authorize_bg(app, true, r.account.clone(), false).await?;
        info = token_info(&state.http, &r.access_token).await;
    }
    let info = info.ok();
    if lacks_drive(info.as_ref().and_then(|i| i.scope.as_deref())) {
        return Err(Error::msg(TICK_DRIVE));
    }
    let user = fetch_user(&state.http, &r.access_token).await.ok();
    let email = known_email(
        r.email
            .clone()
            .filter(|e| !e.is_empty())
            .or_else(|| info.as_ref().and_then(|i| i.email.clone()))
            .or_else(|| user.as_ref().map(|u| u.0.clone())),
    )?;
    let picture = user.and_then(|u| u.1);
    let expires_at = android_expiry_at(now_s(), info.and_then(|i| i.expires_in));
    start_session(app, &profile, Some(&email), |d| {
        d.google.picture = picture.clone();
        d.google.access_token = Some(r.access_token.clone());
        d.google.expires_at = expires_at;
        d.google.email = Some(email.clone());
        d.google.authorized = true;
    })
    .await?;
    Ok(email)
}

/// Asks Google to end the access of a session (best effort, errors ignored; it
/// can also be ended in the Google account settings). Deletes nothing on Drive.
/// Used by: `logout`, profiles.rs (`remove`), reset.rs.
pub async fn revoke(http: &reqwest::Client, g: crate::device::GoogleConfig) {
    if let Some(t) = g.refresh_token.or(g.access_token) {
        let _ = http
            .post("https://oauth2.googleapis.com/revoke")
            .form(&[("token", t)])
            .send()
            .await;
    }
}

/// Clears the session (email included), the Drive file ids and auto backup/load,
/// then revokes the token at Google in the background (best effort, errors
/// ignored): signed out at once, also when Google does not answer.
/// Because the email is cleared, the next login counts as a new account in
/// `same_account`, and `start_session` then resets the sync point and
/// `base.db` too.
pub async fn logout(app: &AppHandle) -> Result<()> {
    let state = app.state::<AppState>();
    let old = state.device.get().google;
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
    let http = state.http.clone();
    tauri::async_runtime::spawn(async move {
        let _ = tokio::time::timeout(std::time::Duration::from_secs(10), revoke(&http, old)).await;
    });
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
    /// Drive's hash of the content (hex): tells whether it is a certain file here.
    #[serde(skip_serializing)]
    pub sha256: Option<String>,
    /// The revision that is its content now (see `overwritten`).
    #[serde(skip_serializing)]
    pub head_revision: Option<String>,
    /// Conversations copies only (chat_sync.rs): `appProperties.mergedAs`,
    /// the stamp a device had merged when it moved the copy to the trash.
    #[serde(skip_serializing)]
    pub merged_as: Option<String>,
    /// Conversations copies only: `appProperties.retiredAt`, when (ms) that
    /// device moved it to the trash. (Drive's own `trashedTime` is only
    /// filled in on shared drives.)
    #[serde(skip_serializing)]
    pub retired_at: Option<i64>,
}

impl DriveFile {
    /// When the file was last modified (Drive's own clock), in ms.
    pub fn modified_ms(&self) -> Option<i64> {
        rfc3339_ms(self.modified_time.as_deref()?)
    }

    /// Its present state, to recognise later what came after it.
    pub fn seen(&self) -> Option<SeenBackup> {
        Some(SeenBackup {
            revision: self.head_revision.clone()?,
            at: self.modified_ms()?,
        })
    }
}

fn rfc3339_ms(t: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(t)
        .ok()
        .map(|d| d.timestamp_millis())
}

/// Drive API file JSON -> `DriveFile` (missing fields become None / "").
fn parse_drive_file(v: &Value) -> DriveFile {
    DriveFile {
        id: v["id"].as_str().unwrap_or("").to_string(),
        modified_time: v["modifiedTime"].as_str().map(String::from),
        size: v["size"].as_str().map(String::from),
        local_modified: v["appProperties"]["localModified"]
            .as_str()
            .and_then(|s| s.parse().ok()),
        device: v["appProperties"]["device"].as_str().map(String::from),
        sha256: v["sha256Checksum"].as_str().map(String::from),
        head_revision: v["headRevisionId"].as_str().map(String::from),
        merged_as: v["appProperties"]["mergedAs"].as_str().map(String::from),
        retired_at: v["appProperties"]["retiredAt"]
            .as_str()
            .and_then(|s| s.parse().ok()),
    }
}

/// What the app asks Drive to tell about a file (`parse_drive_file`).
const FILE_FIELDS: &str = "id,name,modifiedTime,size,appProperties,sha256Checksum,headRevisionId";

/// File or folder `id` as it is on Drive now; None when it is deleted or in
/// the trash (also with the folder it is in). Drive goes on taking uploads
/// into the trash as if nothing had happened, and empties it after 30 days.
/// Used by: `find_backup`, `find_app_folder`, `find_files_folder`.
async fn file_by_id(app: &AppHandle, token: &str, id: &str) -> Result<Option<DriveFile>> {
    let fields = format!("trashed,{FILE_FIELDS}");
    let resp = app
        .state::<AppState>()
        .http
        .get(format!("{DRIVE_FILES}/{id}"))
        .bearer_auth(token)
        .query(&[("fields", fields.as_str())])
        .send()
        .await?;
    let v: Value = match check(resp).await {
        Err(e) if status_of(&e) == Some(404) => return Ok(None),
        r => r?.json().await?,
    };
    Ok(not_trashed(&v))
}

/// The file in a Drive reply that also asked for `trashed`, unless it is there.
fn not_trashed(v: &Value) -> Option<DriveFile> {
    (v["trashed"] != json!(true)).then(|| parse_drive_file(v))
}

/// drive.file scope only sees files this OAuth project created, so a name
/// query finds exactly our backup (shared by the desktop and Android clients
/// as long as both belong to the same Google Cloud project).
/// Returns the newest match, else the remembered backup if it is still there
/// (Drive's search may not show a new file yet), else None. Remembers nothing:
/// a remembered id other than the one found tells sync.rs that its sync point
/// is about another file. Used by: sync.rs, attachments.rs.
pub async fn find_backup(app: &AppHandle) -> Result<Option<DriveFile>> {
    let d = app.state::<AppState>().device.get();
    let epoch = d.drive_epoch;
    let named = find_named(app, epoch, BACKUP_NAME, false).await?;
    if let Some(f) = named.into_iter().next() {
        return Ok(Some(f));
    }
    match d.drive_file_id {
        Some(id) => backup_by_id(app, epoch, &id).await,
        None => Ok(None),
    }
}

/// `file_by_id` for the backup. Used by: `find_backup`, `upload_backup`.
async fn backup_by_id(app: &AppHandle, epoch: u64, id: &str) -> Result<Option<DriveFile>> {
    authed(
        app,
        || session_at(app, epoch),
        |token| async move { file_by_id(app, &token, id).await },
    )
    .await
}

/// Every copy of the conversations file, newest first (normally one; two
/// devices uploading their first one at once make two). Remembers nothing.
/// Used by: chat_sync.rs.
pub async fn find_chat(app: &AppHandle, epoch: u64) -> Result<Vec<DriveFile>> {
    find_named(app, epoch, CHAT_NAME, false).await
}

/// The copies of the conversations file in the trash (`retire_chat_copy`),
/// newest first. Used by: chat_sync.rs.
pub async fn find_chat_trashed(app: &AppHandle, epoch: u64) -> Result<Vec<DriveFile>> {
    find_named(app, epoch, CHAT_NAME, true).await
}

/// The app's Drive files called `name`, in the trash or not, newest first.
/// Used by: `find_backup`, `find_chat`, `find_chat_trashed`.
async fn find_named(
    app: &AppHandle,
    epoch: u64,
    name: &str,
    trashed: bool,
) -> Result<Vec<DriveFile>> {
    let q = format!("name='{name}' and trashed={trashed}");
    let fields = format!("files({FILE_FIELDS})");
    let v: Value = authed(
        app,
        || session_at(app, epoch),
        |token| {
            let (q, fields) = (q.clone(), fields.clone());
            async move {
                let req = app
                    .state::<AppState>()
                    .http
                    .get(DRIVE_FILES)
                    .bearer_auth(&token)
                    .query(&[
                        ("q", q.as_str()),
                        ("spaces", "drive"),
                        ("fields", fields.as_str()),
                        ("orderBy", "modifiedTime desc"),
                        ("pageSize", "1000"),
                    ]);
                Ok(check(req.send().await?).await?.json().await?)
            }
        },
    )
    .await?;
    Ok(v["files"]
        .as_array()
        .map(|a| a.iter().map(parse_drive_file).collect())
        .unwrap_or_default())
}

/// Id of the `SelfManager` folder on Drive: the remembered one if it is still
/// there, else found by name (and remembered). Creates nothing.
/// Used by: `ensure_folder`, `find_files_folder`.
async fn find_app_folder(app: &AppHandle, token: &str, epoch: u64) -> Result<Option<String>> {
    if let Some(id) = drive_state(app, epoch)?.drive_folder_id {
        if file_by_id(app, token, &id).await?.is_some() {
            return Ok(Some(id));
        }
    }
    let all = find_folders(app, token, FOLDER_NAME, None).await?;
    let mut id = all.first().cloned();
    if all.len() > 1 {
        // Two devices made one each at their first backup: the one with the
        // backup, so that all of them keep the attachments in the same place.
        if let Some(backup) = drive_state(app, epoch)?.drive_file_id {
            let parents = parents_of(app, token, &backup).await?;
            if let Some(f) = all.iter().find(|f| parents.contains(f)) {
                id = Some(f.clone());
            }
        }
    }
    record_drive(app, epoch, |d| d.drive_folder_id = id.clone())?;
    Ok(id)
}

/// The folders file `id` is in; none when it is gone. Used by: `find_app_folder`.
async fn parents_of(app: &AppHandle, token: &str, id: &str) -> Result<Vec<String>> {
    let resp = app
        .state::<AppState>()
        .http
        .get(format!("{DRIVE_FILES}/{id}"))
        .bearer_auth(token)
        .query(&[("fields", "parents")])
        .send()
        .await?;
    let v: Value = match check(resp).await {
        Err(e) if status_of(&e) == Some(404) => return Ok(Vec::new()),
        r => r?.json().await?,
    };
    Ok(ids_in(&v["parents"], |p| p))
}

/// The strings `id` finds in the entries of a JSON list.
fn ids_in(list: &Value, id: impl Fn(&Value) -> &Value) -> Vec<String> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| id(x).as_str().map(String::from))
        .collect()
}

/// `find_app_folder`, creating the folder when there is none. One at a time:
/// the attachments and the conversations go up side by side, and would each
/// make a folder.
async fn ensure_folder(app: &AppHandle, token: &str, epoch: u64) -> Result<String> {
    static MAKING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _one = MAKING.lock().await;
    if let Some(id) = find_app_folder(app, token, epoch).await? {
        return Ok(id);
    }
    let id = create_folder(app, token, FOLDER_NAME, None).await?;
    record_drive(app, epoch, |d| d.drive_folder_id = Some(id.clone()))?;
    Ok(id)
}

const FOLDER_MIME: &str = "application/vnd.google-apps.folder";

/// Ids of the Drive folders `name` (inside `parent` if given, else anywhere
/// the app can see), the oldest first: normally one. Remembering it is left to
/// the caller. Used by: `find_app_folder`, `find_files_folder`.
async fn find_folders(
    app: &AppHandle,
    token: &str,
    name: &str,
    parent: Option<&str>,
) -> Result<Vec<String>> {
    let state = app.state::<AppState>();
    let in_parent = parent
        .map(|p| format!("'{p}' in parents and "))
        .unwrap_or_default();
    let q = format!("name='{name}' and {in_parent}mimeType='{FOLDER_MIME}' and trashed=false");
    let v: Value = check(
        state
            .http
            .get(DRIVE_FILES)
            .bearer_auth(token)
            .query(&[
                ("q", q.as_str()),
                ("fields", "files(id)"),
                ("orderBy", "createdTime"),
            ])
            .send()
            .await?,
    )
    .await?
    .json()
    .await?;
    Ok(ids_in(&v["files"], |f| &f["id"]))
}

/// Creates the Drive folder `name` (inside `parent` if given); returns its id.
/// Used by: `ensure_folder`, `ensure_files_folder`.
async fn create_folder(
    app: &AppHandle,
    token: &str,
    name: &str,
    parent: Option<&str>,
) -> Result<String> {
    let mut meta = json!({"name": name, "mimeType": FOLDER_MIME});
    if let Some(p) = parent {
        meta["parents"] = json!([p]);
    }
    let created: Value = check(
        app.state::<AppState>()
            .http
            .post(DRIVE_FILES)
            .bearer_auth(token)
            .json(&meta)
            .send()
            .await?,
    )
    .await?
    .json()
    .await?;
    Ok(created["id"].as_str().unwrap_or("").to_string())
}

/// Uploads the DB snapshot at `path` (streamed, resumable: no 5MB multipart limit).
/// Overwrites the backup `existing` (keeping its Drive id), which the caller has
/// just looked at (`find_backup`); None, or gone since: creates it in the
/// `SelfManager` folder. `local_modified` is stored with it as an appProperty so
/// other devices can compare versions without downloading.
/// Remembering the file is left to the caller. Used by: sync.rs.
pub async fn upload_backup(
    app: &AppHandle,
    path: &std::path::Path,
    local_modified: i64,
    existing: Option<&str>,
) -> Result<DriveFile> {
    let epoch = app.state::<AppState>().device.get().drive_epoch;
    let size = tokio::fs::metadata(path).await?.len();
    let device = if cfg!(target_os = "android") {
        "android"
    } else {
        "desktop"
    };
    let meta = json!({ "appProperties": { "localModified": local_modified.to_string(), "device": device } });
    let upload = authed(
        app,
        || session_at(app, epoch),
        |token| {
            let mut meta = meta.clone();
            async move {
                if existing.is_none() {
                    let folder = ensure_folder(app, &token, epoch).await?;
                    meta["name"] = json!(BACKUP_NAME);
                    meta["parents"] = json!([folder]);
                }
                resumable_upload(app, &token, path, size, meta, existing).await
            }
        },
    );
    let v = match upload.await {
        // Only for a file to overwrite: a new one gets a 404 when its folder
        // is gone, and trying again would end the same way.
        Err(e) if existing.is_some() && status_of(&e) == Some(404) => {
            // An upload session that ran out answers 404 as well: a second
            // backup next to one that is still there would split the devices.
            if let Some(id) = existing {
                if backup_by_id(app, epoch, id).await?.is_some() {
                    return Err(e);
                }
            }
            // The file was deleted from Drive just now: create a new one.
            // An async fn calling itself must box the future (its size would
            // otherwise be infinite); `Box::pin` does that.
            return Box::pin(upload_backup(app, path, local_modified, None)).await;
        }
        r => r?,
    };
    Ok(parse_drive_file(&v))
}

/// The revision of another device's upload that `ours` was written over, if any:
/// Drive has no conditional update, so two devices that compared with the same
/// state (`seen`) both upload onto it and only the later one stays. Asked after
/// the upload; Drive keeps the overwritten content as a revision.
/// Used by: sync.rs (`put_back_overwritten`).
pub async fn overwritten(
    app: &AppHandle,
    epoch: u64,
    ours: &DriveFile,
    seen: &SeenBackup,
) -> Result<Option<String>> {
    let Some(head) = &ours.head_revision else {
        return Ok(None);
    };
    let url = format!("{DRIVE_FILES}/{}/revisions", ours.id);
    let q: Vec<(&str, String)> = vec![
        (
            "fields",
            "nextPageToken,revisions(id,modifiedTime)".to_string(),
        ),
        ("pageSize", "1000".to_string()),
    ];
    let all = authed(
        app,
        || session_at(app, epoch),
        |token| {
            let (url, q) = (url.clone(), q.clone());
            async move {
                let mut all = Vec::new();
                each_page(&app.state::<AppState>().http, &url, &token, q, |v| {
                    for r in v["revisions"].as_array().into_iter().flatten() {
                        let at = r["modifiedTime"].as_str().and_then(rfc3339_ms);
                        if let (Some(id), Some(at)) = (r["id"].as_str(), at) {
                            all.push((id.to_string(), at));
                        }
                    }
                })
                .await?;
                Ok(all)
            }
        },
    )
    .await?;
    Ok(revision_between(all, head, seen))
}

/// The last revision before `ours`, if it came after `seen`. Its time decides
/// as well as its id: Drive drops old revisions, and what then comes before
/// ours may be one from long ago that the user told Drive to keep.
fn revision_between(mut all: Vec<(String, i64)>, ours: &str, seen: &SeenBackup) -> Option<String> {
    all.sort_by_key(|(_, at)| *at);
    let i = all.iter().position(|(id, _)| id == ours)?;
    let (id, at) = all.get(i.checked_sub(1)?)?;
    (ours != seen.revision && *id != seen.revision && *at > seen.at).then(|| id.clone())
}

/// Downloads revision `revision` of Drive file `id` (see `download_to`).
/// Used by: sync.rs (`put_back_overwritten`).
pub async fn download_revision(
    app: &AppHandle,
    epoch: u64,
    id: &str,
    revision: &str,
    dest: &std::path::Path,
) -> Result<()> {
    download_to(
        app,
        epoch,
        &format!("{id}/revisions/{revision}"),
        dest,
        None,
    )
    .await
}

/// Whether the same call may well succeed later. Only Google's own "no" to what
/// was asked for says it won't; the connection, the login, this device's disk or
/// a moment at Google (overloaded, too many requests) pass. A reply cut off
/// midway counts as passing too: reqwest calls it a "decode" error, like one
/// that is no JSON.
/// Used by: sync.rs (`put_back_overwritten`).
pub fn is_passing(e: &Error) -> bool {
    let Error::Google { status, body } = e else {
        return true;
    };
    status.is_server_error()
        || matches!(status.as_u16(), 401 | 408 | 429)
        || (status.as_u16() == 403 && body.contains("ateLimitExceeded"))
}

/// Uploads the conversations snapshot at `path` as a new
/// `SelfManager/selfmanager-chat.db`, never onto an existing copy: Drive has
/// no conditional update, so overwriting could replace another device's
/// upload unmerged (chat_sync.rs moves the old copies to the trash). `stamp`
/// goes with it as the `localModified` appProperty, like the backup's. Refused if the account
/// changed since `epoch`. Used by: chat_sync.rs.
pub async fn upload_chat(
    app: &AppHandle,
    epoch: u64,
    path: &std::path::Path,
    stamp: i64,
) -> Result<DriveFile> {
    let size = tokio::fs::metadata(path).await?.len();
    let device = if cfg!(target_os = "android") {
        "android"
    } else {
        "desktop"
    };
    let meta = json!({ "appProperties": { "localModified": stamp.to_string(), "device": device } });
    let file = authed(
        app,
        || session_at(app, epoch),
        |token| {
            let mut meta = meta.clone();
            async move {
                // The SelfManager folder itself, not files/.
                let folder = ensure_folder(app, &token, epoch).await?;
                meta["name"] = json!(CHAT_NAME);
                meta["parents"] = json!([folder]);
                resumable_upload(app, &token, path, size, meta, None).await
            }
        },
    )
    .await?;
    Ok(parse_drive_file(&file))
}

/// Moves conversations copy `id` to the trash, marked with the stamp this
/// device merged from it (`merged`, its `localModified` when listed). The
/// first 0.4.5 build writes its upload onto the copy it listed, maybe this one
/// meanwhile; that write changes `localModified`, so the mark tells it was
/// not merged (chat_sync.rs). Also marks again a copy already in the trash.
/// `retiredAt` (now) starts the day after which it may be removed for good.
/// Gone already counts as done. Used by: chat_sync.rs.
pub async fn retire_chat_copy(
    app: &AppHandle,
    epoch: u64,
    id: &str,
    merged: Option<i64>,
) -> Result<()> {
    let url = format!("{DRIVE_FILES}/{id}");
    let body = json!({
        "trashed": true,
        "appProperties": {
            "mergedAs": chat_mark(merged),
            "retiredAt": crate::db::now_ms().to_string(),
        },
    });
    authed(
        app,
        || session_at(app, epoch),
        |token| {
            let (url, body) = (url.clone(), body.clone());
            async move {
                let resp = app
                    .state::<AppState>()
                    .http
                    .patch(&url)
                    .bearer_auth(&token)
                    .query(&[("fields", "id")])
                    .json(&body)
                    .send()
                    .await?;
                if resp.status().as_u16() == 404 {
                    return Ok(());
                }
                check(resp).await?;
                Ok(())
            }
        },
    )
    .await
}

/// The `mergedAs` mark for a copy whose `localModified` was `stamp`.
/// Used by: `retire_chat_copy`, chat_sync.rs.
pub fn chat_mark(stamp: Option<i64>) -> String {
    stamp.map_or_else(|| "-".to_string(), |s| s.to_string())
}

// ---------------- Calendar ----------------

/// All primary-calendar events between the two RFC 3339 times, following
/// page tokens. Recurring events come expanded into single instances, and
/// deleted ones are included (status "cancelled") so the sync can delete them.
pub async fn calendar_list(app: &AppHandle, time_min: &str, time_max: &str) -> Result<Vec<Value>> {
    let q: Vec<(&str, String)> = vec![
        ("timeMin", time_min.to_string()),
        ("timeMax", time_max.to_string()),
        ("singleEvents", "true".into()),
        ("showDeleted", "true".into()),
        ("maxResults", "2500".into()),
    ];
    authed(
        app,
        || access_token(app),
        |token| {
            let q = q.clone();
            async move {
                let mut out = Vec::new();
                each_page(&app.state::<AppState>().http, EVENTS_URL, &token, q, |v| {
                    if let Some(items) = v["items"].as_array() {
                        out.extend(items.iter().cloned());
                    }
                })
                .await?;
                Ok(out)
            }
        },
    )
    .await
}

/// One primary-calendar event as it is on Google now.
pub async fn calendar_get(app: &AppHandle, gcal_id: &str) -> Result<Value> {
    let url = format!("{EVENTS_URL}/{}", urlencoding::encode(gcal_id));
    authed(
        app,
        || access_token(app),
        |token| {
            let url = url.clone();
            async move {
                let http = &app.state::<AppState>().http;
                Ok(check(http.get(url).bearer_auth(&token).send().await?)
                    .await?
                    .json()
                    .await?)
            }
        },
    )
    .await
}

/// Insert (id = None) or change a primary-calendar event. Returns the API object.
/// A change is a PATCH: a PUT would replace the whole event and so clear what
/// `body` does not name (guests, colour, visibility, ...).
pub async fn calendar_put(app: &AppHandle, gcal_id: Option<&str>, body: &Value) -> Result<Value> {
    authed(
        app,
        || access_token(app),
        |token| async move {
            let state = app.state::<AppState>();
            let http = &state.http;
            let req = match gcal_id {
                Some(id) => http.patch(format!("{EVENTS_URL}/{}", urlencoding::encode(id))),
                None => http.post(EVENTS_URL),
            };
            Ok(check(req.bearer_auth(&token).json(body).send().await?)
                .await?
                .json()
                .await?)
        },
    )
    .await
}

/// Deletes a primary-calendar event; one already gone counts as success.
pub async fn calendar_delete(app: &AppHandle, gcal_id: &str) -> Result<()> {
    let url = format!("{EVENTS_URL}/{}", urlencoding::encode(gcal_id));
    // 404/410 = already gone, which is what we wanted.
    authed(app, || access_token(app), |token| {
        let url = url.clone();
        async move { delete_gone_ok(&app.state::<AppState>().http, &url, &token, &[404, 410]).await }
    })
    .await
}

// ---------------- Attachment files (SelfManager/files/<sha256>) ----------------

/// Id of `SelfManager/files`: the remembered one if it is still there, else
/// found by name (and remembered). Creates nothing: listing must not put a
/// folder the user deleted back. Used by: `list_files`, `ensure_files_folder`.
async fn find_files_folder(app: &AppHandle, token: &str, epoch: u64) -> Result<Option<String>> {
    if let Some(id) = drive_state(app, epoch)?.drive_files_folder_id {
        if file_by_id(app, token, &id).await?.is_some() {
            return Ok(Some(id));
        }
    }
    let id = match find_app_folder(app, token, epoch).await? {
        Some(parent) => {
            let all = find_folders(app, token, "files", Some(&parent)).await?;
            all.into_iter().next()
        }
        None => None,
    };
    record_drive(app, epoch, |d| d.drive_files_folder_id = id.clone())?;
    Ok(id)
}

/// `find_files_folder`, creating the folder when there is none. A remembered
/// one is taken as it is: this runs for every file, and `list_files` has
/// checked it at the start of the pass.
async fn ensure_files_folder(app: &AppHandle, token: &str, epoch: u64) -> Result<String> {
    if let Some(id) = drive_state(app, epoch)?.drive_files_folder_id {
        return Ok(id);
    }
    if let Some(id) = find_files_folder(app, token, epoch).await? {
        return Ok(id);
    }
    let parent = ensure_folder(app, token, epoch).await?;
    let id = create_folder(app, token, "files", Some(&parent)).await?;
    record_drive(app, epoch, |d| d.drive_files_folder_id = Some(id.clone()))?;
    Ok(id)
}

/// sha256 -> Drive file id of every stored attachment (none when there is no
/// folder for them, yet or any more).
pub async fn list_files(
    app: &AppHandle,
    epoch: u64,
) -> Result<std::collections::HashMap<String, String>> {
    authed(
        app,
        || session_at(app, epoch),
        |token| async move {
            let mut out = std::collections::HashMap::new();
            let Some(folder) = find_files_folder(app, &token, epoch).await? else {
                return Ok(out);
            };
            let q: Vec<(&str, String)> = vec![
                ("q", format!("'{folder}' in parents and trashed=false")),
                ("fields", "nextPageToken,files(id,name)".into()),
                ("pageSize", "1000".into()),
            ];
            each_page(&app.state::<AppState>().http, DRIVE_FILES, &token, q, |v| {
                for f in v["files"].as_array().into_iter().flatten() {
                    if let (Some(name), Some(id)) = (f["name"].as_str(), f["id"].as_str()) {
                        out.insert(name.to_string(), id.to_string());
                    }
                }
            })
            .await?;
            Ok(out)
        },
    )
    .await
}

/// Streams a file to Drive through a resumable session (no size limit, never
/// held in memory). `existing` = Drive id to overwrite, else a new file.
/// Two requests: the first sends the metadata and gets an upload URL (the
/// `location` header); the second streams the bytes there in 1 MB pieces.
/// Returns the Drive file JSON. Fails with a 404 when `existing` no longer
/// exists (handled by `upload_backup`).
pub async fn resumable_upload(
    app: &AppHandle,
    token: &str,
    path: &std::path::Path,
    size: u64,
    meta: Value,
    existing: Option<&str>,
) -> Result<Value> {
    use futures_util::stream;
    use tokio::io::AsyncReadExt;
    let state = app.state::<AppState>();
    let fields = format!("fields={FILE_FIELDS}");
    let url = match existing {
        Some(id) => format!(
            "https://www.googleapis.com/upload/drive/v3/files/{id}?uploadType=resumable&{fields}"
        ),
        None => format!(
            "https://www.googleapis.com/upload/drive/v3/files?uploadType=resumable&{fields}"
        ),
    };
    let req = if existing.is_some() {
        state.http.patch(url)
    } else {
        state.http.post(url)
    };
    let init = req
        .bearer_auth(token)
        .header("X-Upload-Content-Length", size.to_string())
        .json(&meta)
        .send()
        .await?;
    let init = check(init).await?;
    let session = init
        .headers()
        .get("location")
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| Error::msg("업로드 세션을 열지 못했습니다"))?
        .to_string();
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
pub async fn upload_file(
    app: &AppHandle,
    epoch: u64,
    sha: &str,
    path: &std::path::Path,
    size: u64,
) -> Result<()> {
    authed(
        app,
        || session_at(app, epoch),
        |token| async move {
            let folder = ensure_files_folder(app, &token, epoch).await?;
            resumable_upload(
                app,
                &token,
                path,
                size,
                json!({ "name": sha, "parents": [folder] }),
                None,
            )
            .await
        },
    )
    .await?;
    Ok(())
}

/// Downloads to `<dest>.part`, checks the hash, then moves into place.
/// `id` is the Drive file id; `sha` the expected content hash (= its name).
pub async fn download_file(
    app: &AppHandle,
    epoch: u64,
    id: &str,
    dest: &std::path::Path,
    sha: &str,
) -> Result<()> {
    download_to(app, epoch, id, dest, Some(sha)).await
}

/// Streams Drive file `id` to `<dest>.part` (never whole in memory), checks
/// its sha256 when `sha` is given, then moves it into place. Refused if the
/// account changed since `epoch`.
/// Used by: `download_file`, sync.rs and chat_sync.rs (no hash: their files
/// have no fixed content).
pub async fn download_to(
    app: &AppHandle,
    epoch: u64,
    id: &str,
    dest: &std::path::Path,
    sha: Option<&str>,
) -> Result<()> {
    use futures_util::StreamExt;
    use tokio::io::AsyncWriteExt;
    // Only the request is retried on a refused token; the body streams once.
    let resp = authed(
        app,
        || session_at(app, epoch),
        |token| async move {
            let mut req = app
                .state::<AppState>()
                .http
                .get(format!("{DRIVE_FILES}/{id}?alt=media"))
                .bearer_auth(&token);
            // Large attachments get hours; the DB and the conversations file
            // (run under the sync lock) keep the client's default limit.
            if sha.is_some() {
                req = req.timeout(std::time::Duration::from_secs(6 * 3600));
            }
            check(req.send().await?).await
        },
    )
    .await?;
    if let Some(dir) = dest.parent() {
        tokio::fs::create_dir_all(dir).await?;
    }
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
    if sha.is_some_and(|sha| format!("{:x}", h.finalize()) != sha) {
        let _ = tokio::fs::remove_file(&part).await;
        return Err(Error::msg("받은 파일이 손상됐습니다 (해시 불일치)"));
    }
    tokio::fs::rename(&part, dest).await?;
    Ok(())
}

/// Fails (as a passing network error, not as a damaged copy) when the file
/// at `path` is not `expected` bytes long, as Drive listed it: a download cut
/// short must not count as a bad file on Drive.
/// Used by: sync.rs, chat_sync.rs.
pub(crate) fn check_size(path: &std::path::Path, expected: Option<&str>) -> Result<()> {
    let Some(want) = expected.and_then(|s| s.parse::<u64>().ok()) else {
        return Ok(());
    };
    if std::fs::metadata(path)?.len() != want {
        return Err(Error::msg("파일을 끝까지 받지 못했습니다"));
    }
    Ok(())
}

/// Deletes one file of the app on Drive; already gone (404) counts as success.
/// Used by: attachments.rs (attachment files), chat_sync.rs (a
/// conversations copy left in the trash a day after it was merged).
pub async fn delete_file(app: &AppHandle, epoch: u64, id: &str) -> Result<()> {
    let url = format!("{DRIVE_FILES}/{id}");
    authed(
        app,
        || session_at(app, epoch),
        |token| {
            let url = url.clone();
            async move { delete_gone_ok(&app.state::<AppState>().http, &url, &token, &[404]).await }
        },
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::GoogleConfig;

    #[test]
    fn a_session_keeps_the_client_that_issued_its_token() {
        let legacy = GoogleConfig {
            client_id: "old-client".into(),
            client_secret: "old-secret".into(),
            refresh_token: Some("r".into()),
            ..Default::default()
        };
        let c = client(&legacy);
        assert_eq!(
            (c.client_id.as_str(), c.client_secret.as_str()),
            ("old-client", "old-secret"),
            "refresh needs the issuing client"
        );

        // No session: a stored client from an older version is not used.
        let stale = GoogleConfig {
            refresh_token: None,
            ..legacy.clone()
        };
        assert_eq!(
            client(&stale).client_id,
            option_env!("SM_GOOGLE_CLIENT_ID").unwrap_or("")
        );
        // A session from the built-in client (nothing stored) uses the built-in one.
        let fresh = GoogleConfig {
            refresh_token: Some("r".into()),
            ..Default::default()
        };
        assert_eq!(
            client(&fresh).client_id,
            option_env!("SM_GOOGLE_CLIENT_ID").unwrap_or("")
        );
        // A new login always starts from the built-in client.
        assert_eq!(
            built_in(&legacy).client_id,
            option_env!("SM_GOOGLE_CLIENT_ID").unwrap_or("")
        );
    }

    /// The conversations file must never be taken for the backup (older
    /// versions find the backup by this name and would overwrite it).
    #[test]
    fn chat_file_is_not_the_backup() {
        assert_ne!(CHAT_NAME, BACKUP_NAME);
        assert!(!CHAT_NAME.contains('/') && !CHAT_NAME.contains('\''));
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
        assert!(is_network_failure(
            "com.google.android.gms.common.api.ApiException: 7: "
        ));
        assert!(!is_network_failure("구글 재로그인이 필요합니다"));
        assert!(!is_network_failure("4: SIGN_IN_REQUIRED"));
        // A timed-out Play services call keeps the session, like a network error.
        assert!(is_network_failure(AUTH_TIMEOUT));
    }

    #[test]
    fn only_a_rejected_refresh_token_ends_the_session() {
        let body = r#"{ "error": "invalid_grant", "error_description": "Token has been expired or revoked." }"#;
        assert!(is_dead_grant(reqwest::StatusCode::BAD_REQUEST, body));
        // A network hiccup or server error must not log the user out.
        assert!(!is_dead_grant(
            reqwest::StatusCode::INTERNAL_SERVER_ERROR,
            body
        ));
        assert!(!is_dead_grant(
            reqwest::StatusCode::BAD_REQUEST,
            r#"{ "error": "invalid_request" }"#
        ));
    }

    #[test]
    fn drive_state_is_kept_only_for_the_same_known_account() {
        let mut d = crate::device::DeviceConfig::default();
        d.google.email = Some("a@example.com".into());
        // Same account again (e.g. after the login expired): keep it.
        assert!(same_account(&d, Some("a@example.com")));
        assert!(same_account(&d, Some("A@Example.com")));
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
        assert!(
            d.drive_file_id.is_none()
                && d.drive_folder_id.is_none()
                && d.drive_files_folder_id.is_none()
        );
        assert!(
            d.synced_local_modified.is_none(),
            "the next sync must not trust the old account's sync point"
        );
        assert_eq!(
            d.drive_epoch, 1,
            "work started before the reset can no longer record anything"
        );
    }

    /// After an expired login another account must not get this profile's data.
    #[test]
    fn a_profile_takes_another_account_only_after_a_logout() {
        let mut d = crate::device::DeviceConfig::default();
        assert_eq!(belongs_to_other(&d, "b@example.com"), None, "new profile");
        d.google.email = Some("a@example.com".into());
        clear_session(&mut d.google);
        assert_eq!(belongs_to_other(&d, "A@example.com"), None);
        assert_eq!(belongs_to_other(&d, "b@example.com"), Some("a@example.com"));
        d.google.email = Some("".into());
        assert_eq!(belongs_to_other(&d, "b@example.com"), None, "never known");
    }

    #[test]
    fn a_login_without_drive_is_noticed() {
        assert!(!lacks_drive(Some(SCOPES)));
        assert!(!lacks_drive(None) && !lacks_drive(Some(" ")), "unknown");
        assert!(lacks_drive(Some("openid email")));
        let similar = format!("email {DRIVE_SCOPE}.readonly");
        assert!(lacks_drive(Some(&similar)), "a longer name is another one");
        let i = parse_token_info(&json!({ "scope": SCOPES }));
        assert!(!lacks_drive(i.scope.as_deref()));
        let e = r#"{ "error": { "code": 403, "message": "Request had insufficient authentication scopes." } }"#;
        assert!(lacks_permission(&api(403, e)));
        assert!(!lacks_permission(&api(403, "rateLimitExceeded")));
    }

    #[cfg(desktop)]
    #[test]
    fn only_the_answer_to_this_login_counts() {
        let a = |path: &str| redirect_answer(path, "s1");
        assert_eq!(
            a("/?state=s1&code=4%2Fab&scope=x").unwrap().unwrap(),
            "4/ab"
        );
        let refused = a("/?error=access_denied&state=s1").unwrap().unwrap_err();
        assert_eq!(refused.to_string(), "구글 로그인 거부: access_denied");
        for other in [
            "/?error=x",
            "/?error=x&state=s2",
            "/?code=c&state=s2",
            "/?code=c",
            "/?state=s1",
            "/favicon.ico",
            "",
        ] {
            assert!(a(other).is_none(), "{other}");
        }
    }

    /// Two devices uploaded over the same state: the later one has to notice.
    #[test]
    fn an_upload_that_overwrote_another_one_is_noticed() {
        let seen = SeenBackup {
            revision: "x".into(),
            at: 100,
        };
        let revs = |l: &[(&str, i64)]| l.iter().map(|(id, at)| (id.to_string(), *at)).collect();
        let lost = |l: &[(&str, i64)], ours| revision_between(revs(l), ours, &seen);
        assert_eq!(lost(&[("w", 50), ("x", 100), ("a", 200)], "a"), None);
        let both = [("b", 210), ("x", 100), ("a", 200)];
        assert_eq!(lost(&both, "b").as_deref(), Some("a"));
        assert_eq!(
            lost(&both, "a"),
            None,
            "the one that came first lost nothing"
        );
        assert_eq!(
            lost(&[("x", 100), ("a", 200), ("a2", 205), ("b", 210)], "b").as_deref(),
            Some("a2"),
            "the other device's latest"
        );
        // Drive has dropped the state we saw.
        assert_eq!(lost(&[("a", 200), ("b", 210)], "b").as_deref(), Some("a"));
        assert_eq!(lost(&[("kept", 10), ("b", 210)], "b"), None, "years old");
        assert_eq!(lost(&[("b", 210)], "b"), None, "a new file");
        assert_eq!(lost(&[("x", 100)], "b"), None, "not listed yet");
        assert_eq!(lost(&[("w", 50), ("x", 100)], "x"), None, "nothing new");
    }

    /// Drive answers for a file in the trash as if it were in place.
    #[test]
    fn a_file_in_the_trash_counts_as_gone() {
        let v = |trashed| json!({ "id": "f", "trashed": trashed });
        assert!(not_trashed(&v(true)).is_none());
        assert_eq!(not_trashed(&v(false)).unwrap().id, "f");
    }

    #[test]
    fn another_backup_means_other_folders() {
        let mut d = crate::device::DeviceConfig::default();
        let folders = |d: &mut crate::device::DeviceConfig| {
            d.drive_folder_id = Some("a".into());
            d.drive_files_folder_id = Some("b".into());
        };
        remember_backup(&mut d, "f1");
        folders(&mut d);
        remember_backup(&mut d, "f1");
        assert!(d.drive_folder_id.is_some() && d.drive_files_folder_id.is_some());
        remember_backup(&mut d, "f2");
        assert!(d.drive_folder_id.is_none() && d.drive_files_folder_id.is_none());
        assert_eq!(d.drive_file_id.as_deref(), Some("f2"));
    }

    fn api(status: u16, body: &str) -> Error {
        api_error(reqwest::StatusCode::from_u16(status).unwrap(), body)
    }

    fn refused() -> Error {
        api(
            401,
            r#"{ "error": { "code": 401, "message": "Request had invalid authentication credentials." } }"#,
        )
    }

    /// A check that gives up on one of these would let another device's upload go.
    #[test]
    fn a_moment_at_google_is_waited_for() {
        let limit = r#"{ "errors": [{ "reason": "userRateLimitExceeded" }] }"#;
        for e in [api(500, ""), api(503, ""), api(429, ""), api(403, limit)] {
            assert!(is_passing(&e), "{e}");
        }
        for e in [api(403, "forbidden"), api(404, ""), api(400, "")] {
            assert!(!is_passing(&e), "{e}");
        }
        // The login, which has no part in what was asked for.
        for e in [
            refused(),
            Error::msg(AUTH_TIMEOUT),
            Error::msg(REFUSED_AGAIN),
        ] {
            assert!(is_passing(&e), "{e}");
        }
    }

    /// A connection that ends in the middle of a reply, read each way the check
    /// for an overwritten upload reads one.
    #[test]
    fn a_reply_cut_off_midway_is_waited_for() {
        use futures_util::StreamExt;
        use std::io::{Read, Write};
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", server.local_addr().unwrap());
        std::thread::spawn(move || {
            for conn in server.incoming().take(2) {
                let mut conn = conn.unwrap();
                let _ = conn.read(&mut [0u8; 2048]);
                conn.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\n{\"id\":")
                    .unwrap();
            }
        });
        tauri::async_runtime::block_on(async {
            let http = reqwest::Client::new();
            let whole = http.get(&url).send().await.unwrap();
            let e = whole.json::<Value>().await.unwrap_err();
            assert!(e.is_decode() && is_passing(&e.into()));
            let mut parts = http.get(&url).send().await.unwrap().bytes_stream();
            let e = loop {
                match parts.next().await.expect("ends with an error") {
                    Ok(_) => {}
                    Err(e) => break e,
                }
            };
            assert!(is_passing(&e.into()));
        });
    }

    /// The text the user sees, and which errors count as a refused token.
    #[test]
    fn a_google_error_keeps_its_status_and_text() {
        let e = api(404, &"x".repeat(500));
        assert_eq!(
            e.to_string(),
            format!("Google API 404 Not Found: {}", "x".repeat(400))
        );
        assert_eq!(status_of(&e), Some(404));
        assert!(is_unauthorized(&refused()) && is_refused(&refused()));
        assert!(!is_unauthorized(&api(400, "")) && is_refused(&api(400, "")));
        assert!(!is_refused(&api(500, "Google API 401")));
        assert!(!is_refused(&Error::msg("Google API 401 Unauthorized")));
    }

    /// A token Google refuses is dropped and the call made once more with a
    /// fresh one, instead of failing every call until the stored expiry.
    #[test]
    fn a_refused_token_is_dropped_and_the_call_retried_once() {
        use std::cell::RefCell;
        let issued = RefCell::new(vec!["fresh".to_string(), "stale".to_string()]);
        let rejected = RefCell::new(Vec::<String>::new());
        let calls = RefCell::new(Vec::<String>::new());
        let r: Result<&str> = tauri::async_runtime::block_on(retry_unauthorized(
            || {
                let t = issued.borrow_mut().pop().unwrap();
                async move { Ok(t) }
            },
            |t| {
                calls.borrow_mut().push(t.clone());
                async move {
                    if t == "stale" {
                        Err(refused())
                    } else {
                        Ok("done")
                    }
                }
            },
            |t: String| {
                rejected.borrow_mut().push(t);
                async {}
            },
            || true,
        ));
        assert_eq!(r.unwrap(), "done");
        assert_eq!(
            *calls.borrow(),
            vec!["stale".to_string(), "fresh".to_string()]
        );
        assert_eq!(*rejected.borrow(), vec!["stale".to_string()]);
    }

    /// Only a 401 is retried, and only once; other errors pass through as they are.
    #[test]
    fn only_one_retry_and_only_for_a_refused_token() {
        use std::cell::Cell;
        let (gets, calls, rejects) = (Cell::new(0), Cell::new(0), Cell::new(0));
        let always_refused: Result<()> = tauri::async_runtime::block_on(retry_unauthorized(
            || {
                gets.set(gets.get() + 1);
                async { Ok("t".to_string()) }
            },
            |_| {
                calls.set(calls.get() + 1);
                async { Err(refused()) }
            },
            |_| {
                rejects.set(rejects.get() + 1);
                async {}
            },
            || true,
        ));
        let e = always_refused.unwrap_err();
        assert_eq!(
            e.to_string(),
            REFUSED_AGAIN,
            "a second refusal asks for a new login instead of showing Google's raw reply"
        );
        assert!(!is_unauthorized(&e));
        assert_eq!(
            (gets.get(), calls.get(), rejects.get()),
            (2, 2, 2),
            "the second token is dropped too"
        );

        calls.set(0);
        let forbidden: Result<()> = tauri::async_runtime::block_on(retry_unauthorized(
            || async { Ok("t".to_string()) },
            |_| {
                calls.set(calls.get() + 1);
                async { Err(api(403, "quota")) }
            },
            |_| {
                if true {
                    panic!("a 403 is not the token's fault");
                }
                async {}
            },
            || true,
        ));
        assert!(forbidden.is_err());
        assert_eq!(calls.get(), 1);
        assert!(
            !is_unauthorized(&Error::session(refused().to_string())),
            "only a Google API reply counts"
        );
    }

    /// A login, logout or profile switch while a call waits for its retry:
    /// the retry must not send the request with the other account's token.
    #[test]
    fn a_retry_after_an_account_change_is_not_sent() {
        use std::cell::Cell;
        let (calls, switched) = (Cell::new(0), Cell::new(false));
        let r: Result<()> = tauri::async_runtime::block_on(retry_unauthorized(
            || async { Ok("t".to_string()) },
            |_| {
                calls.set(calls.get() + 1);
                async { Err(refused()) }
            },
            // The switch happens while the first (refused) call is out.
            |_| {
                switched.set(true);
                async {}
            },
            || !switched.get(),
        ));
        assert_eq!(r.unwrap_err().to_string(), SESSION_CHANGED);
        assert_eq!(
            calls.get(),
            1,
            "only the first call, with the starting account's token, went out"
        );

        // A switch before the first call: nothing is sent at all.
        calls.set(0);
        let r: Result<()> = tauri::async_runtime::block_on(retry_unauthorized(
            || async { Ok("t".to_string()) },
            |_| {
                calls.set(calls.get() + 1);
                async { Ok(()) }
            },
            |_| async {},
            || false,
        ));
        assert!(r.is_err());
        assert_eq!(calls.get(), 0);
    }

    #[test]
    fn token_info_gives_the_account_and_the_time_left() {
        let i = parse_token_info(
            &json!({"email": "a@example.com", "expires_in": "1234", "exp": "1700000000"}),
        );
        assert_eq!(
            (i.email.as_deref(), i.expires_in),
            (Some("a@example.com"), Some(1234))
        );
        let i = parse_token_info(&json!({"expires_in": 99}));
        assert_eq!((i.email, i.expires_in), (None, Some(99)));
        let i = parse_token_info(&json!({"email": " "}));
        assert_eq!((i.email, i.expires_in), (None, None));
    }

    /// The stored expiry follows what Google says is left, not a fixed 50
    /// minutes from when Play services handed the (possibly old) token over.
    #[test]
    fn an_android_token_is_used_only_as_long_as_google_says() {
        assert_eq!(
            android_expiry_at(1000, Some(600)),
            1000 + 540,
            "an old cached token: minutes, not 50"
        );
        assert_eq!(
            android_expiry_at(1000, Some(3599)),
            1000 + ANDROID_TOKEN_SECS,
            "capped"
        );
        assert_eq!(
            android_expiry_at(1000, Some(90)),
            1000 + 60,
            "short: up to a minute is kept"
        );
        assert_eq!(
            android_expiry_at(1000, Some(30)),
            1000 + 30,
            "about to expire: used for what is left, not renewed on every call"
        );
        assert_eq!(android_expiry_at(1000, Some(0)), 1000);
        assert_eq!(android_expiry_at(1000, Some(-5)), 1000, "never in the past");
        assert_eq!(
            android_expiry_at(1000, None),
            1000 + ANDROID_UNKNOWN_SECS,
            "unknown: checked again soon"
        );
    }

    #[test]
    fn a_refused_or_nearly_expired_token_is_swapped() {
        assert!(stale_token(&Ok(TokenInfo {
            expires_in: Some(MIN_TOKEN_LEFT - 1),
            ..Default::default()
        })));
        assert!(!stale_token(&Ok(TokenInfo {
            expires_in: Some(3000),
            ..Default::default()
        })));
        assert!(
            !stale_token(&Ok(TokenInfo::default())),
            "unknown time: kept, with a short expiry"
        );
        assert!(stale_token(&Err(api(400, r#"{"error": "invalid_token"}"#))));
        assert!(
            !stale_token(&Err(Error::msg("http: connection refused"))),
            "offline: not the token's fault"
        );
        assert!(
            !stale_token(&Err(api(429, "slow down"))),
            "busy: not the token's fault"
        );
    }

    /// A login that could not read the account's address fails instead of
    /// starting a session for an unknown account, which would drop the sync
    /// point and merge base (every difference would then be a conflict).
    #[test]
    fn a_login_without_an_address_is_refused() {
        assert_eq!(
            known_email(Some(" a@example.com ".into())).unwrap(),
            "a@example.com"
        );
        assert!(known_email(Some("".into())).is_err());
        assert!(known_email(None).is_err());
    }
}
