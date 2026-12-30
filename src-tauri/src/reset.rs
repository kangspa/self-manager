//! "초기화" (설정 › 일반, PC): this device goes back to how the app is right after
//! its first start. A portable exe has no uninstaller, so deleting it would leave
//! the data behind. Only this device: what is on Google Drive is never deleted.
//!
//! Steps, each only after the one before succeeded for every account:
//! 1. [`run`] backs up every signed-in profile (sync.rs `backup_everything`) and
//!    checks that Drive has it. Any failure stops here, with nothing deleted.
//! 2. `commit`, with all profile work shut out: checks that nothing changed
//!    since, writes the marker file (from here on the reset is decided), ends the
//!    Google sessions, and restarts the app.
//! 3. [`finish`] at the next start sees the marker and deletes the files, before
//!    the window or any of them is opened: a running app holds its DB, models and
//!    WebView storage open, and Windows does not delete open files. The marker
//!    goes last, and the app does not open before everything is gone: a crash or
//!    a file in use never leaves old data behind unnoticed.
//!
//! Used by: lib.rs (`reset_preview`, `app_reset`, `run` at start).

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;

use serde::Serialize;
use serde_json::json;
use tauri::{AppHandle, Emitter, Manager};

use crate::error::{Error, Result};
use crate::{chat_sync, db, google, profiles, sync, AppState};

/// In the app data folder: the reset is decided and its files are to be deleted.
/// Only a file holding exactly `MARK` counts.
const MARKER: &str = "reset-pending";
const MARK: &str = "reset";
/// The WebView's own folder inside the cache folder.
const WEBVIEW_DIR: &str = "EBWebView";

const BUSY: &str = "동기화·녹음·받아쓰기·업로드가 진행 중입니다. 끝난 뒤 다시 초기화해 주세요.";

/// One profile as the reset dialog lists it.
#[derive(Serialize)]
pub struct Account {
    id: String,
    email: Option<String>,
    /// Backed up and logged out by the reset; without a login its data is only deleted.
    logged_in: bool,
    /// Files that are on no Drive (not set to sync): lost even after a backup.
    local_only: usize,
    /// Nothing was ever written in it.
    empty: bool,
}

#[derive(Serialize)]
pub struct Preview {
    accounts: Vec<Account>,
    /// See [`links_in`].
    links: Vec<String>,
}

/// Every profile on this device and what a reset means for it.
pub fn preview(app: &AppHandle) -> Result<Preview> {
    let state = app.state::<AppState>();
    own_folders(&state.data_dir, &state.cache_dir)?;
    let ids: Vec<String> = profiles::registry(&state)?
        .profiles
        .iter()
        .map(|p| p.id.clone())
        .collect();
    let accounts = ids
        .into_iter()
        .map(|id| {
            let g = profiles::account_of(app, &id);
            let logged_in = g.logged_in();
            let dir = profiles::dir_of(&state.data_dir, &id);
            let local_only = match crate::attachments::local_only_in(&dir) {
                Ok(n) => n,
                // Said to be lost altogether anyway; a damaged DB must not block the reset.
                Err(_) if !logged_in => 0,
                Err(e) => return Err(e),
            };
            Ok(Account {
                email: g.email,
                logged_in,
                local_only,
                empty: untouched(&dir),
                id,
            })
        })
        .collect::<Result<_>>()?;
    let mut links = Vec::new();
    links_in(&state.data_dir, &mut links);
    links_in(&state.cache_dir, &mut links);
    Ok(Preview { accounts, links })
}

/// Nothing was ever written in the profile: its DB is as it was made (or was
/// never made), and it has no conversations (a file of their own).
fn untouched(dir: &Path) -> bool {
    if chat_sync::has_chats(dir) {
        return false;
    }
    let live = dir.join("live.db");
    if !live.exists() {
        return true;
    }
    let meta = |key| db::meta_of(&live, key).ok().flatten();
    let made = meta("created_at");
    made.is_some() && made == meta("last_modified")
}

