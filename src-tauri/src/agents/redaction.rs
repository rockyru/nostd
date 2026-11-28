pub fn redact_secrets(input: &str) -> String {
    let mut text = redact_pem_blocks(input);
    text = redact_bearer_tokens(&text);
    text = redact_url_userinfo(&text);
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
        "AKIA",
        "ASIA",
        "xoxb-",
        "xoxp-",
        "xoxa-",
        "xoxs-",
        "xapp-",
        "glpat-",
        "sk_live_",
        "rk_live_",
    ];

    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        let mut matched = false;
        if let Some(end) = jwt_end(input, i) {
            out.push_str("[REDACTED_TOKEN]");
            i = end;
            continue;
        }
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

/// Redacts values assigned to secret-looking names: `DB_PASSWORD=x`,
/// `AWS_SECRET_ACCESS_KEY: x`, `token="x"`, `GITHUB_TOKEN=x`. Values that
/// cannot be secrets (`${{ ... }}` expressions, numbers, booleans) are kept so
/// CI logs and agent transcripts stay readable.
fn redact_kv_secrets(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    let mut copied = 0;

    while i < bytes.len() {
        let boundary_ok = i == 0 || !is_name_char(bytes[i - 1]);
        if !(boundary_ok && is_name_char(bytes[i])) {
            i += 1;
            continue;
        }
        let name_start = i;
        while i < bytes.len() && is_name_char(bytes[i]) {
            i += 1;
        }
        if !is_secret_name(&input[name_start..i].to_ascii_lowercase()) {
            continue;
        }
        let mut sep = i;
        while sep < bytes.len() && bytes[sep] == b' ' {
            sep += 1;
        }
        if sep >= bytes.len() || !(bytes[sep] == b'=' || bytes[sep] == b':') {
            continue;
        }
        sep += 1;
        while sep < bytes.len() && bytes[sep] == b' ' {
            sep += 1;
        }
        let (val_start, val_end) =
            if sep < bytes.len() && (bytes[sep] == b'"' || bytes[sep] == b'\'') {
                let quote = bytes[sep];
                let start = sep + 1;
                let mut end = start;
                while end < bytes.len() && bytes[end] != quote && bytes[end] != b'\n' {
                    end += 1;
                }
                (start, end)
            } else {
                let mut end = sep;
                while end < bytes.len()
                    && !bytes[end].is_ascii_whitespace()
                    && !matches!(bytes[end], b'"' | b'\'' | b',' | b';' | b'&')
                {
                    end += 1;
                }
                (sep, end)
            };
        if !is_harmless_value(&input[val_start..val_end]) {
            out.push_str(&input[copied..val_start]);
            out.push_str("[REDACTED]");
            copied = val_end;
        }
        i = val_end;
    }
    out.push_str(&input[copied..]);
    out
}

fn is_name_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

fn is_secret_name(name: &str) -> bool {
    const CONTAINS: &[&str] = &[
        "password",
        "passwd",
        "secret",
        "private_key",
        "private-key",
        "credential",
    ];
    const ENDS: &[&str] = &[
        "token",
        "api_key",
        "api-key",
        "apikey",
        "access_key",
        "access-key",
        "auth_key",
    ];
    CONTAINS.iter().any(|k| name.contains(k)) || ENDS.iter().any(|k| name.ends_with(k))
}

fn is_harmless_value(value: &str) -> bool {
    let v = value.trim();
    v.is_empty()
        || v.starts_with("[REDACTED")
        || v.starts_with('$')
        || v.chars().all(|c| c == '*')
        || v.chars().all(|c| c.is_ascii_digit() || c == '.')
        || matches!(
            v.to_ascii_lowercase().as_str(),
            "true" | "false" | "null" | "none" | "required" | "optional"
        )
}

/// `scheme://user:password@host` -> `scheme://user:[REDACTED]@host` for any
/// scheme (https, postgres, redis, amqp, ...).
fn redact_url_userinfo(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut copied = 0;
    let mut search = 0;
    while let Some(rel) = input[search..].find("://") {
        let auth_start = search + rel + 3;
        let rest = &input[auth_start..];
        let end = rest
            .find(|c: char| c.is_whitespace() || matches!(c, '/' | '"' | '\'' | ')' | '>' | '<'))
            .unwrap_or(rest.len());
        let authority = &rest[..end];
        if let Some(at) = authority.rfind('@') {
            if let Some(colon) = authority[..at].find(':') {
                if at > colon + 1 {
                    out.push_str(&input[copied..auth_start + colon + 1]);
                    out.push_str("[REDACTED]");
                    copied = auth_start + at;
                }
            }
        }
        search = auth_start + end;
    }
    out.push_str(&input[copied..]);
    out
}

/// End index of a JWT (`eyJ<header>.<payload>.<signature>`) starting at `i`.
fn jwt_end(input: &str, i: usize) -> Option<usize> {
    let bytes = input.as_bytes();
    if !input[i..].starts_with("eyJ") || (i > 0 && is_token_char(bytes[i - 1])) {
        return None;
    }
    let mut end = i;
    let mut dots = 0;
    while end < bytes.len() && is_token_char(bytes[end]) {
        if bytes[end] == b'.' {
            dots += 1;
        }
        end += 1;
    }
    (dots >= 2 && end - i >= 24).then_some(end)
}

