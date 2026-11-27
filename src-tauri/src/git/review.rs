//! Collects the change set for an AI code review.

use std::fs;
use std::path::Path;
use std::process::Command;

use serde::Serialize;

use super::{git_bin, is_inside_work_tree, read_worktree_text, run_git};
use crate::error::AppError;
use crate::workspace::normalize_relative;

/// Which changes a code review covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ReviewDiffScope {
    /// Staged + unstaged tracked changes against HEAD, plus untracked files.
    WorkingTree,
    /// Only what is staged in the index.
    Staged,
}

/// Raw, unredacted change set for a review. Callers must redact and bound it
/// before it leaves the process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewDiff {
    pub branch: Option<String>,
    pub files: Vec<String>,
    pub diff: String,
}

const MAX_UNTRACKED_REVIEW_FILES: usize = 30;

fn exclude_pathspecs(excludes: &[String]) -> Vec<String> {
    let mut specs = vec![".".to_string()];
    for pattern in excludes {
        let p = pattern.trim();
        if p.is_empty() || p.contains('\0') {
            continue;
        }
        specs.push(format!(":(exclude,glob){p}"));
    }
    specs
}

fn has_head(root: &Path) -> bool {
    Command::new(git_bin())
        .current_dir(root)
        .env("GIT_TERMINAL_PROMPT", "0")
        .args(["rev-parse", "--verify", "--quiet", "HEAD"])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn glob_matches(pattern: &str, path: &str) -> bool {
    // Minimal `**/name`, `*.ext` and literal matching for untracked files;
    // tracked files are filtered by git pathspecs.
    let p = pattern.trim();
    if let Some(rest) = p.strip_prefix("**/") {
        return path == rest || path.ends_with(&format!("/{rest}")) || glob_matches(rest, path);
    }
    if let Some(ext) = p.strip_prefix("*.") {
        return path.ends_with(&format!(".{ext}"));
    }
    if let Some(dir) = p.strip_suffix("/**") {
        return path.starts_with(&format!("{dir}/"));
    }
    path == p
}

pub fn git_review_diff(
    root: &Path,
    scope: ReviewDiffScope,
    excludes: &[String],
) -> Result<ReviewDiff, AppError> {
    if !is_inside_work_tree(root)? {
        return Err(AppError::GitError(
            "Current workspace is not a git repository".into(),
        ));
    }
    let canonical_root = fs::canonicalize(root)?;
    let specs = exclude_pathspecs(excludes);
    let base: Vec<&str> = match scope {
        ReviewDiffScope::Staged => vec!["diff", "--cached"],
        ReviewDiffScope::WorkingTree if has_head(root) => vec!["diff", "HEAD"],
        // Fresh repo without commits: everything tracked is staged-new.
        ReviewDiffScope::WorkingTree => vec!["diff", "--cached"],
    };
    let common = ["--no-color", "--no-ext-diff", "-U3"];

    let mut diff_args: Vec<&str> = base.clone();
    diff_args.extend(common);
    diff_args.push("--");
    diff_args.extend(specs.iter().map(String::as_str));
    let diff_out = run_git(root, &diff_args)?;
    let mut diff = String::from_utf8_lossy(&diff_out.stdout).into_owned();

    let mut name_args: Vec<&str> = base.clone();
    name_args.extend(["--name-only", "-z", "--"]);
    name_args.extend(specs.iter().map(String::as_str));
    let names_out = run_git(root, &name_args)?;
    let mut files: Vec<String> = String::from_utf8_lossy(&names_out.stdout)
        .split('\0')
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();

    if scope == ReviewDiffScope::WorkingTree {
        let untracked_out = run_git(root, &["ls-files", "--others", "--exclude-standard", "-z"])?;
        let untracked: Vec<String> = String::from_utf8_lossy(&untracked_out.stdout)
            .split('\0')
            .filter(|s| !s.is_empty())
            .filter(|p| !excludes.iter().any(|g| glob_matches(g, p)))
            .map(str::to_string)
            .collect();
        for rel in untracked.iter().take(MAX_UNTRACKED_REVIEW_FILES) {
            let Ok(norm) = normalize_relative(rel) else {
                continue;
            };
            let content = match read_worktree_text(&canonical_root, &norm, rel) {
                Ok(Some(text)) => text,
                // Binary, oversized, or unreadable: list it without content.
                _ => String::from("(binary or too large to include)"),
            };
            diff.push_str(&format!(
                "diff --git a/{rel} b/{rel}\nnew file (untracked)\n--- /dev/null\n+++ b/{rel}\n"
            ));
            for line in content.lines() {
                diff.push('+');
                diff.push_str(line);
                diff.push('\n');
            }
            files.push(rel.clone());
        }
        if untracked.len() > MAX_UNTRACKED_REVIEW_FILES {
            diff.push_str(&format!(
                "\n({} more untracked files omitted)\n",
                untracked.len() - MAX_UNTRACKED_REVIEW_FILES
            ));
        }
    }

    let branch = run_git(root, &["rev-parse", "--abbrev-ref", "HEAD"])
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|b| !b.is_empty() && b != "HEAD");

    Ok(ReviewDiff {
        branch,
        files,
        diff,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn git(dir: &Path, args: &[&str]) {
        let out = Command::new(git_bin())
            .current_dir(dir)
            .env("GIT_TERMINAL_PROMPT", "0")
            .args([
                "-c",
                "user.name=nostd-test",
                "-c",
                "user.email=test@nostd.local",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .expect("run git");
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    fn collects_tracked_staged_and_untracked_changes_with_excludes() {
        let dir = tempdir().expect("tempdir");
        let repo = dir.path();
        git(repo, &["init", "-q", "-b", "main"]);
        fs::write(repo.join("a.txt"), "one\n").unwrap();
        fs::write(repo.join("Cargo.lock"), "lock\n").unwrap();
        git(repo, &["add", "."]);
        git(repo, &["commit", "-q", "-m", "init"]);

        fs::write(repo.join("a.txt"), "one\ntwo\n").unwrap();
        fs::write(repo.join("Cargo.lock"), "lock2\n").unwrap();
        fs::write(repo.join("new.rs"), "fn main() {}\n").unwrap();
        fs::write(repo.join("pnpm-lock.yaml"), "x\n").unwrap();
        fs::write(repo.join("staged.txt"), "s\n").unwrap();
        git(repo, &["add", "staged.txt"]);

        let excludes = vec!["**/Cargo.lock".to_string(), "**/pnpm-lock.yaml".to_string()];
        let wt = git_review_diff(repo, ReviewDiffScope::WorkingTree, &excludes).expect("diff");
        assert_eq!(wt.branch.as_deref(), Some("main"));
        assert!(wt.files.contains(&"a.txt".to_string()));
        assert!(wt.files.contains(&"staged.txt".to_string()));
        assert!(wt.files.contains(&"new.rs".to_string()));
        assert!(!wt
            .files
            .iter()
            .any(|f| f.ends_with(".lock") || f.ends_with(".yaml")));
        assert!(wt.diff.contains("+two"));
        assert!(wt.diff.contains("+fn main() {}"));
        assert!(!wt.diff.contains("lock2"));

        let staged = git_review_diff(repo, ReviewDiffScope::Staged, &excludes).expect("staged");
        assert_eq!(staged.files, vec!["staged.txt".to_string()]);
    }

    #[test]
    fn rejects_non_repo_and_matches_globs() {
        let dir = tempdir().expect("tempdir");
        assert!(git_review_diff(dir.path(), ReviewDiffScope::WorkingTree, &[]).is_err());
        assert!(glob_matches("**/yarn.lock", "web/yarn.lock"));
        assert!(glob_matches("**/yarn.lock", "yarn.lock"));
        assert!(glob_matches("*.min.js", "dist/app.min.js"));
        assert!(glob_matches("vendor/**", "vendor/x/y.rs"));
        assert!(!glob_matches("vendor/**", "src/vendor.rs"));
    }
}
