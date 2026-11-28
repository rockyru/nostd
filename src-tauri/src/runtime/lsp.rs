use std::collections::HashMap;
use std::env;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(unix)]
use std::os::unix::process::CommandExt;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::error::AppError;

const MAX_DIAGNOSTICS_PER_FILE: usize = 200;
const MAX_DIAGNOSTIC_FILES: usize = 50;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LspServerStatus {
    pub id: String,
    pub language: String,
    pub binary: String,
    pub installed: bool,
    pub binary_path: Option<String>,
    pub transport: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LspDiagnostic {
    pub file_uri: String,
    pub severity: u8,
    pub line: u32,
    pub character: u32,
    pub end_line: u32,
    pub end_character: u32,
    pub message: String,
    pub source: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LspSessionInfo {
    pub server_id: String,
    pub language: String,
    pub workspace_root: String,
    pub initialized: bool,
    pub diagnostic_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LspCompletionItem {
    pub label: String,
    pub detail: Option<String>,
    pub insert_text: Option<String>,
    pub kind: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LspHoverResult {
    pub contents: String,
}

const KNOWN_LSP_SERVERS: &[(&str, &str, &str, &[&str])] = &[
    ("rust-analyzer", "Rust", "rust-analyzer", &[]),
    (
        "typescript-language-server",
        "TypeScript / JS",
        "typescript-language-server",
        &["--stdio"],
    ),
    (
        "vue-language-server",
        "Vue 3",
        "vue-language-server",
        &["--stdio"],
    ),
    (
        "intelephense",
        "PHP / Laravel",
        "intelephense",
        &["--stdio"],
    ),
    ("pyright", "Python", "pyright-langserver", &["--stdio"]),
    ("gopls", "Go", "gopls", &[]),
];

pub fn discover_lsp_servers() -> Vec<LspServerStatus> {
    let path_var = env::var_os("PATH").unwrap_or_default();
    let mut dirs: Vec<PathBuf> = env::split_paths(&path_var).collect();
    if let Some(home) = crate::platform::user_home_dir() {
        dirs.push(home.join(".cargo").join("bin"));
        dirs.push(home.join(".local").join("bin"));
    }
    #[cfg(unix)]
    {
        dirs.push(PathBuf::from("/opt/homebrew/bin"));
        dirs.push(PathBuf::from("/usr/local/bin"));
    }
    #[cfg(windows)]
    {
        if let Some(app_data) = env::var_os("APPDATA").filter(|s| !s.is_empty()) {
            dirs.push(PathBuf::from(app_data).join("npm"));
        }
    }

    KNOWN_LSP_SERVERS
        .iter()
        .map(|(id, lang, bin, _)| {
            let found = dirs.iter().find_map(|d| {
                #[cfg(windows)]
                {
                    for ext in ["exe", "cmd"] {
                        let c = d.join(format!("{bin}.{ext}"));
                        if c.is_file() {
                            return Some(c);
                        }
                    }
                }
                let direct = d.join(bin);
                direct.is_file().then_some(direct)
            });
            LspServerStatus {
                id: (*id).to_string(),
                language: (*lang).to_string(),
                binary: (*bin).to_string(),
                installed: found.is_some(),
                binary_path: found.map(|p| p.to_string_lossy().to_string()),
                transport: "stdio".to_string(),
            }
        })
        .collect()
}

pub fn validate_local_preview_url(raw: &str) -> Result<String, AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 512 {
        return Err(AppError::InvalidPath("Preview URL length invalid".into()));
    }
    let lower = trimmed.to_ascii_lowercase();
    let is_local_http = lower.starts_with("http://localhost:")
        || lower == "http://localhost"
        || lower.starts_with("http://localhost/")
        || lower.starts_with("http://127.0.0.1:")
        || lower == "http://127.0.0.1"
        || lower.starts_with("http://127.0.0.1/");

    if !is_local_http {
        return Err(AppError::InvalidPath(
            "Local browser preview only permits http://localhost or http://127.0.0.1 URLs".into(),
        ));
    }
    if trimmed.bytes().any(|b| b.is_ascii_control() || b == b' ') {
        return Err(AppError::InvalidPath(
            "Preview URL contains invalid whitespace or control characters".into(),
        ));
    }
    Ok(trimmed.to_string())
}

type PendingMap = Arc<Mutex<HashMap<u64, mpsc::Sender<Value>>>>;

struct LspSessionHandle {
    language: String,
    workspace_root: PathBuf,
    stdin: Arc<Mutex<ChildStdin>>,
    child: Arc<Mutex<Child>>,
    diagnostics: Arc<Mutex<HashMap<String, Vec<LspDiagnostic>>>>,
    pending: PendingMap,
    next_id: AtomicU64,
    initialized: bool,
}

#[derive(Default)]
pub struct LspManager {
    sessions: Mutex<HashMap<String, LspSessionHandle>>,
}

impl LspManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn start_server(
        &self,
        server_id: &str,
        workspace_root: &Path,
    ) -> Result<LspSessionInfo, AppError> {
        let (_, language, _, args) = KNOWN_LSP_SERVERS
            .iter()
            .find(|(id, _, _, _)| *id == server_id)
            .ok_or_else(|| AppError::NotFound(format!("Unknown LSP server: {server_id}")))?;

        let status = discover_lsp_servers()
            .into_iter()
            .find(|s| s.id == server_id)
            .ok_or_else(|| AppError::NotFound(format!("LSP server not found: {server_id}")))?;
        let binary_path = status
            .binary_path
            .ok_or_else(|| AppError::NotFound(format!("{server_id} is not installed")))?;

        let canon_root = std::fs::canonicalize(workspace_root)
            .map_err(|e| AppError::InvalidPath(format!("Invalid workspace root: {e}")))?;

        // Stop any existing session for this server_id first.
        let _ = self.stop_server(server_id);

        let mut cmd = Command::new(&binary_path);
        cmd.args(*args)
            .current_dir(&canon_root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());

        #[cfg(unix)]
        cmd.process_group(0);

        let mut child = cmd
            .spawn()
            .map_err(|e| AppError::Io(format!("Failed to spawn {server_id}: {e}")))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| AppError::Io("Failed to open LSP stdin".into()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| AppError::Io("Failed to open LSP stdout".into()))?;

        let diagnostics: Arc<Mutex<HashMap<String, Vec<LspDiagnostic>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let pending: PendingMap = Arc::new(Mutex::new(HashMap::new()));
        let diag_clone = Arc::clone(&diagnostics);
        let pending_clone = Arc::clone(&pending);

        thread::spawn(move || {
            read_lsp_stdout(stdout, diag_clone, pending_clone);
        });

        let stdin_arc = Arc::new(Mutex::new(stdin));
        let root_uri = path_to_file_uri(&canon_root);
        let init_msg = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "processId": std::process::id(),
                "rootUri": root_uri,
                "capabilities": {
                    "textDocument": {
                        "publishDiagnostics": { "relatedInformation": false }
                    }
                }
            }
        });
        write_lsp_frame(&stdin_arc, &init_msg)?;
        let initialized_msg = json!({
            "jsonrpc": "2.0",
            "method": "initialized",
            "params": {}
        });
        write_lsp_frame(&stdin_arc, &initialized_msg)?;

        let handle = LspSessionHandle {
            language: (*language).to_string(),
            workspace_root: canon_root.clone(),
            stdin: stdin_arc,
            child: Arc::new(Mutex::new(child)),
            diagnostics,
            pending,
            next_id: AtomicU64::new(10),
            initialized: true,
        };

        let mut guard = self
            .sessions
            .lock()
            .map_err(|_| AppError::Io("LSP session lock poisoned".into()))?;
        guard.insert(server_id.to_string(), handle);

        Ok(LspSessionInfo {
            server_id: server_id.to_string(),
            language: (*language).to_string(),
            workspace_root: canon_root.to_string_lossy().to_string(),
            initialized: true,
            diagnostic_count: 0,
        })
    }

    pub fn notify_document(
        &self,
        server_id: &str,
        relative_path: &str,
        language_id: &str,
        version: i64,
        text: &str,
        is_open: bool,
    ) -> Result<(), AppError> {
        let guard = self
            .sessions
            .lock()
            .map_err(|_| AppError::Io("LSP session lock poisoned".into()))?;
        let handle = guard
            .get(server_id)
            .ok_or_else(|| AppError::NotFound(format!("LSP session `{server_id}` not active")))?;

        let rel = Path::new(relative_path);
        if rel.is_absolute()
            || rel
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Err(AppError::InvalidPath(
                "Invalid relative path for LSP document".into(),
            ));
        }

        let target = handle.workspace_root.join(rel);
        let uri = path_to_file_uri(&target);

        let msg = if is_open {
            json!({
                "jsonrpc": "2.0",
                "method": "textDocument/didOpen",
                "params": {
                    "textDocument": {
                        "uri": uri,
                        "languageId": language_id,
                        "version": version,
                        "text": text
                    }
                }
            })
        } else {
            json!({
                "jsonrpc": "2.0",
                "method": "textDocument/didChange",
                "params": {
                    "textDocument": {
                        "uri": uri,
                        "version": version
                    },
                    "contentChanges": [{ "text": text }]
                }
            })
        };

        write_lsp_frame(&handle.stdin, &msg)
    }

    pub fn get_diagnostics(
        &self,
        server_id: &str,
        relative_path: &str,
    ) -> Result<Vec<LspDiagnostic>, AppError> {
        let guard = self
            .sessions
            .lock()
            .map_err(|_| AppError::Io("LSP session lock poisoned".into()))?;
        let handle = guard
            .get(server_id)
            .ok_or_else(|| AppError::NotFound(format!("LSP session `{server_id}` not active")))?;

        let target = handle.workspace_root.join(relative_path);
        let uri = path_to_file_uri(&target);
        let diags = handle
            .diagnostics
            .lock()
            .map_err(|_| AppError::Io("LSP diagnostics lock poisoned".into()))?;
        Ok(diags.get(&uri).cloned().unwrap_or_default())
    }

    pub fn request_completions(
        &self,
        server_id: &str,
        relative_path: &str,
        line: u32,
        character: u32,
    ) -> Result<Vec<LspCompletionItem>, AppError> {
        let result = self.send_position_request(
            server_id,
            relative_path,
            "textDocument/completion",
            line,
            character,
        )?;
        Ok(parse_completion_response(&result))
    }

    pub fn request_hover(
        &self,
        server_id: &str,
        relative_path: &str,
        line: u32,
        character: u32,
    ) -> Result<Option<LspHoverResult>, AppError> {
        let result = self.send_position_request(
            server_id,
            relative_path,
            "textDocument/hover",
            line,
            character,
        )?;
        Ok(parse_hover_response(&result))
    }

    fn send_position_request(
        &self,
        server_id: &str,
        relative_path: &str,
        method: &str,
        line: u32,
        character: u32,
    ) -> Result<Value, AppError> {
        let rel = Path::new(relative_path);
        if rel.is_absolute()
            || rel
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Err(AppError::InvalidPath(
                "Invalid relative path for LSP request".into(),
            ));
        }

        let (stdin, pending, req_id, uri) = {
            let guard = self
                .sessions
                .lock()
                .map_err(|_| AppError::Io("LSP session lock poisoned".into()))?;
            let handle = guard.get(server_id).ok_or_else(|| {
                AppError::NotFound(format!("LSP session `{server_id}` not active"))
            })?;
            let req_id = handle.next_id.fetch_add(1, Ordering::Relaxed);
            let uri = path_to_file_uri(&handle.workspace_root.join(rel));
            (
                Arc::clone(&handle.stdin),
                Arc::clone(&handle.pending),
                req_id,
                uri,
            )
        };

        let (tx, rx) = mpsc::channel();
        {
            let mut p = pending
                .lock()
                .map_err(|_| AppError::Io("LSP pending lock poisoned".into()))?;
            p.insert(req_id, tx);
        }

        let msg = json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "method": method,
            "params": {
                "textDocument": { "uri": uri },
                "position": { "line": line, "character": character }
            }
        });
        if let Err(err) = write_lsp_frame(&stdin, &msg) {
            if let Ok(mut p) = pending.lock() {
                p.remove(&req_id);
            }
            return Err(err);
        }

        match rx.recv_timeout(Duration::from_millis(1500)) {
            Ok(val) => Ok(val),
            Err(_) => {
                if let Ok(mut p) = pending.lock() {
                    p.remove(&req_id);
                }
                Ok(Value::Null)
            }
        }
    }

    pub fn list_active(&self) -> Vec<LspSessionInfo> {
        let Ok(guard) = self.sessions.lock() else {
            return Vec::new();
        };
        guard
            .iter()
            .map(|(id, h)| {
                let count = h
                    .diagnostics
                    .lock()
                    .map(|m| m.values().map(Vec::len).sum())
                    .unwrap_or(0);
                LspSessionInfo {
                    server_id: id.clone(),
                    language: h.language.clone(),
                    workspace_root: h.workspace_root.to_string_lossy().to_string(),
                    initialized: h.initialized,
                    diagnostic_count: count,
                }
            })
            .collect()
    }

    /// Diagnostics already published for files under `root` by running
    /// sessions, as `(relative path, diagnostic)` (SC-08 retrieval). Read
    /// only; never starts a server. URIs are percent-decoded; everything is
    /// collected and sorted (severity, path, line) before truncating to
    /// `limit`, so the result does not depend on map order.
    pub fn diagnostics_under(&self, root: &Path, limit: usize) -> Vec<(String, LspDiagnostic)> {
        let prefix = format!("{}/", path_to_file_uri(root));
        let Ok(guard) = self.sessions.lock() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for handle in guard.values() {
            let Ok(diags) = handle.diagnostics.lock() else {
                continue;
            };
            for (uri, list) in diags.iter() {
                let decoded = percent_decode(uri);
                let Some(rel) = decoded.strip_prefix(&prefix) else {
                    continue;
                };
                for d in list {
                    out.push((rel.to_string(), d.clone()));
                }
            }
        }
        out.sort_by(|a, b| {
            a.1.severity
                .cmp(&b.1.severity)
                .then_with(|| a.0.cmp(&b.0))
                .then_with(|| a.1.line.cmp(&b.1.line))
                .then_with(|| a.1.character.cmp(&b.1.character))
        });
        out.dedup();
        out.truncate(limit);
        out
    }

    pub fn stop_server(&self, server_id: &str) -> Result<(), AppError> {
        let handle = {
            let mut guard = self
                .sessions
                .lock()
                .map_err(|_| AppError::Io("LSP session lock poisoned".into()))?;
            guard.remove(server_id)
        };
        if let Some(h) = handle {
            terminate_lsp_handle(&h);
        }
        Ok(())
    }

    pub fn shutdown_all(&self) {
        let handles: Vec<LspSessionHandle> = {
            let Ok(mut guard) = self.sessions.lock() else {
                return;
            };
            guard.drain().map(|(_, h)| h).collect()
        };
        for h in handles {
            terminate_lsp_handle(&h);
        }
    }
}