fn is_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.'
}

/// Source-code flavour of [`redact_secrets`] for context packaging (SC-08):
/// `true` when `input` likely holds a credential. Uses the same detectors,
/// but only their high-confidence forms, so ordinary code such as
/// `fn check(password: &str)` or `` `Bearer ${token}` `` is not flagged:
/// PEM blocks, known token prefixes and JWTs, URL userinfo passwords,
/// literal bearer tokens, and quoted literals assigned to secret-looking
/// names (`API_TOKEN = "..."`). Best effort, not a guarantee (CE §13).
pub fn contains_likely_secret(input: &str) -> bool {
    redact_pem_blocks(input) != input
        || redact_prefixed_tokens(input) != input
        || redact_url_userinfo(input) != input
        || has_literal_bearer(input)
        || has_quoted_secret_assignment(input)
        || has_unquoted_config_secret(input)
}

/// Config-style lines (`.env`, YAML, INI, properties) that assign an
/// unquoted value to a secret-looking name (`NAME_PASSWORD=<value>`,
/// `export API_TOKEN=<value>`, `password: <value>`). The value must be the
/// rest of the line (an optional ` #` comment aside), at least 8 chars,
/// free of code punctuation, and contain a digit or symbol, so type
/// annotations (`password: string`) and references (`token: env.TOKEN`)
/// stay unflagged.
fn has_unquoted_config_secret(input: &str) -> bool {
    input.lines().any(|line| {
        // Diff markers (`+`/`-`) and YAML list items (`- KEY=value`,
        // docker-compose `environment:`) prefix the assignment.
        let mut line = line.trim_start();
        for _ in 0..2 {
            line = line.strip_prefix(['+', '-']).unwrap_or(line).trim_start();
        }
        let line = line.strip_prefix("export ").unwrap_or(line).trim_start();
        let name_end = line
            .bytes()
            .position(|b| !(is_name_char(b) || b == b'.'))
            .unwrap_or(line.len());
        if name_end == 0 || !is_secret_name(&line[..name_end].to_ascii_lowercase()) {
            return false;
        }
        let rest = line[name_end..].trim_start_matches(' ');
        let Some(rest) = rest.strip_prefix('=').or_else(|| rest.strip_prefix(':')) else {
            return false;
        };
        let rest = rest.trim();
        let value = rest.split(" #").next().unwrap_or(rest).trim_end();
        value.len() >= 8
            && !value.starts_with(['"', '\''])
            && !value
                .chars()
                .any(|c| c.is_whitespace() || "(){}[]<>$`,;".contains(c))
            && !is_harmless_value(value)
            && !is_placeholder_value(value)
            && !is_dotted_reference(value)
    })
}

/// `changeme`, `example`, `xxxxxxxx`, `your-api-key`, `<token>` and the like.
fn is_placeholder_value(value: &str) -> bool {
    let v = value.to_ascii_lowercase();
    v.contains("changeme")
        || v.contains("change_me")
        || v.contains("example")
        || v.contains("xxx")
        || v.contains("placeholder")
        || v.starts_with("your-")
        || v.starts_with("your_")
        || v.starts_with('<')
        || v.starts_with("${")
}

/// `process.env.API_TOKEN`, `config.secret`: a reference, not a value.
fn is_dotted_reference(value: &str) -> bool {
    value.contains('.')
        && value.split('.').all(|part| {
            part.chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        })
}

fn has_literal_bearer(input: &str) -> bool {
    let lower = input.to_ascii_lowercase();
    let bytes = input.as_bytes();
    let mut idx = 0;
    while let Some(rel) = lower[idx..].find("bearer ") {
        let start = idx + rel + "bearer ".len();
        let mut end = start;
        while end < bytes.len()
            && (bytes[end].is_ascii_alphanumeric() || b"-._~+/=".contains(&bytes[end]))
        {
            end += 1;
        }
        let next = bytes.get(end).copied();
        let delimited = next.is_none_or(|b| b.is_ascii_whitespace() || b"\"'`,;)".contains(&b));
        if end - start >= 20 && delimited {
            return true;
        }
        idx = start;
    }
    false
}