/// Steps 1 and 2 (see the module header). `promised`: the profiles the user was
/// told get a backup. On an error nothing was deleted, and the profile in use is
/// the one from before (unless even going back failed; the screen checks).
pub async fn run(app: &AppHandle, promised: Vec<String>) -> Result<()> {
    if cfg!(mobile) {
        return Err(Error::msg("PC에서만 사용할 수 있는 기능입니다"));
    }
    let state = app.state::<AppState>();
    own_folders(&state.data_dir, &state.cache_dir)?;
    let first = profiles::active_id(app);
    crate::chat::cancel();
    let r = match back_up_all(app, promised).await {
        Ok(saved) => commit(app, &saved).await,
        Err(e) => Err(e),
    };
    if let Err(e) = r {
        if profiles::active_id(app) != first {
            if let Err(back) = profiles::switch(app, &first).await {
                eprintln!("reset: back to the profile in use before: {back}");
            }
        }
        return Err(own_words(e));
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        // The screen gets its answer first and forgets what it keeps itself.
        tokio::time::sleep(Duration::from_millis(1500)).await;
        app.request_restart();
    });
    Ok(())
}

/// No reset when the data or cache folder itself is a link: its content is in a
/// folder that may hold other things too, and a reset deletes only in the app's own.
fn own_folders(data_dir: &Path, cache_dir: &Path) -> Result<()> {
    match [data_dir, cache_dir].into_iter().find(|d| is_link(d)) {
        Some(d) => Err(Error::msg(format!(
            "앱의 데이터 폴더가 다른 위치로 연결되어 있어 초기화할 수 없습니다. 연결을 없애고 실제 폴더로 되돌린 뒤 다시 시도해 주세요.\n{}",
            d.display()
        ))),
        None => Ok(()),
    }
}

/// profiles.rs words its refusal for a change of account, and a lost connection
/// comes as reqwest's English text.
fn own_words(e: Error) -> Error {
    match &e {
        Error::Http(h) if h.is_connect() || h.is_timeout() => {
            Error::msg("구글에 연결하지 못했습니다. 인터넷 연결을 확인한 뒤 다시 시도해 주세요.")
        }
        _ if e.to_string() == profiles::BUSY => Error::msg(BUSY),
        _ => e,
    }
}

/// A profile whose data is on Drive, and the DB stamp that is there.
struct Saved {
    id: String,
    stamp: i64,
}

/// Backs up every signed-in profile, the one in use first (the others become
/// the active one for it, as only the active profile can sync).
async fn back_up_all(app: &AppHandle, promised: Vec<String>) -> Result<Vec<Saved>> {
    let state = app.state::<AppState>();
    if !profiles::idle(app) {
        return Err(Error::msg(BUSY));
    }
    drop_opened_copies(&state.cache_dir)?;
    let active = profiles::active_id(app);
    let mut ids: Vec<String> = profiles::registry(&state)?
        .profiles
        .iter()
        .map(|p| p.id.clone())
        .collect();
    ids.retain(|id| profiles::account_of(app, id).logged_in());
    ids.sort_by_key(|id| *id != active);
    // A login that ended since the dialog was read: that account would now be
    // deleted without the backup the user was promised.
    if promised.iter().any(|p| !ids.contains(p)) {
        return Err(Error::msg(
            "그사이 로그인이 풀린 계정이 있어 초기화하지 않았습니다. 다시 로그인한 뒤 시도해 주세요.",
        ));
    }
    let total = ids.len();
    let mut saved = Vec::with_capacity(total);
    for (i, id) in ids.into_iter().enumerate() {
        let email = profiles::account_of(app, &id).email.unwrap_or_default();
        let _ = app.emit(
            "reset-progress",
            json!({ "email": email, "n": i + 1, "total": total }),
        );
        let backup = async {
            if profiles::active_id(app) != id {
                profiles::visit(app, &id).await?;
            }
            sync::backup_everything(app).await
        };
        let stamp = backup
            .await
            .map_err(|e| Error::msg(format!("{email}: {}", own_words(e))))?;
        saved.push(Saved { id, stamp });
    }
    Ok(saved)
}

