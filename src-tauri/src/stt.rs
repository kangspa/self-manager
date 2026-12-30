#![cfg_attr(not(feature = "ai"), allow(unused))]
//! Meeting audio: recording sink, file import (decode + resample to 16 kHz mono),
//! whisper.cpp model management and transcription.
//!
//! Flow, driven by the meeting commands in lib.rs:
//! - Live recording: `meeting_rec_start` -> `Recorder::start` opens a WAV
//!   file; the webview streams raw PCM chunks through `meeting_rec_append` ->
//!   `Recorder::append`; `meeting_rec_stop` -> `Recorder::stop` finalizes it.
//!   One that was cut off (crash, power loss) stays in the audio folder until
//!   the user asks for it: `meeting_rec_recover` -> `leftover`, `repair_header`.
//! - Import: `meeting_import` -> `import_audio` decodes any audio file
//!   (symphonia), mixes it to mono and resamples to 16 kHz WAV.
//! - Transcription: `meeting_transcribe` -> `transcribe` runs whisper.cpp
//!   (crate `whisper-lite`) on the WAV in 10-minute chunks, emitting
//!   "stt-progress" events. Its `Segment`s also feed llm.rs (summaries).
//!
//! All audio here is 16 kHz, mono, 16-bit, the format whisper expects. The
//! model files themselves are listed/downloaded by models.rs.
//!
//! The `ai` Cargo feature gates the on-device AI. Without it, `transcribe`
//! is a stub that returns an error, and the `allow(unused)` at the top
//! silences warnings about helpers only that version would use.

use std::collections::HashMap;
use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::Serialize;
use serde_json::json;
use tauri::{AppHandle, Emitter, Manager};

use crate::error::{Error, Result};
use crate::{AppState, LockExt};

/// Sample rate of every WAV this module writes and of whisper's input.
pub const SAMPLE_RATE: u32 = 16_000;

/// Open recordings by meeting id, each with the token handed out at start.
/// Chunks must bring that token: a meeting id alone could match a meeting of
/// another profile (or an older recording), and chunks would land in it.
/// One instance lives in `AppState.recorder` (lib.rs); the `Mutex` lets
/// several commands use it from different threads.
#[derive(Default)]
pub struct Recorder {
    writers: Mutex<HashMap<i64, Open>>,
}

/// One recording in progress: its token, file and open WAV writer.
struct Open {
    token: String,
    path: PathBuf,
    /// The meeting's status before recording, put back if nothing gets recorded.
    before: Option<String>,
    writer: hound::WavWriter<BufWriter<File>>,
}

/// A finished recording: its length, and the meeting's status from before it.
pub struct Stopped {
    pub seconds: f64,
    pub before: Option<String>,
    /// The finished WAV file.
    pub path: PathBuf,
}

/// 16 kHz, mono, 16-bit integer PCM (`hound` is the WAV library).
fn wav_spec() -> hound::WavSpec {
    hound::WavSpec {
        channels: 1,
        sample_rate: SAMPLE_RATE,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    }
}

/// The active profile's folder for audio that is not an attachment (yet).
fn audio_dir(app: &AppHandle) -> PathBuf {
    app.state::<AppState>().profile_dir().join("audio")
}

/// A file of its own for one recording of a meeting, so two of them never
/// share a file: `<profile>/audio/meeting-<id>-<random hex>.wav`.
/// Used by the `meeting_rec_start` command.
pub fn staged_path(app: &AppHandle, meeting_id: i64) -> PathBuf {
    audio_dir(app).join(format!("meeting-{meeting_id}-{}.wav", crate::db::hex_id()))
}

/// The same for an import. Another name: what a cut-off import leaves is half
/// a copy of the user's file, not a recording to bring back.
/// Used by the `meeting_import` command.
pub fn import_path(app: &AppHandle) -> PathBuf {
    audio_dir(app).join(format!("{IMPORT}{}.wav", crate::db::hex_id()))
}

const IMPORT: &str = "import-";

