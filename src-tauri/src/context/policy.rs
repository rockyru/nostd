//! Mandatory index policy (CE §13): what may never be indexed, whatever the
//! repository's own ignore files or configuration say, plus the size,
//! binary and generated-file filters.

use std::path::Path;

/// Files larger than this are never indexed.
pub const MAX_INDEX_FILE_BYTES: u64 = 512 * 1024;
/// A file with any line longer than this is treated as generated/minified.
pub const MAX_SOURCE_LINE_CHARS: usize = 1_000;
/// Bytes sniffed for a NUL to classify a file as binary.
const BINARY_SNIFF_BYTES: usize = 8_000;

/// Directory names denied at any depth.
const DENIED_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "dist",
    ".pnpm-store",
    "vendor",
    ".ssh",
    ".gnupg",
    ".aws",
    ".docker",
    ".kube",
];

/// Exact file names (lower-case) that hold credentials or tokens.
const DENIED_NAMES: &[&str] = &[
    ".netrc",
    "_netrc",
    // Denied outright rather than sniffed for tokens: the safe default.
    ".npmrc",
    ".yarnrc",
    ".yarnrc.yml",
    ".pypirc",
    ".pgpass",
    ".vault-token",
    ".dev.vars",
    ".git-credentials",
    ".htpasswd",
    "auth.json",
    ".credentials.json",
    "credentials.json",
];

const DENIED_PREFIXES: &[&str] = &[".env", "id_rsa", "id_dsa", "id_ecdsa", "id_ed25519"];

const DENIED_SUFFIXES: &[&str] = &[
    ".pem",
    ".key",
    ".p12",
    ".pfx",
    ".jks",
    ".keystore",
    ".keychain",
    ".keychain-db",
    ".tfvars",
    ".ppk",
    ".kdbx",
    ".gpg",
    ".asc",
];

/// Substrings of the file name (`*.tfstate*` covers backups like `.tfstate.backup`).
const DENIED_NAME_PARTS: &[&str] = &[".tfstate"];

/// Credential files identified by their directory as well as their name.
const DENIED_PATH_SUFFIXES: &[&str] = &[
    ".cargo/credentials",
    ".cargo/credentials.toml",
    ".config/gh/hosts.yml",
];

/// Generated artifacts skipped by name.
const GENERATED_NAMES: &[&str] = &[
    "pnpm-lock.yaml",
    "package-lock.json",
    "yarn.lock",
    "cargo.lock",
    "composer.lock",
    "poetry.lock",
];
const GENERATED_SUFFIXES: &[&str] = &[".min.js", ".min.css", ".map", ".snap"];

/// Mandatory deny list. `rel` is a `/`-separated path relative to the root.
/// Malformed paths (empty, `.`/`..` components, NUL, absolute) are denied.
pub fn is_denied(rel: &str) -> bool {
    if rel.is_empty() || rel.contains('\0') || rel.starts_with('/') || rel.contains('\\') {
        return true;
    }
    let parts: Vec<String> = rel.split('/').map(|p| p.to_ascii_lowercase()).collect();
    if parts.iter().any(|p| p.is_empty() || p == "." || p == "..") {
        return true;
    }
    let (name, dirs) = parts.split_last().expect("non-empty");
    for (i, dir) in dirs.iter().enumerate() {
        if DENIED_DIRS.contains(&dir.as_str()) {
            return true;
        }
        // `.claude/worktrees/` holds other agents' checkouts.
        if dir == ".claude" && dirs.get(i + 1).map(String::as_str) == Some("worktrees") {
            return true;
        }
        // `.nostd/` is local state; only Markdown specs (ADR 0003 §4) are content.
        if dir == ".nostd" && dirs.get(i + 1).map(String::as_str) != Some("specs") {
            return true;
        }
    }
    let lower = parts.join("/");
    if DENIED_PATH_SUFFIXES
        .iter()
        .any(|sfx| lower == *sfx || lower.ends_with(&format!("/{sfx}")))
    {
        return true;
    }
    DENIED_NAMES.contains(&name.as_str())
        || DENIED_NAME_PARTS.iter().any(|p| name.contains(p))
        || DENIED_PREFIXES.iter().any(|p| name.starts_with(p))
        || DENIED_SUFFIXES.iter().any(|s| name.ends_with(s))
}

