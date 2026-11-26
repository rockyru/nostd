use serde::{Deserialize, Serialize};

use crate::error::AppError;

pub const INFRA_READONLY_SNAPSHOT_CMD: &str =
    "printf '__NOSTD_SYSTEMD__\\n'; \
     (systemctl list-units --type=service --all --no-pager --plain --no-legend 2>/dev/null | head -n 60 || true); \
     printf '__NOSTD_NGINX__\\n'; \
     if command -v nginx >/dev/null 2>&1; then \
       nginx -v 2>&1 || true; \
       nginx -t 2>&1 || true; \
       ls -1 /etc/nginx/sites-enabled 2>/dev/null || true; \
     else \
       echo '__NOT_INSTALLED__'; \
     fi; \
     printf '__NOSTD_SSL__\\n'; \
     (certbot certificates 2>/dev/null | head -n 80 || true); \
     printf '__NOSTD_DOCKER__\\n'; \
     (docker ps -a --format '{{.ID}}\\t{{.Names}}\\t{{.Image}}\\t{{.State}}\\t{{.Status}}\\t{{.Ports}}' 2>/dev/null | head -n 60 || true); \
     printf '__NOSTD_CRON__\\n'; \
     (crontab -l 2>/dev/null | grep -v '^#' | grep -v '^$' | head -n 40 || true); \
     printf '__NOSTD_DB__\\n'; \
     (command -v psql >/dev/null 2>&1 && echo \"postgres:$(psql --version 2>/dev/null | head -n 1)\" || true); \
     (command -v mysql >/dev/null 2>&1 && echo \"mysql:$(mysql --version 2>/dev/null | head -n 1)\" || true); \
     (command -v redis-server >/dev/null 2>&1 && echo \"redis:$(redis-server --version 2>/dev/null | head -n 1)\" || true); \
     (command -v sqlite3 >/dev/null 2>&1 && echo \"sqlite:$(sqlite3 --version 2>/dev/null | head -n 1)\" || true); \
     printf '__NOSTD_FIREWALL__\\n'; \
     if command -v ufw >/dev/null 2>&1; then \
       echo 'backend:ufw'; \
       (ufw status numbered 2>/dev/null | head -n 40 || sudo -n ufw status numbered 2>/dev/null | head -n 40 || echo 'status:permission_required'); \
     elif command -v firewall-cmd >/dev/null 2>&1; then \
       echo 'backend:firewalld'; \
       (firewall-cmd --list-all 2>/dev/null | head -n 40 || echo 'status:permission_required'); \
     else \
       echo 'backend:none'; \
     fi";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SystemdUnit {
    pub unit: String,
    pub load: String,
    pub active: String,
    pub sub: String,
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NginxStatus {
    pub installed: bool,
    pub version: Option<String>,
    pub config_valid: bool,
    pub test_output: String,
    pub enabled_sites: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SslCertInfo {
    pub cert_name: String,
    pub domains: String,
    pub expiry: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DockerContainer {
    pub id: String,
    pub name: String,
    pub image: String,
    pub state: String,
    pub status: String,
    pub ports: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CronJob {
    pub schedule: String,
    pub command: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseStatus {
    pub engine: String,
    pub version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FirewallStatus {
    pub backend: String,
    pub active: bool,
    pub rules: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct InfraSnapshot {
    pub server_id: String,
    pub systemd: Vec<SystemdUnit>,
    pub nginx: NginxStatus,
    pub ssl_certs: Vec<SslCertInfo>,
    pub docker: Vec<DockerContainer>,
    pub cron_jobs: Vec<CronJob>,
    pub databases: Vec<DatabaseStatus>,
    pub firewall: FirewallStatus,
    pub observed_at_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct InfraActionRequest {
    pub server_id: String,
    pub category: String,
    pub action: String,
    pub target: String,
    pub approved_by_user: bool,
    pub production_confirmed: bool,
    pub destructive_confirmed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct InfraActionOutcome {
    pub category: String,
    pub action: String,
    pub target: String,
    pub backup_path: Option<String>,
    pub output: String,
    pub status: String,
}

pub fn validate_unit_name(unit: &str) -> Result<&str, AppError> {
    let trimmed = unit.trim();
    if trimmed.is_empty() || trimmed.len() > 128 || trimmed.starts_with('-') {
        return Err(AppError::InvalidPath("Invalid systemd unit name".into()));
    }
    if !trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'@'))
    {
        return Err(AppError::InvalidPath(format!(
            "Unsafe characters in unit name '{trimmed}'"
        )));
    }
    Ok(trimmed)
}

pub fn validate_container_id(id: &str) -> Result<&str, AppError> {
    let trimmed = id.trim();
    if trimmed.is_empty() || trimmed.len() > 128 || trimmed.starts_with('-') {
        return Err(AppError::InvalidPath("Invalid container ID or name".into()));
    }
    if !trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
    {
        return Err(AppError::InvalidPath(format!(
            "Unsafe characters in container ID '{trimmed}'"
        )));
    }
    Ok(trimmed)
}

pub fn validate_firewall_port_rule(rule: &str) -> Result<&str, AppError> {
    let trimmed = rule.trim();
    if trimmed.is_empty() || trimmed.len() > 16 {
        return Err(AppError::InvalidPath("Invalid firewall port rule".into()));
    }
    let (port_str, proto) = match trimmed.split_once('/') {
        Some((p, pr)) => (p, Some(pr)),
        None => (trimmed, None),
    };
    let port: u16 = port_str
        .parse()
        .map_err(|_| AppError::InvalidPath("Firewall port must be 1..65535".into()))?;
    if port == 0 {
        return Err(AppError::InvalidPath("Firewall port must be >= 1".into()));
    }
    if let Some(p) = proto {
        if !matches!(p, "tcp" | "udp") {
            return Err(AppError::InvalidPath(
                "Firewall protocol must be tcp or udp".into(),
            ));
        }
    }
    Ok(trimmed)
}

pub fn build_readonly_logs_command(
    kind: &str,
    target: &str,
    lines: usize,
) -> Result<String, AppError> {
    let bounded = lines.clamp(10, 400);
    match kind {
        "systemd" => {
            let unit = validate_unit_name(target)?;
            Ok(format!(
                "journalctl -u {unit} -n {bounded} --no-pager 2>&1 || true"
            ))
        }
        "docker" => {
            let cid = validate_container_id(target)?;
            Ok(format!("docker logs --tail {bounded} {cid} 2>&1 || true"))
        }
        _ => Err(AppError::InvalidPath(format!(
            "Unsupported log source '{kind}'"
        ))),
    }
}

pub fn build_guarded_infra_command(
    req: &InfraActionRequest,
    environment: &str,
    timestamp_secs: u64,
) -> Result<(String, Option<String>, bool), AppError> {
    if !req.approved_by_user {
        return Err(AppError::SshError(
            "Operation-specific approval is required before executing infrastructure actions"
                .into(),
        ));
    }

    if environment.eq_ignore_ascii_case("production") && !req.production_confirmed {
        return Err(AppError::SshError(
            "Explicit production confirmation is required before modifying production infrastructure"
                .into(),
        ));
    }

    let is_destructive = matches!(
        (req.category.as_str(), req.action.as_str()),
        ("systemd", "stop") | ("docker", "stop" | "remove") | ("firewall", "deny")
    );
    if is_destructive && !req.destructive_confirmed {
        return Err(AppError::SshError(
            "Destructive infrastructure action requires explicit destructive confirmation".into(),
        ));
    }

    match (req.category.as_str(), req.action.as_str()) {
        ("systemd", "start" | "restart" | "stop") => {
            let unit = validate_unit_name(&req.target)?;
            let action = req.action.as_str();
            let cmd = format!("sudo -n systemctl {action} {unit}");
            Ok((cmd, None, is_destructive))
        }
        ("nginx", "validate_reload") => {
            let backup_path = format!("/etc/nginx/nginx.conf.bak.{timestamp_secs}");
            let cmd = format!(
                "sudo -n cp -a /etc/nginx/nginx.conf {backup_path} && sudo -n nginx -t && sudo -n systemctl reload nginx"
            );
            Ok((cmd, Some(backup_path), false))
        }
        ("ssl", "renew_dry_run") => {
            let cmd = "sudo -n certbot renew --dry-run".to_string();
            Ok((cmd, None, false))
        }
        ("ssl", "renew") => {
            let cmd = "sudo -n certbot renew".to_string();
            Ok((cmd, None, false))
        }
        ("docker", "start" | "restart" | "stop") => {
            let cid = validate_container_id(&req.target)?;
            let action = req.action.as_str();
            let cmd = format!("docker {action} {cid}");
            Ok((cmd, None, is_destructive))
        }
        ("docker", "remove") => {
            let cid = validate_container_id(&req.target)?;
            let cmd = format!("docker rm -f {cid}");
            Ok((cmd, None, true))
        }
        ("firewall", "allow" | "deny") => {
            let rule = validate_firewall_port_rule(&req.target)?;
            let backup_path = format!("/tmp/ufw-rules.bak.{timestamp_secs}");
            let action = req.action.as_str();
            let cmd = format!(
                "(sudo -n ufw status numbered > {backup_path} 2>/dev/null || true) && sudo -n ufw {action} {rule}"
            );
            Ok((cmd, Some(backup_path), is_destructive))
        }
        _ => Err(AppError::InvalidPath(format!(
            "Unsupported infrastructure operation '{}:{}'",
            req.category, req.action
        ))),
    }
}

pub fn parse_infra_snapshot(
    server_id: &str,
    raw: &str,
    observed_at_ms: u64,
) -> Result<InfraSnapshot, AppError> {
    let systemd_sec = extract_section(raw, "__NOSTD_SYSTEMD__", "__NOSTD_NGINX__")?;
    let nginx_sec = extract_section(raw, "__NOSTD_NGINX__", "__NOSTD_SSL__")?;
    let ssl_sec = extract_section(raw, "__NOSTD_SSL__", "__NOSTD_DOCKER__")?;
    let docker_sec = extract_section(raw, "__NOSTD_DOCKER__", "__NOSTD_CRON__")?;
    let cron_sec = extract_section(raw, "__NOSTD_CRON__", "__NOSTD_DB__")?;
    let db_sec = extract_section(raw, "__NOSTD_DB__", "__NOSTD_FIREWALL__")?;
    let fw_sec = extract_tail_section(raw, "__NOSTD_FIREWALL__")?;

    Ok(InfraSnapshot {
        server_id: server_id.to_string(),
        systemd: parse_systemd_units(systemd_sec),
        nginx: parse_nginx_status(nginx_sec),
        ssl_certs: parse_ssl_certs(ssl_sec),
        docker: parse_docker_containers(docker_sec),
        cron_jobs: parse_cron_jobs(cron_sec),
        databases: parse_databases(db_sec),
        firewall: parse_firewall(fw_sec),
        observed_at_ms,
    })
}

fn extract_section<'a>(raw: &'a str, start: &str, end: &str) -> Result<&'a str, AppError> {
    let s = raw
        .find(start)
        .map(|i| i + start.len())
        .ok_or_else(|| AppError::SshError(format!("Missing infra marker {start}")))?;
    let e = raw[s..]
        .find(end)
        .map(|rel| s + rel)
        .ok_or_else(|| AppError::SshError(format!("Missing infra marker {end}")))?;
    Ok(raw[s..e].trim())
}

fn extract_tail_section<'a>(raw: &'a str, start: &str) -> Result<&'a str, AppError> {
    let s = raw
        .find(start)
        .map(|i| i + start.len())
        .ok_or_else(|| AppError::SshError(format!("Missing infra marker {start}")))?;
    Ok(raw[s..].trim())
}

fn parse_systemd_units(sec: &str) -> Vec<SystemdUnit> {
    sec.lines()
        .filter_map(|line| {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                return None;
            }
            let parts: Vec<&str> = trimmed.split_whitespace().collect();
            if parts.len() < 4 {
                return None;
            }
            Some(SystemdUnit {
                unit: parts[0].to_string(),
                load: parts[1].to_string(),
                active: parts[2].to_string(),
                sub: parts[3].to_string(),
                description: parts[4..].join(" "),
            })
        })
        .collect()
}

fn parse_nginx_status(sec: &str) -> NginxStatus {
    if sec.trim() == "__NOT_INSTALLED__" || sec.trim().is_empty() {
        return NginxStatus {
            installed: false,
            version: None,
            config_valid: false,
            test_output: String::new(),
            enabled_sites: Vec::new(),
        };
    }
    let mut version = None;
    let mut test_lines = Vec::new();
    let mut sites = Vec::new();
    for line in sec.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if line.starts_with("nginx version:") {
            version = Some(line.trim_start_matches("nginx version:").trim().to_string());
        } else if line.starts_with("nginx:") {
            test_lines.push(line.to_string());
        } else {
            sites.push(line.to_string());
        }
    }
    let test_output = test_lines.join("\n");
    let config_valid =
        test_output.contains("syntax is ok") && test_output.contains("test is successful");
    NginxStatus {
        installed: true,
        version,
        config_valid,
        test_output,
        enabled_sites: sites,
    }
}

fn parse_ssl_certs(sec: &str) -> Vec<SslCertInfo> {
    let mut certs = Vec::new();
    let mut current_name: Option<String> = None;
    let mut current_domains = String::new();
    let mut current_expiry = String::new();

    for line in sec.lines().map(str::trim) {
        if let Some(rest) = line.strip_prefix("Certificate Name:") {
            if let Some(name) = current_name.take() {
                certs.push(SslCertInfo {
                    cert_name: name,
                    domains: std::mem::take(&mut current_domains),
                    expiry: std::mem::take(&mut current_expiry),
                });
            }
            current_name = Some(rest.trim().to_string());
        } else if let Some(rest) = line.strip_prefix("Domains:") {
            current_domains = rest.trim().to_string();
        } else if let Some(rest) = line.strip_prefix("Expiry Date:") {
            current_expiry = rest.trim().to_string();
        }
    }
    if let Some(name) = current_name {
        certs.push(SslCertInfo {
            cert_name: name,
            domains: current_domains,
            expiry: current_expiry,
        });
    }
    certs
}

fn parse_docker_containers(sec: &str) -> Vec<DockerContainer> {
    sec.lines()
        .filter_map(|line| {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                return None;
            }
            let cols: Vec<&str> = trimmed.split('\t').collect();
            if cols.len() < 5 {
                return None;
            }
            Some(DockerContainer {
                id: cols[0].to_string(),
                name: cols[1].to_string(),
                image: cols[2].to_string(),
                state: cols[3].to_string(),
                status: cols[4].to_string(),
                ports: cols.get(5).copied().unwrap_or("").to_string(),
            })
        })
        .collect()
}