/// Deletes what imports cut off by the end of the app left. Used by: lib.rs (start).
pub fn clear_stale_imports(app: &AppHandle) {
    for e in std::fs::read_dir(audio_dir(app))
        .into_iter()
        .flatten()
        .flatten()
    {
        if e.file_name().to_string_lossy().starts_with(IMPORT) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Where recordings went before they became attachments (read for old meetings only).
pub fn audio_path(app: &AppHandle, meeting_id: i64) -> PathBuf {
    audio_dir(app).join(format!("meeting-{meeting_id}.wav"))
}

/// Recordings of the meeting that never became its attachment, newest first.
/// Found by looking in this device's folder: `meetings.audio_path` syncs, so
/// it may be another device's. The caller makes sure none is still recording.
pub fn leftovers(app: &AppHandle, meeting_id: i64) -> Vec<PathBuf> {
    leftovers_in(&audio_dir(app), meeting_id)
}

fn leftovers_in(dir: &Path, meeting_id: i64) -> Vec<PathBuf> {
    let start = format!("meeting-{meeting_id}-");
    let mut found: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            name.starts_with(&start) && name.ends_with(".wav")
        })
        .filter_map(|e| Some((e.metadata().ok()?, e.path())))
        .filter(|(m, _)| audio_bytes(m.len()) > 0)
        .map(|(m, p)| (m.modified().ok(), p))
        .collect();
    found.sort_by(|a, b| b.cmp(a));
    found.into_iter().map(|(_, p)| p).collect()
}

/// Bytes before the samples in the WAV files this module writes (`wav_spec`).
const WAV_HEADER: u64 = 44;

/// Bytes of whole samples in a recording's file of `len` bytes.
fn audio_bytes(len: u64) -> u64 {
    len.saturating_sub(WAV_HEADER) / 2 * 2
}

/// Seconds of audio in a recording's file, by its size (the header of one that
/// was cut off may name less).
pub fn seconds_in(path: &Path) -> f64 {
    let len = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    audio_bytes(len) as f64 / 2.0 / SAMPLE_RATE as f64
}

/// Makes the header of a cut-off recording name all the audio in the file;
/// returns its length in seconds.
pub fn repair_header(path: &Path) -> Result<f64> {
    use std::io::{Seek, SeekFrom, Write};
    let mut f = std::fs::OpenOptions::new().write(true).open(path)?;
    let len = f.metadata()?.len();
    let too_long = |_| Error::msg("녹음 파일이 너무 큽니다");
    let data = u32::try_from(audio_bytes(len)).map_err(too_long)?;
    let riff = u32::try_from(len.saturating_sub(8)).map_err(too_long)?;
    f.seek(SeekFrom::Start(4))?;
    f.write_all(&riff.to_le_bytes())?;
    f.seek(SeekFrom::Start(WAV_HEADER - 4))?;
    f.write_all(&data.to_le_bytes())?;
    f.sync_all()?;
    Ok(seconds_in(path))
}

impl Recorder {
    /// Whether this meeting is recording now. If the lock is poisoned (a
    /// thread panicked while holding it) it answers true, the safe side:
    /// callers then refuse to touch the meeting.
    pub fn is_recording(&self, meeting_id: i64) -> bool {
        self.writers
            .lock()
            .map(|w| w.contains_key(&meeting_id))
            .unwrap_or(true)
    }

    /// A recording is open (its file and row belong to the active profile).
    /// Checked before a profile switch (profiles.rs, lib.rs).
    pub fn busy(&self) -> bool {
        self.writers.lock().map(|w| !w.is_empty()).unwrap_or(true)
    }

    /// Opens the recording; returns the token its chunks must carry. A
    /// meeting already recording is refused: starting again would recreate
    /// the file and lose what was recorded so far.
    pub fn start(&self, path: &Path, meeting_id: i64, before: Option<String>) -> Result<String> {
        let mut map = self.writers.locked();
        if map.contains_key(&meeting_id) {
            return Err(Error::msg("이미 녹음 중입니다"));
        }
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let w =
            hound::WavWriter::create(path, wav_spec()).map_err(|e| Error::msg(e.to_string()))?;
        let token = format!("{}{}", crate::db::hex_id(), crate::db::hex_id());
        map.insert(
            meeting_id,
            Open {
                token: token.clone(),
                path: path.to_path_buf(),
                before,
                writer: w,
            },
        );
        Ok(token)
    }

