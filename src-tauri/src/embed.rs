//! The chatbot's search of records by meaning. An embedding model
//! (Qwen3-Embedding, GGUF, models/embed; see models.rs) turns a text into a
//! vector; texts that mean much the same have vectors pointing the same way,
//! so "치킨 먹은 날" can find an expense named "콰삭킹" with no word in common,
//! and "먹을 거" can find the user's own category "음식".
//!
//! Vectors are kept per profile in `embed-cache.db`, a file of its own: never
//! synced, never part of live.db (older app versions rewrite live.db without
//! tables they do not know), and safe to delete - it is rebuilt as needed.
//! A row's vector is reused while its text is unchanged (`digest`).
//!
//! Used by: chat.rs (loads it), chat/recall.rs (`semantic`, `resolve`). The model itself is
//! `llm::Embedder`; tests use a stand-in through the `Embed` trait.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use rusqlite::{params, Connection, OptionalExtension};

use crate::error::{Error, Result};

/// What turns texts into unit-length vectors: the model, or a stand-in in
/// tests.
pub trait Embed {
    /// One vector per text, in order. `query`: the texts are questions
    /// (Qwen3-Embedding is told the task before each), else records.
    fn embed(&self, texts: &[String], query: bool) -> Result<Vec<Vec<f32>>>;
    /// Names the model: vectors made by another model are not reused.
    fn name(&self) -> &str;
}

/// A shared model embeds as the model does.
impl<T: Embed + ?Sized> Embed for std::sync::Arc<T> {
    fn embed(&self, texts: &[String], query: bool) -> Result<Vec<Vec<f32>>> {
        (**self).embed(texts, query)
    }
    fn name(&self) -> &str {
        (**self).name()
    }
}

/// The task the questions are embedded for (Qwen3-Embedding's format:
/// "Instruct: {task}\nQuery:{question}"; records go in as they are).
#[cfg_attr(not(feature = "ai"), allow(dead_code))] // used by the ai build's model
const TASK: &str ="Given a question about the user's own records (spending, diary, schedule, work, goals), retrieve the records that answer it";

/// A question as Qwen3-Embedding wants it.
#[cfg_attr(not(feature = "ai"), allow(dead_code))] // used by the ai build's model
pub fn query_text(q: &str) -> String {
    task_text(TASK, q)
}

/// A query with its own task (Qwen3-Embedding's instruction format).
pub fn task_text(task: &str, q: &str) -> String {
    format!("Instruct: {task}\nQuery:{q}")
}

/// How alike two unit-length vectors are: 1 the same, about 0 unrelated.
pub fn similarity(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// FNV-1a hash of a text: a row whose text changed is embedded again.
fn digest(text: &str) -> i64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h as i64
}

/// The cache file in a profile folder.
#[cfg_attr(not(feature = "ai"), allow(dead_code))] // opened only by the ai build's chat
const CACHE_NAME: &str = "embed-cache.db";

/// Vectors of texts embedded before, by key ("expenses:12", "label:음식").
pub struct Cache {
    c: Connection,
}

#[cfg_attr(not(feature = "ai"), allow(dead_code))] // opened only by the ai build's chat
impl Cache {
    /// Opens (or creates) the profile's cache file.
    pub fn open(dir: &Path) -> Result<Cache> {
        Cache::on(Connection::open(dir.join(CACHE_NAME))?)
    }

    /// A cache that lives only as long as the value (tests, and a fallback
    /// when the file cannot be opened).
    pub fn in_memory() -> Result<Cache> {
        Cache::on(Connection::open_in_memory()?)
    }

    fn on(c: Connection) -> Result<Cache> {
        c.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA busy_timeout=3000;
             CREATE TABLE IF NOT EXISTS vecs(
               key TEXT PRIMARY KEY, model TEXT NOT NULL, digest INTEGER NOT NULL, v BLOB NOT NULL);",
        )?;
        Ok(Cache { c })
    }

    fn get(&self, key: &str, model: &str, digest: i64) -> Result<Option<Vec<f32>>> {
        let v: Option<Vec<u8>> = self
            .c
            .query_row(
                "SELECT v FROM vecs WHERE key=?1 AND model=?2 AND digest=?3",
                params![key, model, digest],
                |r| r.get(0),
            )
            .optional()?;
        Ok(v.map(|b| {
            b.as_chunks::<4>()
                .0
                .iter()
                .map(|x| f32::from_le_bytes(*x))
                .collect()
        }))
    }

    fn put(&self, key: &str, model: &str, digest: i64, v: &[f32]) -> Result<()> {
        let bytes: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
        self.c.execute(
            "INSERT OR REPLACE INTO vecs(key, model, digest, v) VALUES (?1, ?2, ?3, ?4)",
            params![key, model, digest, bytes],
        )?;
        Ok(())
    }
}

/// Texts embedded per call to the model.
const BATCH: usize = 32;

/// Vectors for `items` (key, text), in order: from the cache when the text
/// is unchanged, the rest from the model (and stored). `cancel` is looked at
/// before each batch; what was embedded by then stays in the cache.
pub fn vectors(
    cache: &Cache,
    emb: &dyn Embed,
    items: &[(String, String)],
    cancel: &AtomicBool,
) -> Result<Vec<Vec<f32>>> {
    let model = emb.name().to_string();
    let mut out: Vec<Option<Vec<f32>>> = Vec::with_capacity(items.len());
    let mut missing = Vec::new();
    for (i, (key, text)) in items.iter().enumerate() {
        let v = cache.get(key, &model, digest(text))?;
        if v.is_none() {
            missing.push(i);
        }
        out.push(v);
    }
    for chunk in missing.chunks(BATCH) {
        if cancel.load(Ordering::SeqCst) {
            return Err(Error::msg(crate::llm::CANCELLED));
        }
        let texts: Vec<String> = chunk.iter().map(|&i| items[i].1.clone()).collect();
        let vs = emb.embed(&texts, false)?;
        let tx = cache.c.unchecked_transaction()?;
        for (&i, v) in chunk.iter().zip(vs) {
            let (key, text) = &items[i];
            cache.put(key, &model, digest(text), &v)?;
            out[i] = Some(v);
        }
        tx.commit()?;
    }
    Ok(out.into_iter().map(Option::unwrap_or_default).collect())
}