fn parse_cron_jobs(sec: &str) -> Vec<CronJob> {
    sec.lines()
        .filter_map(|line| {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                return None;
            }
            let parts: Vec<&str> = trimmed.split_whitespace().collect();
            if parts.len() < 6 {
                return None;
            }
            Some(CronJob {
                schedule: parts[..5].join(" "),
                command: parts[5..].join(" "),
            })
        })
        .collect()
}

fn parse_databases(sec: &str) -> Vec<DatabaseStatus> {
    sec.lines()
        .filter_map(|line| {
            let (engine, version) = line.trim().split_once(':')?;
            Some(DatabaseStatus {
                engine: engine.trim().to_string(),
                version: version.trim().to_string(),
            })
        })
        .collect()
}

fn parse_firewall(sec: &str) -> FirewallStatus {
    let mut backend = "none".to_string();
    let mut active = false;
    let mut rules = Vec::new();
    for line in sec.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(rest) = line.strip_prefix("backend:") {
            backend = rest.trim().to_string();
        } else {
            if line.contains("Status: active") || line.contains("(active)") {
                active = true;
            }
            rules.push(line.to_string());
        }
    }
    FirewallStatus {
        backend,
        active,
        rules,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_hostile_infra_inputs() {
        assert!(validate_unit_name("nginx;rm -rf /").is_err());
        assert!(validate_unit_name("--all").is_err());
        assert!(validate_unit_name("nginx.service").is_ok());

        assert!(validate_container_id("abc$(id)").is_err());
        assert!(validate_container_id("-f").is_err());
        assert!(validate_container_id("api-worker_1").is_ok());

        assert!(validate_firewall_port_rule("80;id").is_err());
        assert!(validate_firewall_port_rule("0/tcp").is_err());
        assert!(validate_firewall_port_rule("443/tcp").is_ok());
    }

    #[test]
    fn enforces_approval_production_and_destructive_gates() {
        let base_req = InfraActionRequest {
            server_id: "srv-1".into(),
            category: "docker".into(),
            action: "remove".into(),
            target: "web-1".into(),
            approved_by_user: false,
            production_confirmed: false,
            destructive_confirmed: false,
        };

        assert!(build_guarded_infra_command(&base_req, "staging", 100).is_err());

        let approved_no_destruct = InfraActionRequest {
            approved_by_user: true,
            ..base_req.clone()
        };
        assert!(build_guarded_infra_command(&approved_no_destruct, "staging", 100).is_err());

        let prod_missing_confirm = InfraActionRequest {
            approved_by_user: true,
            destructive_confirmed: true,
            ..base_req.clone()
        };
        assert!(build_guarded_infra_command(&prod_missing_confirm, "production", 100).is_err());

        let prod_full = InfraActionRequest {
            approved_by_user: true,
            production_confirmed: true,
            destructive_confirmed: true,
            ..base_req
        };
        let (cmd, _, is_dest) =
            build_guarded_infra_command(&prod_full, "production", 100).expect("allowed");
        assert_eq!(cmd, "docker rm -f web-1");
        assert!(is_dest);
    }

    #[test]
    fn nginx_reload_creates_backup_and_validates_before_reload() {
        let req = InfraActionRequest {
            server_id: "srv-1".into(),
            category: "nginx".into(),
            action: "validate_reload".into(),
            target: "nginx".into(),
            approved_by_user: true,
            production_confirmed: true,
            destructive_confirmed: false,
        };
        let (cmd, backup, is_dest) =
            build_guarded_infra_command(&req, "production", 1700000000).expect("valid");
        assert!(!is_dest);
        assert_eq!(
            backup.as_deref(),
            Some("/etc/nginx/nginx.conf.bak.1700000000")
        );
        assert!(cmd.contains("cp -a /etc/nginx/nginx.conf /etc/nginx/nginx.conf.bak.1700000000"));
        assert!(cmd.contains("nginx -t && sudo -n systemctl reload nginx"));
    }

    #[test]
    fn parses_full_infra_snapshot() {
        let raw = "\
__NOSTD_SYSTEMD__
nginx.service loaded active running A high performance web server
__NOSTD_NGINX__
nginx version: nginx/1.24.0
nginx: the configuration file /etc/nginx/nginx.conf syntax is ok
nginx: configuration file /etc/nginx/nginx.conf test is successful
default
__NOSTD_SSL__
Certificate Name: example.com
Domains: example.com www.example.com
Expiry Date: 2027-01-01 00:00:00+00:00 (VALID: 35 days)
__NOSTD_DOCKER__
a1b2c3d4\tweb-api\tghcr.io/org/api:latest\trunning\tUp 3 days\t0.0.0.0:8080->8080/tcp
__NOSTD_CRON__
0 3 * * * /usr/local/bin/backup.sh
__NOSTD_DB__
postgres:psql (PostgreSQL) 16.2
__NOSTD_FIREWALL__
backend:ufw
Status: active
[ 1] 443/tcp ALLOW IN Anywhere";

        let snap = parse_infra_snapshot("srv-1", raw, 42).expect("parsed");
        assert_eq!(snap.systemd.len(), 1);
        assert_eq!(snap.systemd[0].unit, "nginx.service");
        assert!(snap.nginx.installed);
        assert!(snap.nginx.config_valid);
        assert_eq!(snap.nginx.enabled_sites, vec!["default"]);
        assert_eq!(snap.ssl_certs.len(), 1);
        assert_eq!(snap.ssl_certs[0].cert_name, "example.com");
        assert_eq!(snap.docker.len(), 1);
        assert_eq!(snap.docker[0].name, "web-api");
        assert_eq!(snap.cron_jobs.len(), 1);
        assert_eq!(snap.databases[0].engine, "postgres");
        assert_eq!(snap.firewall.backend, "ufw");
        assert!(snap.firewall.active);
    }
}
