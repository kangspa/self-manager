#![cfg_attr(not(feature = "ai"), allow(unused))]
//! Meeting summarization with an on-device model (llama.cpp, GGUF). Runs the
//! same way on PC and Android; nothing leaves the device.
//!
//! Long meetings are summarized map-reduce style: windows that fit the model's
//! context are noted first, then the notes are merged (repeatedly if needed).
//!
//! Two users:
//! - `summarize` (called by the `meeting_summarize` command in meetings.rs on a
//!   worker thread) turns transcript `Segment`s from stt.rs into a Markdown
//!   meeting record.
//! - chat.rs drives `Engine` / `Run` directly for the chatbot (streaming,
//!   tool calls) and uses `visible` to clean what it shows.
//! - embed.rs loads an `Embedder` (an embedding GGUF such as
//!   Qwen3-Embedding) to turn texts into vectors for the record search.
//!
//! Without the `ai` Cargo feature the `engine` module is not compiled and
//! `summarize` is a stub that returns an error.
//!
//! Rust notes: `Run<'a>` borrows the `Engine` (`'a` is a lifetime: the
//! compiler guarantees the run never outlives the loaded model). `AtomicBool`
//! is a thread-safe flag another thread sets to request cancel.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::json;
use tauri::{AppHandle, Emitter};

use crate::error::{Error, Result};
use crate::stt::Segment;

/// System prompt for every summarization call.
const SYSTEM: &str = "당신은 회의록 작성 도우미입니다. 음성 인식으로 만든 회의 전사본을 받아 한국어로 정리합니다. \
전사본에는 인식 오류가 있을 수 있으니 문맥으로 바로잡되, 전사본에 없는 내용은 지어내지 마세요. 발언자 구분 정보는 없습니다.";

/// Output format appended to the final (single-window or merged) request.
const FORMAT: &str = "다음 형식의 마크다운으로만 답하세요(머리말 없이):\n\
## 요약\n3~5문장\n\n## 주요 논의\n- 주제별 핵심 (관련 시각 [mm:ss] 포함)\n\n\
## 결정 사항\n- 결정된 내용 (없으면 '없음')\n\n## 할 일\n- [ ] 할 일 내용 (담당자/기한이 언급됐으면 괄호로)\n\n## 기타 메모\n- 미해결 질문, 다음 회의 안건 등";

/// Seconds -> "mm:ss", or "h:mm:ss" from one hour on.
fn ts(sec: f64) -> String {
    let s = sec.max(0.0) as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
    } else {
        format!("{:02}:{:02}", s / 60, s % 60)
    }
}

/// One transcript line as the model sees it: "[mm:ss] text".
fn line(s: &Segment) -> String {
    format!("[{}] {}", ts(s.start), s.text)
}

/// Removes reasoning blocks some models emit even when asked not to.
/// Handles the `<think>` (Qwen etc.) and Gemma "thought channel" tags; an
/// unclosed block (cut off by the token limit) drops everything after it.
pub fn strip_thinking(s: &str) -> String {
    let mut out = s.to_string();
    for (open, close) in [("<think>", "</think>"), ("<|channel>thought", "<channel|>")] {
        while let Some(a) = out.find(open) {
            match out[a..].find(close) {
                Some(b) => out.replace_range(a..a + b + close.len(), ""),
                None => out.truncate(a),
            }
        }
    }
    out.trim().to_string()
}

/// The llama.cpp wrapper (crate `llama_cpp_2`). Only compiled with the `ai`
/// feature.
#[cfg(feature = "ai")]
mod engine {
    use super::*;
    use llama_cpp_2::context::params::LlamaContextParams;
    use llama_cpp_2::llama_backend::LlamaBackend;
    use llama_cpp_2::llama_batch::LlamaBatch;
    use llama_cpp_2::model::params::LlamaModelParams;
    use llama_cpp_2::model::LlamaModel;
    use llama_cpp_2::sampling::LlamaSampler;
    use std::num::NonZeroU32;
    use std::sync::OnceLock;

    static BACKEND: OnceLock<LlamaBackend> = OnceLock::new();