/// Deletes the copies made to open attachments in other programs (lib.rs
/// `att_open`). One still open there could not be deleted later either, and
/// would stay on the PC after a reset: the user is asked to close it.
fn drop_opened_copies(cache_dir: &Path) -> Result<()> {
    let _in_place = hold(cache_dir)?;
    if remove_all(vec![cache_dir.join("open")], 3).is_empty() {
        return Ok(());
    }
    Err(Error::msg(
        "이 앱에서 연 첨부 파일이 다른 프로그램에 아직 열려 있습니다. 그 프로그램을 닫은 뒤 다시 초기화해 주세요.",
    ))
}

/// The point of no return. Everything that can still say no comes before the marker.
async fn commit(app: &AppHandle, saved: &[Saved]) -> Result<()> {
    let state = app.state::<AppState>();
    let _no_profile_work = profiles::alone(app, &state).await?;
    own_folders(&state.data_dir, &state.cache_dir)?;
    if state.closing.load(Ordering::SeqCst) {
        return Err(Error::msg("창을 닫는 중이라 초기화하지 않았습니다"));
    }
    for s in saved {
        let dir = profiles::dir_of(&state.data_dir, &s.id);
        let now = db::validate_db_file(&dir.join("live.db"))?;
        if now != s.stamp {
            return Err(Error::msg(
                "백업한 뒤에 바뀐 내용이 있어 초기화하지 않았습니다. 다시 시도해 주세요.",
            ));
        }
        chat_sync::check_sent(&dir)?;
    }
    drop_opened_copies(&state.cache_dir)?;
    let sessions: Vec<_> = saved
        .iter()
        .map(|s| profiles::account_of(app, &s.id))
        .collect();
    std::fs::write(state.data_dir.join(MARKER), MARK)?;
    // Bounded: the tokens are deleted with the files in any case.
    let ends = sessions
        .into_iter()
        .map(|g| tokio::time::timeout(Duration::from_secs(10), google::revoke(&state.http, g)));
    futures_util::future::join_all(ends).await;
    Ok(())
}

/// Step 3, at app start before the window or any data file is opened: deletes
/// everything in the data and cache folders when a reset was decided. Returns
/// what could not be deleted; the marker then stays and the app must not open:
/// the old data would show again, or what is written now go at the next start.
#[cfg(desktop)]
fn finish_pending(data_dir: &Path, cache_dir: &Path, tries: u32) -> Vec<PathBuf> {
    // The usual start: nothing is held, made or looked at further.
    match decided(data_dir) {
        Ok(true) => {}
        Ok(false) => return Vec::new(),
        Err(_) => return vec![data_dir.join(MARKER)],
    }
    // Both folders stay in place from here until the end, through every retry.
    let mut held = Vec::new();
    let mut real = Vec::new();
    for dir in [data_dir, cache_dir] {
        match hold_root(dir) {
            Ok((path, folders)) => {
                real.push(path);
                held.extend(folders);
            }
            Err(_) => return vec![dir.to_path_buf()],
        }
    }
    let (data, cache) = (&real[0], &real[1]);
    // Asked again of the folder now held: the first answer may have come from
    // another one that was there a moment ago.
    let left = match decided(data) {
        Ok(true) => wipe(data, cache, tries),
        Ok(false) => return Vec::new(),
        Err(_) => vec![data.join(MARKER)],
    };
    let left = if left.is_empty() {
        remove_all(vec![data.join(MARKER)], tries)
    } else {
        left
    };
    // Named by the paths people know.
    left.into_iter()
        .map(|p| match (p.strip_prefix(data), p.strip_prefix(cache)) {
            (Ok(rest), _) => data_dir.join(rest),
            (_, Ok(rest)) => cache_dir.join(rest),
            _ => p,
        })
        .collect()
}

