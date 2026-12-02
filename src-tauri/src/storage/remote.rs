//! Remote session control (ADR 0004): paired devices and the service's
//! settings. A device row holds the SHA-256 of its token, never the token.

use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::{map_sqlite_err, now_ms, StorageService};
use crate::error::AppError;

const SETTINGS_KEY: &str = "remote_control";
pub const DEFAULT_REMOTE_PORT: u16 = 47_821;
const MAX_DEVICE_NAME_CHARS: usize = 60;
const MAX_PUBLIC_URL_LEN: usize = 300;
/// Bounds a table nobody should fill by hand.
pub const MAX_REMOTE_DEVICES: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RemoteScope {
    View,
    Control,
}

impl RemoteScope {
    fn as_str(self) -> &'static str {
        match self {
            Self::View => "view",
            Self::Control => "control",
        }
    }
    fn parse(s: &str) -> Self {
        if s == "control" {
            Self::Control
        } else {
            Self::View
        }
    }
}

/// Keeps the audit table small; older rows are dropped on insert.
const MAX_AUDIT_ROWS: i64 = 500;
const MAX_AUDIT_DETAIL_CHARS: usize = 140;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RemoteAction {
    Prompt,
    Stop,
    Allow,
    Deny,
}

impl RemoteAction {
    fn as_str(self) -> &'static str {
        match self {
            Self::Prompt => "prompt",
            Self::Stop => "stop",
            Self::Allow => "allow",
            Self::Deny => "deny",
        }
    }
    fn parse(s: &str) -> Self {
        match s {
            "prompt" => Self::Prompt,
            "stop" => Self::Stop,
            "allow" => Self::Allow,
            _ => Self::Deny,
        }
    }
}

/// One action a paired phone took.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteAuditEntry {
    pub id: i64,
    pub created_ms: i64,
    pub device_id: String,
    pub device_name: String,
    pub session_id: String,
    pub action: RemoteAction,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteDevice {
    pub id: String,
    pub name: String,
    pub scope: RemoteScope,
    pub created_ms: i64,
    pub last_seen_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteSettings {
    pub enabled: bool,
    pub port: u16,
    /// `https://<mac>.<tailnet>.ts.net` (or another HTTPS origin the user
    /// forwards to the loopback port). Only used to build the pairing QR.
    pub public_url: Option<String>,
}

impl Default for RemoteSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            port: DEFAULT_REMOTE_PORT,
            public_url: None,
        }
    }
}

/// Trims and bounds a device name; falls back to "Phone".
pub fn clean_device_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_DEVICE_NAME_CHARS)
        .collect();
    let cleaned = cleaned.trim();
    if cleaned.is_empty() {
        "Phone".to_string()
    } else {
        cleaned.to_string()
    }
}

/// Accepts only an `https://` origin (host and optional port, no path,
/// query, fragment or credentials). Empty input clears the URL.
pub fn validate_public_url(url: Option<&str>) -> Result<Option<String>, AppError> {
    let Some(raw) = url.map(str::trim).filter(|u| !u.is_empty()) else {
        return Ok(None);
    };
    let raw = raw.trim_end_matches('/');
    let invalid = || {
        AppError::InvalidInput(
            "Public URL must look like https://my-mac.tailnet.ts.net (no path or credentials)"
                .into(),
        )
    };
    if raw.len() > MAX_PUBLIC_URL_LEN {
        return Err(invalid());
    }
    let host_port = raw.strip_prefix("https://").ok_or_else(invalid)?;
    let (host, port) = match host_port.rsplit_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (host_port, None),
    };
    let host_ok = !host.is_empty()
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
                && !label.starts_with('-')
                && !label.ends_with('-')
        });
    let port_ok = port.is_none_or(|p| p.parse::<u16>().is_ok_and(|n| n > 0));
    if !host_ok || !port_ok {
        return Err(invalid());
    }
    Ok(Some(format!("https://{}", host_port.to_ascii_lowercase())))
}

impl StorageService {
    pub fn get_remote_settings(&self) -> Result<RemoteSettings, AppError> {
        let conn = self.lock_conn()?;
        let raw: Option<String> = conn
            .query_row(
                "SELECT value_json FROM app_settings WHERE key = ?1",
                params![SETTINGS_KEY],
                |row| row.get(0),
            )
            .optional()
            .map_err(map_sqlite_err)?;
        Ok(raw
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default())
    }