    /// `pcm` is little-endian i16 mono at 16 kHz, streamed from the webview.
    /// Refused when no recording is open for the meeting or `token` is not
    /// the one `start` returned.
    pub fn append(&self, meeting_id: i64, token: &str, pcm: &[u8]) -> Result<()> {
        let mut map = self.writers.locked();
        let open = map
            .get_mut(&meeting_id)
            .ok_or_else(|| Error::msg("녹음이 시작되지 않았습니다"))?;
        if open.token != token {
            return Err(Error::msg("다른 녹음의 데이터라 받지 않았습니다"));
        }
        let w = &mut open.writer;
        for ch in pcm.as_chunks::<2>().0 {
            w.write_sample(i16::from_le_bytes([ch[0], ch[1]]))
                .map_err(|e| Error::msg(e.to_string()))?;
        }
        // Chunks come once a second. Each is on its way to the disk with a
        // header that names it, so a crash loses no more than the last one.
        w.flush().map_err(|e| Error::msg(e.to_string()))
    }

    /// Finalizes the WAV header and closes the recording. The length comes
    /// from the sample count (mono, so samples = frames).
    pub fn stop(&self, meeting_id: i64) -> Result<Stopped> {
        let open = self
            .writers
            .locked()
            .remove(&meeting_id)
            .ok_or_else(|| Error::msg("녹음 중이 아닙니다"))?;
        let samples = open.writer.len();
        open.writer
            .finalize()
            .map_err(|e| Error::msg(e.to_string()))?;
        Ok(Stopped {
            seconds: samples as f64 / SAMPLE_RATE as f64,
            before: open.before,
            path: open.path,
        })
    }
}

/// Decodes any supported audio file (mp3, m4a/aac, wav, flac, ogg) to 16 kHz mono WAV.
/// Returns the length in seconds. Steps: probe the container (`ext`, the file
/// extension, is a hint), take the default track, then for each packet:
/// decode -> average the channels to mono -> resample -> write i16 samples.
/// Packets that fail to decode are skipped rather than failing the import.
/// Setting `cancel` ends it with an error; `dest` is then the caller's to delete.
pub fn import_audio(
    src: &Path,
    ext: Option<&str>,
    dest: &Path,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<f64> {
    use symphonia::core::audio::SampleBuffer;
    use symphonia::core::codecs::DecoderOptions;
    use symphonia::core::formats::FormatOptions;
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::MetadataOptions;
    use symphonia::core::probe::Hint;

    let file = File::open(src)?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = ext {
        hint.with_extension(ext);
    }
    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| Error::msg(format!("지원하지 않는 오디오 형식입니다: {e}")))?;
    let mut format = probed.format;
    let track = format
        .default_track()
        .ok_or_else(|| Error::msg("오디오 트랙이 없습니다"))?;
    let track_id = track.id;
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| Error::msg(e.to_string()))?;

    if let Some(dir) = dest.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut writer =
        hound::WavWriter::create(dest, wav_spec()).map_err(|e| Error::msg(e.to_string()))?;
    // Made from the first decoded packet: the rate the container names can
    // differ from what the decoder delivers (HE-AAC: twice as high).
    let mut resampler: Option<LinearResampler> = None;
    let mut written: u64 = 0;
    loop {
        if cancel.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(Error::msg("가져오기를 취소했습니다"));
        }
        // symphonia signals the end of the stream as an "unexpected EOF"
        // I/O error (or ResetRequired for a changed stream); both end the loop.
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(symphonia::core::errors::Error::IoError(e))
                if e.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break
            }
            Err(symphonia::core::errors::Error::ResetRequired) => break,
            Err(e) => return Err(Error::msg(e.to_string())),
        };
        if packet.track_id() != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(symphonia::core::errors::Error::DecodeError(_)) => continue,
            Err(e) => return Err(Error::msg(e.to_string())),
        };
        let spec = *decoded.spec();
        // A damaged file; a rate near 0 would also fill the disk.
        if !(4_000..=384_000).contains(&spec.rate) {
            return Err(Error::msg(format!(
                "지원하지 않는 오디오 형식입니다: {} Hz",
                spec.rate
            )));
        }
        let channels = spec.channels.count().max(1);
        let mut buf = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
        buf.copy_interleaved_ref(decoded);
        let mono: Vec<f32> = buf
            .samples()
            .chunks(channels)
            .map(|f| f.iter().sum::<f32>() / channels as f32)
            .collect();
        let resampler =
            resampler.get_or_insert_with(|| LinearResampler::new(spec.rate, SAMPLE_RATE));
        for s in resampler.process(&mono) {
            writer
                .write_sample((s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16)
                .map_err(|e| Error::msg(e.to_string()))?;
            written += 1;
        }
    }
    writer.finalize().map_err(|e| Error::msg(e.to_string()))?;
    Ok(written as f64 / SAMPLE_RATE as f64)
}

