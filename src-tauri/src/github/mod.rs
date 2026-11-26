use std::process::Command;

use serde::Serialize;

use crate::agents::redaction::redact_secrets;
use crate::error::AppError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitHubMethod {
    Get,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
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

pub trait GitHubTransport {
    fn get_with_headers(
        &self,
        endpoint: &str,
        if_none_match: Option<&str>,
    ) -> Result<String, AppError>;
}

pub struct GhCliReadOnlyTransport;

impl GitHubTransport for GhCliReadOnlyTransport {
    fn get_with_headers(
        &self,
        endpoint: &str,
        if_none_match: Option<&str>,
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

        let output =
            Command::new("gh")
                .args(&args)
                .output()
                .map_err(|e| AppError::GitHubError {
                    status: None,
                    message: format!("Failed to invoke gh CLI: {e}"),
                })?;

        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        if !stdout.is_empty() {
            return Ok(stdout);
        }
        let stderr = redact_secrets(&String::from_utf8_lossy(&output.stderr));
        Err(AppError::GitHubError {
            status: None,
            message: stderr,
        })
    }
}

pub struct GitHubClient<T: GitHubTransport> {
    transport: T,
}

impl<T: GitHubTransport> GitHubClient<T> {
    pub fn new(transport: T) -> Self {
        Self { transport }
    }

    pub fn get_repo(
        &self,
        slug: &str,
        if_none_match: Option<&str>,
    ) -> Result<GitHubResponse, AppError> {
        validate_repo_slug(slug)?;
        let raw = self
            .transport
            .get_with_headers(&format!("/repos/{slug}"), if_none_match)?;
        parse_http_response(&raw)
    }

    pub fn list_pulls_page(
        &self,
        slug: &str,
        page: u32,
        per_page: u8,
        if_none_match: Option<&str>,
    ) -> Result<GitHubResponse, AppError> {
        validate_repo_slug(slug)?;
        let safe_page = page.max(1);
        let safe_per_page = per_page.clamp(1, 100);
        let endpoint =
            format!("/repos/{slug}/pulls?state=all&per_page={safe_per_page}&page={safe_page}");
        let raw = self.transport.get_with_headers(&endpoint, if_none_match)?;
        parse_http_response(&raw)
    }

    pub fn list_workflow_runs_page(
        &self,
        slug: &str,
        page: u32,
        per_page: u8,
        if_none_match: Option<&str>,
    ) -> Result<GitHubResponse, AppError> {
        validate_repo_slug(slug)?;
        let safe_page = page.max(1);
        let safe_per_page = per_page.clamp(1, 100);
        let endpoint =
            format!("/repos/{slug}/actions/runs?per_page={safe_per_page}&page={safe_page}");
        let raw = self.transport.get_with_headers(&endpoint, if_none_match)?;
        parse_http_response(&raw)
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
        let msg = if status == 401 {
            format!("GitHub authentication failed or token revoked: {safe_body}")
        } else if status == 429 || (status == 403 && remaining == Some(0)) {
            format!(
                "GitHub rate limit exhausted (reset {:?}): {safe_body}",
                reset_epoch
            )
        } else if status == 403 {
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
        ) -> Result<String, AppError> {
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
        assert_eq!(err.code(), "GITHUB_ERROR");
        assert!(err.to_string().contains("rate limit exhausted"));

        let auth_401 = "HTTP/2.0 401 Unauthorized\r\n\r\n{\"message\":\"Bad credentials\"}";
        let err_401 = GitHubClient::new(MockTransport {
            response: auth_401.into(),
        })
        .get_repo("rockyru/nostd", None)
        .unwrap_err();
        assert!(err_401.to_string().contains("token revoked"));

        assert_eq!(
            validate_repo_slug("../evil").unwrap_err().code(),
            "INVALID_PATH"
        );
        assert_eq!(
            validate_repo_slug("-bad/repo").unwrap_err().code(),
            "INVALID_PATH"
        );
    }
}