    /// The process-wide llama.cpp backend, initialized on first use (llama.cpp
    /// allows only one). Its log output is silenced.
    fn backend() -> Result<&'static LlamaBackend> {
        if let Some(b) = BACKEND.get() {
            return Ok(b);
        }
        let mut b =
            LlamaBackend::init().map_err(|e| Error::msg(format!("llama 초기화 실패: {e}")))?;
        b.void_logs();
        Ok(BACKEND.get_or_init(|| b))
    }

    /// How a conversation is written into the prompt text. Gemma 4 and
    /// ChatML (Qwen) are formatted by hand; `Native` uses the chat template
    /// stored in the GGUF file.
    #[derive(Clone, Copy)]
    enum Style {
        Gemma4,
        ChatMl,
        Native,
    }

    /// A loaded GGUF model (CPU only) plus its prompt style and context size.
    /// Loading is the slow part; one engine serves many `run`s.
    pub struct Engine {
        model: LlamaModel,
        style: Style,
        n_ctx: u32,
        threads: i32,
    }

    impl Engine {
        /// Loads the model file and detects its prompt style from the
        /// architecture name and the built-in chat template.
        pub fn load(path: &Path, threads: i32) -> Result<Self> {
            let be = backend()?;
            let params = LlamaModelParams::default().with_n_gpu_layers(0);
            let model = LlamaModel::load_from_file(be, path, &params)
                .map_err(|e| Error::msg(format!("AI 모델을 열 수 없습니다: {e}")))?;
            let tmpl = model
                .chat_template(None)
                .ok()
                .and_then(|t| t.to_string().ok())
                .unwrap_or_default();
            let arch = model
                .meta_val_str("general.architecture")
                .unwrap_or_default();
            // llama.cpp has no built-in Gemma 4 template, so format it by hand.
            let style = if arch.starts_with("gemma4") || tmpl.contains("<|turn>") {
                Style::Gemma4
            } else if tmpl.contains("<|im_start|>") || arch.starts_with("qwen") {
                Style::ChatMl
            } else {
                Style::Native
            };
            // 8k keeps memory low on phones and is plenty per window.
            let n_ctx = model.n_ctx_train().clamp(2048, 8192);
            Ok(Engine {
                model,
                style,
                n_ctx,
                threads: threads.max(1),
            })
        }

        /// Token budget available for one window of transcript text.
        /// About 2600 tokens are kept for the prompt and the answer.
        pub fn window_tokens(&self) -> usize {
            (self.n_ctx as usize).saturating_sub(2600).max(1200)
        }

        /// Number of tokens `text` takes for this model.
        pub fn count(&self, text: &str) -> usize {
            self.model
                .vocab()
                .tokenize(text.as_bytes(), false, false)
                .len()
        }

        /// Context size in tokens (prompt + answer must fit in it).
        pub fn n_ctx(&self) -> usize {
            self.n_ctx as usize
        }

        /// A conversation as the model's prompt, ending where the model's
        /// answer starts. `turns` are ("user" | "assistant", text).
        pub fn chat_prompt(&self, system: &str, turns: &[(&str, &str)]) -> Result<String> {
            Ok(match self.style {
                Style::Gemma4 => {
                    let mut s = format!("<|turn>system\n{system}<turn|>\n");
                    for (role, text) in turns {
                        s += &format!(
                            "<|turn>{}\n{text}<turn|>\n",
                            if *role == "assistant" {
                                "model"
                            } else {
                                "user"
                            }
                        );
                    }
                    s + "<|turn>model\n"
                }
                // Empty think block = Qwen's documented way to skip reasoning.
                Style::ChatMl => {
                    let mut s = format!("<|im_start|>system\n{system}<|im_end|>\n");
                    for (role, text) in turns {
                        s += &format!(
                            "<|im_start|>{}\n{text}<|im_end|>\n",
                            if *role == "assistant" {
                                "assistant"
                            } else {
                                "user"
                            }
                        );
                    }
                    s + "<|im_start|>assistant\n<think>\n\n</think>\n\n"
                }
                Style::Native => {
                    use llama_cpp_2::model::LlamaChatMessage;
                    let tmpl = self
                        .model
                        .chat_template(None)
                        .map_err(|e| Error::msg(format!("채팅 템플릿 없음: {e}")))?;
                    let mut msgs = vec![LlamaChatMessage::new("system".into(), system.into())
                        .map_err(|e| Error::msg(e.to_string()))?];
                    for (role, text) in turns {
                        msgs.push(
                            LlamaChatMessage::new(role.to_string(), text.to_string())
                                .map_err(|e| Error::msg(e.to_string()))?,
                        );
                    }
                    self.model
                        .apply_chat_template(&tmpl, &msgs, true)
                        .map_err(|e| Error::msg(e.to_string()))?
                }
            })
        }

        /// What follows the model's tool call in its prompt: the call's turn
        /// closed, the result as the user's turn, the model's next turn opened.
        /// None when only the model's own template knows (rebuild the prompt).
        pub fn tool_reply(&self, result: &str) -> Option<String> {
            match self.style {
                Style::Gemma4 => Some(format!("<turn|>\n<|turn>user\n{result}<turn|>\n<|turn>model\n")),
                Style::ChatMl => Some(format!("<|im_end|>\n<|im_start|>user\n{result}<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n")),
                Style::Native => None,
            }
        }

        /// An inference context: feed text, sample text, repeat. What was fed
        /// and sampled stays in it, so a follow-up costs only the new text.
        /// Sampling: repetition penalty, top-k 40, top-p 0.9, temperature 0.3,
        /// fixed seed (low randomness suits summaries and tool calls).
        pub fn run(&self) -> Result<Run<'_>> {
            let cp = LlamaContextParams::default()
                .with_n_ctx(NonZeroU32::new(self.n_ctx))
                .with_n_batch(512)
                .with_n_threads(self.threads)
                .with_n_threads_batch(self.threads);
            let ctx = self
                .model
                .new_context(backend()?, cp)
                .map_err(|e| Error::msg(format!("추론 준비 실패: {e}")))?;
            let sampler = LlamaSampler::chain_simple([
                // Over the last 128 tokens.
                LlamaSampler::penalties(self.model.n_vocab(), 128, 1.1, 0.0, 0.0),
                LlamaSampler::top_k(40),
                LlamaSampler::top_p(0.9, 1),
                LlamaSampler::temp(0.3),
                LlamaSampler::dist(1234),
            ]);
            Ok(Run {
                eng: self,
                ctx,
                batch: LlamaBatch::new(512, 1),
                pos: 0,
                sampler,
            })
        }

        /// One-shot request: a fresh context, one user message, the visible
        /// answer (at most `max_new` tokens, capped at half the context).
        /// Errors up front if the prompt would not fit. Used by `summarize`.
        pub fn generate(
            &self,
            system: &str,
            user: &str,
            max_new: usize,
            cancel: &AtomicBool,
        ) -> Result<String> {
            let prompt = self.chat_prompt(system, &[("user", user)])?;
            let n = self.count(&prompt);
            let max_new = max_new.min(self.n_ctx as usize / 2);
            if n + max_new > self.n_ctx as usize {
                return Err(Error::msg(format!("입력이 모델 문맥보다 깁니다 ({n}토큰)")));
            }
            let mut run = self.run()?;
            let res = run
                .feed(&prompt, cancel)
                .and_then(|_| run.sample(max_new, &[], false, cancel, |_| {}));
            match res {
                Ok(text) => Ok(visible(&text)),
                Err(_) if cancel.load(Ordering::SeqCst) => Err(Error::msg("요약을 취소했습니다")),
                Err(e) => Err(e),
            }
        }
    }

    /// A loaded embedding model (Qwen3-Embedding GGUF, CPU only): texts in,
    /// one vector per text out. Used by embed.rs for the chatbot's search of
    /// records by meaning.
    pub struct Embedder {
        model: LlamaModel,
        threads: i32,
    }

    /// Texts per decode and tokens kept per text. Records and questions are
    /// short; a long memo is judged by its start.
    const EMBED_SEQS: usize = 16;
    const EMBED_TOKENS: usize = 256;

    impl Embedder {
        /// Loads the model file.
        pub fn load(path: &Path, threads: i32) -> Result<Self> {
            let be = backend()?;
            let params = LlamaModelParams::default().with_n_gpu_layers(0);
            let model = LlamaModel::load_from_file(be, path, &params)
                .map_err(|e| Error::msg(format!("임베딩 모델을 열 수 없습니다: {e}")))?;
            Ok(Embedder {
                model,
                threads: threads.max(1),
            })
        }

        /// One unit-length vector per text, in order: the hidden state of
        /// the end-of-text token after each text (the "last token" pooling
        /// Qwen3-Embedding is trained for).
        pub fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
            use llama_cpp_2::context::params::LlamaPoolingType;
            let room = (EMBED_SEQS * (EMBED_TOKENS + 1)) as u32;
            let cp = LlamaContextParams::default()
                .with_n_ctx(NonZeroU32::new(room))
                .with_n_batch(room)
                // Pooling needs each text whole in one micro-batch.
                .with_n_ubatch(room)
                .with_n_seq_max(EMBED_SEQS as u32)
                .with_embeddings(true)
                .with_pooling_type(LlamaPoolingType::Last)
                .with_n_threads(self.threads)
                .with_n_threads_batch(self.threads);
            let mut ctx = self
                .model
                .new_context(backend()?, cp)
                .map_err(|e| Error::msg(format!("임베딩 준비 실패: {e}")))?;
            let vocab = self.model.vocab();
            let eos = vocab.eos();
            let mut out = Vec::with_capacity(texts.len());
            let mut batch = LlamaBatch::new(room as usize, EMBED_SEQS as i32);
            for chunk in texts.chunks(EMBED_SEQS) {
                batch.clear();
                for (s, text) in chunk.iter().enumerate() {
                    let mut toks = vocab.tokenize(text.as_bytes(), true, false);
                    toks.truncate(EMBED_TOKENS);
                    if toks.last() != Some(&eos) {
                        toks.push(eos);
                    }
                    let n = toks.len();
                    for (i, t) in toks.into_iter().enumerate() {
                        batch
                            .add(t, i as i32, &[s as i32], i + 1 == n)
                            .map_err(|e| Error::msg(e.to_string()))?;
                    }
                }
                ctx.clear_kv_cache();
                ctx.decode(&mut batch)
                    .map_err(|e| Error::msg(format!("임베딩 실패: {e}")))?;
                for s in 0..chunk.len() {
                    let v = ctx
                        .embeddings_seq_ith(s as i32)
                        .map_err(|e| Error::msg(format!("임베딩 실패: {e}")))?;
                    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
                    out.push(v.iter().map(|x| x / norm).collect());
                }
            }
            Ok(out)
        }
    }

    /// One inference session (llama.cpp context + KV cache) on an `Engine`.
    /// `pos` is the number of tokens already in the context.
    pub struct Run<'a> {
        eng: &'a Engine,
        ctx: llama_cpp_2::context::LlamaContext<'a>,
        batch: LlamaBatch<'static>,
        pos: i32,
        sampler: LlamaSampler,
    }

    impl Run<'_> {
        /// Tokens in the context so far.
        pub fn used(&self) -> usize {
            self.pos as usize
        }

        /// Starts over (an empty context).
        pub fn reset(&mut self) {
            self.ctx.clear_kv_cache();
            self.pos = 0;
        }

        /// Appends `text` to the context (runs the model over it, 512 tokens
        /// per batch). Only the very first feed gets the BOS token. Errors if
        /// the context would overflow (16 tokens are kept spare).
        pub fn feed(&mut self, text: &str, cancel: &AtomicBool) -> Result<()> {
            let tokens = self
                .eng
                .model
                .vocab()
                .tokenize(text.as_bytes(), self.pos == 0, true);
            if tokens.is_empty() {
                return Ok(());
            }
            if self.pos as usize + tokens.len() + 16 > self.eng.n_ctx as usize {
                return Err(Error::msg("대화가 모델이 한 번에 읽을 수 있는 길이를 넘었습니다. 새 대화로 시작해 주세요."));
            }
            let mut done = 0usize;
            for chunk in tokens.chunks(512) {
                if cancel.load(Ordering::SeqCst) {
                    return Err(Error::msg(CANCELLED));
                }
                self.batch.clear();
                for (i, t) in chunk.iter().enumerate() {
                    // Logits are needed only for the very last token: that is
                    // where sampling continues.
                    let last = done + i == tokens.len() - 1;
                    self.batch
                        .add(*t, self.pos + i as i32, &[0], last)
                        .map_err(|e| Error::msg(e.to_string()))?;
                }
                self.ctx
                    .decode(&mut self.batch)
                    .map_err(|e| Error::msg(format!("추론 실패: {e}")))?;
                self.pos += chunk.len() as i32;
                done += chunk.len();
            }
            Ok(())
        }

        /// Samples the model's text until its turn ends, a `stops` string
        /// appears (kept in the result), or `max_new` tokens. Every token,
        /// the stop's too, goes into the context, so feeding can continue.
        /// `special`: control tokens appear as text (tool-call tags can be
        /// such tokens). `on_text` gets the whole text so far.
        pub fn sample(
            &mut self,
            max_new: usize,
            stops: &[&str],
            special: bool,
            cancel: &AtomicBool,
            mut on_text: impl FnMut(&str),
        ) -> Result<String> {
            let vocab = self.eng.model.vocab();
            let room = (self.eng.n_ctx as usize).saturating_sub(self.pos as usize + 1);
            let mut out: Vec<u8> = Vec::new();
            for _ in 0..max_new.min(room) {
                if cancel.load(Ordering::SeqCst) {
                    return Err(Error::msg(CANCELLED));
                }
                // Picks the token and accepts it (counted once in the
                // penalties' window).
                let tok = self.sampler.sample(&self.ctx, self.batch.n_tokens() - 1);
                // End-of-generation token: the model finished its turn.
                if vocab.is_eog(tok) {
                    break;
                }
                out.extend(vocab.token_to_piece(tok, special, None));
                self.batch.clear();
                self.batch
                    .add(tok, self.pos, &[0], true)
                    .map_err(|e| Error::msg(e.to_string()))?;
                self.pos += 1;
                self.ctx
                    .decode(&mut self.batch)
                    .map_err(|e| Error::msg(format!("추론 실패: {e}")))?;
                // A character can span tokens: show only whole ones.
                let valid = match std::str::from_utf8(&out) {
                    Ok(s) => s,
                    Err(e) => std::str::from_utf8(&out[..e.valid_up_to()]).unwrap_or(""),
                };
                on_text(valid);
                // End-of-turn tags that arrive as plain text (with `special`).
                if valid.contains("<turn|>")
                    || valid.contains("<|im_end|>")
                    || stops.iter().any(|s| valid.contains(s))
                {
                    break;
                }
            }
            Ok(String::from_utf8_lossy(&out).into_owned())
        }
    }
}

