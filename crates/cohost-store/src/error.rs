//! What the store refuses with: a `kind` the facade maps to its error class and a readable message that never holds a credential.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreError {
    pub kind: String,
    pub message: String,
    /// SQLite's extended result code, when the failure came from SQLite.
    pub sqlite_code: Option<i32>,
}

impl StoreError {
    pub fn new(kind: &str, message: impl Into<String>) -> Self {
        Self {
            kind: kind.to_string(),
            message: message.into(),
            sqlite_code: None,
        }
    }
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for StoreError {}

impl From<rusqlite::Error> for StoreError {
    fn from(e: rusqlite::Error) -> Self {
        let code = match &e {
            rusqlite::Error::SqliteFailure(f, _) => Some(f.extended_code),
            _ => None,
        };
        Self {
            kind: "sqlite".into(),
            message: e.to_string(),
            sqlite_code: code,
        }
    }
}

impl From<std::io::Error> for StoreError {
    fn from(e: std::io::Error) -> Self {
        Self {
            kind: "io".into(),
            message: e.to_string(),
            sqlite_code: None,
        }
    }
}
