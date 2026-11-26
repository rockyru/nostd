use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteDraftStatus {
    pub buffer_key: String,
    pub server_id: String,
    pub remote_path: String,
    pub base_hash: String,
    pub current_hash: String,
    pub dirty: bool,
    pub disconnected: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteReconnectCheck {
    pub buffer_key: String,
    pub conflict: bool,
    pub resolution: String,
}

pub fn remote_buffer_key(server_id: &str, remote_path: &str) -> String {
    format!("remote://{server_id}{remote_path}")
}

pub fn fnv1a_hex(content: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in content.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

pub fn check_remote_reconnect_conflict(
    server_id: &str,
    remote_path: &str,
    base_hash: &str,
    latest_remote_content: &str,
    local_draft_dirty: bool,
) -> RemoteReconnectCheck {
    let latest_hash = fnv1a_hex(latest_remote_content);
    let buffer_key = remote_buffer_key(server_id, remote_path);

    if !local_draft_dirty {
        return RemoteReconnectCheck {
            buffer_key,
            conflict: false,
            resolution: "clean_reload".to_string(),
        };
    }

    if latest_hash == base_hash {
        RemoteReconnectCheck {
            buffer_key,
            conflict: false,
            resolution: "preserve_dirty_draft".to_string(),
        }
    } else {
        RemoteReconnectCheck {
            buffer_key,
            conflict: true,
            resolution: "manual_diff_required".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LoopbackForwardSpec {
    pub local_port: u16,
    pub remote_port: u16,
    pub bind_spec: String,
    pub ssh_args: Vec<String>,
}

/// Validates a loopback-only SSH port forward (`127.0.0.1` only; never exposes `0.0.0.0`).
pub fn validate_loopback_port_forward(
    local_port: u16,
    remote_port: u16,
) -> Result<LoopbackForwardSpec, crate::error::AppError> {
    if local_port < 1024 {
        return Err(crate::error::AppError::InvalidPath(
            "Local forward port must be >= 1024 (unprivileged loopback port)".into(),
        ));
    }
    if remote_port == 0 {
        return Err(crate::error::AppError::InvalidPath(
            "Remote forward port must be >= 1".into(),
        ));
    }
    let bind_spec = format!("127.0.0.1:{local_port}:127.0.0.1:{remote_port}");
    Ok(LoopbackForwardSpec {
        local_port,
        remote_port,
        ssh_args: vec!["-N".into(), "-L".into(), bind_spec.clone()],
        bind_spec,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_unsaved_remote_draft_across_disconnect_and_detects_conflict() {
        let base = "server { listen 80; }";
        let base_hash = fnv1a_hex(base);

        // Remote unchanged after reconnect: preserve unsaved local draft
        let clean_reconn = check_remote_reconnect_conflict(
            "srv-1",
            "/etc/nginx/site.conf",
            &base_hash,
            base,
            true,
        );
        assert!(!clean_reconn.conflict);
        assert_eq!(clean_reconn.resolution, "preserve_dirty_draft");
        assert_eq!(
            clean_reconn.buffer_key,
            "remote://srv-1/etc/nginx/site.conf"
        );

        // Remote changed while disconnected: flag conflict without overwriting unsaved draft
        let conflict_reconn = check_remote_reconnect_conflict(
            "srv-1",
            "/etc/nginx/site.conf",
            &base_hash,
            "server { listen 443 ssl; }",
            true,
        );
        assert!(conflict_reconn.conflict);
        assert_eq!(conflict_reconn.resolution, "manual_diff_required");
    }

    #[test]
    fn enforces_loopback_only_port_forwarding() {
        let ok = validate_loopback_port_forward(5173, 5173).expect("valid forward");
        assert_eq!(ok.bind_spec, "127.0.0.1:5173:127.0.0.1:5173");
        assert_eq!(
            ok.ssh_args,
            vec!["-N", "-L", "127.0.0.1:5173:127.0.0.1:5173"]
        );
        assert!(validate_loopback_port_forward(80, 8080).is_err());
        assert!(validate_loopback_port_forward(5173, 0).is_err());
    }
}