fn has_quoted_secret_assignment(input: &str) -> bool {
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let boundary_ok = i == 0 || !is_name_char(bytes[i - 1]);
        if !(boundary_ok && is_name_char(bytes[i])) {
            i += 1;
            continue;
        }
        let name_start = i;
        while i < bytes.len() && is_name_char(bytes[i]) {
            i += 1;
        }
        if !is_secret_name(&input[name_start..i].to_ascii_lowercase()) {
            continue;
        }
        let mut sep = i;
        while sep < bytes.len() && bytes[sep] == b' ' {
            sep += 1;
        }
        if sep >= bytes.len() || !(bytes[sep] == b'=' || bytes[sep] == b':') {
            continue;
        }
        sep += 1;
        while sep < bytes.len() && bytes[sep] == b' ' {
            sep += 1;
        }
        if sep < bytes.len() && (bytes[sep] == b'"' || bytes[sep] == b'\'') {
            let quote = bytes[sep];
            let start = sep + 1;
            let mut end = start;
            while end < bytes.len() && bytes[end] != quote && bytes[end] != b'\n' {
                end += 1;
            }
            let value = &input[start..end];
            if end < bytes.len()
                && bytes[end] == quote
                && value.len() >= 8
                && !value.chars().any(char::is_whitespace)
                && !value.contains("${")
                && !is_harmless_value(value)
            {
                return true;
            }
        }
    }
    false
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

    #[test]
    fn redacts_cloud_chat_jwt_url_and_env_style_secrets() {
        let aws = ["AKIA", "IOSFODNN7EXAMPLE"].concat();
        let slack = ["xoxb-", "123456789012-abcdefghijkl"].concat();
        let jwt = ["eyJ", "hbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.abcdefSIGNATURE"].concat();
        let url = [
            "https://x-access-token:",
            "s3cr3tvalue",
            "@github.com/o/r.git",
        ]
        .concat();
        let lines = [
            format!("aws {aws}"),
            format!("slack {slack}"),
            format!("jwt {jwt}"),
            format!("clone {url}"),
            "AWS_SECRET_ACCESS_KEY=wJalrXUtnFEMI".to_string(),
            "DB_PASSWORD: \"hunter2 with space\"".to_string(),
            "GITHUB_TOKEN: ${{ secrets.GITHUB_TOKEN }}".to_string(),
            "max_tokens: 4096".to_string(),
            "input_tokens=12".to_string(),
            "error: expected `;` at src/main.rs:10".to_string(),
        ];
        let r = redact_secrets(&lines.join("\n"));
        for leaked in [
            &aws[..],
            &slack[..],
            "SIGNATURE",
            "s3cr3tvalue",
            "wJalrXUtnFEMI",
            "hunter2",
        ] {
            assert!(!r.contains(leaked), "leaked {leaked}: {r}");
        }
        assert!(r.contains("https://x-access-token:[REDACTED]@github.com/o/r.git"));
        assert!(r.contains("${{ secrets.GITHUB_TOKEN }}"));
        assert!(r.contains("max_tokens: 4096"));
        assert!(r.contains("input_tokens=12"));
        assert!(r.contains("error: expected `;` at src/main.rs:10"));
    }

    #[test]
    fn likely_secret_detection_ignores_ordinary_code() {
        for code in [
            "export function validatePassword(password: string): boolean {",
            "headers: { Authorization: `Bearer ${token}` }",
            "const message = 'password: must be at least 8 characters';",
            "let token = getToken();",
            "password = \"required\"",
            "  password: string;",
            "DB_PASSWORD=changeme",
            "API_TOKEN=your-api-token",
            "token = <your token>",
            "SECRET_KEY=xxxxxxxxxxxx",
            "token: process.env.API_TOKEN",
            "secret = getSecret(name)",
            "max_tokens: 4096",
            "DB_PASSWORD=${DB_PASSWORD}",
        ] {
            assert!(!contains_likely_secret(code), "{code}");
        }
        // Built at runtime so no credential-shaped literal sits in source.
        let j = |parts: &[&str]| parts.concat();
        for secret in [
            format!(
                "const API_{} = \"{}\";",
                "TOKEN",
                j(&["q8Zr", "1vLx", "0pT4", "kW2n"])
            ),
            format!(
                "gh = '{}'",
                j(&["gh", "p_", "abcdefghijklmnop", "qrstuvwxyz0123456789"])
            ),
            format!("postgres://app:{}@db.local/app", j(&["hun", "ter", "22"])),
            j(&[
                "-----BEGIN ",
                "PRIVATE KEY-----\nabc\n-----END ",
                "PRIVATE KEY-----",
            ]),
            format!(
                "curl -H 'Authorization: {} {}'",
                j(&["Bear", "er"]),
                j(&["abcdefghijklm", "nopqrstuvwxyz012345"])
            ),
            format!("DB_{}={}", "PASSWORD", j(&["hun", "ter2", "abc"])),
            format!(
                "export API_{}={}",
                "TOKEN",
                j(&["q8Zr", "1vLx", "0pT4", "kW2n"])
            ),
            format!(
                "database:\n  {}: {}  # prod",
                "password",
                j(&["s3c", "r3t!", "pw"])
            ),
            format!("app.datasource.{}={}", "password", j(&["Xk9", "#mP", "2q"])),
            format!(
                "services:\n  db:\n    environment:\n      - POSTGRES_{}={}",
                "PASSWORD",
                j(&["super", "secret", "pw"])
            ),
            format!("{} = {}", "token", j(&["abcdef", "ghijkl"])),
            format!("db_{}: {}", "password", j(&["plain", "letters"])),
            format!(
                "@@ -1,2 +1,2 @@\n-DB_{p}={}\n+DB_{p}=${{DB_{p}}}",
                j(&["old", "secret", "99"]),
                p = "PASSWORD"
            ),
        ] {
            assert!(contains_likely_secret(&secret), "{secret}");
        }
    }
}
