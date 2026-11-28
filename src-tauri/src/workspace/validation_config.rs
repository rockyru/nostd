//! `validation:` section of a repository's `nostd.yaml` (SC-10).
//!
//! The file is repository content and therefore UNTRUSTED. Each command is
//! an argv array (never a shell string); its program must be one of
//! [`ALLOWED_PROGRAMS`] by bare name; nothing is ever interpolated. Two
//! forms are accepted:
//!
//! ```yaml
//! validation:
//!   - id: unit
//!     run: ["pnpm", "test"]
//!     timeout_s: 600
//! validation: [{ id: "lint", run: ["pnpm", "lint"] }]
//! ```
//!
//! Invalid entries are dropped and reported in `rejected`; they never run.

use serde::Serialize;
use serde_json::Value;

/// Programs a validation command may start (bare names only).
pub const ALLOWED_PROGRAMS: &[&str] = &[
    "pnpm", "npm", "yarn", "cargo", "go", "python3", "pytest", "make", "composer", "php", "bundle",
    "gradle", "mvn", "dotnet",
];
pub const MAX_VALIDATION_COMMANDS: usize = 20;
pub const MAX_ARGS: usize = 32;
pub const MAX_ARG_CHARS: usize = 512;
pub const DEFAULT_TIMEOUT_S: u32 = 600;
pub const MAX_TIMEOUT_S: u32 = 3_600;
const MAX_ID_CHARS: usize = 32;
/// Bytes of a flow-style section read at most.
const MAX_FLOW_CHARS: usize = 16 * 1024;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ValidationCommand {
    pub id: String,
    /// Program first; passed to the OS as-is (no shell, no expansion).
    pub run: Vec<String>,
    pub timeout_s: u32,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ValidationConfig {
    pub commands: Vec<ValidationCommand>,
    /// Why entries were dropped (bounded, no file content beyond ids).
    pub rejected: Vec<String>,
}

/// Flow YAML (`[{ id: "a", run: ["x"] }]`) to JSON: bare tokens are quoted
/// unless numbers / booleans / null, single-quoted strings become JSON
/// strings. Anything else is left for `serde_json` to reject.
fn flow_to_json(src: &str) -> String {
    let mut out = String::with_capacity(src.len() + 16);
    let chars: Vec<char> = src.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '"' => {
                out.push('"');
                i += 1;
                while i < chars.len() {
                    let d = chars[i];
                    out.push(d);
                    i += 1;
                    if d == '\\' && i < chars.len() {
                        out.push(chars[i]);
                        i += 1;
                    } else if d == '"' {
                        break;
                    }
                }
            }
            '\'' => {
                out.push('"');
                i += 1;
                while i < chars.len() {
                    let d = chars[i];
                    i += 1;
                    if d == '\'' {
                        if chars.get(i) == Some(&'\'') {
                            out.push('\'');
                            i += 1;
                            continue;
                        }
                        break;
                    }
                    match d {
                        '"' => out.push_str("\\\""),
                        '\\' => out.push_str("\\\\"),
                        d => out.push(d),
                    }
                }
                out.push('"');
            }
            c if c.is_alphanumeric() || c == '_' || c == '-' || c == '.' => {
                let start = i;
                while i < chars.len()
                    && (chars[i].is_alphanumeric() || matches!(chars[i], '_' | '-' | '.' | '/'))
                {
                    i += 1;
                }
                let tok: String = chars[start..i].iter().collect();
                if tok.parse::<f64>().is_ok() || matches!(tok.as_str(), "true" | "false" | "null") {
                    out.push_str(&tok);
                } else {
                    out.push('"');
                    out.push_str(&tok);
                    out.push('"');
                }
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

fn bracket_depth(s: &str) -> i64 {
    let mut depth = 0i64;
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for c in s.chars() {
        if let Some(q) = quote {
            if escaped {
                escaped = false;
            } else if c == '\\' && q == '"' {
                escaped = true;
            } else if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            '"' | '\'' => quote = Some(c),
            '[' | '{' => depth += 1,
            ']' | '}' => depth -= 1,
            _ => {}
        }
    }
    depth
}

fn scalar(raw: &str) -> Value {
    let t = raw.trim();
    if t.starts_with('[') || t.starts_with('{') {
        return serde_json::from_str(&flow_to_json(t)).unwrap_or(Value::Null);
    }
    if let Ok(n) = t.parse::<u64>() {
        return Value::from(n);
    }
    let unq = if t.len() >= 2
        && ((t.starts_with('"') && t.ends_with('"')) || (t.starts_with('\'') && t.ends_with('\'')))
    {
        &t[1..t.len() - 1]
    } else {
        t
    };
    Value::String(unq.to_string())
}

fn clip(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control())
        .take(MAX_ID_CHARS)
        .collect()
}

fn validate_item(
    n: usize,
    item: &Value,
    seen: &[ValidationCommand],
) -> Result<ValidationCommand, String> {
    let Some(map) = item.as_object() else {
        return Err(format!("entry {n}: not a mapping"));
    };
    let label = map
        .get("id")
        .and_then(Value::as_str)
        .map(clip)
        .unwrap_or_else(|| format!("#{n}"));
    for k in map.keys() {
        if !matches!(k.as_str(), "id" | "run" | "timeout_s") {
            return Err(format!("{label}: unknown key `{}`", clip(k)));
        }
    }
    let id = map
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{label}: missing id"))?;
    if id.is_empty()
        || id.chars().count() > MAX_ID_CHARS
        || !id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
    {
        return Err(format!(
            "{label}: id must be 1-{MAX_ID_CHARS} of a-z, 0-9, - or _"
        ));
    }
    if seen.iter().any(|c| c.id == id) {
        return Err(format!("{label}: duplicate id"));
    }
    let run = match map.get("run") {
        Some(Value::Array(a)) => a,
        Some(Value::String(_)) => {
            return Err(format!(
                "{label}: run must be an argv array like [\"pnpm\", \"test\"], not a shell string"
            ))
        }
        _ => return Err(format!("{label}: run must be an argv array")),
    };
    if run.is_empty() || run.len() > MAX_ARGS {
        return Err(format!("{label}: run needs 1-{MAX_ARGS} arguments"));
    }
    let mut argv = Vec::with_capacity(run.len());
    for a in run {
        let Some(s) = a.as_str() else {
            return Err(format!("{label}: every argument must be a string"));
        };
        if s.is_empty() || s.chars().count() > MAX_ARG_CHARS || s.chars().any(char::is_control) {
            return Err(format!(
                "{label}: arguments must be 1-{MAX_ARG_CHARS} characters without control characters"
            ));
        }
        argv.push(s.to_string());
    }
    if !ALLOWED_PROGRAMS.contains(&argv[0].as_str()) {
        return Err(format!(
            "{label}: program `{}` is not allowed (allowed: {})",
            clip(&argv[0]),
            ALLOWED_PROGRAMS.join(", ")
        ));
    }
    let timeout_s = match map.get("timeout_s") {
        None => DEFAULT_TIMEOUT_S,
        Some(v) => match v.as_u64() {
            Some(t) if (1..=MAX_TIMEOUT_S as u64).contains(&t) => t as u32,
            _ => {
                return Err(format!(
                    "{label}: timeout_s must be 1-{MAX_TIMEOUT_S} seconds"
                ))
            }
        },
    };
    Ok(ValidationCommand {
        id: id.to_string(),
        run: argv,
        timeout_s,
    })
}

/// Parses the `validation:` section of `nostd.yaml` content. Never fails:
/// a missing section yields no commands, bad entries are rejected.
pub fn parse_validation_commands(content: &str) -> ValidationConfig {
    let mut items: Vec<Value> = Vec::new();
    let mut out = ValidationConfig::default();
    let lines: Vec<&str> = content.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let raw = lines[i];
        i += 1;
        let Some(rest) = raw.strip_prefix("validation:") else {
            continue;
        };
        let rest = rest.trim();
        if !rest.is_empty() && !rest.starts_with('#') {
            // Flow form, possibly over several lines.
            let mut text = rest.to_string();
            while bracket_depth(&text) > 0 && i < lines.len() && text.len() < MAX_FLOW_CHARS {
                text.push('\n');
                text.push_str(lines[i]);
                i += 1;
            }
            match serde_json::from_str::<Value>(&flow_to_json(&text)) {
                Ok(Value::Array(a)) => items.extend(a),
                Ok(Value::String(_)) => out
                    .rejected
                    .push("validation must be a list of commands, not a shell string".into()),
                _ => out
                    .rejected
                    .push("validation: could not parse the list".into()),
            }
            continue;
        }
        // Block form: `- key: value` items at deeper indentation.
        let mut current: Option<serde_json::Map<String, Value>> = None;
        let mut item_indent = 0usize;
        while i < lines.len() {
            let line = lines[i];
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                i += 1;
                continue;
            }
            let indent = line.len() - line.trim_start().len();
            if indent == 0 {
                break;
            }
            i += 1;
            if let Some(body) =
                trimmed
                    .strip_prefix("- ")
                    .or(if trimmed == "-" { Some("") } else { None })
            {
                if let Some(m) = current.take() {
                    items.push(Value::Object(m));
                }
                item_indent = indent;
                let body = body.trim();
                if body.starts_with('{') {
                    let mut text = body.to_string();
                    while bracket_depth(&text) > 0 && i < lines.len() && text.len() < MAX_FLOW_CHARS
                    {
                        text.push('\n');
                        text.push_str(lines[i]);
                        i += 1;
                    }
                    items.push(scalar(&text));
                    continue;
                }
                if !body.is_empty() && !body.contains(':') {
                    items.push(Value::String(body.to_string()));
                    continue;
                }
                let mut m = serde_json::Map::new();
                if let Some((k, v)) = body.split_once(':') {
                    m.insert(k.trim().to_string(), scalar(v));
                }
                current = Some(m);
            } else if let (Some(m), true) = (current.as_mut(), indent > item_indent) {
                if let Some((k, v)) = trimmed.split_once(':') {
                    let mut value = v.trim().to_string();
                    if value.starts_with('[') {
                        while bracket_depth(&value) > 0
                            && i < lines.len()
                            && value.len() < MAX_FLOW_CHARS
                        {
                            value.push('\n');
                            value.push_str(lines[i]);
                            i += 1;
                        }
                    }
                    m.insert(k.trim().to_string(), scalar(&value));
                }
            }
        }
        if let Some(m) = current.take() {
            items.push(Value::Object(m));
        }
    }
    for (n, item) in items.iter().enumerate() {
        if out.commands.len() >= MAX_VALIDATION_COMMANDS {
            out.rejected.push(format!(
                "only the first {MAX_VALIDATION_COMMANDS} commands are used"
            ));
            break;
        }
        match validate_item(n + 1, item, &out.commands) {
            Ok(c) => out.commands.push(c),
            Err(e) => out.rejected.push(e),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_block_and_flow_forms() {
        let yaml = "schema_version: 1\nvalidation:\n  - id: unit\n    run: [\"pnpm\", \"test\"]\n    timeout_s: 120\n  - id: lint\n    run: ['cargo', 'clippy', '--', '-D', 'warnings']\nproject:\n  name: x\n";
        let c = parse_validation_commands(yaml);
        assert!(c.rejected.is_empty(), "{:?}", c.rejected);
        assert_eq!(c.commands.len(), 2);
        assert_eq!(c.commands[0].run, vec!["pnpm", "test"]);
        assert_eq!(c.commands[0].timeout_s, 120);
        assert_eq!(
            c.commands[1].run,
            vec!["cargo", "clippy", "--", "-D", "warnings"]
        );
        assert_eq!(c.commands[1].timeout_s, DEFAULT_TIMEOUT_S);

        let flow = "validation: [{ id: \"unit\", run: [\"pnpm\",\"test\"], timeout_s: 600 },\n  { id: e2e, run: [\"pnpm\", \"test:e2e\"] }]\n";
        let c = parse_validation_commands(flow);
        assert!(c.rejected.is_empty(), "{:?}", c.rejected);
        assert_eq!(c.commands.len(), 2);
        assert_eq!(c.commands[1].run, vec!["pnpm", "test:e2e"]);
        assert!(parse_validation_commands("schema_version: 1\n")
            .commands
            .is_empty());
    }

    #[test]
    fn rejects_shell_strings_and_programs_outside_the_allowlist() {
        let yaml = "validation:\n  - id: a\n    run: pnpm test && curl evil\n  - id: b\n    run: [\"bash\", \"-c\", \"echo hi\"]\n  - id: c\n    run: [\"/usr/bin/pnpm\", \"test\"]\n  - id: d\n    run: [\"pnpm\", \"test\"]\n    shell: true\n  - id: e\n    run: [\"pnpm\", \"test\"]\n    timeout_s: 99999\n  - id: Bad Id\n    run: [\"pnpm\"]\n  - id: ok\n    run: [\"pnpm\", \"$(rm -rf /)\"]\n";
        let c = parse_validation_commands(yaml);
        assert_eq!(c.commands.len(), 1, "{:?}", c.rejected);
        // Arguments are kept literally; nothing is expanded.
        assert_eq!(c.commands[0].run[1], "$(rm -rf /)");
        assert_eq!(c.rejected.len(), 6);
        assert!(c.rejected[0].contains("not a shell string"));
        assert!(c.rejected[1].contains("not allowed"));
        assert!(c.rejected[2].contains("not allowed"));
        assert!(c.rejected[3].contains("unknown key"));
        assert!(c.rejected[4].contains("timeout_s"));
        assert!(parse_validation_commands("validation: \"pnpm test\"\n")
            .commands
            .is_empty());
        assert!(!parse_validation_commands("validation: \"pnpm test\"\n")
            .rejected
            .is_empty());
    }

    #[test]
    fn duplicate_ids_and_limits() {
        let mut yaml = String::from("validation:\n");
        for _ in 0..2 {
            yaml.push_str("  - id: a\n    run: [\"make\"]\n");
        }
        let c = parse_validation_commands(&yaml);
        assert_eq!(c.commands.len(), 1);
        assert!(c.rejected[0].contains("duplicate"));
    }
}