/// Streaming linear-interpolation resampler. Good enough for speech
/// recognition, which only needs content below 8 kHz.
/// "Streaming" means it is fed one decoded packet at a time and carries
/// its position and the last sample over to the next call.
struct LinearResampler {
    /// Input samples advanced per output sample (e.g. 48000/16000 = 3.0).
    step: f64,
    /// Read position for the next output, relative to the next input block.
    pos: f64,
    /// Last sample of the previous block, to interpolate across the boundary.
    prev: f32,
}

impl LinearResampler {
    fn new(from: u32, to: u32) -> Self {
        LinearResampler {
            step: from as f64 / to as f64,
            pos: 0.0,
            prev: 0.0,
        }
    }

    fn process(&mut self, input: &[f32]) -> Vec<f32> {
        let mut out = Vec::with_capacity((input.len() as f64 / self.step) as usize + 1);
        // Virtual array v = [prev, input[0], input[1], ...]; `pos` indexes v and
        // we interpolate between v[k] and v[k+1].
        let prev = self.prev;
        let v = |j: usize| if j == 0 { prev } else { input[j - 1] };
        while self.pos < input.len() as f64 {
            let k = self.pos.floor() as usize;
            let frac = (self.pos - k as f64) as f32;
            let (a, b) = (v(k), v(k + 1));
            out.push(a + (b - a) * frac);
            self.pos += self.step;
        }
        self.pos -= input.len() as f64;
        if let Some(l) = input.last() {
            self.prev = *l;
        }
        out
    }
}

// ---------------- Transcription ----------------