/// Lock files, minified bundles and source maps.
pub fn is_generated_name(rel: &str) -> bool {
    let name = rel.rsplit('/').next().unwrap_or(rel).to_ascii_lowercase();
    GENERATED_NAMES.contains(&name.as_str()) || GENERATED_SUFFIXES.iter().any(|s| name.ends_with(s))
}

pub fn is_binary(bytes: &[u8]) -> bool {
    bytes[..bytes.len().min(BINARY_SNIFF_BYTES)].contains(&0)
}

/// Very long lines mean minified or generated output.
pub fn looks_minified(text: &str) -> bool {
    text.lines()
        .any(|l| l.len() > MAX_SOURCE_LINE_CHARS && l.chars().count() > MAX_SOURCE_LINE_CHARS)
}

pub fn language_for(rel: &str) -> Option<&'static str> {
    let ext = Path::new(rel).extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "rs" => "rust",
        "ts" | "mts" | "cts" => "typescript",
        "tsx" => "tsx",
        "js" | "mjs" | "cjs" => "javascript",
        "jsx" => "jsx",
        "vue" => "vue",
        "svelte" => "svelte",
        "py" => "python",
        "go" => "go",
        "java" => "java",
        "kt" | "kts" => "kotlin",
        "swift" => "swift",
        "c" | "h" => "c",
        "cc" | "cpp" | "cxx" | "hpp" | "hh" => "cpp",
        "cs" => "csharp",
        "rb" => "ruby",
        "php" => "php",
        "md" | "markdown" => "markdown",
        "json" => "json",
        "yaml" | "yml" => "yaml",
        "toml" => "toml",
        "sql" => "sql",
        "sh" | "bash" | "zsh" => "shell",
        "css" | "scss" | "less" => "css",
        "html" | "htm" => "html",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn denies_secrets_and_local_state_at_any_depth() {
        for rel in [
            ".env",
            ".env.local",
            "apps/web/.env.production",
            "certs/server.pem",
            "keys/Private.KEY",
            "home/.ssh/config",
            ".ssh/id_rsa",
            "id_rsa.pub",
            "id_ed25519",
            ".netrc",
            ".npmrc",
            "pkg/.npmrc",
            "store.p12",
            "login.keychain-db",
            ".codex/auth.json",
            "worker/.dev.vars",
            ".cargo/credentials",
            "home/.cargo/credentials.toml",
            ".yarnrc",
            "web/.yarnrc.yml",
            ".pgpass",
            ".vault-token",
            "infra/terraform.tfstate",
            "infra/terraform.tfstate.backup",
            "infra/prod.tfvars",
            "putty.ppk",
            "vault.kdbx",
            ".config/gh/hosts.yml",
            "home/.config/gh/hosts.yml",
            "backup.tar.gpg",
            "signing-key.asc",
            "release.jks",
            "android/app.keystore",
            ".claude/.credentials.json",
            ".git/config",
            "sub/.git/HEAD",
            "node_modules/x/index.js",
            "a/node_modules/b.js",
            "target/debug/x.rs",
            "web/dist/app.js",
            ".claude/worktrees/agent-1/src/lib.rs",
            ".nostd/cache/x.md",
            ".nostd/extensions/e/nostd-extension.json",
            "../escape.rs",
            "a/./b.rs",
            "a//b.rs",
            "/abs.rs",
            "",
        ] {
            assert!(is_denied(rel), "{rel} must be denied");
        }
        for rel in [
            "src/main.rs",
            "README.md",
            "env.ts",
            "src/environment.ts",
            ".claude/settings.json",
            ".nostd/specs/SPEC-001-x/spec.md",
            "docs/keys.md",
            "monkey.rs",
            "src/credentials.rs",
            ".config/gh/config.yml",
            "docs/terraform.md",
        ] {
            assert!(!is_denied(rel), "{rel} must be allowed");
        }
    }

    #[test]
    fn classifies_generated_binary_and_minified() {
        assert!(is_generated_name("pnpm-lock.yaml"));
        assert!(is_generated_name("web/app.min.js"));
        assert!(is_generated_name("web/app.js.map"));
        assert!(!is_generated_name("src/app.ts"));
        assert!(is_binary(b"abc\0def"));
        assert!(!is_binary(b"plain text"));
        assert!(looks_minified(&"x".repeat(MAX_SOURCE_LINE_CHARS + 1)));
        assert!(!looks_minified("short\nlines\n"));
        assert_eq!(language_for("a/b.TS"), Some("typescript"));
        assert_eq!(language_for("Makefile"), None);
    }
}
