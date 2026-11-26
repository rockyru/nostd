use serde::{Deserialize, Serialize};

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
}

/// Parses a repository-supplied `nostd.yaml` with strict safety validation.
/// Rejects raw credential fields and flags production environments without `approval_required: true`.
pub fn parse_project_config_yaml(content: &str) -> Result<ProjectConfigSummary, AppError> {
    let mut schema_version: u32 = 0;
    let mut project_name = String::new();
    let mut repository: Option<String> = None;
    let mut environments: Vec<ProjectEnvConfig> = Vec::new();
    let mut untrusted_warnings: Vec<String> = Vec::new();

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
    })
}

pub fn export_sanitized_project_config(
    project_name: &str,
    repository: Option<&str>,
    environments: &[ProjectEnvConfig],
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
    }

    #[test]
    fn rejects_raw_credentials_in_project_yaml() {
        let yaml = "schema_version: 1\nproject:\n  name: Bad\n  token: ghp_secret\n";
        assert!(parse_project_config_yaml(yaml).is_err());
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
}
