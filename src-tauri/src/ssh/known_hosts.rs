use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use serde::Serialize;
use uuid::Uuid;

use crate::error::AppError;
use crate::ssh::validation::{validate_hostname, validate_port};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostFingerprint {
    pub bits: u32,
    pub sha256: String,
    pub key_type: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostVerificationResult {
    pub status: String,
    pub host: String,
    pub port: u16,
    pub fingerprint: HostFingerprint,
    pub observed_entry_line: String,
    pub expected_key: Option<String>,
    pub actual_key: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KnownHostStatus {
    Trusted,
    UnknownHost,
    HostKeyChanged {
        expected_key: String,
        actual_key: String,
    },
}

pub fn format_host_token(host: &str, port: u16) -> String {
    if port == 22 {
        host.to_string()
    } else {
        format!("[{host}]:{port}")
    }
}

pub fn parse_ssh_keygen_fingerprint(output: &str) -> Result<HostFingerprint, AppError> {
    let line = output
        .lines()
        .find(|l| l.contains("SHA256:"))
        .ok_or_else(|| {
            AppError::SshError("No SHA256 fingerprint found in ssh-keygen output".into())
        })?;
    let parts: Vec<&str> = line.split_whitespace().collect();
    if parts.len() < 4 {
        return Err(AppError::SshError(format!(
            "Malformed ssh-keygen fingerprint line: {line}"
        )));
    }
    let bits = parts[0]
        .parse::<u32>()
        .map_err(|_| AppError::SshError(format!("Invalid bit length in fingerprint: {line}")))?;
    let sha256 = parts[1].to_string();
    let key_type = parts
        .last()
        .map(|s| s.trim_matches(|c| c == '(' || c == ')').to_string())
        .unwrap_or_else(|| "UNKNOWN".to_string());

    Ok(HostFingerprint {
        bits,
        sha256,
        key_type,
    })
}

pub fn check_known_host(
    known_hosts_path: &Path,
    host: &str,
    port: u16,
    observed_entry_line: &str,
) -> Result<KnownHostStatus, AppError> {
    let (obs_algo, obs_key) = parse_key_pair(observed_entry_line)?;
    if !known_hosts_path.exists() {
        return Ok(KnownHostStatus::UnknownHost);
    }

    let content = fs::read_to_string(known_hosts_path)?;
    let target_token = format_host_token(host, port);
    let mut saw_same_algo_mismatch: Option<String> = None;

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 3 {
            continue;
        }
        let hosts = parts[0];
        let algo = parts[1];
        let key_b64 = parts[2];

        let host_matches = hosts.split(',').any(|h| h == target_token);
        if !host_matches {
            continue;
        }

        if algo == obs_algo {
            if key_b64 == obs_key {
                return Ok(KnownHostStatus::Trusted);
            }
            saw_same_algo_mismatch = Some(key_b64.to_string());
        } else {
            saw_same_algo_mismatch.get_or_insert_with(|| format!("{algo}:{key_b64}"));
        }
    }

    if let Some(expected_key) = saw_same_algo_mismatch {
        Ok(KnownHostStatus::HostKeyChanged {
            expected_key,
            actual_key: obs_key.to_string(),
        })
    } else {
        Ok(KnownHostStatus::UnknownHost)
    }
}

pub fn pin_known_host(
    known_hosts_path: &Path,
    host: &str,
    port: u16,
    observed_entry_line: &str,
) -> Result<(), AppError> {
    match check_known_host(known_hosts_path, host, port, observed_entry_line)? {
        KnownHostStatus::Trusted => return Ok(()),
        KnownHostStatus::HostKeyChanged {
            expected_key,
            actual_key,
        } => {
            return Err(AppError::HostKeyChanged(format!(
                "Refusing to overwrite host key for {}:{} (expected {expected_key}, got {actual_key})",
                host, port
            )));
        }
        KnownHostStatus::UnknownHost => {}
    }

    if let Some(parent) = known_hosts_path.parent() {
        fs::create_dir_all(parent)?;
    }

    let (algo, key_b64) = parse_key_pair(observed_entry_line)?;
    let token = format_host_token(host, port);
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(known_hosts_path)?;
    writeln!(file, "{token} {algo} {key_b64}")?;
    file.sync_all()?;
    Ok(())
}

pub fn probe_host_key(
    known_hosts_path: &Path,
    host: &str,
    port: u16,
    timeout_secs: u64,
) -> Result<HostVerificationResult, AppError> {
    validate_hostname(host)?;
    validate_port(port)?;

    let timeout = timeout_secs.clamp(2, 30).to_string();
    let port_str = port.to_string();

    let keyscan_bin = crate::platform::resolve_ssh_binary("ssh-keyscan")?;
    let scan = Command::new(&keyscan_bin)
        .args(["-T", &timeout, "-p", &port_str, host])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| {
            AppError::SshError(format!("Failed spawning {}: {e}", keyscan_bin.display()))
        })?;

    let stdout = String::from_utf8_lossy(&scan.stdout);
    let chosen_line = select_preferred_key_line(&stdout).ok_or_else(|| {
        let stderr = String::from_utf8_lossy(&scan.stderr).trim().to_string();
        AppError::SshError(if stderr.is_empty() {
            format!("No SSH host key returned by {host}:{port}")
        } else {
            format!("Failed probing SSH host key for {host}:{port}: {stderr}")
        })
    })?;

    let fingerprint = fingerprint_key_line(&chosen_line)?;
    verify_against_known_hosts(known_hosts_path, host, port, &chosen_line, fingerprint)
}

