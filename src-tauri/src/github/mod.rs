use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::agents::redaction::redact_secrets;
use crate::error::AppError;

pub const DEFAULT_MAX_JOB_LOG_BYTES: usize = 512 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitHubMethod {
    Get,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RateLimitInfo {
    pub limit: Option<u32>,
    pub remaining: Option<u32>,
    pub reset_epoch: Option<u64>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitHubResponse {
    pub status: u16,
    pub etag: Option<String>,
    pub next_link: Option<String>,
    pub rate_limit: RateLimitInfo,
    pub body: String,
    pub not_modified: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitHubAuthStatus {
    pub authenticated: bool,
    pub username: Option<String>,
    pub host: String,
    pub scopes: Vec<String>,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitHubRepoSummary {
    pub full_name: String,
    pub description: Option<String>,
    pub private: bool,
    pub default_branch: String,
    pub html_url: String,
    pub open_issues_count: u32,
    pub stargazers_count: u32,
    pub forks_count: u32,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitHubPullRequest {
    pub number: u64,
    pub title: String,
    pub state: String,
    pub draft: bool,
    pub author: String,
    pub head_ref: String,
    pub base_ref: String,
    pub html_url: String,
    pub created_at: String,
    pub updated_at: String,
    /// Set when the PR was merged (GitHub reports merged PRs as `closed`).
    pub merged_at: Option<String>,
}

/// One file changed by a pull request (patch text is never fetched).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitHubPullFile {
    pub filename: String,
    pub status: String,
    pub additions: u64,
    pub deletions: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitHubWorkflowRun {
    pub id: u64,
    pub name: String,
    pub display_title: Option<String>,
    pub status: String,
    pub conclusion: Option<String>,
    pub event: String,
    pub head_branch: Option<String>,
    pub head_sha: String,
    pub run_number: u64,
    pub html_url: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitHubJobStep {
    pub name: String,
    pub status: String,
    pub conclusion: Option<String>,
    pub number: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitHubWorkflowJob {
    pub id: u64,
    pub name: String,
    pub status: String,
    pub conclusion: Option<String>,
    pub started_at: Option<String>,
    pub completed_at: Option<String>,
    pub html_url: String,
    pub steps: Vec<GitHubJobStep>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitHubJobLogs {
    pub job_id: u64,
    pub content: String,
    pub truncated: bool,
    pub byte_len: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitHubApiResult<T> {
    pub data: Option<T>,
    pub etag: Option<String>,
    pub next_page: Option<u32>,
    pub rate_limit: RateLimitInfo,
    pub not_modified: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitHubWorkflowDef {
    pub id: u64,
    pub name: String,
    pub path: String,
    pub state: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitHubEnvironment {
    pub id: u64,
    pub name: String,
    pub protected_branches: bool,
    pub has_reviewers: bool,
    pub html_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitHubDeployment {
    pub id: u64,
    pub environment: String,
    pub git_ref: String,
    pub task: String,
    pub creator: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Default)]
struct TrackerState {
    active_pids: HashMap<String, u32>,
    canceled_ids: HashSet<String>,
}

/// Tracks in-flight `gh` subprocesses by request ID so the UI can cancel them.
#[derive(Default)]
pub struct GitHubRequestTracker {
    inner: Mutex<TrackerState>,
}

impl GitHubRequestTracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_canceled(&self, request_id: &str) -> bool {
        self.inner
            .lock()
            .map(|s| s.canceled_ids.contains(request_id))
            .unwrap_or(false)
    }

    /// Registers a spawned child PID. Returns `false` if `request_id` was already canceled.
    pub fn register(&self, request_id: &str, pid: u32) -> bool {
        if let Ok(mut state) = self.inner.lock() {
            if state.canceled_ids.contains(request_id) {
                return false;
            }
            state.active_pids.insert(request_id.to_string(), pid);
            true
        } else {
            true
        }
    }

    pub fn unregister(&self, request_id: &str) {
        if let Ok(mut state) = self.inner.lock() {
            state.active_pids.remove(request_id);
            state.canceled_ids.remove(request_id);
        }
    }

    /// Marks `request_id` canceled and terminates any active child process.
    pub fn cancel(&self, request_id: &str) -> bool {
        let pid = if let Ok(mut state) = self.inner.lock() {
            state.canceled_ids.insert(request_id.to_string());
            state.active_pids.remove(request_id)
        } else {
            None
        };
        if let Some(pid) = pid {
            terminate_pid(pid);
            true
        } else {
            false
        }
    }

    /// Terminates all active GitHub CLI child processes (called on app exit).
    pub fn cancel_all(&self) {
        let pids: Vec<u32> = if let Ok(mut state) = self.inner.lock() {
            let ids: Vec<String> = state.active_pids.keys().cloned().collect();
            for id in ids {
                state.canceled_ids.insert(id);
            }
            state.active_pids.drain().map(|(_, pid)| pid).collect()
        } else {
            Vec::new()
        };
        for pid in pids {
            terminate_pid(pid);
        }
    }
}

fn terminate_pid(pid: u32) {
    crate::platform::terminate_process_group(pid, true);
}

pub trait GitHubTransport {
    fn get_with_headers(
        &self,
        endpoint: &str,
        if_none_match: Option<&str>,
        request_id: Option<&str>,
    ) -> Result<String, AppError>;

    fn get_raw_bounded(
        &self,
        endpoint: &str,
        max_bytes: usize,
        request_id: Option<&str>,
    ) -> Result<(String, bool), AppError> {
        let raw = self.get_with_headers(endpoint, None, request_id)?;
        let mut truncated = false;
        let mut text = raw;
        if text.len() > max_bytes {
            let mut end = max_bytes;
            while end > 0 && !text.is_char_boundary(end) {
                end -= 1;
            }
            text.truncate(end);
            truncated = true;
        }
        Ok((text, truncated))
    }

    fn auth_status(&self, request_id: Option<&str>) -> Result<GitHubAuthStatus, AppError> {
        let _ = request_id;
        Ok(GitHubAuthStatus {
            authenticated: false,
            username: None,
            host: "github.com".to_string(),
            scopes: Vec::new(),
            message: Some("Auth check not supported by transport".to_string()),
        })
    }

    fn post_json(
        &self,
        endpoint: &str,
        body_json: Option<&str>,
        request_id: Option<&str>,
    ) -> Result<String, AppError> {
        let _ = (endpoint, body_json, request_id);
        Err(AppError::GitHubError {
            status: None,
            message: "POST not supported by this transport".to_string(),
        })
    }
}

#[derive(Default)]
pub struct GhCliReadOnlyTransport {
    tracker: Option<Arc<GitHubRequestTracker>>,
}

impl GhCliReadOnlyTransport {
    pub fn new(tracker: Arc<GitHubRequestTracker>) -> Self {
        Self {
            tracker: Some(tracker),
        }
    }

    fn resolve_gh_binary() -> Result<std::path::PathBuf, AppError> {
        crate::platform::resolve_gh_binary().ok_or_else(|| AppError::GitHubError {
            status: None,
            message: "GitHub CLI (`gh`) was not found in allowlisted system paths".to_string(),
        })
    }

    fn run_gh_command(
        &self,
        args: &[String],
        max_stdout_bytes: Option<usize>,
        request_id: Option<&str>,
    ) -> Result<(Vec<u8>, bool, String, bool), AppError> {
        self.run_gh_command_with_stdin(args, None, max_stdout_bytes, request_id)
    }

    fn run_gh_command_with_stdin(
        &self,
        args: &[String],
        stdin_bytes: Option<&[u8]>,
        max_stdout_bytes: Option<usize>,
        request_id: Option<&str>,
    ) -> Result<(Vec<u8>, bool, String, bool), AppError> {
        if let (Some(tracker), Some(id)) = (&self.tracker, request_id) {
            if tracker.is_canceled(id) {
                return Err(AppError::Canceled);
            }
        }

        let gh_bin = Self::resolve_gh_binary()?;
        let mut child = Command::new(gh_bin)
            .args(args)
            .env("GH_PROMPT_DISABLED", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(if stdin_bytes.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| AppError::GitHubError {
                status: None,
                message: format!("Failed to invoke gh CLI: {e}"),
            })?;

        if let Some(bytes) = stdin_bytes {
            if let Some(mut child_stdin) = child.stdin.take() {
                let _ = child_stdin.write_all(bytes);
            }
        }

        let pid = child.id();
        if let (Some(tracker), Some(id)) = (&self.tracker, request_id) {
            if !tracker.register(id, pid) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(AppError::Canceled);
            }
        }

        let mut stdout_buf = Vec::new();
        let mut truncated = false;
        if let Some(mut stdout) = child.stdout.take() {
            if let Some(limit) = max_stdout_bytes {
                let mut limited = stdout.take((limit + 1) as u64);
                let _ = limited.read_to_end(&mut stdout_buf);
                if stdout_buf.len() > limit {
                    stdout_buf.truncate(limit);
                    truncated = true;
                    let _ = child.kill();
                }
            } else {
                let _ = stdout.read_to_end(&mut stdout_buf);
            }
        }

        let mut stderr_buf = Vec::new();
        if let Some(stderr) = child.stderr.take() {
            let _ = stderr.take(64 * 1024).read_to_end(&mut stderr_buf);
        }

        let status = child.wait().map_err(|e| AppError::GitHubError {
            status: None,
            message: format!("Failed waiting for gh CLI: {e}"),
        })?;

        let was_canceled = self
            .tracker
            .as_ref()
            .zip(request_id)
            .map(|(t, id)| {
                let canceled = t.is_canceled(id);
                t.unregister(id);
                canceled
            })
            .unwrap_or(false);

        if was_canceled {
            return Err(AppError::Canceled);
        }

        let stderr_text = redact_secrets(&String::from_utf8_lossy(&stderr_buf));
        Ok((stdout_buf, truncated, stderr_text, status.success()))
    }
}

impl GitHubTransport for GhCliReadOnlyTransport {
    fn get_with_headers(
        &self,
        endpoint: &str,
        if_none_match: Option<&str>,
        request_id: Option<&str>,
    ) -> Result<String, AppError> {
        validate_endpoint_path(endpoint)?;
        let mut args = vec![
            "api".to_string(),
            "-i".to_string(),
            "--method".to_string(),
            "GET".to_string(),
        ];
        if let Some(etag) = if_none_match {
            if !etag.contains('\n') && !etag.contains('\r') {
                args.push("-H".to_string());
                args.push(format!("If-None-Match: {etag}"));
            }
        }
        args.push(endpoint.to_string());

        let (stdout_buf, _, stderr, ok) = self.run_gh_command(&args, None, request_id)?;
        let stdout = String::from_utf8_lossy(&stdout_buf).to_string();
        if !stdout.is_empty() {
            return Ok(stdout);
        }
        if !ok && is_auth_error_text(&stderr) {
            return Err(AppError::GitHubAuthRequired);
        }
        Err(AppError::GitHubError {
            status: None,
            message: if stderr.is_empty() {
                "Empty response from gh CLI".to_string()
            } else {
                stderr
            },
        })
    }

    fn get_raw_bounded(
        &self,
        endpoint: &str,
        max_bytes: usize,
        request_id: Option<&str>,
    ) -> Result<(String, bool), AppError> {
        validate_endpoint_path(endpoint)?;
        let args = vec![
            "api".to_string(),
            "--method".to_string(),
            "GET".to_string(),
            endpoint.to_string(),
        ];

        let (stdout_buf, truncated, stderr, ok) =
            self.run_gh_command(&args, Some(max_bytes), request_id)?;

        if !ok && !truncated {
            if is_auth_error_text(&stderr) {
                return Err(AppError::GitHubAuthRequired);
            }
            let msg = if stderr.is_empty() {
                String::from_utf8_lossy(&stdout_buf).trim().to_string()
            } else {
                stderr
            };
            return Err(AppError::GitHubError {
                status: None,
                message: redact_secrets(&msg),
            });
        }

        let text = String::from_utf8_lossy(&stdout_buf).to_string();
        Ok((redact_secrets(&text), truncated))
    }

    fn auth_status(&self, request_id: Option<&str>) -> Result<GitHubAuthStatus, AppError> {
        let args = vec![
            "auth".to_string(),
            "status".to_string(),
            "--hostname".to_string(),
            "github.com".to_string(),
        ];
        let (stdout_buf, _, stderr, ok) = self.run_gh_command(&args, None, request_id)?;
        let combined = redact_secrets(&format!(
            "{}\n{}",
            String::from_utf8_lossy(&stdout_buf),
            stderr
        ));
        Ok(parse_gh_auth_status(&combined, ok))
    }

    fn post_json(
        &self,
        endpoint: &str,
        body_json: Option<&str>,
        request_id: Option<&str>,
    ) -> Result<String, AppError> {
        validate_post_endpoint_allowlist(endpoint)?;
        let mut args = vec![
            "api".to_string(),
            "-i".to_string(),
            "--method".to_string(),
            "POST".to_string(),
        ];
        if body_json.is_some() {
            args.push("--input".to_string());
            args.push("-".to_string());
        }
        args.push(endpoint.to_string());

        let (stdout_buf, _, stderr, ok) =
            self.run_gh_command_with_stdin(&args, body_json.map(str::as_bytes), None, request_id)?;
        let stdout = String::from_utf8_lossy(&stdout_buf).to_string();
        if !stdout.is_empty() {
            return Ok(stdout);
        }
        if !ok && is_auth_error_text(&stderr) {
            return Err(AppError::GitHubAuthRequired);
        }
        Err(AppError::GitHubError {
            status: None,
            message: if stderr.is_empty() {
                "Empty response from gh CLI".to_string()
            } else {
                stderr
            },
        })
    }
}

fn is_auth_error_text(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("gh auth login")
        || lower.contains("not logged into any github hosts")
        || lower.contains("authentication required")
        || lower.contains("bad credentials")
}

pub fn parse_gh_auth_status(output: &str, success: bool) -> GitHubAuthStatus {
    let mut username = None;
    let mut scopes = Vec::new();
    for line in output.lines() {
        let trimmed = line.trim();
        if let Some(idx) = trimmed.find("account ") {
            let after = &trimmed[idx + "account ".len()..];
            let user = after.split_whitespace().next().unwrap_or_default();
            if !user.is_empty() {
                username = Some(user.to_string());
            }
        }
        if let Some(idx) = trimmed.find("Token scopes:") {
            let raw_scopes = &trimmed[idx + "Token scopes:".len()..];
            for part in raw_scopes.split(',') {
                let s = part.trim().trim_matches('\'').trim_matches('"');
                if !s.is_empty() {
                    scopes.push(s.to_string());
                }
            }
        }
    }
    let authenticated = success && username.is_some();
    let message = if authenticated {
        None
    } else {
        let first_non_empty = output
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .map(ToString::to_string);
        first_non_empty.or_else(|| Some("Not authenticated with GitHub CLI".to_string()))
    };

    GitHubAuthStatus {
        authenticated,
        username,
        host: "github.com".to_string(),
        scopes,
        message,
    }
}

pub struct GitHubClient<T: GitHubTransport> {
    transport: T,
}

impl<T: GitHubTransport> GitHubClient<T> {
    pub fn new(transport: T) -> Self {
        Self { transport }
    }

    pub fn auth_status(&self, request_id: Option<&str>) -> Result<GitHubAuthStatus, AppError> {
        self.transport.auth_status(request_id)
    }

    pub fn get_repo(
        &self,
        slug: &str,
        if_none_match: Option<&str>,
    ) -> Result<GitHubResponse, AppError> {
        self.get_repo_with_id(slug, if_none_match, None)
    }

    pub fn get_repo_with_id(
        &self,
        slug: &str,
        if_none_match: Option<&str>,
        request_id: Option<&str>,
    ) -> Result<GitHubResponse, AppError> {
        validate_repo_slug(slug)?;
        let raw = self.transport.get_with_headers(
            &format!("/repos/{slug}"),
            if_none_match,
            request_id,
        )?;
        parse_http_response(&raw)
    }

    pub fn get_repo_summary(
        &self,
        slug: &str,
        if_none_match: Option<&str>,
        request_id: Option<&str>,
    ) -> Result<GitHubApiResult<GitHubRepoSummary>, AppError> {
        let resp = self.get_repo_with_id(slug, if_none_match, request_id)?;
        if resp.not_modified {
            return Ok(not_modified_result(resp));
        }
        let raw: RawRepoJson =
            serde_json::from_str(&resp.body).map_err(|e| AppError::GitHubError {
                status: Some(resp.status),
                message: format!("Failed to parse GitHub repository payload: {e}"),
            })?;
        Ok(GitHubApiResult {
            data: Some(GitHubRepoSummary {
                full_name: raw.full_name,
                description: raw.description,
                private: raw.private,
                default_branch: raw.default_branch,
                html_url: raw.html_url,
                open_issues_count: raw.open_issues_count,
                stargazers_count: raw.stargazers_count,
                forks_count: raw.forks_count,
                updated_at: raw.updated_at,
            }),
            etag: resp.etag,
            next_page: None,
            rate_limit: resp.rate_limit,
            not_modified: false,
        })
    }

    pub fn list_pulls_page(
        &self,
        slug: &str,
        page: u32,
        per_page: u8,
        if_none_match: Option<&str>,
    ) -> Result<GitHubResponse, AppError> {
        self.list_pulls_page_with_id(slug, "all", page, per_page, if_none_match, None)
    }

    pub fn list_pulls_page_with_id(
        &self,
        slug: &str,
        state: &str,
        page: u32,
        per_page: u8,
        if_none_match: Option<&str>,
        request_id: Option<&str>,
    ) -> Result<GitHubResponse, AppError> {
        validate_repo_slug(slug)?;
        let safe_state = match state {
            "open" | "closed" | "all" => state,
            _ => "all",
        };
        let safe_page = page.max(1);
        let safe_per_page = per_page.clamp(1, 100);
        let endpoint = format!(
            "/repos/{slug}/pulls?state={safe_state}&per_page={safe_per_page}&page={safe_page}"
        );
        let raw = self
            .transport
            .get_with_headers(&endpoint, if_none_match, request_id)?;
        parse_http_response(&raw)
    }

    pub fn list_pulls(
        &self,
        slug: &str,
        state: &str,
        page: u32,
        per_page: u8,
        if_none_match: Option<&str>,
        request_id: Option<&str>,
    ) -> Result<GitHubApiResult<Vec<GitHubPullRequest>>, AppError> {
        let resp =
            self.list_pulls_page_with_id(slug, state, page, per_page, if_none_match, request_id)?;
        if resp.not_modified {
            return Ok(not_modified_result(resp));
        }
        let raw: Vec<RawPullJson> =
            serde_json::from_str(&resp.body).map_err(|e| AppError::GitHubError {
                status: Some(resp.status),
                message: format!("Failed to parse GitHub pull requests payload: {e}"),
            })?;
        let pulls = raw
            .into_iter()
            .map(|p| GitHubPullRequest {
                number: p.number,
                title: p.title,
                state: p.state,
                draft: p.draft.unwrap_or(false),
                author: p.user.map(|u| u.login).unwrap_or_else(|| "unknown".into()),
                head_ref: p.head.ref_name,
                base_ref: p.base.ref_name,
                html_url: p.html_url,
                created_at: p.created_at,
                updated_at: p.updated_at,
                merged_at: p.merged_at,
            })
            .collect();
        let next_page = resp.next_link.as_deref().and_then(extract_page_param);
        Ok(GitHubApiResult {
            data: Some(pulls),
            etag: resp.etag,
            next_page,
            rate_limit: resp.rate_limit,
            not_modified: false,
        })
    }

    /// Lists files changed by a pull request (first 100; names and line counts only).
    pub fn list_pull_files(
        &self,
        slug: &str,
        number: u64,
        request_id: Option<&str>,
    ) -> Result<GitHubApiResult<Vec<GitHubPullFile>>, AppError> {
        validate_repo_slug(slug)?;
        if number == 0 {
            return Err(AppError::GitHubError {
                status: None,
                message: "Invalid pull request number".into(),
            });
        }
        let endpoint = format!("/repos/{slug}/pulls/{number}/files?per_page=100");
        let raw = self
            .transport
            .get_with_headers(&endpoint, None, request_id)?;
        let resp = parse_http_response(&raw)?;
        let files: Vec<RawPullFileJson> =
            serde_json::from_str(&resp.body).map_err(|e| AppError::GitHubError {
                status: Some(resp.status),
                message: format!("Failed to parse pull request files payload: {e}"),
            })?;
        Ok(GitHubApiResult {
            data: Some(
                files
                    .into_iter()
                    .map(|f| GitHubPullFile {
                        filename: f.filename,
                        status: f.status,
                        additions: f.additions,
                        deletions: f.deletions,
                    })
                    .collect(),
            ),
            etag: resp.etag,
            next_page: None,
            rate_limit: resp.rate_limit,
            not_modified: false,
        })
    }

    pub fn list_workflow_runs_page(
        &self,
        slug: &str,
        page: u32,
        per_page: u8,
        if_none_match: Option<&str>,
    ) -> Result<GitHubResponse, AppError> {
        self.list_workflow_runs_page_with_id(slug, page, per_page, if_none_match, None)
    }

    pub fn list_workflow_runs_page_with_id(
        &self,
        slug: &str,
        page: u32,
        per_page: u8,
        if_none_match: Option<&str>,
        request_id: Option<&str>,
    ) -> Result<GitHubResponse, AppError> {
        validate_repo_slug(slug)?;
        let safe_page = page.max(1);
        let safe_per_page = per_page.clamp(1, 100);
        let endpoint =
            format!("/repos/{slug}/actions/runs?per_page={safe_per_page}&page={safe_page}");
        let raw = self
            .transport
            .get_with_headers(&endpoint, if_none_match, request_id)?;
        parse_http_response(&raw)
    }

    pub fn list_workflow_runs(
        &self,
        slug: &str,
        page: u32,
        per_page: u8,
        if_none_match: Option<&str>,
        request_id: Option<&str>,
    ) -> Result<GitHubApiResult<Vec<GitHubWorkflowRun>>, AppError> {
        let resp =
            self.list_workflow_runs_page_with_id(slug, page, per_page, if_none_match, request_id)?;
        if resp.not_modified {
            return Ok(not_modified_result(resp));
        }
        let raw: RawWorkflowRunsJson =
            serde_json::from_str(&resp.body).map_err(|e| AppError::GitHubError {
                status: Some(resp.status),
                message: format!("Failed to parse GitHub workflow runs payload: {e}"),
            })?;
        let runs = raw.workflow_runs.into_iter().map(run_from_raw).collect();
        let next_page = resp.next_link.as_deref().and_then(extract_page_param);
        Ok(GitHubApiResult {
            data: Some(runs),
            etag: resp.etag,
            next_page,
            rate_limit: resp.rate_limit,
            not_modified: false,
        })
    }

    /// Workflow runs of one commit (`head_sha` filter), following at most
    /// `max_pages` pages of 100 (SC-16 CI evidence).
    pub fn list_workflow_runs_for_sha(
        &self,
        slug: &str,
        sha: &str,
        max_pages: u32,
    ) -> Result<Vec<GitHubWorkflowRun>, AppError> {
        validate_repo_slug(slug)?;
        if !(7..=64).contains(&sha.len()) || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(AppError::InvalidInput("Invalid commit sha".into()));
        }
        let mut out = Vec::new();
        let mut page = 1u32;
        loop {
            let endpoint =
                format!("/repos/{slug}/actions/runs?head_sha={sha}&per_page=100&page={page}");
            let raw = self.transport.get_with_headers(&endpoint, None, None)?;
            let resp = parse_http_response(&raw)?;
            let parsed: RawWorkflowRunsJson =
                serde_json::from_str(&resp.body).map_err(|e| AppError::GitHubError {
                    status: Some(resp.status),
                    message: format!("Failed to parse GitHub workflow runs payload: {e}"),
                })?;
            out.extend(parsed.workflow_runs.into_iter().map(run_from_raw));
            match resp.next_link.as_deref().and_then(extract_page_param) {
                Some(next) if next > page && page < max_pages => page = next,
                _ => return Ok(out),
            }
        }
    }

    pub fn list_run_jobs(
        &self,
        slug: &str,
        run_id: u64,
        if_none_match: Option<&str>,
        request_id: Option<&str>,
    ) -> Result<GitHubApiResult<Vec<GitHubWorkflowJob>>, AppError> {
        validate_repo_slug(slug)?;
        let endpoint = format!("/repos/{slug}/actions/runs/{run_id}/jobs?per_page=100");
        let raw = self
            .transport
            .get_with_headers(&endpoint, if_none_match, request_id)?;
        let resp = parse_http_response(&raw)?;
        if resp.not_modified {
            return Ok(not_modified_result(resp));
        }
        let parsed: RawRunJobsJson =
            serde_json::from_str(&resp.body).map_err(|e| AppError::GitHubError {
                status: Some(resp.status),
                message: format!("Failed to parse GitHub run jobs payload: {e}"),
            })?;
        let jobs = parsed
            .jobs
            .into_iter()
            .map(|j| GitHubWorkflowJob {
                id: j.id,
                name: j.name,
                status: j.status,
                conclusion: j.conclusion,
                started_at: j.started_at,
                completed_at: j.completed_at,
                html_url: j.html_url,
                steps: j
                    .steps
                    .unwrap_or_default()
                    .into_iter()
                    .map(|s| GitHubJobStep {
                        name: s.name,
                        status: s.status,
                        conclusion: s.conclusion,
                        number: s.number,
                    })
                    .collect(),
            })
            .collect();
        Ok(GitHubApiResult {
            data: Some(jobs),
            etag: resp.etag,
            next_page: None,
            rate_limit: resp.rate_limit,
            not_modified: false,
        })
    }

    pub fn get_job_logs(
        &self,
        slug: &str,
        job_id: u64,
        max_bytes: usize,
        request_id: Option<&str>,
    ) -> Result<GitHubJobLogs, AppError> {
        validate_repo_slug(slug)?;
        let safe_max = max_bytes.clamp(4096, 2 * 1024 * 1024);
        let endpoint = format!("/repos/{slug}/actions/jobs/{job_id}/logs");
        let (content, truncated) = self
            .transport
            .get_raw_bounded(&endpoint, safe_max, request_id)?;
        let byte_len = content.len();
        Ok(GitHubJobLogs {
            job_id,
            content,
            truncated,
            byte_len,
        })
    }

    pub fn list_workflows(
        &self,
        slug: &str,
        request_id: Option<&str>,
    ) -> Result<GitHubApiResult<Vec<GitHubWorkflowDef>>, AppError> {
        validate_repo_slug(slug)?;
        let endpoint = format!("/repos/{slug}/actions/workflows?per_page=100");
        let raw = self
            .transport
            .get_with_headers(&endpoint, None, request_id)?;
        let resp = parse_http_response(&raw)?;
        let parsed: RawWorkflowsJson =
            serde_json::from_str(&resp.body).map_err(|e| AppError::GitHubError {
                status: Some(resp.status),
                message: format!("Failed to parse GitHub workflows payload: {e}"),
            })?;
        let workflows = parsed
            .workflows
            .into_iter()
            .map(|w| GitHubWorkflowDef {
                id: w.id,
                name: w.name,
                path: w.path,
                state: w.state,
            })
            .collect();
        Ok(GitHubApiResult {
            data: Some(workflows),
            etag: resp.etag,
            next_page: None,
            rate_limit: resp.rate_limit,
            not_modified: false,
        })
    }

    pub fn list_environments(
        &self,
        slug: &str,
        request_id: Option<&str>,
    ) -> Result<GitHubApiResult<Vec<GitHubEnvironment>>, AppError> {
        validate_repo_slug(slug)?;
        let endpoint = format!("/repos/{slug}/environments?per_page=100");
        let raw = self
            .transport
            .get_with_headers(&endpoint, None, request_id)?;
        let resp = parse_http_response(&raw)?;
        let parsed: RawEnvironmentsJson =
            serde_json::from_str(&resp.body).map_err(|e| AppError::GitHubError {
                status: Some(resp.status),
                message: format!("Failed to parse GitHub environments payload: {e}"),
            })?;
        let envs = parsed
            .environments
            .unwrap_or_default()
            .into_iter()
            .map(|e| {
                let protected_branches = e
                    .deployment_branch_policy
                    .as_ref()
                    .and_then(|p| p.protected_branches)
                    .unwrap_or(false);
                let has_reviewers = e
                    .protection_rules
                    .unwrap_or_default()
                    .iter()
                    .any(|r| r.rule_type.as_deref() == Some("required_reviewers"));
                GitHubEnvironment {
                    id: e.id,
                    name: e.name,
                    protected_branches,
                    has_reviewers,
                    html_url: e.html_url.unwrap_or_default(),
                }
            })
            .collect();
        Ok(GitHubApiResult {
            data: Some(envs),
            etag: resp.etag,
            next_page: None,
            rate_limit: resp.rate_limit,
            not_modified: false,
        })
    }

    pub fn list_deployments(
        &self,
        slug: &str,
        environment: Option<&str>,
        page: u32,
        per_page: u8,
        request_id: Option<&str>,
    ) -> Result<GitHubApiResult<Vec<GitHubDeployment>>, AppError> {
        validate_repo_slug(slug)?;
        let safe_page = page.max(1);
        let safe_per_page = per_page.clamp(1, 100);
        let mut endpoint =
            format!("/repos/{slug}/deployments?per_page={safe_per_page}&page={safe_page}");
        if let Some(env_name) = environment.filter(|e| !e.trim().is_empty()) {
            if env_name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
            {
                endpoint.push_str(&format!("&environment={env_name}"));
            }
        }
        let raw = self
            .transport
            .get_with_headers(&endpoint, None, request_id)?;
        let resp = parse_http_response(&raw)?;
        let parsed: Vec<RawDeploymentJson> =
            serde_json::from_str(&resp.body).map_err(|e| AppError::GitHubError {
                status: Some(resp.status),
                message: format!("Failed to parse GitHub deployments payload: {e}"),
            })?;
        let deployments = parsed
            .into_iter()
            .map(|d| GitHubDeployment {
                id: d.id,
                environment: d.environment,
                git_ref: d.git_ref,
                task: d.task,
                creator: d
                    .creator
                    .map(|u| u.login)
                    .unwrap_or_else(|| "unknown".into()),
                created_at: d.created_at,
                updated_at: d.updated_at,
            })
            .collect();
        let next_page = resp.next_link.as_deref().and_then(extract_page_param);
        Ok(GitHubApiResult {
            data: Some(deployments),
            etag: resp.etag,
            next_page,
            rate_limit: resp.rate_limit,
            not_modified: false,
        })
    }

    pub fn dispatch_workflow(
        &self,
        slug: &str,
        workflow_id: &str,
        git_ref: &str,
        inputs: Option<serde_json::Value>,
        request_id: Option<&str>,
    ) -> Result<(), AppError> {
        validate_repo_slug(slug)?;
        if workflow_id.trim().is_empty()
            || !workflow_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        {
            return Err(AppError::InvalidPath("Invalid workflow identifier".into()));
        }
        if git_ref.trim().is_empty() || git_ref.contains('\n') || git_ref.contains('\r') {
            return Err(AppError::InvalidPath("Invalid git ref".into()));
        }
        let endpoint = format!("/repos/{slug}/actions/workflows/{workflow_id}/dispatches");
        let mut payload = serde_json::json!({ "ref": git_ref.trim() });
        if let Some(inp) = inputs {
            if inp.is_object() {
                payload["inputs"] = inp;
            }
        }
        let body_str = serde_json::to_string(&payload).map_err(|e| AppError::GitHubError {
            status: None,
            message: format!("Failed to serialize dispatch payload: {e}"),
        })?;
        let raw = self
            .transport
            .post_json(&endpoint, Some(&body_str), request_id)?;
        let _ = parse_http_response(&raw)?;
        Ok(())
    }

    pub fn rerun_workflow(
        &self,
        slug: &str,
        run_id: u64,
        failed_only: bool,
        request_id: Option<&str>,
    ) -> Result<(), AppError> {
        validate_repo_slug(slug)?;
        let suffix = if failed_only {
            "rerun-failed-jobs"
        } else {
            "rerun"
        };
        let endpoint = format!("/repos/{slug}/actions/runs/{run_id}/{suffix}");
        let raw = self.transport.post_json(&endpoint, None, request_id)?;
        let _ = parse_http_response(&raw)?;
        Ok(())
    }

    pub fn cancel_workflow_run(
        &self,
        slug: &str,
        run_id: u64,
        request_id: Option<&str>,
    ) -> Result<(), AppError> {
        validate_repo_slug(slug)?;
        let endpoint = format!("/repos/{slug}/actions/runs/{run_id}/cancel");
        let raw = self.transport.post_json(&endpoint, None, request_id)?;
        let _ = parse_http_response(&raw)?;
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowDagNode {
    pub id: String,
    pub name: String,
    pub needs: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowYamlDiagnostic {
    pub file: String,
    pub line: usize,
    pub severity: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowAnalysis {
    pub file: String,
    pub jobs: Vec<WorkflowDagNode>,
    pub diagnostics: Vec<WorkflowYamlDiagnostic>,
}

pub fn analyze_workflow_yaml(file: &str, content: &str) -> WorkflowAnalysis {
    let mut jobs: Vec<WorkflowDagNode> = Vec::new();
    let mut diagnostics: Vec<WorkflowYamlDiagnostic> = Vec::new();
    let mut has_on = false;
    let mut has_jobs = false;
    let mut in_jobs = false;
    let mut current_job_idx: Option<usize> = None;
    let mut in_needs_list = false;

    for (idx, raw_line) in content.lines().enumerate() {
        let line_no = idx + 1;
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = raw_line.len() - raw_line.trim_start().len();

        if indent == 0 {
            in_needs_list = false;
            current_job_idx = None;
            if trimmed.starts_with("on:") {
                has_on = true;
            }
            in_jobs = trimmed == "jobs:";
            if in_jobs {
                has_jobs = true;
            }
        } else if in_jobs && indent == 2 && trimmed.ends_with(':') && !trimmed.starts_with('-') {
            let job_id = trimmed.trim_end_matches(':').trim().to_string();
            in_needs_list = false;
            if jobs.iter().any(|j| j.id == job_id) {
                diagnostics.push(WorkflowYamlDiagnostic {
                    file: file.to_string(),
                    line: line_no,
                    severity: "error".into(),
                    message: format!("Duplicate job id `{job_id}`"),
                });
            }
            jobs.push(WorkflowDagNode {
                id: job_id.clone(),
                name: job_id,
                needs: Vec::new(),
            });
            current_job_idx = Some(jobs.len() - 1);
        } else if let Some(jidx) = current_job_idx {
            if indent == 4 && trimmed.starts_with("name:") {
                in_needs_list = false;
                let val = trimmed
                    .trim_start_matches("name:")
                    .trim()
                    .trim_matches('"')
                    .trim_matches('\'');
                if !val.is_empty() {
                    jobs[jidx].name = val.to_string();
                }
            } else if indent == 4 && trimmed.starts_with("needs:") {
                let rest = trimmed.trim_start_matches("needs:").trim();
                if rest.is_empty() {
                    in_needs_list = true;
                } else if rest.starts_with('[') && rest.ends_with(']') {
                    in_needs_list = false;
                    for item in rest[1..rest.len() - 1].split(',') {
                        let dep = item.trim().trim_matches('"').trim_matches('\'');
                        if !dep.is_empty() {
                            jobs[jidx].needs.push(dep.to_string());
                        }
                    }
                } else {
                    in_needs_list = false;
                    jobs[jidx]
                        .needs
                        .push(rest.trim_matches('"').trim_matches('\'').to_string());
                }
            } else if in_needs_list && trimmed.starts_with("- ") {
                let dep = trimmed
                    .trim_start_matches("- ")
                    .trim()
                    .trim_matches('"')
                    .trim_matches('\'');
                if !dep.is_empty() {
                    jobs[jidx].needs.push(dep.to_string());
                }
            } else if indent <= 4 {
                in_needs_list = false;
            }
        }

        if trimmed.contains("pull_request_target") {
            diagnostics.push(WorkflowYamlDiagnostic {
                file: file.to_string(),
                line: line_no,
                severity: "warning".into(),
                message: "Review `pull_request_target` carefully to avoid executing untrusted PR code with secrets".into(),
            });
        }
        if let Some(uses_val) = trimmed
            .strip_prefix("uses:")
            .or_else(|| trimmed.strip_prefix("- uses:"))
        {
            let target = uses_val.trim().trim_matches('"').trim_matches('\'');
            if !target.starts_with("./") && !target.starts_with("docker://") {
                if let Some((_, ref_part)) = target.split_once('@') {
                    let is_sha =
                        ref_part.len() == 40 && ref_part.bytes().all(|b| b.is_ascii_hexdigit());
                    if !is_sha {
                        diagnostics.push(WorkflowYamlDiagnostic {
                            file: file.to_string(),
                            line: line_no,
                            severity: "warning".into(),
                            message: format!(
                                "Action `{target}` is not pinned to a 40-char commit SHA"
                            ),
                        });
                    }
                } else {
                    diagnostics.push(WorkflowYamlDiagnostic {
                        file: file.to_string(),
                        line: line_no,
                        severity: "error".into(),
                        message: format!("Action `{target}` is missing a version/SHA ref (`@ref`)"),
                    });
                }
            }
        }
    }

    if !has_on {
        diagnostics.push(WorkflowYamlDiagnostic {
            file: file.to_string(),
            line: 1,
            severity: "error".into(),
            message: "Workflow is missing top-level `on:` trigger".into(),
        });
    }
    if !has_jobs {
        diagnostics.push(WorkflowYamlDiagnostic {
            file: file.to_string(),
            line: 1,
            severity: "error".into(),
            message: "Workflow is missing top-level `jobs:` section".into(),
        });
    }

    WorkflowAnalysis {
        file: file.to_string(),
        jobs,
        diagnostics,
    }
}

pub fn analyze_workspace_workflows(
    root: &std::path::Path,
) -> Result<Vec<WorkflowAnalysis>, AppError> {
    let dir = root.join(".github").join("workflows");
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut results = Vec::new();
    let entries = std::fs::read_dir(&dir)
        .map_err(|e| AppError::Io(format!("Failed reading .github/workflows: {e}")))?;
    for entry in entries.flatten() {
        let path = entry.path();
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if ext != "yml" && ext != "yaml" {
            continue;
        }
        if let Ok(content) = std::fs::read_to_string(&path) {
            let rel = format!(
                ".github/workflows/{}",
                path.file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("workflow.yml")
            );
            results.push(analyze_workflow_yaml(&rel, &content));
        }
    }
    results.sort_by(|a, b| a.file.cmp(&b.file));
    Ok(results)
}

fn not_modified_result<T>(resp: GitHubResponse) -> GitHubApiResult<T> {
    GitHubApiResult {
        data: None,
        etag: resp.etag,
        next_page: None,
        rate_limit: resp.rate_limit,
        not_modified: true,
    }
}

#[derive(Deserialize)]
struct RawRepoJson {
    full_name: String,
    description: Option<String>,
    private: bool,
    default_branch: String,
    html_url: String,
    open_issues_count: u32,
    stargazers_count: u32,
    forks_count: u32,
    updated_at: String,
}

#[derive(Deserialize)]
struct RawUserJson {
    login: String,
}

#[derive(Deserialize)]
struct RawBranchRefJson {
    #[serde(rename = "ref")]
    ref_name: String,
}

#[derive(Deserialize)]
struct RawPullJson {
    number: u64,
    title: String,
    state: String,
    draft: Option<bool>,
    user: Option<RawUserJson>,
    head: RawBranchRefJson,
    base: RawBranchRefJson,
    html_url: String,
    created_at: String,
    updated_at: String,
    #[serde(default)]
    merged_at: Option<String>,
}

#[derive(Deserialize)]
struct RawPullFileJson {
    filename: String,
    status: String,
    #[serde(default)]
    additions: u64,
    #[serde(default)]
    deletions: u64,
}

fn run_from_raw(r: RawWorkflowRunItemJson) -> GitHubWorkflowRun {
    GitHubWorkflowRun {
        id: r.id,
        name: r.name.unwrap_or_else(|| "Workflow".to_string()),
        display_title: r.display_title,
        status: r.status.unwrap_or_else(|| "unknown".to_string()),
        conclusion: r.conclusion,
        event: r.event,
        head_branch: r.head_branch,
        head_sha: r.head_sha,
        run_number: r.run_number,
        html_url: r.html_url,
        created_at: r.created_at,
        updated_at: r.updated_at,
    }
}

#[derive(Deserialize)]
struct RawWorkflowRunsJson {
    workflow_runs: Vec<RawWorkflowRunItemJson>,
}

#[derive(Deserialize)]
struct RawWorkflowRunItemJson {
    id: u64,
    name: Option<String>,
    display_title: Option<String>,
    status: Option<String>,
    conclusion: Option<String>,
    event: String,
    head_branch: Option<String>,
    head_sha: String,
    run_number: u64,
    html_url: String,
    created_at: String,
    updated_at: String,
}

#[derive(Deserialize)]
struct RawRunJobsJson {
    jobs: Vec<RawRunJobItemJson>,
}

#[derive(Deserialize)]
struct RawRunJobItemJson {
    id: u64,
    name: String,
    status: String,
    conclusion: Option<String>,
    started_at: Option<String>,
    completed_at: Option<String>,
    html_url: String,
    steps: Option<Vec<RawJobStepJson>>,
}

#[derive(Deserialize)]
struct RawJobStepJson {
    name: String,
    status: String,
    conclusion: Option<String>,
    number: u64,
}

#[derive(Deserialize)]
struct RawWorkflowsJson {
    workflows: Vec<RawWorkflowDefJson>,
}

#[derive(Deserialize)]
struct RawWorkflowDefJson {
    id: u64,
    name: String,
    path: String,
    state: String,
}

#[derive(Deserialize)]
struct RawEnvironmentsJson {
    environments: Option<Vec<RawEnvironmentItemJson>>,
}

#[derive(Deserialize)]
struct RawEnvironmentItemJson {
    id: u64,
    name: String,
    html_url: Option<String>,
    deployment_branch_policy: Option<RawBranchPolicyJson>,
    protection_rules: Option<Vec<RawProtectionRuleJson>>,
}

#[derive(Deserialize)]
struct RawBranchPolicyJson {
    protected_branches: Option<bool>,
}

#[derive(Deserialize)]
struct RawProtectionRuleJson {
    #[serde(rename = "type")]
    rule_type: Option<String>,
}

#[derive(Deserialize)]
struct RawDeploymentJson {
    id: u64,
    environment: String,
    #[serde(rename = "ref")]
    git_ref: String,
    task: String,
    creator: Option<RawUserJson>,
    created_at: String,
    updated_at: String,
}

/// Strictly allowlists POST endpoints to workflow dispatch and run rerun only.
pub fn validate_post_endpoint_allowlist(endpoint: &str) -> Result<(), AppError> {
    validate_endpoint_path(endpoint)?;
    let trimmed = endpoint.trim_start_matches('/');
    let parts: Vec<&str> = trimmed.split('/').collect();
    // Allowed:
    // repos/{owner}/{repo}/actions/workflows/{workflow_id}/dispatches
    // repos/{owner}/{repo}/actions/runs/{run_id}/rerun
    // repos/{owner}/{repo}/actions/runs/{run_id}/rerun-failed-jobs
    let is_dispatch = parts.len() == 7
        && parts[0] == "repos"
        && parts[3] == "actions"
        && parts[4] == "workflows"
        && parts[6] == "dispatches";
    let is_rerun = parts.len() == 7
        && parts[0] == "repos"
        && parts[3] == "actions"
        && parts[4] == "runs"
        && matches!(parts[6], "rerun" | "rerun-failed-jobs" | "cancel");
    if is_dispatch || is_rerun {
        Ok(())
    } else {
        Err(AppError::InvalidPath(format!(
            "GitHub POST endpoint is not allowlisted: {endpoint}"
        )))
    }
}

pub fn validate_repo_slug(slug: &str) -> Result<(), AppError> {
    let parts: Vec<&str> = slug.split('/').collect();
    if parts.len() != 2 {
        return Err(AppError::InvalidPath(format!(
            "Repository slug must be 'owner/repo': {slug}"
        )));
    }
    for part in parts {
        if part.is_empty()
            || part.starts_with('-')
            || part.contains("..")
            || !part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        {
            return Err(AppError::InvalidPath(format!(
                "Invalid repository slug segment in: {slug}"
            )));
        }
    }
    Ok(())
}

fn validate_endpoint_path(endpoint: &str) -> Result<(), AppError> {
    if !endpoint.starts_with('/')
        || endpoint.contains("..")
        || endpoint.contains('\n')
        || endpoint.contains('\r')
    {
        return Err(AppError::InvalidPath(format!(
            "Invalid GitHub API endpoint: {endpoint}"
        )));
    }
    Ok(())
}

pub fn parse_http_response(raw_with_headers: &str) -> Result<GitHubResponse, AppError> {
    let normalized = raw_with_headers.replace("\r\n", "\n");
    let (header_block, body) = match normalized.split_once("\n\n") {
        Some((h, b)) => (h, b.to_string()),
        None => (normalized.as_str(), String::new()),
    };

    let mut lines = header_block.lines();
    let status_line = lines.next().unwrap_or_default();
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| AppError::GitHubError {
            status: None,
            message: format!("Malformed HTTP status line: {status_line}"),
        })?;

    let mut etag = None;
    let mut next_link = None;
    let mut limit = None;
    let mut remaining = None;
    let mut reset_epoch = None;
    let mut retry_after_hdr = None;

    for line in lines {
        if let Some((name, val)) = line.split_once(':') {
            let lname = name.trim().to_ascii_lowercase();
            let v = val.trim();
            match lname.as_str() {
                "etag" => etag = Some(v.to_string()),
                "link" => next_link = extract_next_link(v),
                "x-ratelimit-limit" => limit = v.parse::<u32>().ok(),
                "x-ratelimit-remaining" => remaining = v.parse::<u32>().ok(),
                "x-ratelimit-reset" => reset_epoch = v.parse::<u64>().ok(),
                "retry-after" => retry_after_hdr = v.parse::<u64>().ok(),
                _ => {}
            }
        }
    }

    let rate_limit = RateLimitInfo {
        limit,
        remaining,
        reset_epoch,
    };

    if status == 304 {
        return Ok(GitHubResponse {
            status,
            etag,
            next_link,
            rate_limit,
            body,
            not_modified: true,
        });
    }

    if status >= 400 {
        let safe_body = redact_secrets(&body);
        if status == 401 {
            return Err(AppError::GitHubAuthRequired);
        }
        if status == 429 || (status == 403 && remaining == Some(0)) {
            let now_secs = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let retry_after_secs = retry_after_hdr
                .or_else(|| reset_epoch.map(|r| r.saturating_sub(now_secs)))
                .unwrap_or(60)
                .max(1);
            return Err(AppError::GitHubRateLimited { retry_after_secs });
        }
        let msg = if status == 403 {
            format!("GitHub permission denied: {safe_body}")
        } else {
            safe_body
        };
        return Err(AppError::GitHubError {
            status: Some(status),
            message: msg,
        });
    }

    Ok(GitHubResponse {
        status,
        etag,
        next_link,
        rate_limit,
        body,
        not_modified: false,
    })
}

fn extract_next_link(link_header: &str) -> Option<String> {
    for segment in link_header.split(',') {
        if segment.contains("rel=\"next\"") {
            if let (Some(s), Some(e)) = (segment.find('<'), segment.find('>')) {
                if e > s + 1 {
                    return Some(segment[s + 1..e].to_string());
                }
            }
        }
    }
    None
}

fn extract_page_param(url: &str) -> Option<u32> {
    let query = url.split_once('?')?.1;
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == "page" {
                return v.parse::<u32>().ok();
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MockTransport {
        response: String,
    }

    impl GitHubTransport for MockTransport {
        fn get_with_headers(
            &self,
            _endpoint: &str,
            _if_none_match: Option<&str>,
            _request_id: Option<&str>,
        ) -> Result<String, AppError> {
            Ok(self.response.clone())
        }

        fn post_json(
            &self,
            endpoint: &str,
            _body_json: Option<&str>,
            _request_id: Option<&str>,
        ) -> Result<String, AppError> {
            validate_post_endpoint_allowlist(endpoint)?;
            Ok(self.response.clone())
        }
    }

    #[test]
    fn parses_ok_pagination_and_etag_304() {
        let raw_ok = "HTTP/2.0 200 OK\r\nETag: \"abc123\"\r\nX-RateLimit-Limit: 5000\r\nX-RateLimit-Remaining: 4998\r\nX-RateLimit-Reset: 1700000000\r\nLink: <https://api.github.com/repos/rockyru/nostd/pulls?page=2>; rel=\"next\", <https://api.github.com/repos/rockyru/nostd/pulls?page=4>; rel=\"last\"\r\n\r\n[{\"number\":1}]";
        let client = GitHubClient::new(MockTransport {
            response: raw_ok.into(),
        });
        let resp = client
            .list_pulls_page("rockyru/nostd", 1, 30, None)
            .unwrap();
        assert_eq!(resp.status, 200);
        assert_eq!(resp.etag.as_deref(), Some("\"abc123\""));
        assert_eq!(
            resp.next_link.as_deref(),
            Some("https://api.github.com/repos/rockyru/nostd/pulls?page=2")
        );
        assert_eq!(
            extract_page_param(resp.next_link.as_deref().unwrap()),
            Some(2)
        );
        assert_eq!(resp.rate_limit.remaining, Some(4998));
        assert!(!resp.not_modified);

        let raw_304 =
            "HTTP/2.0 304 Not Modified\r\nETag: \"abc123\"\r\nX-RateLimit-Remaining: 4998\r\n\r\n";
        let client_304 = GitHubClient::new(MockTransport {
            response: raw_304.into(),
        });
        let cached = client_304
            .get_repo("rockyru/nostd", Some("\"abc123\""))
            .unwrap();
        assert_eq!(cached.status, 304);
        assert!(cached.not_modified);
    }

    #[test]
    fn maps_rate_limit_revoked_and_bad_slugs_cleanly() {
        let rate_403 = "HTTP/2.0 403 Forbidden\r\nX-RateLimit-Remaining: 0\r\nX-RateLimit-Reset: 1700000999\r\n\r\n{\"message\":\"API rate limit exceeded\"}";
        let err = GitHubClient::new(MockTransport {
            response: rate_403.into(),
        })
        .get_repo("rockyru/nostd", None)
        .unwrap_err();
        assert_eq!(err.code(), "GITHUB_RATE_LIMITED");

        let auth_401 = "HTTP/2.0 401 Unauthorized\r\n\r\n{\"message\":\"Bad credentials\"}";
        let err_401 = GitHubClient::new(MockTransport {
            response: auth_401.into(),
        })
        .get_repo("rockyru/nostd", None)
        .unwrap_err();
        assert_eq!(err_401.code(), "GITHUB_AUTH_REQUIRED");

        assert_eq!(
            validate_repo_slug("../evil").unwrap_err().code(),
            "INVALID_PATH"
        );
        assert_eq!(
            validate_repo_slug("-bad/repo").unwrap_err().code(),
            "INVALID_PATH"
        );
    }

    #[test]
    fn parses_merged_state_and_pull_files() {
        let merged_raw = "HTTP/2.0 200 OK\r\n\r\n[{\"number\":9,\"title\":\"Merged\",\"state\":\"closed\",\"draft\":false,\"user\":{\"login\":\"rockyru\"},\"head\":{\"ref\":\"feat/m\"},\"base\":{\"ref\":\"main\"},\"html_url\":\"https://github.com/rockyru/nostd/pull/9\",\"created_at\":\"2026-11-25T00:00:00Z\",\"updated_at\":\"2026-11-25T01:00:00Z\",\"merged_at\":\"2026-11-25T01:00:00Z\"}]";
        let pulls = GitHubClient::new(MockTransport {
            response: merged_raw.into(),
        })
        .list_pulls("rockyru/nostd", "all", 1, 25, None, None)
        .unwrap()
        .data
        .unwrap();
        assert_eq!(pulls[0].merged_at.as_deref(), Some("2026-11-25T01:00:00Z"));

        let files_raw = "HTTP/2.0 200 OK\r\n\r\n[{\"filename\":\"src/a.ts\",\"status\":\"modified\",\"additions\":4,\"deletions\":1,\"patch\":\"@@ secret-free patch\"}]";
        let files = GitHubClient::new(MockTransport {
            response: files_raw.into(),
        })
        .list_pull_files("rockyru/nostd", 9, None)
        .unwrap()
        .data
        .unwrap();
        assert_eq!(
            files,
            vec![GitHubPullFile {
                filename: "src/a.ts".into(),
                status: "modified".into(),
                additions: 4,
                deletions: 1,
            }]
        );

        let client = GitHubClient::new(MockTransport {
            response: files_raw.into(),
        });
        assert!(client.list_pull_files("../evil", 9, None).is_err());
        assert!(client.list_pull_files("rockyru/nostd", 0, None).is_err());
    }

    #[test]
    fn parses_typed_dtos_and_auth_status() {
        let pulls_raw = "HTTP/2.0 200 OK\r\nETag: \"p1\"\r\nLink: <https://api.github.com/repos/rockyru/nostd-dev/pulls?state=all&per_page=25&page=2>; rel=\"next\"\r\n\r\n[{\"number\":7,\"title\":\"Phase 2\",\"state\":\"closed\",\"draft\":false,\"user\":{\"login\":\"rockyru\"},\"head\":{\"ref\":\"feat/p2\"},\"base\":{\"ref\":\"main\"},\"html_url\":\"https://github.com/rockyru/nostd-dev/pull/7\",\"created_at\":\"2026-11-25T00:00:00Z\",\"updated_at\":\"2026-11-25T01:00:00Z\"}]";
        let client = GitHubClient::new(MockTransport {
            response: pulls_raw.into(),
        });
        let res = client
            .list_pulls("rockyru/nostd-dev", "all", 1, 25, None, None)
            .unwrap();
        assert_eq!(res.next_page, Some(2));
        let pulls = res.data.unwrap();
        assert_eq!(pulls.len(), 1);
        assert_eq!(pulls[0].number, 7);
        assert_eq!(pulls[0].author, "rockyru");
        assert_eq!(pulls[0].head_ref, "feat/p2");

        let auth_out = "github.com\n  ✓ Logged in to github.com account rockyru (keyring)\n  - Token scopes: 'gist', 'read:org', 'repo'\n";
        let auth = parse_gh_auth_status(auth_out, true);
        assert!(auth.authenticated);
        assert_eq!(auth.username.as_deref(), Some("rockyru"));
        assert_eq!(auth.scopes, vec!["gist", "read:org", "repo"]);
    }

    #[test]
    fn request_tracker_records_and_cancels_ids() {
        let tracker = GitHubRequestTracker::new();
        assert!(!tracker.is_canceled("req-1"));
        assert!(tracker.register("req-1", 999_999_999));
        tracker.unregister("req-1");

        // Pre-canceling prevents registration.
        assert!(!tracker.cancel("req-2"));
        assert!(tracker.is_canceled("req-2"));
        assert!(!tracker.register("req-2", 999_999_999));
    }

    #[test]
    fn post_allowlist_and_cicd_dtos_work_cleanly() {
        assert!(validate_post_endpoint_allowlist(
            "/repos/rockyru/nostd/actions/workflows/ci.yml/dispatches"
        )
        .is_ok());
        assert!(
            validate_post_endpoint_allowlist("/repos/rockyru/nostd/actions/runs/42/rerun").is_ok()
        );
        assert!(validate_post_endpoint_allowlist(
            "/repos/rockyru/nostd/actions/runs/42/rerun-failed-jobs"
        )
        .is_ok());
        assert!(validate_post_endpoint_allowlist("/repos/rockyru/nostd/pulls").is_err());
        assert!(validate_post_endpoint_allowlist("/repos/rockyru/nostd/deployments").is_err());

        let env_raw = "HTTP/2.0 200 OK\r\n\r\n{\"environments\":[{\"id\":1,\"name\":\"production\",\"html_url\":\"https://github.com/rockyru/nostd/deployments\",\"deployment_branch_policy\":{\"protected_branches\":true},\"protection_rules\":[{\"type\":\"required_reviewers\"}]}]}";
        let envs = GitHubClient::new(MockTransport {
            response: env_raw.into(),
        })
        .list_environments("rockyru/nostd", None)
        .unwrap()
        .data
        .unwrap();
        assert_eq!(envs.len(), 1);
        assert_eq!(envs[0].name, "production");
        assert!(envs[0].protected_branches);
        assert!(envs[0].has_reviewers);

        let dispatch_client = GitHubClient::new(MockTransport {
            response: "HTTP/2.0 204 No Content\r\n\r\n".into(),
        });
        assert!(dispatch_client
            .dispatch_workflow("rockyru/nostd", "ci.yml", "main", None, None)
            .is_ok());
        assert!(dispatch_client
            .rerun_workflow("rockyru/nostd", 42, true, None)
            .is_ok());
    }
}
