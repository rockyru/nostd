use serde::{Deserialize, Serialize};

use crate::agents::redaction::redact_secrets;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Provider {
    Codex,
    ClaudeTerminal,
    Antigravity,
    Local,
    #[serde(rename = "openrouter")]
    OpenRouter,
    #[serde(rename = "openai-api")]
    OpenAiApi,
    #[serde(rename = "anthropic-api")]
    AnthropicApi,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BillingMode {
    Subscription,
    ApiMetered,
    Local,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SessionState {
    Starting,
    AuthRequired,
    Ready,
    Running,
    AwaitingApproval,
    Canceling,
    Failed,
    Closed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionRequest {
    pub id: serde_json::Value,
    pub session_id: String,
    pub tool_name: String,
    pub title: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PermissionDecision {
    AllowOnce,
    AllowAlways,
    Deny,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ApprovalMode {
    #[default]
    Ask,
    Auto,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentEvent {
    pub sequence: u64,
    pub method: String,
    pub payload: serde_json::Value,
}

#[derive(Debug)]
pub struct BoundedStderrBuffer {
    max_bytes: usize,
    total_bytes_seen: usize,
    dropped_lines: usize,
    lines: Vec<String>,
    current_bytes: usize,
}

impl BoundedStderrBuffer {
    pub fn new(max_bytes: usize) -> Self {
        Self {
            max_bytes: max_bytes.max(128),
            total_bytes_seen: 0,
            dropped_lines: 0,
            lines: Vec::new(),
            current_bytes: 0,
        }
    }

    pub fn push_line(&mut self, raw_line: &str) {
        self.total_bytes_seen += raw_line.len();
        let redacted = redact_secrets(raw_line);
        let entry = if redacted.len() > self.max_bytes {
            let cut = redacted.len() - self.max_bytes;
            redacted[cut..].to_string()
        } else {
            redacted
        };

        self.current_bytes += entry.len();
        self.lines.push(entry);

        while self.current_bytes > self.max_bytes && !self.lines.is_empty() {
            let removed = self.lines.remove(0);
            self.current_bytes = self.current_bytes.saturating_sub(removed.len());
            self.dropped_lines += 1;
        }
    }

    pub fn current_bytes(&self) -> usize {
        self.current_bytes
    }

    pub fn dropped_lines(&self) -> usize {
        self.dropped_lines
    }

    pub fn total_bytes_seen(&self) -> usize {
        self.total_bytes_seen
    }

    pub fn joined(&self) -> String {
        self.lines.join("\n")
    }
}