pub fn trust_host_key(
    known_hosts_path: &Path,
    host: &str,
    port: u16,
    observed_entry_line: &str,
) -> Result<HostVerificationResult, AppError> {
    validate_hostname(host)?;
    validate_port(port)?;

    pin_known_host(known_hosts_path, host, port, observed_entry_line)?;
    let fingerprint = fingerprint_key_line(observed_entry_line)?;
    verify_against_known_hosts(
        known_hosts_path,
        host,
        port,
        observed_entry_line,
        fingerprint,
    )
}

pub fn forget_host_key(known_hosts_path: &Path, host: &str, port: u16) -> Result<(), AppError> {
    validate_hostname(host)?;
    validate_port(port)?;

    if !known_hosts_path.exists() {
        return Ok(());
    }

    let token = format_host_token(host, port);
    let content = fs::read_to_string(known_hosts_path)?;
    let retained: Vec<&str> = content
        .lines()
        .filter(|raw| {
            let trimmed = raw.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                return true;
            }
            let Some(first) = trimmed.split_whitespace().next() else {
                return true;
            };
            !first.split(',').any(|h| h == token)
        })
        .collect();

    let parent = known_hosts_path
        .parent()
        .ok_or_else(|| AppError::InvalidPath("known_hosts path has no parent".into()))?;
    fs::create_dir_all(parent)?;
    let tmp_path = parent.join(format!(".nostd-kh-tmp-{}", Uuid::new_v4()));

    let write_res = (|| -> Result<(), AppError> {
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        if !retained.is_empty() {
            writeln!(f, "{}", retained.join("\n"))?;
        }
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp_path, known_hosts_path)?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    Ok(())
}

fn select_preferred_key_line(scan_output: &str) -> Option<String> {
    let candidates: Vec<&str> = scan_output
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter(|l| l.split_whitespace().count() >= 3)
        .collect();

    for preferred_algo in [
        "ssh-ed25519",
        "ecdsa-sha2-nistp256",
        "ecdsa-sha2-nistp384",
        "ssh-rsa",
    ] {
        if let Some(found) = candidates.iter().find(|line| {
            line.split_whitespace()
                .nth(1)
                .is_some_and(|algo| algo == preferred_algo)
        }) {
            return Some((*found).to_string());
        }
    }

    candidates.first().map(|s| (*s).to_string())
}

