//! On-device AI model files: catalog, resumable download, delete, import.
//! Speech models (whisper.cpp ggml .bin) live in models/stt, summary models
//! (llama.cpp .gguf) in models/llm, embedding models (.gguf, the chatbot's
//! search of records by meaning, see embed.rs) in models/embed. Nothing is bundled with the app, so a user
//! who never records meetings never spends the disk space.
//!
//! The folder is `<app data>/models`, shared by all profiles (not per
//! profile). The UI's AI model screen calls the commands in lib.rs:
//! `models_list` -> `list`, `model_download` -> `download`, `model_cancel` ->
//! `cancel_download`, `model_delete` -> `delete`, `model_import` -> `import`;
//! `device_settings` shows `total_size` and `total_ram`.
//! `path_of` is how stt/llm callers (meetings.rs, chat.rs) find
//! the chosen model file.
//!
//! Downloads write to `<file>.part` and rename to the final name only when
//! complete (a catalog file also only when its sha256 fits: native code parses
//! it); a later download of the same file resumes with an HTTP Range request.
//! `<file>.part.url` keeps a typed address for that. `import` copies to
//! `<file>.copying` first.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde::Serialize;
use serde_json::json;
use tauri::{AppHandle, Emitter, Manager};

use crate::error::{Error, Result};
use crate::{AppState, LockExt};

/// Which engine a model is for: speech recognition (whisper), language
/// model (llama) or embedding model (llama, vectors only). Sent as "stt" /
/// "llm" / "embed" in JSON.
#[derive(Clone, Copy, PartialEq, Eq, Hash, serde::Deserialize, Serialize, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Stt,
    Llm,
    Embed,
}

impl Kind {
    /// Subfolder name under `models/`.
    fn dir(self) -> &'static str {
        match self {
            Kind::Stt => "stt",
            Kind::Llm => "llm",
            Kind::Embed => "embed",
        }
    }
    /// Whether `name` has the right extension for this kind (case-insensitive).
    fn ext_ok(self, name: &str) -> bool {
        let n = name.to_ascii_lowercase();
        match self {
            Kind::Stt => n.ends_with(".bin"),
            Kind::Llm | Kind::Embed => n.ends_with(".gguf"),
        }
    }
}

/// A model offered in the catalog. `size` is the expected download size in
/// bytes (shown before download; the installed file's real size wins).
pub struct Preset {
    pub kind: Kind,
    pub file: &'static str,
    pub label: &'static str,
    pub note: &'static str,
    /// Names a commit, not `main`: with a moving link the hash would stop
    /// fitting as soon as the repository changes.
    pub url: &'static str,
    /// The file at that commit (take commit, hash and size together).
    pub sha256: &'static str,
    pub size: u64,
}