    pub fn set_remote_settings(&self, settings: &RemoteSettings) -> Result<(), AppError> {
        let json = serde_json::to_string(settings)
            .map_err(|e| AppError::StorageError(format!("Remote settings: {e}")))?;
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO app_settings (key, value_json, updated_at_ms)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET
               value_json = excluded.value_json,
               updated_at_ms = excluded.updated_at_ms",
            params![SETTINGS_KEY, json, now_ms() as i64],
        )
        .map_err(map_sqlite_err)?;
        Ok(())
    }

    pub fn insert_remote_device(
        &self,
        id: &str,
        name: &str,
        token_hash: &str,
        scope: RemoteScope,
    ) -> Result<RemoteDevice, AppError> {
        let conn = self.lock_conn()?;
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM remote_devices", [], |r| r.get(0))
            .map_err(map_sqlite_err)?;
        if count as usize >= MAX_REMOTE_DEVICES {
            return Err(AppError::InvalidInput(format!(
                "At most {MAX_REMOTE_DEVICES} paired devices; remove one first"
            )));
        }
        let created = now_ms() as i64;
        let name = clean_device_name(name);
        conn.execute(
            "INSERT INTO remote_devices (id, name, token_hash, scope, created_ms)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id, name, token_hash, scope.as_str(), created],
        )
        .map_err(map_sqlite_err)?;
        Ok(RemoteDevice {
            id: id.to_string(),
            name,
            scope,
            created_ms: created,
            last_seen_ms: None,
        })
    }

    pub fn list_remote_devices(&self) -> Result<Vec<RemoteDevice>, AppError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, name, scope, created_ms, last_seen_ms
                 FROM remote_devices ORDER BY created_ms DESC",
            )
            .map_err(map_sqlite_err)?;
        let rows = stmt
            .query_map([], |row| {
                Ok(RemoteDevice {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    scope: RemoteScope::parse(&row.get::<_, String>(2)?),
                    created_ms: row.get(3)?,
                    last_seen_ms: row.get(4)?,
                })
            })
            .map_err(map_sqlite_err)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(map_sqlite_err)
    }

    /// Looks a device up by token hash and records that it was seen.
    pub fn touch_remote_device(&self, token_hash: &str) -> Result<Option<RemoteDevice>, AppError> {
        let conn = self.lock_conn()?;
        let now = now_ms() as i64;
        conn.execute(
            "UPDATE remote_devices SET last_seen_ms = ?2 WHERE token_hash = ?1",
            params![token_hash, now],
        )
        .map_err(map_sqlite_err)?;
        conn.query_row(
            "SELECT id, name, scope, created_ms, last_seen_ms
             FROM remote_devices WHERE token_hash = ?1",
            params![token_hash],
            |row| {
                Ok(RemoteDevice {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    scope: RemoteScope::parse(&row.get::<_, String>(2)?),
                    created_ms: row.get(3)?,
                    last_seen_ms: row.get(4)?,
                })
            },
        )
        .optional()
        .map_err(map_sqlite_err)
    }

    pub fn delete_remote_device(&self, id: &str) -> Result<bool, AppError> {
        let conn = self.lock_conn()?;
        let n = conn
            .execute("DELETE FROM remote_devices WHERE id = ?1", params![id])
            .map_err(map_sqlite_err)?;
        Ok(n > 0)
    }

    /// Records a phone action. `detail` must already be redacted; it is
    /// flattened and cut to a short preview here.
    pub fn record_remote_action(
        &self,
        device: &RemoteDevice,
        session_id: &str,
        action: RemoteAction,
        detail: &str,
    ) -> Result<(), AppError> {
        let flat = detail.split_whitespace().collect::<Vec<_>>().join(" ");
        let mut preview: String = flat.chars().take(MAX_AUDIT_DETAIL_CHARS).collect();
        if flat.chars().count() > MAX_AUDIT_DETAIL_CHARS {
            preview.push('…');
        }
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO remote_audit (created_ms, device_id, device_name, session_id, action, detail)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                now_ms() as i64,
                device.id,
                device.name,
                session_id,
                action.as_str(),
                preview
            ],
        )
        .map_err(map_sqlite_err)?;
        conn.execute(
            "DELETE FROM remote_audit WHERE id <= (SELECT MAX(id) FROM remote_audit) - ?1",
            params![MAX_AUDIT_ROWS],
        )
        .map_err(map_sqlite_err)?;
        Ok(())
    }

    /// Newest first.
    pub fn list_remote_actions(&self, limit: usize) -> Result<Vec<RemoteAuditEntry>, AppError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, created_ms, device_id, device_name, session_id, action, detail
                 FROM remote_audit ORDER BY id DESC LIMIT ?1",
            )
            .map_err(map_sqlite_err)?;
        let rows = stmt
            .query_map(params![limit as i64], |row| {
                Ok(RemoteAuditEntry {
                    id: row.get(0)?,
                    created_ms: row.get(1)?,
                    device_id: row.get(2)?,
                    device_name: row.get(3)?,
                    session_id: row.get(4)?,
                    action: RemoteAction::parse(&row.get::<_, String>(5)?),
                    detail: row.get(6)?,
                })
            })
            .map_err(map_sqlite_err)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(map_sqlite_err)
    }

    /// A paired device may approve and prompt.
    pub fn has_control_device(&self) -> Result<bool, AppError> {
        let conn = self.lock_conn()?;
        let n: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM remote_devices WHERE scope = 'control'",
                [],
                |r| r.get(0),
            )
            .map_err(map_sqlite_err)?;
        Ok(n > 0)
    }

    pub fn set_remote_device_scope(&self, id: &str, scope: RemoteScope) -> Result<(), AppError> {
        let conn = self.lock_conn()?;
        let n = conn
            .execute(
                "UPDATE remote_devices SET scope = ?2 WHERE id = ?1",
                params![id, scope.as_str()],
            )
            .map_err(map_sqlite_err)?;
        if n == 0 {
            return Err(AppError::NotFound(format!("Remote device {id}")));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn svc() -> (tempfile::TempDir, StorageService) {
        let dir = tempfile::tempdir().unwrap();
        let svc = StorageService::open_path(&dir.path().join("nostd.db")).unwrap();
        (dir, svc)
    }

    #[test]
    fn device_round_trip_touch_and_delete() {
        let (_d, s) = svc();
        let dev = s
            .insert_remote_device("d1", "  iPhone\u{7} ", "hash-1", RemoteScope::View)
            .unwrap();
        assert_eq!(dev.name, "iPhone");
        assert!(s.touch_remote_device("nope").unwrap().is_none());
        let seen = s.touch_remote_device("hash-1").unwrap().unwrap();
        assert_eq!(seen.id, "d1");
        assert!(seen.last_seen_ms.is_some());
        s.set_remote_device_scope("d1", RemoteScope::Control)
            .unwrap();
        assert_eq!(
            s.list_remote_devices().unwrap()[0].scope,
            RemoteScope::Control
        );
        assert!(s.delete_remote_device("d1").unwrap());
        assert!(s.touch_remote_device("hash-1").unwrap().is_none());
        assert!(s.set_remote_device_scope("d1", RemoteScope::View).is_err());
    }

    #[test]
    fn audit_is_bounded_previewed_and_newest_first() {
        let (_d, s) = svc();
        let dev = s
            .insert_remote_device("d1", "iPhone", "h", RemoteScope::Control)
            .unwrap();
        assert!(s.has_control_device().unwrap());
        s.record_remote_action(
            &dev,
            "s1",
            RemoteAction::Prompt,
            &format!("fix\n  it {}", "x".repeat(300)),
        )
        .unwrap();
        s.record_remote_action(&dev, "s1", RemoteAction::Allow, "Run tests")
            .unwrap();
        let rows = s.list_remote_actions(10).unwrap();
        assert_eq!(rows[0].action, RemoteAction::Allow);
        assert_eq!(rows[1].detail.chars().count(), MAX_AUDIT_DETAIL_CHARS + 1);
        assert!(rows[1].detail.starts_with("fix it x"));
        for _ in 0..(MAX_AUDIT_ROWS + 10) {
            s.record_remote_action(&dev, "s1", RemoteAction::Stop, "")
                .unwrap();
        }
        assert_eq!(
            s.list_remote_actions(10_000).unwrap().len() as i64,
            MAX_AUDIT_ROWS
        );
        s.set_remote_device_scope("d1", RemoteScope::View).unwrap();
        assert!(!s.has_control_device().unwrap());
    }

    #[test]
    fn device_count_is_bounded() {
        let (_d, s) = svc();
        for i in 0..MAX_REMOTE_DEVICES {
            s.insert_remote_device(&format!("d{i}"), "p", &format!("h{i}"), RemoteScope::View)
                .unwrap();
        }
        assert!(s
            .insert_remote_device("x", "p", "hx", RemoteScope::View)
            .is_err());
    }

    #[test]
    fn settings_default_and_round_trip() {
        let (_d, s) = svc();
        assert_eq!(s.get_remote_settings().unwrap(), RemoteSettings::default());
        let set = RemoteSettings {
            enabled: true,
            port: 50_000,
            public_url: Some("https://mac.tail1.ts.net".into()),
        };
        s.set_remote_settings(&set).unwrap();
        assert_eq!(s.get_remote_settings().unwrap(), set);
    }

    #[test]
    fn public_url_validation() {
        assert_eq!(validate_public_url(None).unwrap(), None);
        assert_eq!(validate_public_url(Some("  ")).unwrap(), None);
        assert_eq!(
            validate_public_url(Some("https://My-Mac.tail1.ts.net/")).unwrap(),
            Some("https://my-mac.tail1.ts.net".into())
        );
        assert!(validate_public_url(Some("https://mac.ts.net:8443")).is_ok());
        for bad in [
            "http://mac.ts.net",
            "https://user:pw@mac.ts.net",
            "https://mac.ts.net/path",
            "https://mac.ts.net?x=1",
            "https://-bad.ts.net",
            "https://mac.ts.net:0",
            "https://",
            "javascript:alert(1)",
        ] {
            assert!(validate_public_url(Some(bad)).is_err(), "{bad}");
        }
    }
}
