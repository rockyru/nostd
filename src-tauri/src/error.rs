use serde::Serialize;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum AppError {
    #[error("No workspace is currently open")]
    WorkspaceNotOpen,

    #[error("Invalid path: {0}")]
    InvalidPath(String),

    #[error("Path escapes workspace boundary: {0}")]
    PathEscape(String),

    #[error("File exceeds maximum allowed size ({actual_bytes} bytes > {max_bytes} bytes)")]
    FileTooLarge { max_bytes: u64, actual_bytes: u64 },

    #[error("File appears to be binary or is not valid UTF-8: {0}")]
    BinaryOrInvalidUtf8(String),

    #[error("Path not found: {0}")]
    NotFound(String),

    #[error("Terminal error: {0}")]
    PtyError(String),

    #[error("External editor not available: {0}")]
    EditorNotFound(String),

    #[error("I/O error: {0}")]
    Io(String),
}

impl AppError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::WorkspaceNotOpen => "WORKSPACE_NOT_OPEN",
            Self::InvalidPath(_) => "INVALID_PATH",
            Self::PathEscape(_) => "PATH_ESCAPE",
            Self::FileTooLarge { .. } => "FILE_TOO_LARGE",
            Self::BinaryOrInvalidUtf8(_) => "BINARY_OR_INVALID_UTF8",
            Self::NotFound(_) => "NOT_FOUND",
            Self::PtyError(_) => "PTY_ERROR",
            Self::EditorNotFound(_) => "EDITOR_NOT_FOUND",
            Self::Io(_) => "IO_ERROR",
        }
    }
}

impl Serialize for AppError {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut state = serializer.serialize_struct("AppError", 2)?;
        state.serialize_field("code", self.code())?;
        state.serialize_field("message", &self.to_string())?;
        state.end()
    }
}

impl From<std::io::Error> for AppError {
    fn from(err: std::io::Error) -> Self {
        match err.kind() {
            std::io::ErrorKind::NotFound => Self::NotFound(err.to_string()),
            _ => Self::Io(err.to_string()),
        }
    }
}