fn fingerprint_key_line(entry_line: &str) -> Result<HostFingerprint, AppError> {
    let keygen_bin = crate::platform::resolve_ssh_binary("ssh-keygen")?;
    let mut child = Command::new(&keygen_bin)
        .args(["-lf", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            AppError::SshError(format!("Failed spawning {}: {e}", keygen_bin.display()))
        })?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(entry_line.as_bytes())?;
        stdin.write_all(b"\n")?;
    }

    let out = child
        .wait_with_output()
        .map_err(|e| AppError::SshError(format!("Failed waiting on ssh-keygen: {e}")))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(AppError::SshError(format!(
            "ssh-keygen fingerprint failed: {stderr}"
        )));
    }

    parse_ssh_keygen_fingerprint(&String::from_utf8_lossy(&out.stdout))
}

fn verify_against_known_hosts(
    known_hosts_path: &Path,
    host: &str,
    port: u16,
    entry_line: &str,
    fingerprint: HostFingerprint,
) -> Result<HostVerificationResult, AppError> {
    match check_known_host(known_hosts_path, host, port, entry_line)? {
        KnownHostStatus::Trusted => Ok(HostVerificationResult {
            status: "trusted".into(),
            host: host.to_string(),
            port,
            fingerprint,
            observed_entry_line: entry_line.to_string(),
            expected_key: None,
            actual_key: None,
        }),
        KnownHostStatus::UnknownHost => Ok(HostVerificationResult {
            status: "unknown".into(),
            host: host.to_string(),
            port,
            fingerprint,
            observed_entry_line: entry_line.to_string(),
            expected_key: None,
            actual_key: None,
        }),
        KnownHostStatus::HostKeyChanged {
            expected_key,
            actual_key,
        } => Ok(HostVerificationResult {
            status: "changed".into(),
            host: host.to_string(),
            port,
            fingerprint,
            observed_entry_line: entry_line.to_string(),
            expected_key: Some(expected_key),
            actual_key: Some(actual_key),
        }),
    }
}

fn parse_key_pair(entry_line: &str) -> Result<(&str, &str), AppError> {
    let parts: Vec<&str> = entry_line.split_whitespace().collect();
    if parts.len() < 3 {
        return Err(AppError::SshError(
            "Observed known_hosts entry must have '<host> <algo> <base64>'".into(),
        ));
    }
    Ok((parts[1], parts[2]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn parses_sha256_fingerprint_output() {
        let fp = parse_ssh_keygen_fingerprint(
            "256 SHA256:abcdefghijklmnopqrstuvwxyz0123456789ABCDEFG [127.0.0.1]:2222 (ED25519)",
        )
        .expect("parse fingerprint");
        assert_eq!(fp.bits, 256);
        assert_eq!(fp.key_type, "ED25519");
        assert!(fp.sha256.starts_with("SHA256:"));
    }

    #[test]
    fn unknown_pin_trust_and_changed_key_rejection() {
        let dir = tempdir().expect("tempdir");
        let kh = dir.path().join("known_hosts");
        let line1 = "[127.0.0.1]:2222 ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIKeyOne";
        let line2 = "[127.0.0.1]:2222 ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIKeyTwo";

        assert_eq!(
            check_known_host(&kh, "127.0.0.1", 2222, line1).unwrap(),
            KnownHostStatus::UnknownHost
        );

        pin_known_host(&kh, "127.0.0.1", 2222, line1).expect("first-use pin");
        assert_eq!(
            check_known_host(&kh, "127.0.0.1", 2222, line1).unwrap(),
            KnownHostStatus::Trusted
        );

        let changed = check_known_host(&kh, "127.0.0.1", 2222, line2).unwrap();
        assert!(matches!(changed, KnownHostStatus::HostKeyChanged { .. }));

        let err = pin_known_host(&kh, "127.0.0.1", 2222, line2)
            .expect_err("changed host key must never overwrite");
        assert_eq!(err.code(), "HOST_KEY_CHANGED");
    }
}
