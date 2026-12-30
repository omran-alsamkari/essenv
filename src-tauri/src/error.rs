//! The error type every command returns. The UI gets `{ kind, message }` and can branch on `kind`
//! (e.g. offer "check your connection" for Network) instead of parsing message text.

use serde::Serialize;
use specta::Type;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
pub enum ErrorKind {
    /// An argument from the UI was rejected (bad version, path, name, ...).
    Validation,
    /// The runtime / tool needed for this is not installed.
    NotInstalled,
    /// A file, folder, site or package does not exist.
    NotFound,
    /// A download or registry request failed (offline, DNS, server error).
    Network,
    /// Reading or writing a file failed.
    Io,
    /// Anything else (a process failed, unexpected data, ...).
    Failed,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct AppError {
    pub kind: ErrorKind,
    pub message: String,
}

impl AppError {
    /// Every command error is created here, so this is also where failures are logged.
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        let message = message.into();
        tracing::warn!(kind = ?kind, "command failed: {message}");
        Self { kind, message }
    }
}

impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}: {}", self.kind, self.message)
    }
}

/// Kind for a plain message (from code that reports errors as text).
fn kind_of_message(msg: &str) -> ErrorKind {
    let m = msg.to_ascii_lowercase();
    if m.contains("not installed") {
        ErrorKind::NotInstalled
    } else if m.contains("not found") {
        ErrorKind::NotFound
    } else {
        ErrorKind::Failed
    }
}

impl From<anyhow::Error> for AppError {
    fn from(e: anyhow::Error) -> Self {
        let message = format!("{e:#}");
        // The cause decides the kind: look through the whole context chain (AppError::new logs it).
        for cause in e.chain() {
            if cause.downcast_ref::<reqwest::Error>().is_some() {
                return Self::new(ErrorKind::Network, message);
            }
            if let Some(io) = cause.downcast_ref::<std::io::Error>() {
                let kind = if io.kind() == std::io::ErrorKind::NotFound { ErrorKind::NotFound } else { ErrorKind::Io };
                return Self::new(kind, message);
            }
            if let Some(invalid) = cause.downcast_ref::<Invalid>() {
                return Self::new(ErrorKind::Validation, invalid.0.clone());
            }
        }
        Self::new(kind_of_message(&message), message)
    }
}

impl From<String> for AppError {
    fn from(message: String) -> Self {
        Self::new(kind_of_message(&message), message)
    }
}

impl From<&str> for AppError {
    fn from(message: &str) -> Self {
        message.to_string().into()
    }
}

impl From<std::io::Error> for AppError {
    fn from(e: std::io::Error) -> Self {
        anyhow::Error::from(e).into()
    }
}

/// A rejected argument (see `validate.rs`). Becomes `ErrorKind::Validation`.
#[derive(Debug, Clone)]
pub struct Invalid(pub String);

impl std::fmt::Display for Invalid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Invalid {}

impl From<Invalid> for AppError {
    fn from(e: Invalid) -> Self {
        Self::new(ErrorKind::Validation, e.0)
    }
}

impl From<Invalid> for String {
    fn from(e: Invalid) -> Self {
        e.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_errors() {
        let io = anyhow::Error::from(std::io::Error::new(std::io::ErrorKind::NotFound, "gone")).context("reading php.ini");
        assert_eq!(AppError::from(io).kind, ErrorKind::NotFound);
        let denied = anyhow::Error::from(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "no"));
        assert_eq!(AppError::from(denied).kind, ErrorKind::Io);
        assert_eq!(AppError::from(anyhow::anyhow!("PHP 8.4.1 is not installed")).kind, ErrorKind::NotInstalled);
        assert_eq!(AppError::from(Invalid("bad".into())).kind, ErrorKind::Validation);
        assert_eq!(AppError::from(anyhow::Error::new(Invalid("bad".into()))).kind, ErrorKind::Validation);
        assert_eq!(AppError::from("something broke").kind, ErrorKind::Failed);
    }
}
