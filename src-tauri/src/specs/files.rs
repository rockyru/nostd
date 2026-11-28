//! Spec folders on disk (SC-04): `<repo root>/.nostd/specs/SPEC-NNN-<slug>/`.
//!
//! Every path is built here from a canonical repository root (resolved by
//! `workspace::scope::resolve_scope`) and fixed, validated names; nothing
//! takes a path from the caller. Symlinks anywhere below the root (`.nostd`,
//! `specs`, the spec folder, the file, dangling or not) are refused, and the
//! spec folder must canonicalize to exactly `<root>/.nostd/specs/<name>`.
//! Writes go through the workspace atomic replace (temp file in the same
//! folder, `sync_all`, rename).

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::AppError;
use crate::workspace::atomic_replace;

pub const NOSTD_DIR: &str = ".nostd";
pub const SPECS_DIR: &str = "specs";
pub const MANIFEST_FILE: &str = "manifest.json";
/// Largest spec artifact read or written.
pub const MAX_SPEC_FILE_BYTES: u64 = 1024 * 1024;
pub const MAX_MANIFEST_BYTES: u64 = 64 * 1024;
pub const MAX_SLUG_LEN: usize = 48;
/// Directory entries of `.nostd/specs` looked at per repository.
pub const MAX_SPEC_DIRS_SCANNED: usize = 5_000;
pub const MANIFEST_SCHEMA: u32 = 1;

/// The Markdown artifacts of a spec folder (an allowlist; no other names).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SpecFileKind {
    #[serde(rename = "spec.md")]
    Spec,
    #[serde(rename = "plan.md")]
    Plan,
    #[serde(rename = "tasks.md")]
    Tasks,
    #[serde(rename = "acceptance.md")]
    Acceptance,
    #[serde(rename = "decisions.md")]
    Decisions,
}

impl SpecFileKind {
    pub const ALL: [SpecFileKind; 5] = [
        Self::Spec,
        Self::Plan,
        Self::Tasks,
        Self::Acceptance,
        Self::Decisions,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Spec => "spec.md",
            Self::Plan => "plan.md",
            Self::Tasks => "tasks.md",
            Self::Acceptance => "acceptance.md",
            Self::Decisions => "decisions.md",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == s)
    }
}

/// One repository of the spec's scope, by name and role only (portable).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ManifestRepo {
    pub name: String,
    #[serde(default)]
    pub role: Option<String>,
}

/// `manifest.json`: portable metadata, no absolute paths and no secrets.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub schema: u32,
    pub id: String,
    pub title: String,
    pub state: String,
    /// Unix milliseconds.
    pub created_at: i64,
    pub revision: i64,
    #[serde(default)]
    pub scope: Vec<ManifestRepo>,
}

pub fn manifest_json(m: &Manifest) -> Result<String, AppError> {
    let mut s = serde_json::to_string_pretty(m)
        .map_err(|e| AppError::Io(format!("serialize manifest: {e}")))?;
    s.push('\n');
    Ok(s)
}

/// Lenient read: unknown fields are ignored; problems become a message.
pub fn parse_manifest(bytes: &[u8]) -> Result<Manifest, String> {
    let m: Manifest =
        serde_json::from_slice(bytes).map_err(|e| format!("manifest.json is not valid: {e}"))?;
    if m.schema != MANIFEST_SCHEMA {
        return Err(format!(
            "manifest.json schema {} is not supported (expected {MANIFEST_SCHEMA})",
            m.schema
        ));
    }
    Ok(m)
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

/// Folder slug from a title: `[a-z0-9-]`, no leading/trailing/double `-`,
/// at most [`MAX_SLUG_LEN`] characters; `spec` when nothing is left.
pub fn slugify(title: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in title.chars() {
        let c = c.to_ascii_lowercase();
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
            dash = false;
        } else if !dash && !out.is_empty() {
            out.push('-');
            dash = true;
        }
        if out.len() >= MAX_SLUG_LEN {
            break;
        }
    }
    out.truncate(MAX_SLUG_LEN);
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "spec".into()
    } else {
        out
    }
}

pub fn spec_key(seq: u32) -> String {
    format!("SPEC-{seq:03}")
}

