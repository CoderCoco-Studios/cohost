//! What the store refuses with: a `kind` the facade maps to its error class and a readable message that never holds a credential.

/// One problem of a value, by its dotted path (`llm.model`, `tools.servers.search.token`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreIssue {
    pub path: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreError {
    pub kind: String,
    pub message: String,
    /// The problems of an `invalid` error, by path.
    pub issues: Vec<StoreIssue>,
    /// SQLite's extended result code, when the failure came from SQLite.
    pub sqlite_code: Option<i32>,
}

impl StoreError {
    pub fn new(kind: &str, message: impl Into<String>) -> Self {
        Self {
            kind: kind.to_string(),
            message: message.into(),
            issues: Vec::new(),
            sqlite_code: None,
        }
    }

    pub fn invalid(message: impl Into<String>, issues: Vec<StoreIssue>) -> Self {
        Self {
            issues,
            ..Self::new("invalid", message)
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
            issues: Vec::new(),
            sqlite_code: code,
        }
    }
}

impl From<std::io::Error> for StoreError {
    fn from(e: std::io::Error) -> Self {
        Self {
            kind: "io".into(),
            message: e.to_string(),
            issues: Vec::new(),
            sqlite_code: None,
        }
    }
}
