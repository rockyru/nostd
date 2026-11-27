use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::agents::redaction::redact_secrets;
use crate::error::AppError;

const DEFAULT_MAX_ATTACHMENT_BYTES: usize = 16 * 1024;
const HARD_MAX_ATTACHMENT_BYTES: usize = 32 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticAttachment {
    pub id: String,
    pub label: String,
    pub source_kind: String,
    pub sanitized_content: String,
    pub byte_len: usize,
    pub redacted_count: usize,
    pub truncated: bool,
    /// Log lines left out by the error-focused excerpt (0 = nothing dropped).
    #[serde(default)]
    pub omitted_lines: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProposedPatch {
    pub id: String,
    pub title: String,
    pub unified_diff: String,
    pub target_file_hint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProposedCommand {
    pub id: String,
    pub command: String,
    pub privileged: bool,
    pub requires_review: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProposedFixPlan {
    pub patches: Vec<ProposedPatch>,
    pub commands: Vec<ProposedCommand>,
}

pub fn sanitize_diagnostic_attachment(
    label: &str,
    source_kind: &str,
    raw_content: &str,
    max_bytes: Option<usize>,
) -> Result<DiagnosticAttachment, AppError> {
    let label_clean = label.trim();
    if label_clean.is_empty() || label_clean.len() > 120 {
        return Err(AppError::InvalidPath(
            "Diagnostic attachment label must be 1..120 characters".into(),
        ));
    }
    if !matches!(
        source_kind,
        "git_diff" | "infra_logs" | "job_logs" | "custom"
    ) {
        return Err(AppError::InvalidPath(format!(
            "Unsupported diagnostic sourceKind '{source_kind}'"
        )));
    }

    let default_limit = if source_kind == "job_logs" {
        HARD_MAX_ATTACHMENT_BYTES
    } else {
        DEFAULT_MAX_ATTACHMENT_BYTES
    };
    let limit = max_bytes
        .unwrap_or(default_limit)
        .clamp(512, HARD_MAX_ATTACHMENT_BYTES);

    // Redact the whole input first so excerpting can never split a secret
    // (e.g. a PEM block) and leak part of it.
    let mut sanitized = redact_secrets(raw_content);
    let mut omitted_lines = 0;
    if matches!(source_kind, "job_logs" | "infra_logs") {
        if source_kind == "job_logs" {
            sanitized = strip_actions_timestamps(&sanitized);
        }
        if sanitized.len() > limit {
            let (excerpt, omitted) = excerpt_log(&sanitized, limit);
            sanitized = excerpt;
            omitted_lines = omitted;
        }
    }

    let mut truncated = omitted_lines > 0;
    if sanitized.len() > limit {
        truncated = true;
        let mut end = limit;
        while end > 0 && !sanitized.is_char_boundary(end) {
            end -= 1;
        }
        sanitized.truncate(end);
        sanitized.push_str("\n... [TRUNCATED]");
    }

    let redacted_count = sanitized.matches("[REDACTED").count();
    let byte_len = sanitized.len();

    Ok(DiagnosticAttachment {
        id: Uuid::new_v4().to_string(),
        label: label_clean.to_string(),
        source_kind: source_kind.to_string(),
        sanitized_content: sanitized,
        byte_len,
        redacted_count,
        truncated,
        omitted_lines,
    })
}

/// GitHub Actions prefixes every line with `2024-01-01T00:00:00.0000000Z `.
fn strip_actions_timestamps(text: &str) -> String {
    text.lines()
        .map(|line| {
            let b = line.as_bytes();
            if b.len() > 20 && b[4] == b'-' && b[7] == b'-' && b[10] == b'T' {
                if let Some(z) = line[..line.len().min(36)].find("Z ") {
                    return &line[z + 2..];
                }
            }
            line
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn is_error_line(line: &str) -> bool {
    let l = line.to_ascii_lowercase();
    [
        "##[error]",
        "error",
        "failed",
        "failure",
        "panicked",
        "exception",
        "traceback",
        "fatal",
        "exit code",
        "assert",
    ]
    .iter()
    .any(|k| l.contains(k))
}

/// Keeps the end of the log plus context around error lines (latest errors
/// first) within `limit` bytes; returns the excerpt and the omitted line count.
fn excerpt_log(text: &str, limit: usize) -> (String, usize) {
    const TAIL: usize = 80;
    const BEFORE: usize = 8;
    const AFTER: usize = 4;
    const MAX_LINE: usize = 2000;

    let lines: Vec<&str> = text.lines().collect();
    let n = lines.len();
    let cost = |i: usize| lines[i].len().min(MAX_LINE) + 1;

    let mut priority: Vec<usize> = (n.saturating_sub(TAIL)..n).rev().collect();
    for i in (0..n).rev().filter(|&i| is_error_line(lines[i])) {
        priority.extend(i.saturating_sub(BEFORE)..(i + AFTER + 1).min(n));
    }

    let budget = limit.saturating_sub(400);
    let mut keep = vec![false; n];
    let mut used = 0;
    for i in priority {
        if keep[i] {
            continue;
        }
        let c = cost(i) + 40; // room for an omission marker
        if used + c > budget {
            continue;
        }
        keep[i] = true;
        used += c;
    }

    let mut out = String::new();
    let mut omitted = 0;
    let mut gap = 0;
    for (i, line) in lines.iter().enumerate() {
        if !keep[i] {
            gap += 1;
            continue;
        }
        if gap > 0 {
            out.push_str(&format!("... [{gap} lines omitted]\n"));
            omitted += gap;
            gap = 0;
        }
        if line.len() > MAX_LINE {
            let mut end = MAX_LINE;
            while !line.is_char_boundary(end) {
                end -= 1;
            }
            out.push_str(&line[..end]);
            out.push_str(" ...");
        } else {
            out.push_str(line);
        }
        out.push('\n');
    }
    if gap > 0 {
        out.push_str(&format!("... [{gap} lines omitted]\n"));
        omitted += gap;
    }
    (out, omitted)
}

pub fn build_diagnostic_prompt(
    user_question: &str,
    attachments: &[DiagnosticAttachment],
) -> Result<String, AppError> {
    let question = user_question.trim();
    if question.is_empty() {
        return Err(AppError::InvalidPath(
            "Diagnostic prompt question cannot be empty".into(),
        ));
    }

    let mut prompt = String::new();
    prompt.push_str("User-directed diagnostic request.\n");
    prompt.push_str("Constraints: Do NOT execute privileged actions automatically. ");
    prompt.push_str(
        "Propose human-reviewable unified diffs (```diff) and/or inspectable commands (```bash) only.\n\n",
    );
    prompt.push_str("Question:\n");
    prompt.push_str(question);
    prompt.push('\n');

    if !attachments.is_empty() {
        prompt.push_str("\nSanitized Attachments:\n");
        for (idx, att) in attachments.iter().enumerate() {
            // Attachments come back from the frontend: redact and bound them
            // again rather than trusting they are still sanitized.
            let mut content = redact_secrets(&att.sanitized_content);
            if content.len() > HARD_MAX_ATTACHMENT_BYTES {
                let mut end = HARD_MAX_ATTACHMENT_BYTES;
                while !content.is_char_boundary(end) {
                    end -= 1;
                }
                content.truncate(end);
                content.push_str("\n... [TRUNCATED]");
            }
            prompt.push_str(&format!(
                "\n--- Attachment {} [{}] ({}) ---\n{}\n",
                idx + 1,
                redact_secrets(&att.source_kind),
                redact_secrets(&att.label),
                content
            ));
        }
    }

    Ok(prompt)
}

pub fn parse_proposed_fixes(agent_output: &str) -> ProposedFixPlan {
    let mut patches = Vec::new();
    let mut commands = Vec::new();

    let mut lines = agent_output.lines();
    while let Some(line) = lines.next() {
        let trimmed = line.trim();
        if let Some(lang) = trimmed.strip_prefix("```") {
            let lang_norm = lang.trim().to_ascii_lowercase();
            let mut body = Vec::new();
            for inner in lines.by_ref() {
                if inner.trim() == "```" {
                    break;
                }
                body.push(inner);
            }
            let content = body.join("\n").trim().to_string();
            if content.is_empty() {
                continue;
            }

            if matches!(lang_norm.as_str(), "diff" | "patch") {
                let target_file_hint = extract_diff_target_hint(&content);
                patches.push(ProposedPatch {
                    id: Uuid::new_v4().to_string(),
                    title: target_file_hint
                        .clone()
                        .unwrap_or_else(|| format!("Proposed Patch #{}", patches.len() + 1)),
                    unified_diff: content,
                    target_file_hint,
                });
            } else if matches!(lang_norm.as_str(), "bash" | "sh" | "zsh" | "shell") {
                let privileged = is_privileged_command(&content);
                commands.push(ProposedCommand {
                    id: Uuid::new_v4().to_string(),
                    command: content,
                    privileged,
                    requires_review: true,
                });
            }
        }
    }

    ProposedFixPlan { patches, commands }
}

fn extract_diff_target_hint(diff: &str) -> Option<String> {
    for line in diff.lines() {
        if let Some(rest) = line.strip_prefix("+++ ") {
            let clean = rest.trim().trim_start_matches("b/");
            if !clean.is_empty() && clean != "/dev/null" {
                return Some(clean.to_string());
            }
        }
    }
    None
}

fn is_privileged_command(cmd: &str) -> bool {
    let lower = cmd.to_ascii_lowercase();
    [
        "sudo ",
        "systemctl ",
        "docker rm",
        "docker stop",
        "ufw ",
        "firewall-cmd",
        "certbot ",
        "nginx -s",
        "rm -",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_secrets_credential_urls_and_bounds_size() {
        let sk_prefix = ["sk", "-"].concat();
        let sk_tok = format!("{sk_prefix}1234567890abcdef123456");
        let raw = format!(
            "Authorization: Bearer super-secret-jwt\n\
             DATABASE_URL=postgres://appuser:topsecretpass@db.internal:5432/prod\n\
             OPENAI_KEY={sk_tok}\n"
        );
        let att = sanitize_diagnostic_attachment("nginx-env", "infra_logs", &raw, Some(1024))
            .expect("sanitized");
        assert!(!att.sanitized_content.contains("super-secret-jwt"));
        assert!(!att.sanitized_content.contains("topsecretpass"));
        assert!(!att.sanitized_content.contains(&sk_tok[..13]));
        assert!(att.redacted_count >= 3);
        assert!(!att.truncated);

        let long = "a".repeat(2000);
        let bounded =
            sanitize_diagnostic_attachment("big-log", "custom", &long, Some(512)).expect("bounded");
        assert!(bounded.truncated);
        assert!(bounded.sanitized_content.ends_with("[TRUNCATED]"));
    }

    #[test]
    fn extracts_human_reviewed_diffs_and_flags_privileged_commands() {
        let output = "Here is a fix:\n```diff\n--- a/nginx.conf\n+++ b/nginx.conf\n@@ -1 +1 @@\n-worker_processes 1;\n+worker_processes auto;\n```\nAnd inspect/reload:\n```bash\nsudo systemctl reload nginx\n```";
        let plan = parse_proposed_fixes(output);
        assert_eq!(plan.patches.len(), 1);
        assert_eq!(
            plan.patches[0].target_file_hint.as_deref(),
            Some("nginx.conf")
        );
        assert_eq!(plan.commands.len(), 1);
        assert!(plan.commands[0].privileged);
        assert!(plan.commands[0].requires_review);
    }

    #[test]
    fn job_log_excerpt_keeps_errors_and_tail_drops_setup_and_timestamps() {
        let mut lines = Vec::new();
        for i in 0..3000 {
            lines.push(format!(
                "2026-11-27T10:00:00.1234567Z setup step {i} downloading dependency cache chunk"
            ));
            if i == 1500 {
                lines.push(
                    "2026-11-27T10:00:01.0000000Z ##[error]src/lib.rs:42: mismatched types"
                        .to_string(),
                );
            }
        }
        lines.push(
            "2026-11-27T10:00:09.0000000Z ##[error]Process completed with exit code 101.".into(),
        );
        let raw = lines.join("\n");
        assert!(raw.len() > 200_000);

        let att = sanitize_diagnostic_attachment("ci", "job_logs", &raw, None).expect("ok");
        let c = &att.sanitized_content;
        assert!(
            att.byte_len <= HARD_MAX_ATTACHMENT_BYTES + 32,
            "{}",
            att.byte_len
        );
        assert!(c.contains("##[error]src/lib.rs:42: mismatched types"));
        assert!(c.contains("Process completed with exit code 101."));
        assert!(
            c.contains("setup step 1499 "),
            "context before the error is kept"
        );
        assert!(
            !c.contains("setup step 10 "),
            "early setup noise is dropped"
        );
        assert!(!c.contains("2026-11-27T10:00"), "timestamps stripped");
        assert!(c.contains("lines omitted]"));
        assert!(att.truncated);
        assert!(att.omitted_lines > 2000);
    }

    #[test]
    fn redacts_before_excerpting_and_again_when_building_prompt() {
        let pem = format!(
            "{}RSA PRIVATE KEY-----\n{}\n{}RSA PRIVATE KEY-----",
            "-----BEGIN ",
            "QUJDREVGR0hJSktMTU5PUA==\n".repeat(400),
            "-----END "
        );
        let raw = format!("{pem}\n##[error]boom\n");
        let att = sanitize_diagnostic_attachment("ci", "job_logs", &raw, Some(1024)).expect("ok");
        assert!(!att.sanitized_content.contains("QUJDREVGR0hJSktMTU5PUA"));
        assert!(att.sanitized_content.contains("##[error]boom"));

        let mut tampered = att.clone();
        let tok = ["ghp", "_1234567890abcdef1234"].concat();
        tampered.sanitized_content = format!("leaked {tok}");
        let prompt = build_diagnostic_prompt("why?", &[tampered]).expect("prompt");
        assert!(!prompt.contains(&tok));
        assert!(prompt.contains("[REDACTED_TOKEN]"));
    }
}