pub fn dir_name(seq: u32, slug: &str) -> String {
    format!("{}-{slug}", spec_key(seq))
}

/// `SPEC-<3..6 digits>-<slug>` → (number, `SPEC-NNN`). Anything else
/// (including case variants and other characters) is not a spec folder.
pub fn parse_dir_name(name: &str) -> Option<(u32, String)> {
    let rest = name.strip_prefix("SPEC-")?;
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if !(3..=6).contains(&digits) {
        return None;
    }
    let slug = rest[digits..].strip_prefix('-')?;
    let ok = !slug.is_empty()
        && slug.len() <= MAX_SLUG_LEN
        && slug
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if !ok {
        return None;
    }
    let seq: u32 = rest[..digits].parse().ok()?;
    Some((seq, format!("SPEC-{}", &rest[..digits])))
}

/// `.nostd/specs/<name>` as stored in SQLite (always `/`-separated).
pub fn rel_dir(name: &str) -> String {
    format!("{NOSTD_DIR}/{SPECS_DIR}/{name}")
}

/// Folder name of a stored `rel_dir`, validated.
pub fn name_of_rel_dir(rel: &str) -> Result<&str, AppError> {
    let name = rel
        .strip_prefix(&format!("{NOSTD_DIR}/{SPECS_DIR}/"))
        .filter(|n| parse_dir_name(n).is_some())
        .ok_or_else(|| AppError::PathEscape(format!("Not a spec folder: {rel}")))?;
    Ok(name)
}

/// `Ok(true)` for a real directory, `Ok(false)` when absent; a symlink (even
/// dangling) or any other file type is refused.
fn real_dir(path: &Path) -> Result<bool, AppError> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() => Err(AppError::PathEscape(format!(
            "Refusing to follow a symlink: {}",
            display_rel(path)
        ))),
        Ok(m) if m.is_dir() => Ok(true),
        Ok(_) => Err(AppError::InvalidPath(format!(
            "{} is not a folder",
            display_rel(path)
        ))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(AppError::Io(e.to_string())),
    }
}

/// Last components only, so error messages never carry the full local path.
fn display_rel(path: &Path) -> String {
    let parts: Vec<String> = path
        .components()
        .rev()
        .take(3)
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    parts.into_iter().rev().collect::<Vec<_>>().join("/")
}

/// `<root>/.nostd/specs`, refusing symlinks; created when `create`. `None`
/// when it does not exist and `create` is false.
pub fn specs_root(root: &Path, create: bool) -> Result<Option<PathBuf>, AppError> {
    let nostd = root.join(NOSTD_DIR);
    if !real_dir(&nostd)? {
        if !create {
            return Ok(None);
        }
        fs::create_dir(&nostd).map_err(|e| AppError::Io(format!("create .nostd: {e}")))?;
    }
    let specs = nostd.join(SPECS_DIR);
    if !real_dir(&specs)? {
        if !create {
            return Ok(None);
        }
        fs::create_dir(&specs).map_err(|e| AppError::Io(format!("create .nostd/specs: {e}")))?;
    }
    let canonical = fs::canonicalize(&specs).map_err(|e| AppError::Io(e.to_string()))?;
    if canonical != root.join(NOSTD_DIR).join(SPECS_DIR) {
        return Err(AppError::PathEscape(
            ".nostd/specs does not resolve inside the repository".into(),
        ));
    }
    Ok(Some(canonical))
}

/// The spec folder for a stored `rel_dir`, or `None` when it is gone.
/// Requires `root` to be canonical.
pub fn spec_dir(root: &Path, rel: &str) -> Result<Option<PathBuf>, AppError> {
    let name = name_of_rel_dir(rel)?;
    let Some(specs) = specs_root(root, false)? else {
        return Ok(None);
    };
    let dir = specs.join(name);
    if !real_dir(&dir)? {
        return Ok(None);
    }
    let canonical = fs::canonicalize(&dir).map_err(|e| AppError::Io(e.to_string()))?;
    if canonical != dir || !canonical.starts_with(root) {
        return Err(AppError::PathEscape(format!(
            "{rel} escapes the repository"
        )));
    }
    Ok(Some(canonical))
}