#[cfg(feature = "ai")]
pub use engine::{Embedder, Engine, Run};

/// Error text of the stubs used in builds without the `ai` feature.
/// Used by: this module (`summarize`), stt.rs (`transcribe`), chat.rs (`answer`).
#[cfg_attr(feature = "ai", allow(dead_code))]
pub const NO_AI: &str = "이 빌드에는 온디바이스 AI(ai 기능)가 포함되지 않았습니다";

/// The error a cancelled run ends with (`Run::feed` / `Run::sample`).
pub const CANCELLED: &str = "취소했습니다";

/// Removes end-of-turn and other control tokens left in sampled text
/// (`<|im_end|>`, `<|turn>`, `<turn|>`, ...). Text from elsewhere needs more
/// (chat's `untrusted`).
pub fn clean_tokens(s: &str) -> String {
    let re = crate::literal_regex(r"<\|[A-Za-z_]+\|>|<\|[A-Za-z_]+>|<[A-Za-z_]+\|>");
    re.replace_all(s, "").into_owned()
}

/// What the reader should see of sampled text: no reasoning, no control tokens.
/// Used by: `Engine::generate`, chat.rs.
pub fn visible(s: &str) -> String {
    clean_tokens(&strip_thinking(s))
}

/// Splits transcript lines into windows of at most `budget` tokens.
/// Lines are never split, so a single line longer than `budget` becomes a
/// window of its own. `count` is the tokenizer (a closure, so tests can fake
/// it). Also used to group notes in the reduce step.
fn windows_by(lines: &[String], budget: usize, count: impl Fn(&str) -> usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut used = 0;
    for l in lines {
        let n = count(l) + 1;
        if used + n > budget && !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
            used = 0;
        }
        cur.push_str(l);
        cur.push('\n');
        used += n;
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Writes the Markdown meeting record for `segs`. Blocking (run on a worker
/// thread). A transcript that fits one window is summarized in one call;
/// otherwise map (notes per window) -> reduce (merge notes until they fit)
/// -> final record. Emits "llm-progress" (`{id, done, total, stage}`).
#[cfg(feature = "ai")]
pub fn summarize(
    app: &AppHandle,
    meeting_id: i64,
    model: &Path,
    threads: i32,
    title: &str,
    segs: &[Segment],
    cancel: &AtomicBool,
) -> Result<String> {
    if segs.is_empty() {
        return Err(Error::msg("전사된 내용이 없습니다"));
    }
    let eng = engine::Engine::load(model, threads)?;
    let budget = eng.window_tokens();
    let lines: Vec<String> = segs.iter().map(line).collect();
    let windows = windows_by(&lines, budget, |s| eng.count(s));
    let progress = |done: usize, total: usize, stage: &str| {
        let _ = app.emit(
            "llm-progress",
            json!({ "id": meeting_id, "done": done, "total": total, "stage": stage }),
        );
    };

    if windows.len() == 1 {
        progress(0, 1, "요약 중");
        let user = format!(
            "회의 제목: {title}\n\n<전사본>\n{}</전사본>\n\n{FORMAT}",
            windows[0]
        );
        return eng.generate(SYSTEM, &user, 1800, cancel);
    }

    // Map: notes per window.
    let total = windows.len() + 1;
    let mut notes = Vec::new();
    for (i, w) in windows.iter().enumerate() {
        progress(
            i,
            total,
            &format!("구간 {}/{} 정리 중", i + 1, windows.len()),
        );
        let user = format!("회의 '{title}'의 {}번째 구간 전사본입니다. 이 구간의 논의, 결정, 할 일을 빠짐없이 짧은 글머리표로 정리하세요. 시각 [mm:ss]를 유지하세요.\n\n{w}", i + 1);
        notes.push(format!(
            "### 구간 {}\n{}",
            i + 1,
            eng.generate(SYSTEM, &user, 700, cancel)?
        ));
    }
    // Reduce: merge notes, in rounds if they still do not fit one context.
    let mut round = notes;
    while round.iter().map(|n| eng.count(n)).sum::<usize>() > budget && round.len() > 1 {
        let groups = windows_by(&round, budget, |s| eng.count(s));
        // No progress (every note is its own group): stop instead of looping
        // forever; the final call then gets the notes as they are.
        if groups.len() >= round.len() {
            break;
        }
        let mut next = Vec::new();
        for g in groups {
            let user = format!("아래 회의 메모들을 중복 없이 하나의 글머리표 메모로 합치세요. 시각은 유지하세요.\n\n{g}");
            next.push(eng.generate(SYSTEM, &user, 900, cancel)?);
        }
        round = next;
    }
    progress(total - 1, total, "전체 회의록 작성 중");
    let user = format!("회의 제목: {title}\n\n아래는 회의를 구간별로 정리한 메모입니다. 이를 하나의 회의록으로 합치세요. 중복은 합치고 순서는 시간순으로.\n\n{}\n\n{FORMAT}", round.join("\n\n"));
    eng.generate(SYSTEM, &user, 1800, cancel)
}

/// Stub for builds without the `ai` feature: same signature, always an error.
#[cfg(not(feature = "ai"))]
pub fn summarize(
    _: &AppHandle,
    _: i64,
    _: &Path,
    _: i32,
    _: &str,
    _: &[Segment],
    _: &AtomicBool,
) -> Result<String> {
    Err(Error::msg(NO_AI))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_respect_budget() {
        let lines: Vec<String> = (0..10).map(|i| format!("line {i}")).collect();
        let w = windows_by(&lines, 9, |s| s.len() / 2); // each line ~3+1 tokens
        assert!(w.len() >= 4);
        assert_eq!(w.concat().lines().count(), 10);
        assert_eq!(ts(3725.0), "1:02:05");
    }

    #[test]
    fn strips_reasoning() {
        assert_eq!(
            strip_thinking("<think>hmm</think>\n## 요약\nok"),
            "## 요약\nok"
        );
        assert_eq!(strip_thinking("## 요약<think>unfinished"), "## 요약");
    }
}