/// One transcribed piece of speech; `start`/`end` are seconds from the start
/// of the recording. Sent to the UI as JSON and used by llm.rs.
#[derive(Serialize, Clone)]
pub struct Segment {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

/// Opens a 16 kHz mono WAV. Other formats are refused; recordings and imports
/// are always written in this format.
fn open_wav_16k(path: &Path) -> Result<hound::WavReader<std::io::BufReader<File>>> {
    let r = hound::WavReader::open(path).map_err(|e| Error::msg(e.to_string()))?;
    let spec = r.spec();
    if spec.sample_rate != SAMPLE_RATE || spec.channels != 1 {
        return Err(Error::msg("16kHz 모노 WAV만 지원합니다"));
    }
    Ok(r)
}

/// Calls `f(index, number of chunks, samples)` for each `chunk` samples of the
/// WAV, as f32 in -1.0..1.0 (whisper's input). One chunk is in memory at a
/// time: a long meeting as a whole is more than a phone can hold.
fn each_chunk(
    mut wav: hound::WavReader<impl std::io::Read>,
    chunk: usize,
    mut f: impl FnMut(usize, usize, &[f32]) -> Result<()>,
) -> Result<()> {
    let total = wav.duration() as usize;
    let n_chunks = total.div_ceil(chunk);
    let mut samples = wav.samples::<i16>();
    let mut buf: Vec<f32> = Vec::with_capacity(total.min(chunk));
    for i in 0..n_chunks {
        buf.clear();
        // Samples that can't be read (a file cut short) are left out.
        buf.extend(
            samples
                .by_ref()
                .take(chunk)
                .filter_map(|s| s.ok())
                .map(|s| s as f32 / i16::MAX as f32),
        );
        if !buf.is_empty() {
            f(i, n_chunks, &buf)?;
        }
    }
    Ok(())
}

/// Chunk length fed to whisper at once. Keeps memory flat on phones and lets
/// us report progress (and honour cancel) between chunks.
const CHUNK_SEC: usize = 600;

/// Transcribes the WAV with the whisper model at `model`. Blocking and slow:
/// the caller runs it on a worker thread. Splits the audio into `CHUNK_SEC`
/// chunks, emits "stt-progress" (`{id, progress: 0..1}`) to the UI, shifts
/// each chunk's segment times by the chunk offset, and drops empty segments.
/// Setting `cancel` (an atomic flag, safe to flip from another thread) stops
/// it with a "cancelled" error.
#[cfg(feature = "ai")]
pub fn transcribe(
    app: &AppHandle,
    meeting_id: i64,
    wav: &Path,
    model: &Path,
    language: &str,
    threads: i32,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<Vec<Segment>> {
    let wav = open_wav_16k(wav)?;
    let mut w = whisper_lite::Whisper::load(model).map_err(Error::Msg)?;
    let chunk = CHUNK_SEC * SAMPLE_RATE as usize;
    let mut out = Vec::new();
    each_chunk(wav, chunk, |ci, n_chunks, part| {
        let offset = (ci * CHUNK_SEC) as f64;
        // The progress closure is `move` (it owns what it uses), so it gets
        // its own clone of the app handle.
        let app2 = app.clone();
        let segs = w
            .transcribe(part, language, threads, cancel, move |p| {
                let overall = (ci as f64 + p as f64 / 100.0) / n_chunks as f64;
                let _ = app2.emit(
                    "stt-progress",
                    json!({ "id": meeting_id, "progress": overall }),
                );
            })
            .map_err(|e| {
                if e == "cancelled" {
                    Error::msg("받아쓰기를 취소했습니다")
                } else {
                    Error::Msg(e)
                }
            })?;
        out.extend(
            segs.into_iter()
                .filter(|s| !s.text.is_empty())
                .map(|s| Segment {
                    start: offset + s.start,
                    end: offset + s.end,
                    text: s.text,
                }),
        );
        Ok(())
    })?;
    Ok(out)
}

/// Stub for builds without the `ai` feature: same signature, always an error.
#[cfg(not(feature = "ai"))]
pub fn transcribe(
    _: &AppHandle,
    _: i64,
    _: &Path,
    _: &Path,
    _: &str,
    _: i32,
    _: &std::sync::atomic::AtomicBool,
) -> Result<Vec<Segment>> {
    Err(Error::msg(crate::llm::NO_AI))
}

#[cfg(test)]
mod tests {
    use super::LinearResampler;

    #[test]
    fn resampler_ratio() {
        let mut r = LinearResampler::new(48_000, 16_000);
        let total: usize = (0..10).map(|_| r.process(&vec![0.5; 4800]).len()).sum();
        assert!((15_990..=16_010).contains(&total), "{total}");
    }
}

#[cfg(test)]
mod recorder_tests {
    use super::*;

    /// `n` samples 0, 1, 2, ... in a recording that is never stopped.
    fn cut_off(path: &Path, n: usize) -> Recorder {
        let rec = Recorder::default();
        let token = rec.start(path, 7, None).unwrap();
        let pcm: Vec<u8> = (0..n).flat_map(|i| (i as i16).to_le_bytes()).collect();
        rec.append(7, &token, &pcm).unwrap();
        rec
    }

    #[test]
    fn a_recording_that_is_never_stopped_can_be_read() {
        let dir = crate::db::test_dir("rec", "cut");
        let path = dir.join("meeting-7-a.wav");
        let _still_open = cut_off(&path, 16_000);
        let r = open_wav_16k(&path).unwrap();
        assert_eq!(r.duration(), 16_000);
        assert_eq!(seconds_in(&path), 1.0);
    }

    #[test]
    fn a_header_that_names_no_audio_is_repaired() {
        let dir = crate::db::test_dir("rec", "repair");
        let path = dir.join("meeting-7-a.wav");
        cut_off(&path, 8_000).stop(7).unwrap();
        // As older versions left it: lengths 0, and half a sample at the end.
        let mut bytes = std::fs::read(&path).unwrap();
        assert_eq!(bytes.len(), 16_044);
        for at in [4, 40] {
            bytes[at..at + 4].fill(0);
        }
        bytes.push(9);
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(repair_header(&path).unwrap(), 0.5);
        let mut r = open_wav_16k(&path).unwrap();
        assert_eq!(r.duration(), 8_000);
        assert_eq!(r.samples::<i16>().last().unwrap().unwrap(), 7_999);
    }

    #[test]
    fn leftovers_are_this_meetings_own_newest_first() {
        let dir = crate::db::test_dir("rec", "left");
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
        for (name, bytes) in [
            ("meeting-7-a.wav", 100),
            ("meeting-7-b.wav", 100),
            ("meeting-7-empty.wav", 44),
            ("meeting-77-c.wav", 100),
            ("meeting-7.wav", 100),
            ("import-d.wav", 100),
        ] {
            std::fs::write(dir.join(name), vec![0u8; bytes]).unwrap();
        }
        std::fs::File::options()
            .write(true)
            .open(dir.join("meeting-7-b.wav"))
            .and_then(|f| f.set_modified(old))
            .unwrap();
        assert_eq!(
            leftovers_in(&dir, 7),
            [dir.join("meeting-7-a.wav"), dir.join("meeting-7-b.wav")]
        );
        assert!(leftovers_in(&dir.join("none"), 7).is_empty());
    }

    /// whisper.cpp throws on sizes like these; it must not end the app.
    #[cfg(feature = "ai")]
    #[test]
    fn a_damaged_model_is_an_error() {
        let path = crate::db::test_dir("rec", "model").join("ggml-bad.bin");
        // The magic number, the model's own numbers, then an absurd filter size.
        let numbers: [i32; 14] = [
            0x6767_6d6c,
            51_865,
            1500,
            384,
            6,
            4,
            448,
            384,
            6,
            4,
            80,
            1,
            -1,
            1,
        ];
        let bytes: Vec<u8> = numbers.iter().flat_map(|n| n.to_le_bytes()).collect();
        std::fs::write(&path, bytes).unwrap();
        assert!(whisper_lite::Whisper::load(&path).is_err());
    }

    #[test]
    fn a_long_recording_comes_in_chunks() {
        let dir = crate::db::test_dir("rec", "chunks");
        for (n, sizes) in [(0, vec![]), (10, vec![10]), (21, vec![10, 10, 1])] {
            let path = dir.join(format!("{n}.wav"));
            cut_off(&path, n).stop(7).unwrap();
            let mut got = Vec::new();
            let mut all = Vec::new();
            each_chunk(open_wav_16k(&path).unwrap(), 10, |i, of, part| {
                assert_eq!((i, of), (got.len(), sizes.len()));
                got.push(part.len());
                all.extend(part.iter().map(|s| (s * i16::MAX as f32).round() as usize));
                Ok(())
            })
            .unwrap();
            assert_eq!(got, sizes);
            assert_eq!(all, (0..n).collect::<Vec<_>>());
        }
    }

    fn import(src: &Path, cancelled: bool) -> Result<f64> {
        let cancel = std::sync::atomic::AtomicBool::new(cancelled);
        import_audio(src, Some("wav"), &src.with_extension("out"), &cancel)
    }

    #[test]
    fn an_import_follows_the_real_rate_and_can_be_cancelled() {
        let dir = crate::db::test_dir("rec", "import");
        let wav = |name: &str, sample_rate: u32| {
            let path = dir.join(name);
            let spec = hound::WavSpec {
                sample_rate,
                ..wav_spec()
            };
            let mut w = hound::WavWriter::create(&path, spec).unwrap();
            for _ in 0..48_000 {
                w.write_sample(100i16).unwrap();
            }
            w.finalize().unwrap();
            path
        };
        let good = wav("good.wav", 48_000);
        assert!((import(&good, false).unwrap() - 1.0).abs() < 0.01);
        assert!(import(&good, true).is_err());
        // One output second per input sample would fill the disk.
        assert!(import(&wav("slow.wav", 1), false).is_err());
    }

    /// Chunks only reach the recording they belong to: the same meeting id
    /// with another token (another profile's screen, an older recording) is refused.
    #[test]
    fn chunks_need_the_token_of_the_open_recording() {
        let dir = std::env::temp_dir().join(format!("sm-rec-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let rec = Recorder::default();
        let path = dir.join("meeting-7.wav");
        let token = rec.start(&path, 7, Some("transcribed".into())).unwrap();
        assert!(rec.busy());
        let second = vec![0u8; (SAMPLE_RATE * 2) as usize];
        assert!(rec.append(7, "someone-else", &second).is_err());
        rec.append(7, &token, &second).unwrap();
        // A second start while it records is refused and keeps what was recorded.
        assert!(rec.start(&path, 7, None).is_err());
        // A recording started again for the same id hands out a new token.
        let done = rec.stop(7).unwrap();
        assert!(
            (done.seconds - 1.0).abs() < 1e-9,
            "only the one valid second was written"
        );
        assert_eq!(done.before.as_deref(), Some("transcribed"));
        let again = rec.start(&path, 7, None).unwrap();
        assert_ne!(again, token);
        assert!(
            rec.append(7, &token, &second).is_err(),
            "the old recording's token no longer fits"
        );
        assert_eq!(
            rec.stop(7).unwrap().seconds,
            0.0,
            "nothing recorded this time"
        );
        assert!(!rec.busy());
    }
}
