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
}