/// The built-in catalog shown on the AI model screen.
pub const PRESETS: &[Preset] = &[
    Preset { kind: Kind::Stt, file: "ggml-base.bin", label: "Whisper base", note: "가장 빠름, 정확도 낮음", url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-base.bin", sha256: "60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe", size: 147_951_465 },
    Preset { kind: Kind::Stt, file: "ggml-small.bin", label: "Whisper small", note: "폰 권장", url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-small.bin", sha256: "1be3a9b2063867b937e64e2ec7483364a79917e157fa98c5d94b5c1fffea987b", size: 487_601_967 },
    Preset { kind: Kind::Stt, file: "ggml-large-v3-turbo-q5_0.bin", label: "Whisper large-v3 turbo (Q5)", note: "가장 정확, PC 권장", url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-large-v3-turbo-q5_0.bin", sha256: "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2", size: 574_041_195 },
    Preset { kind: Kind::Llm, file: "Qwen3.5-2B-Q4_K_M.gguf", label: "Qwen3.5 2B", note: "폰 권장 (RAM 6GB 이상)", url: "https://huggingface.co/unsloth/Qwen3.5-2B-GGUF/resolve/f6d5376be1edb4d416d56da11e5397a961aca8ae/Qwen3.5-2B-Q4_K_M.gguf", sha256: "aaf42c8b7c3cab2bf3d69c355048d4a0ee9973d48f16c731c0520ee914699223", size: 1_280_835_840 },
    Preset { kind: Kind::Llm, file: "Qwen3.5-4B-Q4_K_M.gguf", label: "Qwen3.5 4B", note: "고사양 폰(RAM 8GB+) · PC", url: "https://huggingface.co/unsloth/Qwen3.5-4B-GGUF/resolve/e87f176479d0855a907a41277aca2f8ee7a09523/Qwen3.5-4B-Q4_K_M.gguf", sha256: "00fe7986ff5f6b463e62455821146049db6f9313603938a70800d1fb69ef11a4", size: 2_740_937_888 },
    Preset { kind: Kind::Llm, file: "Qwen3.5-9B-Q4_K_M.gguf", label: "Qwen3.5 9B", note: "PC 전용 · RAM 16GB 이상 권장", url: "https://huggingface.co/unsloth/Qwen3.5-9B-GGUF/resolve/3885219b6810b007914f3a7950a8d1b469d598a5/Qwen3.5-9B-Q4_K_M.gguf", sha256: "03b74727a860a56338e042c4420bb3f04b2fec5734175f4cb9fa853daf52b7e8", size: 5_680_522_464 },
    Preset { kind: Kind::Llm, file: "gemma-4-E2B-it-Q4_K_M.gguf", label: "Gemma 4 E2B", note: "PC · 한국어 요약 품질 좋음", url: "https://huggingface.co/unsloth/gemma-4-E2B-it-GGUF/resolve/0314792d7f1f7e229411f620751375812bb9faf2/gemma-4-E2B-it-Q4_K_M.gguf", sha256: "740185b21d22ceb83a11c3aa62ad5842ef32c70f6096d756bbee85a1e4ec34b8", size: 3_106_738_272 },
    Preset { kind: Kind::Embed, file: "Qwen3-Embedding-0.6B-Q8_0.gguf", label: "Qwen3 Embedding 0.6B", note: "챗봇 기록 검색 보조 · 폰·PC", url: "https://huggingface.co/Qwen/Qwen3-Embedding-0.6B-GGUF/resolve/370f27d7550e0def9b39c1f16d3fbaa13aa67728/Qwen3-Embedding-0.6B-Q8_0.gguf", sha256: "06507c7b42688469c4e7298b0a1e16deff06caf291cf0a5b278c308249c3e439", size: 639_150_592 },
    Preset { kind: Kind::Llm, file: "gemma-4-E4B-it-Q4_K_M.gguf", label: "Gemma 4 E4B", note: "PC 권장 · 요약 품질 가장 좋음", url: "https://huggingface.co/unsloth/gemma-4-E4B-it-GGUF/resolve/bfc15c382204943c3a8fff0c750b94ae2364d7a3/gemma-4-E4B-it-Q4_K_M.gguf", sha256: "85a896a047553e842f25297ee5b031d64ff30147d9c4af17b1e4b394cd1fab87", size: 4_977_171_584 },
];

/// Downloads in progress (in `AppState.downloads`): file name -> cancel
/// flag. Being in the map also means "downloading", which blocks a second
/// download of the same file. `Arc` is a shared, reference-counted pointer,
/// so the map and the running download hold the same flag.
#[derive(Default)]
pub struct Downloads {
    cancel: Mutex<HashMap<String, Arc<AtomicBool>>>,
}

/// `<app data>/models/stt` or `.../llm`.
pub fn dir(app: &AppHandle, kind: Kind) -> PathBuf {
    app.state::<AppState>()
        .data_dir
        .join("models")
        .join(kind.dir())
}

/// Path of an installed model file, or None. Also finds files from the
/// pre-0.2 layout (models/ggml-*.bin).
/// Names with path separators are refused so a stored setting cannot point
/// outside the model folder. Used by: meetings.rs (meeting_transcribe,
/// meeting_summarize), chat.rs.
pub fn path_of(app: &AppHandle, kind: Kind, file: &str) -> Option<PathBuf> {
    if file.is_empty() || file.contains(['/', '\\']) {
        return None;
    }
    let p = dir(app, kind).join(file);
    if p.exists() {
        return Some(p);
    }
    let legacy = app.state::<AppState>().data_dir.join("models").join(file);
    (kind == Kind::Stt && legacy.exists()).then_some(legacy)
}

/// One row of the AI model screen (sent as JSON by `models_list`).
/// `preset`: from the catalog (false = a file the user added).
#[derive(Serialize)]
pub struct ModelInfo {
    pub kind: Kind,
    pub file: String,
    pub label: String,
    pub note: String,
    pub size: u64,
    pub installed: bool,
    pub preset: bool,
    /// Bytes already downloaded into a .part file (resumable).
    pub partial: u64,
    pub downloading: bool,
    /// Estimated memory while the model runs (bytes); see `estimate_ram`.
    pub ram: u64,
}

const MB: u64 = 1024 * 1024;

/// Memory a model needs while it runs - an estimate, not a measurement.
/// Whisper: the figures whisper.cpp publishes per model size (weights plus
/// its compute buffers), else about 1.6 x the file. LLM: the weights (the
/// file), the attention cache for the context this app opens (up to 8k
/// tokens, about a quarter of the weights for these small models) and about
/// 0.5 GB of compute buffers.
pub fn estimate_ram(kind: Kind, file: &str, size: u64) -> u64 {
    match kind {
        Kind::Stt => {
            let f = file.to_ascii_lowercase();
            let table: &[(&str, u64)] = &[
                ("tiny", 273),
                ("base", 388),
                ("small", 852),
                ("medium", 2100),
            ];
            if let Some((_, mb)) = table.iter().find(|(k, _)| f.contains(k)) {
                return mb * MB;
            }
            if f.contains("large") && !f.contains("q5") && !f.contains("q8") && !f.contains("q4") {
                return 3900 * MB;
            }
            size + size * 6 / 10 + 200 * MB
        }
        Kind::Llm => size + size / 4 + 512 * MB,
        // Short texts only: a small context and batch.
        Kind::Embed => size + 256 * MB,
    }
}

/// The embedding model to search records with: the catalog's when installed,
/// else the first .gguf the user added to models/embed. None: the chatbot
/// searches by words only. Used by: chat.rs.
#[cfg_attr(not(feature = "ai"), allow(dead_code))] // the chat uses it only in the ai build
pub fn embed_model(app: &AppHandle) -> Option<PathBuf> {
    PRESETS
        .iter()
        .filter(|p| p.kind == Kind::Embed)
        .find_map(|p| path_of(app, Kind::Embed, p.file))
        .or_else(|| {
            let d = dir(app, Kind::Embed);
            let mut names: Vec<String> = std::fs::read_dir(&d)
                .ok()?
                .flatten()
                .map(|e| e.file_name().to_string_lossy().to_string())
                .filter(|n| Kind::Embed.ext_ok(n))
                .collect();
            names.sort();
            names.first().map(|n| d.join(n))
        })
}

/// Total memory of this device, for comparing with the estimates.
pub fn total_ram() -> u64 {
    // 0 when it cannot be read (the screen then shows no comparison).
    sysinfo::System::new()
        .map(|mut s| {
            s.refresh_memory();
            s.total_memory()
        })
        .unwrap_or(0)
}

/// The catalog with each preset's install/download state, followed by any
/// other model files found in the folders.
pub fn list(app: &AppHandle) -> Vec<ModelInfo> {
    // Names of the files downloading right now.
    let dl = app
        .state::<AppState>()
        .downloads
        .cancel
        .locked()
        .keys()
        .cloned()
        .collect::<Vec<_>>();
    let mut out = Vec::new();
    for kind in [Kind::Stt, Kind::Llm, Kind::Embed] {
        let d = dir(app, kind);
        for p in PRESETS.iter().filter(|p| p.kind == kind) {
            let installed = path_of(app, kind, p.file);
            let partial = std::fs::metadata(d.join(format!("{}.part", p.file)))
                .map(|m| m.len())
                .unwrap_or(0);
            out.push(ModelInfo {
                kind,
                file: p.file.into(),
                label: p.label.into(),
                note: p.note.into(),
                size: installed
                    .as_ref()
                    .and_then(|x| std::fs::metadata(x).ok())
                    .map(|m| m.len())
                    .unwrap_or(p.size),
                installed: installed.is_some(),
                preset: true,
                partial,
                downloading: dl.contains(&p.file.to_string()),
                ram: estimate_ram(kind, p.file, p.size),
            });
        }
        for (name, size, installed) in added(&d, kind) {
            out.push(ModelInfo {
                kind,
                label: name
                    .trim_end_matches(".gguf")
                    .trim_end_matches(".bin")
                    .to_string(),
                note: "직접 추가한 모델".into(),
                size,
                ram: estimate_ram(kind, &name, size),
                installed,
                preset: false,
                partial: if installed { 0 } else { size },
                downloading: dl.contains(&name),
                file: name,
            });
        }
    }
    out
}

/// Files the user added by URL or import, as (name, bytes on disk, installed).
/// A stopped download from a typed URL is one too (not installed), or its
/// gigabytes could neither be resumed nor deleted.
fn added(dir: &Path, kind: Kind) -> Vec<(String, u64, bool)> {
    let mut out: Vec<(String, u64, bool)> = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let on_disk = e.file_name().to_string_lossy().to_string();
        let (name, installed) = match on_disk.strip_suffix(".part") {
            Some(n) => (n.to_string(), false),
            None => (on_disk, true),
        };
        if !kind.ext_ok(&name)
            || PRESETS.iter().any(|p| p.file == name)
            || (!installed && dir.join(&name).exists())
        {
            continue;
        }
        out.push((name, e.metadata().map(|m| m.len()).unwrap_or(0), installed));
    }
    out
}

/// Last path segment of a URL, without the query string:
/// "https://h/a/b.gguf?x=1" -> "b.gguf".
fn file_from_url(url: &str) -> String {
    url.split('?')
        .next()
        .unwrap_or(url)
        .rsplit('/')
        .next()
        .unwrap_or("")
        .to_string()
}

/// The error for a file name or address of the wrong type for `kind`.
fn wrong_type(kind: Kind) -> Error {
    Error::msg(if kind != Kind::Stt {
        "주소가 .gguf 파일이어야 합니다"
    } else {
        "주소가 whisper ggml .bin 파일이어야 합니다"
    })
}

/// Where the address of a typed-URL download is kept while its `.part` is
/// there, so the list can offer to resume it.
fn url_note(dir: &Path, file: &str) -> PathBuf {
    dir.join(format!("{file}.part.url"))
}

/// The address a stopped typed-URL download of `file` came from.
fn resume_url(dir: &Path, kind: Kind, file: &str) -> Result<String> {
    if !kind.ext_ok(file) || file.contains(['/', '\\']) {
        return Err(Error::msg("알 수 없는 모델"));
    }
    std::fs::read_to_string(url_note(dir, file))
        .ok()
        .filter(|u| u.starts_with("https://") && file_from_url(u) == file)
        .ok_or_else(|| {
            Error::msg(
                "이어받을 주소를 알 수 없습니다. 주소를 다시 넣어 받거나, 받던 파일을 지워 주세요",
            )
        })
}

/// Whether two addresses name the same file: the query may differ (a signed
/// link gets a new one each time).
fn same_address(a: &str, b: &str) -> bool {
    a.split('?').next() == b.split('?').next()
}

/// The full size a 416 answer names ("Content-Range: bytes */123").
fn size_in_range(header: &str) -> Option<u64> {
    header.rsplit('/').next()?.trim().parse().ok()
}

/// Whether the finished `.part` is the catalog's file. One that is not is
/// deleted: resuming it would only fail again. Reads the whole file (blocking).
fn check_preset(part: &Path, sha256: &str) -> Result<()> {
    if crate::attachments::hash_file(part)?.0 == sha256 {
        return Ok(());
    }
    std::fs::remove_file(part)?;
    Err(Error::msg(
        "받은 파일이 원본과 달라 지웠습니다. 다시 내려받아 주세요",
    ))
}

/// Downloads `url` into the model folder, resuming a previous partial download.
/// Pass either `file` (a preset, or a stopped typed-URL download) or `url` (an
/// https link to a .gguf / .bin; the file name is taken from the URL). Returns
/// the file name. A preset is checked against its sha256 before it is used.
/// Emits "model-progress" (`{file, got, total}`) about every 4 MB, and
/// "model-ended" (the file name) when the download has ended, however it
/// ended. A cancel or a dropped connection keeps the `.part` file for resuming.
pub async fn download(
    app: &AppHandle,
    kind: Kind,
    file: Option<String>,
    url: Option<String>,
) -> Result<String> {
    let d = dir(app, kind);
    let (file, url, preset) = match (file, url) {
        (Some(f), None) => match PRESETS.iter().find(|p| p.file == f && p.kind == kind) {
            Some(p) => (f, p.url.to_string(), Some(p)),
            None => {
                let u = resume_url(&d, kind, &f)?;
                (f, u, None)
            }
        },
        (_, Some(u)) => {
            if !u.starts_with("https://") {
                return Err(Error::msg("https:// 주소만 받을 수 있습니다"));
            }
            let f = file_from_url(&u);
            if !kind.ext_ok(&f) || f.contains(['/', '\\']) {
                return Err(wrong_type(kind));
            }
            (f, u, None)
        }
        _ => return Err(Error::msg("모델을 지정하세요")),
    };
    let state = app.state::<AppState>();
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut map = state.downloads.cancel.locked();
        if map.contains_key(&file) {
            return Err(Error::msg("이미 받는 중입니다"));
        }
        map.insert(file.clone(), cancel.clone());
    }
    // However it ends (`?` errors included), the entry is removed from the map.
    let result = fetch(app, &d, &file, &url, preset, &cancel).await;
    state.downloads.cancel.locked().remove(&file);
    // However it ended, and last: the settings tab then reads the list again, so the
    // file shows as running until it is checked and in place.
    let _ = app.emit("model-ended", &file);
    result.map(|()| file)
}

/// The work of `download`: `<file>.part` is filled, checked and put in place.
async fn fetch(
    app: &AppHandle,
    d: &Path,
    file: &str,
    url: &str,
    preset: Option<&'static Preset>,
    cancel: &AtomicBool,
) -> Result<()> {
    tokio::fs::create_dir_all(d).await?;
    let dest = d.join(file);
    let part = d.join(format!("{file}.part"));
    let note = url_note(d, file);
    let mut have = tokio::fs::metadata(&part)
        .await
        .map(|m| m.len())
        .unwrap_or(0);
    // What is there can't be the start of this file: longer than the whole, or
    // begun from another address.
    let foreign = match preset {
        Some(p) => have > p.size,
        None => tokio::fs::read_to_string(&note)
            .await
            .is_ok_and(|u| !same_address(&u, url)),
    };
    if foreign && have > 0 {
        tokio::fs::remove_file(&part).await?;
        have = 0;
    }
    if preset.is_none() {
        tokio::fs::write(&note, url).await?;
    }
    // All of it may be there already (the app ended before the rename).
    if preset.is_none_or(|p| have != p.size) {
        if let Err(e) = fill(app, file, url, &part, have, cancel).await {
            // Nothing came at all (a wrong address): nothing to resume either.
            if !part.exists() {
                let _ = tokio::fs::remove_file(&note).await;
            }
            return Err(e);
        }
    }
    if let Some(p) = preset {
        let part = part.clone();
        tauri::async_runtime::spawn_blocking(move || check_preset(&part, p.sha256))
            .await
            .map_err(|e| Error::msg(e.to_string()))??;
    }
    if cancel.load(Ordering::SeqCst) {
        return Err(Error::msg(STOPPED));
    }
    tokio::fs::rename(&part, &dest).await?;
    let _ = tokio::fs::remove_file(&note).await;
    Ok(())
}

const STOPPED: &str = "다운로드를 멈췄습니다 (이어받기 가능)";

/// Fetches what is missing of `part`, which holds the first `have` bytes.
async fn fill(
    app: &AppHandle,
    file: &str,
    url: &str,
    part: &Path,
    have: u64,
    cancel: &AtomicBool,
) -> Result<()> {
    use futures_util::StreamExt;
    use tokio::io::AsyncWriteExt;
    let mut req = app
        .state::<AppState>()
        .http
        .get(url)
        .timeout(std::time::Duration::from_secs(6 * 3600));
    if have > 0 {
        req = req.header("Range", format!("bytes={have}-"));
    }
    let resp = req.send().await?;
    // 416: nothing after `have`, so the file is complete - unless the server
    // names another size, then the part is not of this file.
    if have > 0 && resp.status().as_u16() == 416 {
        let size = resp
            .headers()
            .get("content-range")
            .and_then(|v| v.to_str().ok())
            .and_then(size_in_range);
        if size.is_none_or(|s| s == have) {
            return Ok(());
        }
        tokio::fs::remove_file(part).await?;
        return Err(Error::msg(
            "주소의 파일이 바뀌어 받던 것을 지웠습니다. 다시 내려받아 주세요",
        ));
    }
    let resp = resp.error_for_status()?;
    // 206 Partial Content: the server honoured the Range header, so append.
    // A plain 200 means it sent the whole file: start the .part over.
    let resumed = resp.status().as_u16() == 206;
    let total = resp
        .content_length()
        .map(|l| if resumed { l + have } else { l })
        .unwrap_or(0);
    if have > 0 && total == have {
        return Ok(());
    }
    let mut f = if resumed {
        tokio::fs::OpenOptions::new()
            .append(true)
            .open(part)
            .await?
    } else {
        tokio::fs::File::create(part).await?
    };
    let mut got = if resumed { have } else { 0 };
    let mut last = 0u64;
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        if cancel.load(Ordering::SeqCst) {
            f.flush().await?;
            return Err(Error::msg(STOPPED));
        }
        let chunk = chunk?;
        f.write_all(&chunk).await?;
        got += chunk.len() as u64;
        if got - last > 4_000_000 {
            last = got;
            let _ = app.emit(
                "model-progress",
                json!({ "file": file, "got": got, "total": total }),
            );
        }
    }
    f.flush().await?;
    if total > 0 && got < total {
        return Err(Error::msg(
            "다운로드가 중간에 끊겼습니다. 다시 누르면 이어받습니다",
        ));
    }
    Ok(())
}