/// Is there a marker of a decided reset in the folder? An error when that can't be read.
#[cfg(desktop)]
fn decided(data_dir: &Path) -> std::io::Result<bool> {
    match std::fs::read(data_dir.join(MARKER)) {
        Ok(text) => Ok(text == MARK.as_bytes()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// Holds one of the app's two folders ([`hold`]; a missing one is made, as
/// `setup` would) and gives its path without any link on the way to it: a link
/// further up that is changed meanwhile then leads nowhere else either.
#[cfg(desktop)]
fn hold_root(dir: &Path) -> std::io::Result<(PathBuf, [std::fs::File; 2])> {
    let _ = std::fs::create_dir_all(dir);
    let named = hold(dir)?;
    // Some RAM disks can't resolve paths.
    let path = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let resolved = hold(&path)?;
    Ok((path, [named, resolved]))
}

/// [`finish_pending`] for the running app, asking to try again while something
/// is left. False: the user gave up for now, and the app closes; the next start
/// goes on with it.
#[cfg(desktop)]
pub fn finish(app: &AppHandle) -> bool {
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
    let (Ok(data_dir), Ok(cache_dir)) = (app.path().app_data_dir(), app.path().app_cache_dir())
    else {
        // Without them `setup` cannot open anything either, and says so.
        return true;
    };
    loop {
        // The app that restarted, and its WebView, take a moment to let go of their files.
        let left = finish_pending(&data_dir, &cache_dir, 25);
        let Some(first) = left.first() else {
            return true;
        };
        let more = match left.len() {
            1 => String::new(),
            n => format!("\n외 {}개", n - 1),
        };
        let (why, what_to_do) = if is_link(first) {
            (
                "앱 폴더가 다른 위치로 연결되어 있어 지우지 않았습니다.",
                "연결을 없애고 실제 폴더로 되돌린 뒤 다시 시도해 주세요.",
            )
        } else {
            (
                "다른 프로그램이 쓰고 있어 지우지 못한 파일이 있습니다.",
                "그 프로그램을 닫은 뒤 다시 시도해 주세요. 계속 안 되면 PC를 다시 시작한 뒤 앱을 열면 이어서 지웁니다.",
            )
        };
        let again = app
            .dialog()
            .message(format!(
                "초기화가 아직 끝나지 않았습니다. {why}\n\n{}{more}\n\n{what_to_do}\n\n확인: 다시 시도\n취소: 앱 닫기",
                first.display()
            ))
            .title("Self Manager")
            .kind(MessageDialogKind::Warning)
            .buttons(MessageDialogButtons::OkCancel)
            .blocking_show();
        if !again {
            return false;
        }
    }
}

/// Deletes the content of both folders except the marker, trying up to `tries`
/// times, 0.2 s apart. Returns what is still there.
#[cfg(desktop)]
fn wipe(data_dir: &Path, cache_dir: &Path, tries: u32) -> Vec<PathBuf> {
    // The logins and sync points first, and nothing else while one is left: a
    // login that outlived its DB would back the new, empty DB up over the real
    // backup on Drive (an older exe started now knows no marker).
    let others = data_dir.join("profiles");
    let mut logins = vec![data_dir.join("device.json")];
    let mut held = Vec::new();
    if is_folder(&others) {
        let (Ok(folder), Ok(dirs)) = (hold(&others), entries(&others)) else {
            return vec![others];
        };
        held.push(folder);
        for dir in dirs.into_iter().filter(|d| is_folder(d)) {
            match hold(&dir) {
                Ok(folder) => held.push(folder),
                Err(_) => return vec![dir],
            }
            logins.push(dir.join("device.json"));
        }
    }
    let left = remove_all(logins, tries);
    // Let go: these folders are deleted next.
    drop(held);
    if !left.is_empty() {
        return left;
    }
    let mut rest = Vec::new();
    for dir in [data_dir, cache_dir] {
        match entries(dir) {
            Ok(all) => rest.extend(all),
            Err(_) => return vec![dir.to_path_buf()],
        }
    }
    let marker = data_dir.join(MARKER);
    rest.retain(|p| *p != marker);
    remove_all(rest, tries)
}

/// Links to other places inside the app's folders (a folder someone moved to
/// another drive, say). A reset takes the link away and leaves what is behind it,
/// so the user is told.
fn links_in(dir: &Path, found: &mut Vec<String>) {
    // One that can't be read stops the deletion later, with a message.
    for p in entries(dir).unwrap_or_default() {
        if is_folder(&p) {
            // The WebView's own folder: many files, none put there by people.
            if !p.ends_with(WEBVIEW_DIR) {
                links_in(&p, found);
            }
        } else if is_link(&p) {
            found.push(p.display().to_string());
        }
    }
}

/// Opens a real folder so that, until the result is dropped, nobody can move it
/// away and put a link in its place: what is deleted by a path through it is
/// really in it. An error for a link.
fn hold(p: &Path) -> std::io::Result<std::fs::File> {
    let mut how = std::fs::OpenOptions::new();
    how.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_SHARE_READ | FILE_SHARE_WRITE, without FILE_SHARE_DELETE: no
        // renaming or deleting meanwhile.
        how.share_mode(0x1 | 0x2);
        // FILE_FLAG_BACKUP_SEMANTICS (needed for folders) and
        // FILE_FLAG_OPEN_REPARSE_POINT (a link itself, not what it points to).
        how.custom_flags(0x0200_0000 | 0x0020_0000);
    }
    #[cfg(not(windows))]
    if is_link(p) {
        return Err(std::io::Error::other("a link, not a folder"));
    }
    let folder = how.open(p)?;
    if folder.metadata()?.is_dir() {
        Ok(folder)
    } else {
        Err(std::io::Error::other("not a folder"))
    }
}

/// A symbolic link or a junction.
fn is_link(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.is_symlink())
}

/// A real folder; false for a link to one.
fn is_folder(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir())
}