/// `%XX` escapes decoded (invalid escapes and non-UTF-8 results are kept
/// as they are).
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
            if let Some(v) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

fn path_to_file_uri(path: &Path) -> String {
    format!("file://{}", path.to_string_lossy())
}

fn write_lsp_frame(stdin: &Arc<Mutex<ChildStdin>>, payload: &Value) -> Result<(), AppError> {
    let body = serde_json::to_string(payload).map_err(|e| AppError::Io(e.to_string()))?;
    let frame = format!("Content-Length: {}\r\n\r\n{}", body.len(), body);
    let mut guard = stdin
        .lock()
        .map_err(|_| AppError::Io("LSP stdin lock poisoned".into()))?;
    guard
        .write_all(frame.as_bytes())
        .and_then(|()| guard.flush())
        .map_err(|e| AppError::Io(format!("Failed writing to LSP stdin: {e}")))
}

fn read_lsp_stdout(
    stdout: std::process::ChildStdout,
    diagnostics: Arc<Mutex<HashMap<String, Vec<LspDiagnostic>>>>,
    pending: PendingMap,
) {
    let mut reader = BufReader::new(stdout);
    loop {
        let mut content_len: Option<usize> = None;
        loop {
            let mut line = String::new();
            match reader.read_line(&mut line) {
                Ok(0) | Err(_) => return,
                Ok(_) => {
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        break;
                    }
                    if let Some(rest) = trimmed.strip_prefix("Content-Length:") {
                        content_len = rest.trim().parse::<usize>().ok();
                    }
                }
            }
        }
        let Some(len) = content_len else {
            continue;
        };
        if len > 4 * 1024 * 1024 {
            return;
        }
        let mut buf = vec![0u8; len];
        if reader.read_exact(&mut buf).is_err() {
            return;
        }
        if let Ok(val) = serde_json::from_slice::<Value>(&buf) {
            if let Some(id) = val.get("id").and_then(Value::as_u64) {
                if let Ok(mut guard) = pending.lock() {
                    if let Some(tx) = guard.remove(&id) {
                        let _ = tx.send(val.get("result").cloned().unwrap_or(Value::Null));
                        continue;
                    }
                }
            }
            if let Some((uri, items)) = parse_publish_diagnostics(&val) {
                if let Ok(mut guard) = diagnostics.lock() {
                    if guard.len() >= MAX_DIAGNOSTIC_FILES && !guard.contains_key(&uri) {
                        if let Some(first_key) = guard.keys().next().cloned() {
                            guard.remove(&first_key);
                        }
                    }
                    guard.insert(uri, items);
                }
            }
        }
    }
}

