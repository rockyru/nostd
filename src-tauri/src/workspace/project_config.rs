use serde::{Deserialize, Serialize};

use crate::agents::review::RepoReviewPolicy;
use crate::agents::workflow::AgentWorkflowConfig;
use crate::error::AppError;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectEnvConfig {
    pub name: String,
    pub kind: String,
    pub server_ref: Option<String>,
    pub branch: Option<String>,
    pub workflow: Option<String>,
    pub health_url: Option<String>,
    pub approval_required: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectConfigSummary {
    pub schema_version: u32,
    pub project_name: String,
    pub repository: Option<String>,
    pub environments: Vec<ProjectEnvConfig>,
    pub untrusted_warnings: Vec<String>,
    #[serde(default)]
    pub agent_workflow: Option<AgentWorkflowConfig>,
    #[serde(default)]
    pub review_policy: Option<RepoReviewPolicy>,
}

/// Parses a repository-supplied `nostd.yaml` with strict safety validation.
/// Rejects raw credential fields and flags production environments without `approval_required: true`.
pub fn parse_project_config_yaml(content: &str) -> Result<ProjectConfigSummary, AppError> {
    let mut schema_version: u32 = 0;
    let mut project_name = String::new();
    let mut repository: Option<String> = None;
    let mut environments: Vec<ProjectEnvConfig> = Vec::new();
    let mut untrusted_warnings: Vec<String> = Vec::new();
    let mut agent_workflow: Option<AgentWorkflowConfig> = None;
    let mut review_policy: Option<RepoReviewPolicy> = None;
    let mut review_list = "";

    let mut section = "";
    let mut current_env: Option<usize> = None;

    for (idx, raw_line) in content.lines().enumerate() {
        let line_no = idx + 1;
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let lower = trimmed.to_ascii_lowercase();
        if lower.starts_with("password:")
            || lower.starts_with("private_key:")
            || lower.starts_with("api_key:")
            || lower.starts_with("token:")
            || lower.starts_with("secret:")
        {
            return Err(AppError::InvalidPath(format!(
                "Project config rejected at line {line_no}: raw credential fields are forbidden in nostd.yaml"
            )));
        }

        let indent = raw_line.len() - raw_line.trim_start().len();
        if indent == 0 {
            current_env = None;
            if let Some(rest) = trimmed.strip_prefix("schema_version:") {
                schema_version = rest.trim().parse::<u32>().unwrap_or(0);
                section = "";
            } else if trimmed == "project:" {
                section = "project";
            } else if trimmed == "environments:" {
                section = "environments";
            } else if trimmed == "agent_workflow:" {
                section = "agent_workflow";
                if agent_workflow.is_none() {
                    agent_workflow = Some(AgentWorkflowConfig::default());
                }
            } else if trimmed == "review:" {
                section = "review";
                review_policy.get_or_insert_with(RepoReviewPolicy::default);
            } else {
                section = "";
            }
            continue;
        }

        if section == "project" && indent == 2 {
            if let Some(v) = trimmed.strip_prefix("name:") {
                project_name = strip_quotes(v);
            } else if let Some(v) = trimmed.strip_prefix("repository:") {
                let val = strip_quotes(v);
                if !val.is_empty() {
                    repository = Some(val);
                }
            }
        } else if section == "environments" {
            if indent == 2 && trimmed.ends_with(':') {
                let env_name = trimmed.trim_end_matches(':').trim().to_string();
                environments.push(ProjectEnvConfig {
                    name: env_name.clone(),
                    kind: "local".to_string(),
                    server_ref: None,
                    branch: None,
                    workflow: None,
                    health_url: None,
                    approval_required: env_name.eq_ignore_ascii_case("production"),
                });
                current_env = Some(environments.len() - 1);
            } else if indent == 4 {
                if let Some(eidx) = current_env {
                    if let Some(v) = trimmed.strip_prefix("type:") {
                        environments[eidx].kind = strip_quotes(v);
                    } else if let Some(v) = trimmed.strip_prefix("server_ref:") {
                        environments[eidx].server_ref = Some(strip_quotes(v));
                    } else if let Some(v) = trimmed.strip_prefix("branch:") {
                        environments[eidx].branch = Some(strip_quotes(v));
                    } else if let Some(v) = trimmed.strip_prefix("workflow:") {
                        environments[eidx].workflow = Some(strip_quotes(v));
                    } else if let Some(v) = trimmed.strip_prefix("health_url:") {
                        environments[eidx].health_url = Some(strip_quotes(v));
                    } else if let Some(v) = trimmed.strip_prefix("approval_required:") {
                        environments[eidx].approval_required =
                            strip_quotes(v).eq_ignore_ascii_case("true");
                    }
                }
            }
        } else if section == "review" {
            let policy = review_policy.get_or_insert_with(RepoReviewPolicy::default);
            if indent == 2 {
                review_list = "";
                if let Some(v) = trimmed.strip_prefix("min_severity:") {
                    policy.min_severity = Some(strip_quotes(v));
                } else if let Some(v) = trimmed.strip_prefix("require_human_approval:") {
                    policy.require_human_approval = strip_quotes(v).eq_ignore_ascii_case("true");
                } else if trimmed == "exclude:" {
                    review_list = "exclude";
                }
            } else if review_list == "exclude" {
                if let Some(v) = trimmed.strip_prefix("- ") {
                    policy.exclude.push(strip_quotes(v));
                }
            }
        } else if section == "agent_workflow" && indent == 2 {
            let wf = agent_workflow.get_or_insert_with(AgentWorkflowConfig::default);
            if let Some(v) = trimmed.strip_prefix("enabled:") {
                wf.enabled = strip_quotes(v).eq_ignore_ascii_case("true");
            } else if let Some(v) = trimmed.strip_prefix("profile:") {
                wf.profile = strip_quotes(v);
            } else if let Some(v) = trimmed.strip_prefix("antigravity_prefer_orchestrator:") {
                wf.antigravity_prefer_orchestrator = strip_quotes(v).eq_ignore_ascii_case("true");
            } else if let Some(v) = trimmed.strip_prefix("antigravity_model_hint:") {
                wf.antigravity_model_hint = strip_quotes(v);
            } else if let Some(v) = trimmed.strip_prefix("claude_subagent_hints:") {
                wf.claude_subagent_hints = strip_quotes(v).eq_ignore_ascii_case("true");
            } else if let Some(v) = trimmed.strip_prefix("claude_fallback_model:") {
                let val = strip_quotes(v);
                wf.claude_fallback_model = if val.is_empty() || val.eq_ignore_ascii_case("none") {
                    None
                } else {
                    Some(val)
                };
            } else if let Some(v) = trimmed.strip_prefix("adaptive_effort:") {
                wf.adaptive_effort = strip_quotes(v).eq_ignore_ascii_case("true");
            } else if let Some(v) = trimmed.strip_prefix("http_max_history_messages:") {
                if let Ok(n) = strip_quotes(v).parse::<u16>() {
                    wf.http_max_history_messages = n;
                }
            } else if let Some(v) = trimmed.strip_prefix("http_concise_system_prompt:") {
                wf.http_concise_system_prompt = strip_quotes(v).eq_ignore_ascii_case("true");
            } else if let Some(v) = trimmed.strip_prefix("compact_suggest_pct:") {
                if let Ok(n) = strip_quotes(v).parse::<u8>() {
                    wf.compact_suggest_pct = n;
                }
            }
        }
    }

    if schema_version != 1 {
        return Err(AppError::InvalidPath(format!(
            "Unsupported or missing schema_version (expected 1, got {schema_version})"
        )));
    }
    if project_name.is_empty() {
        return Err(AppError::InvalidPath(
            "Project config missing project.name".into(),
        ));
    }

    for env in &environments {
        if env.name.eq_ignore_ascii_case("production") && !env.approval_required {
            untrusted_warnings.push(
                "Production environment sets approval_required: false; local production gate will still be enforced.".into(),
            );
        }
        if env.server_ref.is_some() {
            untrusted_warnings.push(format!(
                "Environment `{}` references server `{}` — verify trusted local server profile before connecting.",
                env.name,
                env.server_ref.as_deref().unwrap_or("")
            ));
        }
    }

    Ok(ProjectConfigSummary {
        schema_version,
        project_name,
        repository,
        environments,
        untrusted_warnings,
        agent_workflow: agent_workflow.map(|cfg| cfg.sanitized()),
        review_policy: review_policy.map(|p| p.sanitized()),
    })
}

pub fn export_sanitized_project_config(
    project_name: &str,
    repository: Option<&str>,
    environments: &[ProjectEnvConfig],
) -> String {
    export_sanitized_project_config_with_workflow(project_name, repository, environments, None)
}

pub fn export_sanitized_project_config_with_workflow(
    project_name: &str,
    repository: Option<&str>,
    environments: &[ProjectEnvConfig],
    workflow: Option<&AgentWorkflowConfig>,
) -> String {
    let mut out = String::new();
    out.push_str("schema_version: 1\n");
    out.push_str("project:\n");
    out.push_str(&format!("  name: \"{}\"\n", project_name.replace('"', "")));
    if let Some(repo) = repository {
        if !repo.trim().is_empty() {
            out.push_str(&format!(
                "  repository: \"{}\"\n",
                repo.trim().replace('"', "")
            ));
        }
    }
    out.push_str("environments:\n");
    if environments.is_empty() {
        out.push_str("  development:\n    type: local\n");
    } else {
        for env in environments {
            out.push_str(&format!("  {}:\n", env.name));
            out.push_str(&format!("    type: {}\n", env.kind));
            if let Some(sr) = &env.server_ref {
                out.push_str(&format!("    server_ref: {sr}\n"));
            }
            if let Some(br) = &env.branch {
                out.push_str(&format!("    branch: {br}\n"));
            }
            if let Some(wf) = &env.workflow {
                out.push_str(&format!("    workflow: {wf}\n"));
            }
            if let Some(url) = &env.health_url {
                out.push_str(&format!("    health_url: {url}\n"));
            }
            if env.approval_required {
                out.push_str("    approval_required: true\n");
            }
        }
    }
    if let Some(wf) = workflow {
        let safe = wf.sanitized();
        out.push_str("agent_workflow:\n");
        out.push_str(&format!("  enabled: {}\n", safe.enabled));
        out.push_str(&format!("  profile: \"{}\"\n", safe.profile));
        out.push_str(&format!(
            "  antigravity_prefer_orchestrator: {}\n",
            safe.antigravity_prefer_orchestrator
        ));
        out.push_str(&format!(
            "  antigravity_model_hint: \"{}\"\n",
            safe.antigravity_model_hint.replace('"', "")
        ));
        out.push_str(&format!(
            "  claude_subagent_hints: {}\n",
            safe.claude_subagent_hints
        ));
        if let Some(fb) = &safe.claude_fallback_model {
            out.push_str(&format!("  claude_fallback_model: \"{fb}\"\n"));
        }
        out.push_str(&format!("  adaptive_effort: {}\n", safe.adaptive_effort));
        out.push_str(&format!(
            "  http_max_history_messages: {}\n",
            safe.http_max_history_messages
        ));
        out.push_str(&format!(
            "  http_concise_system_prompt: {}\n",
            safe.http_concise_system_prompt
        ));
        out.push_str(&format!(
            "  compact_suggest_pct: {}\n",
            safe.compact_suggest_pct
        ));
    }
    out
}

fn strip_quotes(raw: &str) -> String {
    raw.trim().trim_matches('"').trim_matches('\'').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_project_yaml_and_flags_untrusted_server_refs() {
        let yaml = r#"
schema_version: 1
project:
  name: Demo App
  repository: rockyru/nostd
environments:
  development:
    type: local
  production:
    type: ssh
    server_ref: prod-host
    branch: main
    workflow: deploy.yml
    approval_required: false
"#;
        let parsed = parse_project_config_yaml(yaml).expect("parse ok");
        assert_eq!(parsed.project_name, "Demo App");
        assert_eq!(parsed.repository.as_deref(), Some("rockyru/nostd"));
        assert_eq!(parsed.environments.len(), 2);
        assert!(parsed.untrusted_warnings.len() >= 2);
        assert!(parsed.agent_workflow.is_none());
    }

    #[test]
    fn rejects_raw_credentials_in_project_yaml() {
        let yaml = "schema_version: 1\nproject:\n  name: Bad\n  token: ghp_secret\n";
        assert!(parse_project_config_yaml(yaml).is_err());

        let yaml_in_workflow =
            "schema_version: 1\nproject:\n  name: Bad\nagent_workflow:\n  api_key: sk-forbidden\n";
        assert!(parse_project_config_yaml(yaml_in_workflow).is_err());
    }

    #[test]
    fn exports_sanitized_yaml_roundtrip() {
        let exported = export_sanitized_project_config(
            "nostd",
            Some("rockyru/nostd"),
            &[ProjectEnvConfig {
                name: "staging".into(),
                kind: "ssh".into(),
                server_ref: Some("staging-1".into()),
                branch: Some("develop".into()),
                workflow: Some("deploy.yml".into()),
                health_url: None,
                approval_required: false,
            }],
        );
        let reparsed = parse_project_config_yaml(&exported).expect("roundtrip ok");
        assert_eq!(reparsed.project_name, "nostd");
        assert_eq!(reparsed.environments.len(), 1);
    }

    #[test]
    fn exports_and_parses_agent_workflow_section_roundtrip() {
        let wf = AgentWorkflowConfig {
            profile: "economy".into(),
            claude_fallback_model: Some("haiku".into()),
            http_max_history_messages: 12,
            compact_suggest_pct: 60,
            ..AgentWorkflowConfig::default()
        };
        let exported = export_sanitized_project_config_with_workflow(
            "nostd",
            Some("rockyru/nostd"),
            &[],
            Some(&wf),
        );
        let reparsed = parse_project_config_yaml(&exported).expect("workflow roundtrip");
        let parsed_wf = reparsed.agent_workflow.expect("agent_workflow present");
        assert_eq!(parsed_wf.profile, "economy");
        assert_eq!(parsed_wf.claude_fallback_model.as_deref(), Some("haiku"));
        assert_eq!(parsed_wf.http_max_history_messages, 12);
        assert_eq!(parsed_wf.compact_suggest_pct, 60);

        let legacy_yaml = exported.replace("profile: \"economy\"", "profile: \"max-savings\"");
        let reparsed_legacy =
            parse_project_config_yaml(&legacy_yaml).expect("legacy profile normalizes");
        assert_eq!(
            reparsed_legacy.agent_workflow.expect("workflow").profile,
            "economy"
        );
    }

    #[test]
    fn parses_review_policy_section() {
        let yaml = "schema_version: 1\nproject:\n  name: Demo\nreview:\n  min_severity: high\n  require_human_approval: true\n  exclude:\n    - \"docs/**\"\n    - '*.snap'\nagent_workflow:\n  enabled: true\n";
        let parsed = parse_project_config_yaml(yaml).expect("parse");
        let policy = parsed.review_policy.expect("review policy");
        assert_eq!(policy.min_severity.as_deref(), Some("high"));
        assert!(policy.require_human_approval);
        assert_eq!(
            policy.exclude,
            vec!["docs/**".to_string(), "*.snap".to_string()]
        );
        assert!(parsed.agent_workflow.is_some());

        let none =
            parse_project_config_yaml("schema_version: 1\nproject:\n  name: X\n").expect("parse");
        assert!(none.review_policy.is_none());
    }
}
