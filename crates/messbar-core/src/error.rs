use std::time::Duration;

/// Unified error type for all drivers.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Gerät nicht gefunden: {0}")]
    NotFound(String),
    #[error("Zeitüberschreitung nach {0:?}: {1}")]
    Timeout(Duration, String),
    #[error("Protokollfehler: {0}")]
    Protocol(String),
    #[error("Übertragungsfehler: {0}")]
    Transport(String),
    #[error("Ungültige Einstellung: {0}")]
    Config(String),
    #[error("Nicht unterstützt: {0}")]
    Unsupported(String),
    #[error("Verbindung zum Gerät ist geschlossen")]
    Closed,
}

pub type Result<T> = std::result::Result<T, Error>;