/// Spec folder names in `<root>/.nostd/specs` (sorted, bounded). Entries
/// that are not real folders with a valid name are skipped.
pub fn list_spec_dirs(root: &Path) -> Result<Vec<String>, AppError> {
    let Some(specs) = specs_root(root, false)? else {
        return Ok(Vec::new());
    };
    let mut names = Vec::new();
    let rd = fs::read_dir(&specs).map_err(|e| AppError::Io(e.to_string()))?;
    for entry in rd.take(MAX_SPEC_DIRS_SCANNED) {
        let entry = entry.map_err(|e| AppError::Io(e.to_string()))?;
        let Ok(ft) = entry.file_type() else { continue };
        if !ft.is_dir() || ft.is_symlink() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        if parse_dir_name(&name).is_some() {
            names.push(name);
        }
    }
    names.sort();
    Ok(names)
}

/// Size and modification time of a regular file, `None` when absent.
pub fn stat_file(dir: &Path, name: &str) -> Result<Option<(u64, i64)>, AppError> {
    let path = dir.join(name);
    match fs::symlink_metadata(&path) {
        Ok(m) if m.file_type().is_symlink() => Err(AppError::PathEscape(format!(
            "Refusing to follow a symlink: {name}"
        ))),
        Ok(m) if m.is_file() => Ok(Some((m.len(), modified_ms(&m)))),
        Ok(_) => Err(AppError::InvalidPath(format!("{name} is not a file"))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(AppError::Io(e.to_string())),
    }
}

fn modified_ms(m: &fs::Metadata) -> i64 {
    m.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// A file read from a spec folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRead {
    pub bytes: Vec<u8>,
    pub hash: String,
    pub size: u64,
    pub modified_ms: i64,
}

/// Reads `<dir>/<name>` if it exists: regular file only (no symlink), at
/// most `max` bytes.
pub fn read_file(dir: &Path, name: &str, max: u64) -> Result<Option<FileRead>, AppError> {
    let Some((size, _)) = stat_file(dir, name)? else {
        return Ok(None);
    };
    if size > max {
        return Err(AppError::FileTooLarge {
            max_bytes: max,
            actual_bytes: size,
        });
    }
    let file = open_no_follow(&dir.join(name))?;
    // Check the opened handle itself: a regular file, still within bounds.
    let meta = file.metadata().map_err(|e| AppError::Io(e.to_string()))?;
    if !meta.is_file() {
        return Err(AppError::InvalidPath(format!("{name} is not a file")));
    }
    if meta.len() > max {
        return Err(AppError::FileTooLarge {
            max_bytes: max,
            actual_bytes: meta.len(),
        });
    }
    let modified_ms = modified_ms(&meta);
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| AppError::Io(e.to_string()))?;
    if bytes.len() as u64 > max {
        return Err(AppError::FileTooLarge {
            max_bytes: max,
            actual_bytes: bytes.len() as u64,
        });
    }
    Ok(Some(FileRead {
        hash: sha256_hex(&bytes),
        size: bytes.len() as u64,
        modified_ms,
        bytes,
    }))
}

/// Opens for reading without following a final symlink (`O_NOFOLLOW` on
/// unix), so a file swapped for a symlink after the `symlink_metadata`
/// check fails instead of being read through.
fn open_no_follow(path: &Path) -> Result<fs::File, AppError> {
    let mut opts = fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW);
    }
    opts.open(path).map_err(|e| {
        #[cfg(unix)]
        if e.raw_os_error() == Some(libc::ELOOP) {
            return AppError::PathEscape(format!(
                "Refusing to follow a symlink: {}",
                display_rel(path)
            ));
        }
        AppError::Io(e.to_string())
    })
}

