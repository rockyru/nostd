use serde::Serialize;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum AppError {
    #[error("No workspace is currently open")]
    WorkspaceNotOpen,

    #[error("Invalid path: {0}")]
    InvalidPath(String),

    #[error("Invalid input: {0}")]
    InvalidInput(String),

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

    #[error("Agent error: {0}")]
    AgentError(String),

    #[error("Operation timed out: {0}")]
    Timeout(String),

    #[error("SSH error: {0}")]
    SshError(String),

    #[error("SSH host key changed (possible MITM): {0}")]
    HostKeyChanged(String),

    #[error("GitHub API error (status {status:?}): {message}")]
    GitHubError {
        status: Option<u16>,
        message: String,
    },

    #[error("GitHub authentication required; run `gh auth login`")]
    GitHubAuthRequired,

    #[error("GitHub rate limit exceeded (retry after {retry_after_secs}s)")]
    GitHubRateLimited { retry_after_secs: u64 },

    #[error("Operation canceled")]
    Canceled,

    #[error("Storage error: {0}")]
    StorageError(String),

    #[error("Git error: {0}")]
    GitError(String),

    #[error("Refusing to remove dirty git worktree: {0}")]
    GitDirtyWorktree(String),

    #[error("Search error: {0}")]
    SearchError(String),

    #[error("File modified externally on disk: {relative_path}")]
    FileConflict {
        relative_path: String,
        disk_modified_ms: Option<u64>,
        expected_modified_ms: Option<u64>,
    },

    /// Optimistic concurrency: the record changed since the caller read it.
    #[error("Conflict: {0}")]
    Conflict(String),

    #[error("I/O error: {0}")]
    Io(String),

    /// A spec artifact changed on disk since the caller read it (SC-04).
    /// Carries the current content hash (`None` when the file is gone) so
    /// the UI can offer "Reload" or an explicit overwrite.
    #[error("{file} changed on disk since it was loaded")]
    ArtifactConflict {
        file: String,
        current_hash: Option<String>,
    },

    /// A task's workflow gates are not met (SC-06). `gates` lists the unmet
    /// gates as short human-readable lines.
    #[error("Workflow gates not met: {}", gates.join("; "))]
    GatesUnmet { gates: Vec<String> },
}

impl AppError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::WorkspaceNotOpen => "WORKSPACE_NOT_OPEN",
            Self::InvalidPath(_) => "INVALID_PATH",
            Self::InvalidInput(_) => "INVALID_INPUT",
            Self::PathEscape(_) => "PATH_ESCAPE",
            Self::FileTooLarge { .. } => "FILE_TOO_LARGE",
            Self::BinaryOrInvalidUtf8(_) => "BINARY_OR_INVALID_UTF8",
            Self::NotFound(_) => "NOT_FOUND",
            Self::PtyError(_) => "PTY_ERROR",
            Self::EditorNotFound(_) => "EDITOR_NOT_FOUND",
            Self::AgentError(_) => "AGENT_ERROR",
            Self::Timeout(_) => "TIMEOUT",
            Self::SshError(_) => "SSH_ERROR",
            Self::HostKeyChanged(_) => "HOST_KEY_CHANGED",
            Self::GitHubError { .. } => "GITHUB_ERROR",
            Self::GitHubAuthRequired => "GITHUB_AUTH_REQUIRED",
            Self::GitHubRateLimited { .. } => "GITHUB_RATE_LIMITED",
            Self::Canceled => "CANCELED",
            Self::StorageError(_) => "STORAGE_ERROR",
            Self::GitError(_) => "GIT_ERROR",
            Self::GitDirtyWorktree(_) => "GIT_DIRTY_WORKTREE",
            Self::SearchError(_) => "SEARCH_ERROR",
            Self::FileConflict { .. } => "FILE_CONFLICT",
            Self::Conflict(_) => "CONFLICT",
            Self::Io(_) => "IO_ERROR",
            Self::ArtifactConflict { .. } => "ARTIFACT_CONFLICT",
            Self::GatesUnmet { .. } => "GATES_UNMET",
        }
    }
}

impl Serialize for AppError {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let fields = if matches!(
            self,
            Self::ArtifactConflict { .. } | Self::GatesUnmet { .. }
        ) {
            3
        } else {
            2
        };
        let mut state = serializer.serialize_struct("AppError", fields)?;
        state.serialize_field("code", self.code())?;
        state.serialize_field("message", &self.to_string())?;
        if let Self::ArtifactConflict { current_hash, .. } = self {
            state.serialize_field("currentHash", current_hash)?;
        }
        if let Self::GatesUnmet { gates } = self {
            state.serialize_field("gates", gates)?;
        }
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
