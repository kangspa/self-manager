//! The one error type of the backend, and the `Result<T>` alias every module
//! returns.
//!
//! Rust has no exceptions: a function that can fail returns `Result<T>`, which
//! is either `Ok(value)` or `Err(Error)`. Writing `?` after a call returns the
//! error to the caller right away (like letting an exception propagate), so
//! most code just chains calls with `?`.
//!
//! The `#[from]` variants below let `?` convert library errors (SQLite, file
//! I/O, JSON, HTTP, Tauri) into this type automatically. Tauri commands in
//! lib.rs return `Result<T>`; an `Err` reaches the frontend as a rejected
//! promise whose value is the error's message string (see `Serialize` below).
//!
//! Used by: every module (`use crate::error::{Error, Result}`).
use serde::{Serialize, Serializer};

/// Everything that can go wrong in a command. `#[error("...")]` is the text
/// `to_string()` gives (the message the user sees).
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("database: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
    #[error("http: {0}")]
    Http(#[from] reqwest::Error),
    #[error("tauri: {0}")]
    Tauri(#[from] tauri::Error),
    /// A plain message written for the user (most app-level errors, in Korean).
    #[error("{0}")]
    Msg(String),
    /// The Google session is gone or changed (expired, another account, a newer
    /// login). Raised for work of an old session: it is stale once a new login
    /// is in place, and is then not shown (see `google::is_stale_session_error`).
    #[error("{0}")]
    Session(String),
}

impl Error {
    /// Shorthand constructors: `Error::msg("text")` accepts `&str` or `String`.
    pub fn msg(s: impl Into<String>) -> Self {
        Error::Msg(s.into())
    }
    pub fn session(s: impl Into<String>) -> Self {
        Error::Session(s.into())
    }
}

// Commands return errors to the frontend as plain strings.
impl Serialize for Error {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_string())
    }
}

/// `Result<T>` with this module's `Error` filled in, so signatures can say
/// `Result<Value>` instead of `std::result::Result<Value, Error>`.
pub type Result<T> = std::result::Result<T, Error>;