fn parse_completion_response(result: &Value) -> Vec<LspCompletionItem> {
    let items_arr = if let Some(arr) = result.as_array() {
        arr
    } else if let Some(arr) = result.get("items").and_then(Value::as_array) {
        arr
    } else {
        return Vec::new();
    };
    items_arr
        .iter()
        .take(100)
        .filter_map(|item| {
            let label = item.get("label")?.as_str()?.to_string();
            let detail = item
                .get("detail")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            let insert_text = item
                .get("insertText")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            let kind = item.get("kind").and_then(Value::as_u64).map(|k| k as u32);
            Some(LspCompletionItem {
                label,
                detail,
                insert_text,
                kind,
            })
        })
        .collect()
}

fn parse_hover_response(result: &Value) -> Option<LspHoverResult> {
    let contents = result.get("contents")?;
    let text = if let Some(s) = contents.as_str() {
        s.to_string()
    } else if let Some(v) = contents.get("value").and_then(Value::as_str) {
        v.to_string()
    } else {
        let arr = contents.as_array()?;
        arr.iter()
            .filter_map(|item| {
                item.as_str().map(ToString::to_string).or_else(|| {
                    item.get("value")
                        .and_then(Value::as_str)
                        .map(ToString::to_string)
                })
            })
            .collect::<Vec<_>>()
            .join("\n\n")
    };
    if text.trim().is_empty() {
        None
    } else {
        Some(LspHoverResult { contents: text })
    }
}