/// Atomically replaces (or creates) `<dir>/<name>`. Refuses a symlink
/// target (dangling included) or a folder, and more than `max` bytes.
pub fn write_file(dir: &Path, name: &str, bytes: &[u8], max: u64) -> Result<(), AppError> {
    if bytes.len() as u64 > max {
        return Err(AppError::FileTooLarge {
            max_bytes: max,
            actual_bytes: bytes.len() as u64,
        });
    }
    // Errors for symlinks and non-files.
    stat_file(dir, name)?;
    atomic_replace(&dir.join(name), bytes)?;
    // `dir` was canonical when resolved. If it was swapped for a symlink in
    // between, the rename went elsewhere: report it. Residual window (as for
    // the workspace save): a swap between this check and the rename itself
    // cannot be detected without openat/renameat on a directory handle.
    let still = fs::symlink_metadata(dir)
        .map(|m| m.is_dir() && !m.file_type().is_symlink())
        .unwrap_or(false)
        && fs::canonicalize(dir).ok().as_deref() == Some(dir);
    if !still {
        return Err(AppError::PathEscape(format!(
            "{} changed while saving; check the folder before retrying",
            display_rel(dir)
        )));
    }
    Ok(())
}

/// Creates a new spec folder (fails if it exists).
pub fn create_spec_dir(specs: &Path, name: &str) -> Result<PathBuf, AppError> {
    if parse_dir_name(name).is_none() {
        return Err(AppError::InvalidInput(format!(
            "Invalid spec folder name: {name}"
        )));
    }
    let dir = specs.join(name);
    fs::create_dir(&dir).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            AppError::Conflict(format!("{name} already exists; retry"))
        } else {
            AppError::Io(format!("create spec folder: {e}"))
        }
    })?;
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::os::unix::fs::symlink;
    use tempfile::tempdir;

    fn root() -> (tempfile::TempDir, PathBuf) {
        let t = tempdir().unwrap();
        let r = fs::canonicalize(t.path()).unwrap();
        (t, r)
    }

    #[test]
    fn slugs_are_strict_and_bounded() {
        assert_eq!(slugify("Login rate limit!"), "login-rate-limit");
        assert_eq!(slugify("  --Über Café 2.0--  "), "ber-caf-2-0");
        assert_eq!(slugify("日本語"), "spec");
        assert_eq!(slugify(""), "spec");
        assert_eq!(slugify("../../etc/passwd"), "etc-passwd");
        let long = slugify(&"ab ".repeat(100));
        assert!(long.len() <= MAX_SLUG_LEN);
        assert!(!long.ends_with('-'));
        assert!(long
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'));
    }

    #[test]
    fn dir_names_round_trip_and_reject_junk() {
        assert_eq!(dir_name(7, "x"), "SPEC-007-x");
        assert_eq!(parse_dir_name("SPEC-007-x"), Some((7, "SPEC-007".into())));
        assert_eq!(
            parse_dir_name("SPEC-1234-big"),
            Some((1234, "SPEC-1234".into()))
        );
        for bad in [
            "SPEC-01-x",
            "spec-001-x",
            "SPEC-001",
            "SPEC-001-",
            "SPEC-001-A",
            "SPEC-001-a/b",
            "SPEC-001-..",
            "SPEC-001-a b",
            "x",
        ] {
            assert_eq!(parse_dir_name(bad), None, "{bad}");
        }
        assert!(name_of_rel_dir(".nostd/specs/SPEC-001-a").is_ok());
        assert!(name_of_rel_dir(".nostd/specs/../x").is_err());
        assert!(name_of_rel_dir("/etc/SPEC-001-a").is_err());
    }

    #[test]
    fn creates_and_reads_inside_the_repo() {
        let (_t, r) = root();
        assert_eq!(specs_root(&r, false).unwrap(), None);
        let specs = specs_root(&r, true).unwrap().unwrap();
        let dir = create_spec_dir(&specs, "SPEC-001-a").unwrap();
        assert!(matches!(
            create_spec_dir(&specs, "SPEC-001-a"),
            Err(AppError::Conflict(_))
        ));
        write_file(&dir, "spec.md", b"# A\n", MAX_SPEC_FILE_BYTES).unwrap();
        let f = read_file(&dir, "spec.md", MAX_SPEC_FILE_BYTES)
            .unwrap()
            .unwrap();
        assert_eq!(f.bytes, b"# A\n");
        assert_eq!(f.hash, sha256_hex(b"# A\n"));
        assert_eq!(
            read_file(&dir, "plan.md", MAX_SPEC_FILE_BYTES).unwrap(),
            None
        );
        assert_eq!(
            spec_dir(&r, ".nostd/specs/SPEC-001-a").unwrap(),
            Some(dir.clone())
        );
        assert_eq!(spec_dir(&r, ".nostd/specs/SPEC-002-b").unwrap(), None);
        assert_eq!(list_spec_dirs(&r).unwrap(), ["SPEC-001-a"]);
        // No temp files are left behind.
        let left: Vec<_> = fs::read_dir(&dir).unwrap().collect();
        assert_eq!(left.len(), 1);
    }

    #[test]
    fn size_limit_applies_to_reads_and_writes() {
        let (_t, r) = root();
        let specs = specs_root(&r, true).unwrap().unwrap();
        let dir = create_spec_dir(&specs, "SPEC-001-a").unwrap();
        let big = vec![b'a'; MAX_SPEC_FILE_BYTES as usize + 1];
        assert!(matches!(
            write_file(&dir, "spec.md", &big, MAX_SPEC_FILE_BYTES),
            Err(AppError::FileTooLarge { .. })
        ));
        let exact = vec![b'a'; MAX_SPEC_FILE_BYTES as usize];
        write_file(&dir, "spec.md", &exact, MAX_SPEC_FILE_BYTES).unwrap();
        fs::write(dir.join("plan.md"), &big).unwrap();
        assert!(matches!(
            read_file(&dir, "plan.md", MAX_SPEC_FILE_BYTES),
            Err(AppError::FileTooLarge { .. })
        ));
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_are_refused_everywhere() {
        // A symlinked .nostd pointing outside the repository.
        let (_t, r) = root();
        let (_o, outside) = root();
        fs::create_dir_all(outside.join("specs/SPEC-001-a")).unwrap();
        symlink(&outside, r.join(".nostd")).unwrap();
        assert!(matches!(specs_root(&r, true), Err(AppError::PathEscape(_))));
        assert!(matches!(
            spec_dir(&r, ".nostd/specs/SPEC-001-a"),
            Err(AppError::PathEscape(_))
        ));

        // A symlinked spec folder.
        let (_t, r) = root();
        let specs = specs_root(&r, true).unwrap().unwrap();
        symlink(outside.join("specs/SPEC-001-a"), specs.join("SPEC-001-a")).unwrap();
        assert!(matches!(
            spec_dir(&r, ".nostd/specs/SPEC-001-a"),
            Err(AppError::PathEscape(_))
        ));
        assert!(list_spec_dirs(&r).unwrap().is_empty());

        // A symlinked (and a dangling) file inside a real spec folder.
        let dir = create_spec_dir(&specs, "SPEC-002-b").unwrap();
        fs::write(outside.join("secret.md"), "x").unwrap();
        symlink(outside.join("secret.md"), dir.join("spec.md")).unwrap();
        symlink(outside.join("missing.md"), dir.join("plan.md")).unwrap();
        assert!(matches!(
            read_file(&dir, "spec.md", MAX_SPEC_FILE_BYTES),
            Err(AppError::PathEscape(_))
        ));
        assert!(matches!(
            write_file(&dir, "spec.md", b"y", MAX_SPEC_FILE_BYTES),
            Err(AppError::PathEscape(_))
        ));
        assert!(matches!(
            write_file(&dir, "plan.md", b"y", MAX_SPEC_FILE_BYTES),
            Err(AppError::PathEscape(_))
        ));
        assert_eq!(fs::read_to_string(outside.join("secret.md")).unwrap(), "x");
        assert!(!outside.join("missing.md").exists());
    }

    #[test]
    fn manifest_round_trips_without_paths() {
        let m = Manifest {
            schema: 1,
            id: "SPEC-001".into(),
            title: "T".into(),
            state: "draft".into(),
            created_at: 5,
            revision: 1,
            scope: vec![ManifestRepo {
                name: "api".into(),
                role: Some("home".into()),
            }],
        };
        let s = manifest_json(&m).unwrap();
        assert!(s.contains("\"createdAt\": 5"));
        assert_eq!(parse_manifest(s.as_bytes()).unwrap(), m);
        assert!(parse_manifest(b"{").is_err());
        assert!(parse_manifest(
            br#"{"schema":2,"id":"x","title":"t","state":"draft","createdAt":1,"revision":1}"#
        )
        .is_err());
    }
}