/// What is in a folder; nothing when there is no such folder.
fn entries(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    match std::fs::read_dir(dir) {
        Ok(d) => d.map(|e| e.map(|e| e.path())).collect(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

/// Deletes `paths`, folders with their content; returns the files that are still
/// there after the last try. One that is stuck does not keep the others.
fn remove_all(mut paths: Vec<PathBuf>, tries: u32) -> Vec<PathBuf> {
    let mut stuck = Vec::new();
    for n in 0..tries.max(1) {
        if n > 0 {
            std::thread::sleep(Duration::from_millis(200));
        }
        stuck.clear();
        paths.retain(|p| !remove_tree(p, &mut stuck));
        if paths.is_empty() {
            return Vec::new();
        }
    }
    for p in &stuck {
        eprintln!("reset: could not delete {}", p.display());
    }
    stuck
}

/// Deletes a file, or a folder file by file; what can't be deleted goes into
/// `stuck`. True when nothing is left. A link is removed itself; what it points
/// to is outside the app's folders and stays (see [`links_in`]).
fn remove_tree(p: &Path, stuck: &mut Vec<PathBuf>) -> bool {
    if is_folder(p) {
        let (Ok(held), Ok(inside)) = (hold(p), entries(p)) else {
            stuck.push(p.to_path_buf());
            return false;
        };
        let mut all = true;
        for e in inside {
            all &= remove_tree(&e, stuck);
        }
        // From here only an empty folder, or a link itself, can be deleted.
        drop(held);
        if !all {
            return false;
        }
    }
    let gone = remove(p).is_ok();
    if !gone {
        stuck.push(p.to_path_buf());
    }
    gone
}

/// Deletes a file, a link or an empty folder; "already gone" is fine.
fn remove(p: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(p) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        // Windows deletes folders, and links to them, only this way.
        Err(e) => std::fs::remove_dir(p).map_err(|_| e),
        r => r,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A data and a cache folder with the files of two profiles.
    fn folders(name: &str) -> (PathBuf, PathBuf) {
        let root = db::test_dir("reset", name);
        let (data, cache) = (root.join("data"), root.join("cache"));
        for f in [
            "data/live.db",
            "data/device.json",
            "data/profiles.json",
            "data/models/llm/a.gguf",
            "data/files/abc",
            "data/profiles/00112233aabbccdd/live.db",
            "data/profiles/00112233aabbccdd/device.json",
            "cache/upload.db",
            "cache/open/1/a.pdf",
            "cache/EBWebView/Default/x",
        ] {
            let p = root.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "x").unwrap();
        }
        (data, cache)
    }

    #[test]
    fn a_start_without_the_marker_deletes_nothing() {
        let (data, cache) = folders("none");
        assert!(finish_pending(&data, &cache, 1).is_empty());
        // Cut off while it was written: the reset was not decided.
        std::fs::write(data.join(MARKER), "res").unwrap();
        assert!(finish_pending(&data, &cache, 1).is_empty());
        assert!(data.join("live.db").exists() && cache.join("upload.db").exists());
    }

    #[test]
    fn a_decided_reset_empties_both_folders_once() {
        let (data, cache) = folders("all");
        std::fs::write(data.join(MARKER), MARK).unwrap();
        // Write-protected files (a copied attachment, say) go too.
        let kept = data.join("files/abc");
        let mut rights = std::fs::metadata(&kept).unwrap().permissions();
        rights.set_readonly(true);
        std::fs::set_permissions(&kept, rights).unwrap();
        assert!(finish_pending(&data, &cache, 1).is_empty());
        assert!(entries(&data).unwrap().is_empty(), "the marker is gone too");
        assert!(entries(&cache).unwrap().is_empty());
        // A cache folder that is not there is no problem.
        std::fs::remove_dir(&cache).unwrap();
        std::fs::write(data.join(MARKER), MARK).unwrap();
        assert!(finish_pending(&data, &cache, 1).is_empty());
        // What is written afterwards stays at the next start.
        std::fs::write(data.join("live.db"), "new").unwrap();
        assert!(finish_pending(&data, &cache, 1).is_empty());
        assert!(data.join("live.db").exists());
    }

    /// Opens a file as other programs do, so Windows does not delete it.
    #[cfg(windows)]
    fn hold_open(p: &Path) -> std::fs::File {
        use std::os::windows::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(p)
            .unwrap()
    }

    #[cfg(windows)]
    #[test]
    fn no_data_goes_while_a_login_file_is_stuck() {
        let (data, cache) = folders("stuck");
        let login = data.join("profiles/00112233aabbccdd/device.json");
        let open = hold_open(&login);
        assert_eq!(wipe(&data, &cache, 2), vec![login]);
        assert!(data.join("live.db").exists());
        drop(open);
        assert!(wipe(&data, &cache, 2).is_empty());
        assert!(entries(&data).unwrap().is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn a_stuck_file_is_reported_and_the_reset_goes_on_at_the_next_start() {
        for stuck in [
            "data/live.db",
            "data/files/abc",
            "cache/open/1/a.pdf",
            "cache/EBWebView/Default/x",
        ] {
            let (data, cache) = folders("left");
            std::fs::write(data.join(MARKER), MARK).unwrap();
            let path = data.with_file_name("").join(stuck);
            let open = hold_open(&path);
            assert_eq!(finish_pending(&data, &cache, 1), vec![path.clone()]);
            assert!(data.join(MARKER).exists() && !data.join("profiles").exists());
            drop(open);
            assert!(finish_pending(&data, &cache, 1).is_empty());
            assert!(!path.exists() && !data.join(MARKER).exists());
        }
    }

    #[cfg(windows)]
    fn junction(link: &Path, target: &Path) {
        let made = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .args([link, target])
            .output()
            .unwrap();
        assert!(made.status.success());
    }

    /// The data or the cache folder itself is a link: refused, and also at the
    /// start nothing in either folder is deleted.
    #[cfg(windows)]
    #[test]
    fn nothing_is_deleted_when_an_app_folder_is_a_link() {
        for name in ["data", "cache"] {
            let (data, cache) = folders("root");
            assert!(own_folders(&data, &cache).is_ok());
            std::fs::write(data.join(MARKER), MARK).unwrap();
            let root = data.with_file_name(name);
            let away = data.with_file_name("away");
            std::fs::rename(&root, &away).unwrap();
            std::fs::write(away.join("not ours.txt"), "x").unwrap();
            junction(&root, &away);
            assert!(own_folders(&data, &cache).is_err());
            assert_eq!(finish_pending(&data, &cache, 1), vec![root]);
            assert!(away.join("not ours.txt").exists());
            for f in ["live.db", "device.json", "files/abc", MARKER] {
                assert!(data.join(f).exists(), "{f}");
            }
            assert!(cache.join("upload.db").exists());
        }
    }

    /// While the deletion waits for a file in use, no folder it works in can be
    /// swapped for a link.
    #[cfg(windows)]
    #[test]
    fn folders_cannot_be_swapped_for_links_between_the_tries() {
        let (data, cache) = folders("swap");
        std::fs::write(data.join(MARKER), MARK).unwrap();
        let open = hold_open(&cache.join("open/1/a.pdf"));
        let (d, c) = (data.clone(), cache.clone());
        let reset = std::thread::spawn(move || finish_pending(&d, &c, 50));
        // The first try is through: the retries are running.
        let start = std::time::Instant::now();
        while data.join("profiles").exists() || cache.join("upload.db").exists() {
            assert!(!reset.is_finished() && start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(20));
        }
        for root in [&data, &cache] {
            assert!(std::fs::rename(root, root.with_file_name("moved")).is_err());
        }
        assert!(!reset.is_finished());
        drop(open);
        assert!(reset.join().unwrap().is_empty());
        assert!(entries(&cache).unwrap().is_empty() && !data.join(MARKER).exists());
        // Let go afterwards; and a link can't be held at all.
        let away = data.with_file_name("moved");
        std::fs::rename(&data, &away).unwrap();
        junction(&data, &away);
        assert!(hold(&away).is_ok() && hold(&data).is_err());
    }

    /// A link above the app's folders (a moved AppData, say) is fine: they are
    /// reached by their real path, and named as people know them.
    #[cfg(windows)]
    #[test]
    fn a_link_further_up_leads_to_the_real_folders() {
        let (data, cache) = folders("above");
        let root = data.with_file_name("");
        let up = root.join("up");
        junction(&up, &root);
        std::fs::write(data.join(MARKER), MARK).unwrap();
        let (d, c) = (up.join("data"), up.join("cache"));
        let (path, held) = hold_root(&d).unwrap();
        assert_eq!(path, std::fs::canonicalize(&data).unwrap());
        drop(held);
        let open = hold_open(&data.join("files/abc"));
        assert_eq!(finish_pending(&d, &c, 1), vec![d.join("files").join("abc")]);
        drop(open);
        assert!(finish_pending(&d, &c, 1).is_empty());
        assert!(entries(&data).unwrap().is_empty() && entries(&cache).unwrap().is_empty());
        std::fs::remove_dir(&up).unwrap();
    }

    /// A folder moved elsewhere with a link (junction) in its place.
    #[cfg(windows)]
    #[test]
    fn links_are_reported_and_what_is_behind_them_stays() {
        let (data, cache) = folders("links");
        let away = data.with_file_name("away");
        std::fs::create_dir_all(&away).unwrap();
        std::fs::rename(data.join("profiles"), away.join("profiles")).unwrap();
        let link = data.join("profiles");
        junction(&link, &away.join("profiles"));
        let mut found = Vec::new();
        links_in(&data, &mut found);
        assert_eq!(found, vec![link.display().to_string()]);
        std::fs::write(data.join(MARKER), MARK).unwrap();
        assert!(finish_pending(&data, &cache, 1).is_empty());
        assert!(entries(&data).unwrap().is_empty());
        for f in ["live.db", "device.json"] {
            assert!(away.join("profiles/00112233aabbccdd").join(f).exists());
        }
    }

    #[test]
    fn a_new_database_counts_as_untouched_until_the_first_edit() {
        let dir = db::test_dir("reset", "untouched");
        assert!(untouched(&dir), "no DB at all");
        let live = db::Db::open(dir.join("live.db")).unwrap();
        assert!(untouched(&dir));
        // Conversations are a file of their own.
        let chats = chat_sync::open(&dir).unwrap();
        assert!(untouched(&dir));
        chats
            .execute(
                "INSERT INTO chat_sessions(id, title, title_at, created_at, updated_at) VALUES(1, 'x', 1, 1, 1)",
                [],
            )
            .unwrap();
        assert!(!untouched(&dir));
        chats.execute("DELETE FROM chat_sessions", []).unwrap();
        live.write(|_| Ok(())).unwrap();
        assert!(untouched(&dir), "nothing was written");
        live.write(|tx| Ok(tx.execute("INSERT INTO memos(id, title) VALUES (1, 'x')", [])?))
            .unwrap();
        assert!(!untouched(&dir));
    }
}