/// Asks a running download to stop (it checks the flag between chunks).
/// No-op if the file is not downloading.
pub fn cancel_download(app: &AppHandle, file: &str) {
    if let Some(c) = app.state::<AppState>().downloads.cancel.locked().get(file) {
        c.store(true, Ordering::SeqCst);
    }
}

/// Copies that `import` did not finish (the app ended meanwhile): gigabytes no
/// screen shows. Used by: lib.rs (start).
pub fn clear_stale_copies(app: &AppHandle) {
    for kind in [Kind::Stt, Kind::Llm, Kind::Embed] {
        for e in std::fs::read_dir(dir(app, kind))
            .into_iter()
            .flatten()
            .flatten()
        {
            if e.file_name().to_string_lossy().ends_with(COPYING) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

/// Removes an installed model (and any partial download of it).
pub fn delete(app: &AppHandle, kind: Kind, file: &str) -> Result<()> {
    if file.is_empty() || file.contains(['/', '\\']) || !kind.ext_ok(file) {
        return Err(Error::msg("잘못된 파일 이름"));
    }
    cancel_download(app, file);
    if let Some(p) = path_of(app, kind, file) {
        std::fs::remove_file(p).map_err(|e| {
            Error::msg(format!(
                "모델 파일을 지우지 못했습니다. 사용 중이면 잠시 뒤 다시 해 주세요. ({e})"
            ))
        })?;
    }
    let part = dir(app, kind).join(format!("{file}.part"));
    if part.exists() {
        std::fs::remove_file(part)?;
    }
    let _ = std::fs::remove_file(url_note(&dir(app, kind), file));
    Ok(())
}

/// Ending of a file `import` is still copying. Not `.part`: a download would
/// resume onto it.
const COPYING: &str = ".copying";

/// Copies a model file the user already has (PC) into the model folder.
/// Returns the file name; a file of the same name is overwritten.
pub fn import(app: &AppHandle, kind: Kind, src: &Path) -> Result<String> {
    let name = src
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    if !kind.ext_ok(&name) {
        return Err(Error::msg(if kind != Kind::Stt {
            ".gguf 파일만 추가할 수 있습니다"
        } else {
            ".bin(whisper ggml) 파일만 추가할 수 있습니다"
        }));
    }
    let d = dir(app, kind);
    std::fs::create_dir_all(&d)?;
    copy_whole(src, &d.join(&name))?;
    Ok(name)
}

/// Copies `src` to `dest`, which appears only once all of it is there: a cut-off
/// copy under the final name would be listed as an installed model.
fn copy_whole(src: &Path, dest: &Path) -> Result<()> {
    let mut tmp = dest.as_os_str().to_owned();
    tmp.push(COPYING);
    let tmp = PathBuf::from(tmp);
    let done = std::fs::copy(src, &tmp).and_then(|_| std::fs::rename(&tmp, dest));
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    Ok(done?)
}

/// Disk space used by everything under `models/` (bytes, recursive,
/// `.part` files included).
pub fn total_size(app: &AppHandle) -> u64 {
    fn walk(p: &Path) -> u64 {
        std::fs::read_dir(p)
            .map(|rd| {
                rd.flatten()
                    .map(|e| {
                        if e.path().is_dir() {
                            walk(&e.path())
                        } else {
                            e.metadata().map(|m| m.len()).unwrap_or(0)
                        }
                    })
                    .sum()
            })
            .unwrap_or(0)
    }
    walk(&app.state::<AppState>().data_dir.join("models"))
}

#[cfg(test)]
mod file_tests {
    use super::*;

    #[test]
    fn presets_name_a_commit_and_a_hash() {
        for p in PRESETS {
            let rev = p
                .url
                .split("/resolve/")
                .nth(1)
                .and_then(|r| r.split('/').next())
                .unwrap_or("");
            let hex = |s: &str, n: usize| {
                s.len() == n
                    && s.bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            };
            assert!(hex(rev, 40), "{}: not pinned to a commit", p.file);
            assert!(hex(p.sha256, 64), "{}", p.file);
            assert_eq!(file_from_url(p.url), p.file);
        }
    }

    #[test]
    fn a_preset_with_a_changed_byte_is_not_installed() {
        let dir = crate::db::test_dir("models", "hash");
        let part = dir.join("m.bin.part");
        std::fs::write(&part, b"abc").unwrap();
        let sha = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        check_preset(&part, sha).unwrap();
        assert!(part.exists());
        std::fs::write(&part, b"abd").unwrap();
        assert!(check_preset(&part, sha).is_err());
        assert!(!part.exists(), "it would fail again on every try");
    }

    #[test]
    fn a_stopped_typed_download_is_listed_and_resumed() {
        let dir = crate::db::test_dir("models", "typed");
        std::fs::write(dir.join("a.gguf"), b"12345").unwrap();
        std::fs::write(dir.join("a.gguf.part"), b"1").unwrap();
        std::fs::write(dir.join("b.gguf.part"), b"123").unwrap();
        std::fs::write(dir.join("b.gguf.part.url"), "https://h/x/b.gguf?t=1").unwrap();
        std::fs::write(dir.join("c.gguf.copying"), b"1").unwrap();
        std::fs::write(dir.join(format!("{}.part", PRESETS[3].file)), b"1").unwrap();
        let mut rows = added(&dir, Kind::Llm);
        rows.sort();
        assert_eq!(
            rows,
            [("a.gguf".into(), 5, true), ("b.gguf".into(), 3, false)]
        );
        assert_eq!(
            resume_url(&dir, Kind::Llm, "b.gguf").unwrap(),
            "https://h/x/b.gguf?t=1"
        );
        // From an older version (no address), another file's address, a path.
        assert!(resume_url(&dir, Kind::Llm, "a.gguf").is_err());
        std::fs::write(dir.join("a.gguf.part.url"), "https://h/b.gguf").unwrap();
        assert!(resume_url(&dir, Kind::Llm, "a.gguf").is_err());
        std::fs::write(dir.join("a.gguf.part.url"), "http://h/a.gguf").unwrap();
        assert!(resume_url(&dir, Kind::Llm, "a.gguf").is_err());
        assert!(resume_url(&dir, Kind::Llm, "../b.gguf").is_err());
    }

    #[test]
    fn a_new_token_in_the_address_still_resumes() {
        assert!(same_address("https://h/a.gguf?t=1", "https://h/a.gguf?t=2"));
        assert!(!same_address("https://h/a.gguf", "https://other/a.gguf"));
    }

    #[test]
    fn the_size_a_refused_range_names() {
        assert_eq!(size_in_range("bytes */1234"), Some(1234));
        assert_eq!(size_in_range("bytes */*"), None);
    }

    #[test]
    fn an_import_that_fails_leaves_nothing() {
        let dir = crate::db::test_dir("models", "import");
        let dest = dir.join("a.gguf");
        assert!(copy_whole(&dir.join("missing.gguf"), &dest).is_err());
        std::fs::write(dir.join("src.gguf"), b"123").unwrap();
        copy_whole(&dir.join("src.gguf"), &dest).unwrap();
        // Again over the installed one, as before.
        std::fs::write(dir.join("src.gguf"), b"4567").unwrap();
        copy_whole(&dir.join("src.gguf"), &dest).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"4567");
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            2,
            "no .copying file"
        );
    }
}

#[cfg(test)]
mod ram_tests {
    use super::*;

    #[test]
    fn estimates_follow_the_model() {
        assert_eq!(
            estimate_ram(Kind::Stt, "ggml-small.bin", 487_601_967),
            852 * MB
        );
        assert_eq!(
            estimate_ram(Kind::Stt, "ggml-base.bin", 147_951_465),
            388 * MB
        );
        // A quantized large model is far smaller than the f16 one.
        assert!(estimate_ram(Kind::Stt, "ggml-large-v3-turbo-q5_0.bin", 574_041_195) < 1500 * MB);
        let llm = estimate_ram(Kind::Llm, "Qwen3.5-2B-Q4_K_M.gguf", 1_280_835_840);
        assert!(llm > 1_280_835_840 && llm < 2_500 * MB);
    }
}
