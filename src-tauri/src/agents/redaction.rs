pub fn redact_secrets(input: &str) -> String {
    let mut text = redact_pem_blocks(input);
    text = redact_bearer_tokens(&text);
    text = redact_prefixed_tokens(&text);
    redact_kv_secrets(&text)
}

/// Redacts secrets inside every string of a JSON tree, keeping the structure
/// valid. Values under a `data` key (base64 attachment payloads) are left
/// untouched so images/PDFs aren't corrupted.
pub fn redact_json_strings(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::String(s) => {
            let redacted = redact_secrets(s);
            if redacted != *s {
                *s = redacted;
            }
        }
        serde_json::Value::Array(items) => items.iter_mut().for_each(redact_json_strings),
        serde_json::Value::Object(map) => {
            for (key, v) in map.iter_mut() {
                if key == "data" && v.is_string() {
                    continue;
                }
                redact_json_strings(v);
            }
        }
        _ => {}
    }
}

fn redact_pem_blocks(input: &str) -> String {
    let mut out = input.to_string();
    while let Some(start) = out.find("-----BEGIN ") {
        if let Some(rel_end) = out[start..].find("-----END ") {
            let end_line_start = start + rel_end;
            let after_end = match out[end_line_start..].find("-----") {
                Some(_) => {
                    if let Some(tail) = out[end_line_start + 9..].find("-----") {
                        end_line_start + 9 + tail + 5
                    } else {
                        out.len()
                    }
                }
                None => out.len(),
            };
            out.replace_range(start..after_end, "[REDACTED_PRIVATE_KEY]");
        } else {
            out.replace_range(start.., "[REDACTED_PRIVATE_KEY]");
            break;
        }
    }
    out
}

fn redact_bearer_tokens(input: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let needle = "bearer ";
    let mut out = String::with_capacity(input.len());
    let mut idx = 0;

    while let Some(rel) = lower[idx..].find(needle) {
        let pos = idx + rel;
        out.push_str(&input[idx..pos]);
        out.push_str("Bearer [REDACTED]");
        let mut cursor = pos + needle.len();
        while cursor < input.len() && input.as_bytes()[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        while cursor < input.len() && !input.as_bytes()[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        idx = cursor;
    }
    out.push_str(&input[idx..]);
    out
}

fn redact_prefixed_tokens(input: &str) -> String {
    const PREFIXES: &[&str] = &[
        "sk-",
        "ghp_",
        "gho_",
        "ghu_",
        "ghs_",
        "ghr_",
        "github_pat_",
        "AIza",
        "ya29.",
    ];

    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        let mut matched = false;
        for prefix in PREFIXES {
            if input[i..].starts_with(prefix) {
                let mut end = i + prefix.len();
                while end < bytes.len() && is_token_char(bytes[end]) {
                    end += 1;
                }
                if end - (i + prefix.len()) >= 8 {
                    out.push_str("[REDACTED_TOKEN]");
                    i = end;
                    matched = true;
                    break;
                }
            }
        }
        if !matched {
            let ch = input[i..].chars().next().unwrap_or('\0');
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn redact_kv_secrets(input: &str) -> String {
    const KEYS: &[&str] = &[
        "api_key", "api-key", "apikey", "password", "secret", "token",
    ];
    let lower = input.to_ascii_lowercase();
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;

    while i < bytes.len() {
        let mut handled = false;
        for key in KEYS {
            let boundary_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
            if boundary_ok && lower[i..].starts_with(key) {
                let after_key = i + key.len();
                let mut sep = after_key;
                while sep < bytes.len() && bytes[sep] == b' ' {
                    sep += 1;
                }
                if sep < bytes.len() && (bytes[sep] == b'=' || bytes[sep] == b':') {
                    sep += 1;
                    while sep < bytes.len() && bytes[sep] == b' ' {
                        sep += 1;
                    }
                    let mut val_end = sep;
                    while val_end < bytes.len()
                        && !bytes[val_end].is_ascii_whitespace()
                        && bytes[val_end] != b'"'
                        && bytes[val_end] != b'\''
                        && bytes[val_end] != b','
                    {
                        val_end += 1;
                    }
                    if val_end > sep {
                        out.push_str(&input[i..sep]);
                        out.push_str("[REDACTED]");
                        i = val_end;
                        handled = true;
                        break;
                    }
                }
            }
        }
        if !handled {
            let ch = input[i..].chars().next().unwrap_or('\0');
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn is_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.'
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_tokens_keys_and_pem_without_clobbering_normal_text() {
        let bearer_hdr = format!("{} abcdef.12345.xyz", ["Bear", "er"].concat());
        let gh_tok = format!("{}{}", "ghp", "_1234567890abcdef1234");
        let sk_tok = format!("{}{}", "sk", "-test1234567890");
        let kv_pair = format!("{}=my_secret_value", ["api", "_key"].concat());
        let pem = format!(
            "{}OPENSSH PRIVATE KEY-----\nAAAABBBBCCCC\n{}OPENSSH PRIVATE KEY-----",
            "-----BEGIN ", "-----END "
        );
        let raw = format!(
            "INFO connected workspace=/tmp/demo Authorization: {bearer_hdr} token={gh_tok} {kv_pair} {sk_tok} {pem}"
        );
        let redacted = redact_secrets(&raw);
        assert!(redacted.contains("INFO connected workspace=/tmp/demo"));
        assert!(!redacted.contains("abcdef.12345.xyz"));
        assert!(!redacted.contains(&gh_tok));
        assert!(!redacted.contains("my_secret_value"));
        assert!(!redacted.contains(&sk_tok));
        assert!(!redacted.contains("AAAABBBBCCCC"));
        assert!(redacted.contains("Bearer [REDACTED]"));
        assert!(redacted.contains("[REDACTED_PRIVATE_KEY]"));
    }

    #[test]
    fn redacts_json_string_leaves_but_keeps_structure_and_attachment_data() {
        let gh_tok = format!("{}{}", "ghp", "_1234567890abcdef1234");
        let mut v = serde_json::json!({
            "text": format!("Authorization: {} abc.def", ["Bear", "er"].concat()),
            "nested": [{ "out": format!("token={gh_tok}") }],
            "data": format!("AIza{}", "x".repeat(20)),
            "n": 3
        });
        redact_json_strings(&mut v);
        let s = serde_json::to_string(&v).unwrap();
        assert!(!s.contains("abc.def"));
        assert!(!s.contains(&gh_tok));
        assert_eq!(v["data"], format!("AIza{}", "x".repeat(20)));
        assert_eq!(v["n"], 3);
    }
}