fn parse_publish_diagnostics(val: &Value) -> Option<(String, Vec<LspDiagnostic>)> {
    if val.get("method")?.as_str()? != "textDocument/publishDiagnostics" {
        return None;
    }
    let params = val.get("params")?;
    let uri = params.get("uri")?.as_str()?.to_string();
    let arr = params.get("diagnostics")?.as_array()?;
    let mut parsed = Vec::new();
    for item in arr.iter().take(MAX_DIAGNOSTICS_PER_FILE) {
        let range = item.get("range");
        let start = range.and_then(|r| r.get("start"));
        let end = range.and_then(|r| r.get("end"));
        let line = start
            .and_then(|s| s.get("line"))
            .and_then(Value::as_u64)
            .unwrap_or(0) as u32;
        let character = start
            .and_then(|s| s.get("character"))
            .and_then(Value::as_u64)
            .unwrap_or(0) as u32;
        let end_line = end
            .and_then(|s| s.get("line"))
            .and_then(Value::as_u64)
            .unwrap_or(u64::from(line)) as u32;
        let end_character = end
            .and_then(|s| s.get("character"))
            .and_then(Value::as_u64)
            .unwrap_or(u64::from(character)) as u32;
        let severity = item.get("severity").and_then(Value::as_u64).unwrap_or(1) as u8;
        let message = item
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let source = item
            .get("source")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        parsed.push(LspDiagnostic {
            file_uri: uri.clone(),
            severity,
            line,
            character,
            end_line,
            end_character,
            message,
            source,
        });
    }
    Some((uri, parsed))
}

