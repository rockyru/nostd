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

    let limit = max_bytes
        .unwrap_or(DEFAULT_MAX_ATTACHMENT_BYTES)
        .clamp(512, HARD_MAX_ATTACHMENT_BYTES);

    let mut sanitized = redact_secrets(raw_content);
    sanitized = redact_credential_urls(&sanitized);

    let mut truncated = false;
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
    })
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
            prompt.push_str(&format!(
                "\n--- Attachment {} [{}] ({}) ---\n{}\n",
                idx + 1,
                att.source_kind,
                att.label,
                att.sanitized_content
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

fn redact_credential_urls(input: &str) -> String {
    let mut out = input.to_string();
    for scheme in [
        "postgres://",
        "postgresql://",
        "mysql://",
        "redis://",
        "amqp://",
    ] {
        let mut search_from = 0;
        while let Some(rel) = out[search_from..].find(scheme) {
            let after_scheme = search_from + rel + scheme.len();
            let rest = &out[after_scheme..];
            let end_token = rest
                .find(|c: char| c.is_ascii_whitespace() || matches!(c, '"' | '\'' | ')'))
                .unwrap_or(rest.len());
            let token = &rest[..end_token];
            if let Some(at_pos) = token.find('@') {
                let userinfo = &token[..at_pos];
                if let Some(colon_pos) = userinfo.find(':') {
                    let pass_start = after_scheme + colon_pos + 1;
                    let pass_end = after_scheme + at_pos;
                    out.replace_range(pass_start..pass_end, "[REDACTED]");
                    search_from = after_scheme + colon_pos + 1 + "[REDACTED]".len();
                    continue;
                }
            }
            search_from = after_scheme;
        }
    }
    out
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
}