/// The loaded model, kept between questions and let go after a while
/// unused (like the chat model in chat.rs).
#[cfg(feature = "ai")]
mod loaded {
    use super::*;
    use crate::llm::Embedder;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    type Slot = Option<(PathBuf, Arc<Model>, Instant)>;
    static MODEL: Mutex<Slot> = Mutex::new(None);

    /// `Embedder` with its file name, which names its vectors in the cache.
    pub struct Model {
        e: Embedder,
        name: String,
    }

    impl Embed for Model {
        fn embed(&self, texts: &[String], query: bool) -> Result<Vec<Vec<f32>>> {
            if query {
                let q: Vec<String> = texts.iter().map(|t| query_text(t)).collect();
                self.e.embed(&q)
            } else {
                self.e.embed(texts)
            }
        }
        fn name(&self) -> &str {
            &self.name
        }
    }

    /// The model at `path`, loading it if another (or none) is loaded.
    pub fn model(path: &Path, threads: i32) -> Result<Arc<Model>> {
        let mut slot = MODEL
            .lock()
            .map_err(|_| crate::error::Error::msg("embed lock poisoned"))?;
        if let Some((p, m, at)) = slot.as_mut() {
            if p == path {
                *at = Instant::now();
                return Ok(m.clone());
            }
        }
        *slot = None;
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let m = Arc::new(Model {
            e: Embedder::load(path, threads)?,
            name,
        });
        *slot = Some((path.to_path_buf(), m.clone(), Instant::now()));
        Ok(m)
    }

    /// Lets the model go if unused for `idle` (or at once with zero, so its
    /// file can be deleted). An answer holding it keeps it until done.
    pub fn release(idle: Duration) {
        if let Ok(mut slot) = MODEL.lock() {
            if slot.as_ref().is_some_and(|(_, _, at)| at.elapsed() >= idle) {
                *slot = None;
            }
        }
    }
}

#[cfg(feature = "ai")]
pub use loaded::{model, release};

#[cfg(test)]
mod tests {
    use super::*;

    /// Counts calls, and makes a vector from the text's characters.
    struct Fake {
        calls: std::cell::Cell<usize>,
    }

    impl Embed for Fake {
        fn embed(&self, texts: &[String], _query: bool) -> Result<Vec<Vec<f32>>> {
            self.calls.set(self.calls.get() + texts.len());
            Ok(texts
                .iter()
                .map(|t| {
                    let mut v = [0f32; 8];
                    for c in t.chars() {
                        v[c as usize % 8] += 1.0;
                    }
                    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
                    v.iter().map(|x| x / n).collect()
                })
                .collect())
        }
        fn name(&self) -> &str {
            "fake"
        }
    }

    #[test]
    fn vectors_are_reused_until_the_text_changes() {
        let cache = Cache::in_memory().unwrap();
        let f = Fake {
            calls: std::cell::Cell::new(0),
        };
        let items = vec![
            ("expenses:1".to_string(), "콰삭킹 치킨".to_string()),
            ("expenses:2".to_string(), "스팀 게임".to_string()),
        ];
        let go = AtomicBool::new(false);
        let a = vectors(&cache, &f, &items, &go).unwrap();
        assert_eq!(f.calls.get(), 2);
        let b = vectors(&cache, &f, &items, &go).unwrap();
        assert_eq!(f.calls.get(), 2, "cached");
        assert_eq!(a, b);
        assert!((similarity(&a[0], &a[0]) - 1.0).abs() < 1e-5);
        // An edited row is embedded again; the other is not.
        let edited = vec![
            ("expenses:1".to_string(), "콰삭킹 치킨 2마리".to_string()),
            items[1].clone(),
        ];
        vectors(&cache, &f, &edited, &go).unwrap();
        assert_eq!(f.calls.get(), 3);
    }

    /// Stops the answer while its first batch is embedded.
    struct Stopping<'a>(&'a AtomicBool);

    impl Embed for Stopping<'_> {
        fn embed(&self, texts: &[String], _query: bool) -> Result<Vec<Vec<f32>>> {
            self.0.store(true, Ordering::SeqCst);
            Ok(vec![vec![1.0]; texts.len()])
        }
        fn name(&self) -> &str {
            "stopping"
        }
    }

    #[test]
    fn a_stop_ends_at_the_next_batch_and_keeps_the_work() {
        let cache = Cache::in_memory().unwrap();
        let stop = AtomicBool::new(false);
        let items: Vec<(String, String)> = (0..BATCH + 1)
            .map(|i| (format!("memos:{i}"), format!("글 {i}")))
            .collect();
        let r = vectors(&cache, &Stopping(&stop), &items, &stop);
        assert!(r.is_err_and(|e| e.to_string() == crate::llm::CANCELLED));
        let kept: i64 = cache
            .c
            .query_row("SELECT count(*) FROM vecs", [], |r| r.get(0))
            .unwrap();
        assert_eq!(kept as usize, BATCH);
    }

    #[test]
    fn questions_carry_the_task() {
        assert!(query_text("치킨 먹은 날").ends_with("\nQuery:치킨 먹은 날"));
        assert!(query_text("x").starts_with("Instruct: "));
    }
}