fn terminate_lsp_handle(handle: &LspSessionHandle) {
    let _ = write_lsp_frame(
        &handle.stdin,
        &json!({ "jsonrpc": "2.0", "id": 9999, "method": "shutdown" }),
    );
    let _ = write_lsp_frame(
        &handle.stdin,
        &json!({ "jsonrpc": "2.0", "method": "exit" }),
    );
    if let Ok(mut child) = handle.child.lock() {
        let deadline = Instant::now() + Duration::from_millis(250);
        loop {
            if let Ok(Some(_)) = child.try_wait() {
                return;
            }
            if Instant::now() >= deadline {
                break;
            }
            thread::sleep(Duration::from_millis(25));
        }
        #[cfg(unix)]
        {
            let pid = child.id() as libc::pid_t;
            unsafe {
                libc::killpg(pid, libc::SIGTERM);
            }
            thread::sleep(Duration::from_millis(100));
            if let Ok(None) = child.try_wait() {
                unsafe {
                    libc::killpg(pid, libc::SIGKILL);
                }
                let _ = child.wait();
            }
        }
        #[cfg(not(unix))]
        {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_known_lsp_servers() {
        let list = discover_lsp_servers();
        assert_eq!(list.len(), 6);
        assert!(list.iter().any(|s| s.id == "rust-analyzer"));
        assert!(list.iter().any(|s| s.id == "vue-language-server"));
    }

    #[test]
    fn restricts_browser_preview_to_localhost_http() {
        assert!(validate_local_preview_url("http://localhost:5173/dashboard").is_ok());
        assert!(validate_local_preview_url("http://127.0.0.1:8000").is_ok());
        assert!(validate_local_preview_url("https://evil.example.com").is_err());
        assert!(validate_local_preview_url("javascript:alert(1)").is_err());
        assert!(validate_local_preview_url("file:///etc/passwd").is_err());
    }

    #[test]
    fn parses_publish_diagnostics_notifications() {
        let payload = json!({
            "jsonrpc": "2.0",
            "method": "textDocument/publishDiagnostics",
            "params": {
                "uri": "file:///tmp/demo/src/main.rs",
                "diagnostics": [
                    {
                        "range": {
                            "start": { "line": 4, "character": 8 },
                            "end": { "line": 4, "character": 15 }
                        },
                        "severity": 1,
                        "source": "rustc",
                        "message": "cannot find value `missing` in this scope"
                    }
                ]
            }
        });
        let (uri, items) = parse_publish_diagnostics(&payload).expect("parsed");
        assert_eq!(uri, "file:///tmp/demo/src/main.rs");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].line, 4);
        assert_eq!(items[0].character, 8);
        assert_eq!(items[0].severity, 1);
        assert_eq!(items[0].source.as_deref(), Some("rustc"));
    }

    #[test]
    fn parses_completion_and_hover_responses() {
        let comp = json!({
            "items": [
                { "label": "println!", "detail": "macro", "insertText": "println!(\"$1\")", "kind": 15 }
            ]
        });
        let items = parse_completion_response(&comp);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].label, "println!");
        assert_eq!(items[0].detail.as_deref(), Some("macro"));

        let hover = json!({
            "contents": { "kind": "markdown", "value": "```rust\nfn main()\n```" }
        });
        let parsed = parse_hover_response(&hover).expect("hover");
        assert!(parsed.contents.contains("fn main()"));
    }

    #[test]
    fn percent_decoding_of_file_uris() {
        assert_eq!(
            percent_decode("file:///a%20b/c%2Ed.rs"),
            "file:///a b/c.d.rs"
        );
        assert_eq!(percent_decode("x%zz%2"), "x%zz%2");
    }
}
