//! Collects the change set for an AI code review.

use std::fs;
use std::path::Path;
use std::process::Command;

use serde::Serialize;

use super::{
    git_bin, is_inside_work_tree, read_worktree_text, run_git, validate_branch_name, NOT_A_GIT_REPO,
};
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
    /// Everything on the current branch since it forked from a base branch
    /// (pull request review). Never committable.
    Branch,
}

/// Raw, unredacted change set for a review. Callers must redact and bound it
/// before it leaves the process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewDiff {
    pub branch: Option<String>,
    pub files: Vec<String>,
    pub diff: String,
    /// Changed files that are part of the change set (and of a commit of it)
    /// but not in `diff`: excluded by pattern, or untracked past the cap.
    pub unreviewed_files: Vec<String>,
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

/// Merge base of HEAD with `base` (preferring `origin/<base>`).
fn merge_base(root: &Path, base: &str) -> Result<String, AppError> {
    validate_branch_name(base)?;
    for candidate in [format!("origin/{base}"), base.to_string()] {
        if let Ok(out) = run_git(root, &["merge-base", &candidate, "HEAD"]) {
            let sha = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !sha.is_empty() {
                return Ok(sha);
            }
        }
    }
    Err(AppError::GitError(format!(
        "Base branch '{base}' was not found locally. Fetch it first."
    )))
}

pub fn git_review_diff(
    root: &Path,
    scope: ReviewDiffScope,
    excludes: &[String],
    base_ref: Option<&str>,
) -> Result<ReviewDiff, AppError> {
    if !is_inside_work_tree(root)? {
        return Err(AppError::GitError(NOT_A_GIT_REPO.into()));
    }
    let canonical_root = fs::canonicalize(root)?;
    let specs = exclude_pathspecs(excludes);
    let fork_point = match scope {
        ReviewDiffScope::Branch => {
            let base = base_ref
                .map(str::trim)
                .filter(|b| !b.is_empty())
                .ok_or_else(|| AppError::GitError("A base branch is required.".into()))?;
            Some(merge_base(root, base)?)
        }
        _ => None,
    };
    let base: Vec<&str> = match scope {
        ReviewDiffScope::Branch => vec!["diff", fork_point.as_deref().unwrap_or("HEAD")],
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

    // Everything the change set holds, to name what the excludes hid.
    let mut unreviewed: Vec<String> = Vec::new();
    if specs.len() > 1 {
        let mut all_args: Vec<&str> = base.clone();
        all_args.extend(["--name-only", "-z", "--", "."]);
        let all_out = run_git(root, &all_args)?;
        unreviewed.extend(
            String::from_utf8_lossy(&all_out.stdout)
                .split('\0')
                .filter(|s| !s.is_empty() && !files.iter().any(|f| f == s))
                .map(str::to_string),
        );
    }

    if scope == ReviewDiffScope::WorkingTree {
        let untracked_out = run_git(root, &["ls-files", "--others", "--exclude-standard", "-z"])?;
        let (untracked, hidden): (Vec<String>, Vec<String>) =
            String::from_utf8_lossy(&untracked_out.stdout)
                .split('\0')
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .partition(|p| !excludes.iter().any(|g| glob_matches(g, p)));
        unreviewed.extend(hidden);
        unreviewed.extend(untracked.iter().skip(MAX_UNTRACKED_REVIEW_FILES).cloned());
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
        unreviewed_files: unreviewed,
    })
}

/// Lines added/removed in one file of a review diff.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ReviewFileStat {
    pub path: String,
    pub additions: u32,
    pub deletions: u32,
}

/// Per-file +/- counts parsed from a review diff (including the synthetic
/// untracked-file entries `git_review_diff` appends). Binary files count 0/0.
pub fn diff_file_stats(diff: &str) -> Vec<ReviewFileStat> {
    let mut out: Vec<ReviewFileStat> = Vec::new();
    let mut in_body = false;
    for line in diff.lines() {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            // "a/<old> b/<new>": the new path follows the last " b/".
            let path = rest
                .rfind(" b/")
                .map(|i| rest[i + 3..].to_string())
                .unwrap_or_else(|| rest.to_string());
            out.push(ReviewFileStat {
                path,
                additions: 0,
                deletions: 0,
            });
            in_body = false;
            continue;
        }
        let Some(cur) = out.last_mut() else {
            continue;
        };
        if !in_body {
            if line.starts_with("+++ ") || line.starts_with("@@") {
                in_body = true;
            }
            continue;
        }
        if line.starts_with('+') {
            cur.additions += 1;
        } else if line.starts_with('-') {
            cur.deletions += 1;
        }
    }
    out
}

/// Result of committing an approved change set.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ReviewCommitResult {
    pub sha: String,
    pub branch: Option<String>,
}

const MAX_COMMIT_MESSAGE_CHARS: usize = 5_000;

fn git_with_index(root: &Path, index: &Path, args: &[&str]) -> Result<String, AppError> {
    let out = Command::new(git_bin())
        .current_dir(root)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_INDEX_FILE", index)
        .args(args)
        .output()
        .map_err(|e| AppError::GitError(format!("Failed executing git: {e}")))?;
    if !out.status.success() {
        return Err(AppError::GitError(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn index_path(root: &Path) -> Result<std::path::PathBuf, AppError> {
    let out = run_git(root, &["rev-parse", "--git-path", "index"])?;
    let rel = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let p = Path::new(&rel);
    Ok(if p.is_absolute() {
        p.to_path_buf()
    } else {
        root.join(p)
    })
}

/// Git tree id of exactly what a commit of `scope` would contain right now,
/// computed without touching the real index. Any edit after the review
/// changes it, so an approval can be bound to the reviewed change set.
pub fn review_tree_id(root: &Path, scope: ReviewDiffScope) -> Result<String, AppError> {
    if scope == ReviewDiffScope::Branch {
        return Err(AppError::GitError(
            "Branch reviews are not committable.".into(),
        ));
    }
    let index = index_path(root)?;
    // A private copy of the index per call: the real index is never locked or
    // written, and concurrent calls (a refresh and a commit check) can't collide.
    static NEXT_TMP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT_TMP.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = index.with_extension(format!("nostd-review-{}-{n}", std::process::id()));
    if index.exists() {
        fs::copy(&index, &tmp)?;
    }
    let result = if scope == ReviewDiffScope::Staged {
        git_with_index(root, &tmp, &["write-tree"])
    } else {
        git_with_index(root, &tmp, &["add", "-A"])
            .and_then(|_| git_with_index(root, &tmp, &["write-tree"]))
    };
    let _ = fs::remove_file(&tmp);
    result
}

/// Commits the change set only if it is still the one the user approved.
/// Runs a normal `git commit`, so hooks and signing config apply.
pub fn git_commit_approved(
    root: &Path,
    scope: ReviewDiffScope,
    approved_tree: &str,
    message: &str,
) -> Result<ReviewCommitResult, AppError> {
    let message = message.trim();
    if message.is_empty() {
        return Err(AppError::GitError("The commit message is empty.".into()));
    }
    if message.chars().count() > MAX_COMMIT_MESSAGE_CHARS || message.contains('\0') {
        return Err(AppError::GitError("The commit message is too long.".into()));
    }
    if !approved_tree.chars().all(|c| c.is_ascii_hexdigit()) || approved_tree.len() < 40 {
        return Err(AppError::GitError("Invalid approval fingerprint.".into()));
    }
    if review_tree_id(root, scope)? != approved_tree {
        return Err(AppError::GitError(
            "The changes were edited after the review. Run the review again before committing."
                .into(),
        ));
    }
    if scope == ReviewDiffScope::WorkingTree {
        run_git(root, &["add", "-A"])?;
    }
    run_git(root, &["commit", "-q", "-m", message])?;
    let sha_out = run_git(root, &["rev-parse", "HEAD"])?;
    let branch_out = run_git(root, &["branch", "--show-current"])?;
    let branch = String::from_utf8_lossy(&branch_out.stdout)
        .trim()
        .to_string();
    Ok(ReviewCommitResult {
        sha: String::from_utf8_lossy(&sha_out.stdout).trim().to_string(),
        branch: (!branch.is_empty()).then_some(branch),
    })
}

/// Pull request opened from an approved review.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ReviewPublishResult {
    pub branch: String,
    pub url: String,
}

const MAX_PR_TITLE_CHARS: usize = 256;
const MAX_PR_BODY_CHARS: usize = 20_000;

/// Checks a publish request before anything leaves the machine; returns the
/// current branch.
fn check_publish(
    root: &Path,
    approved_sha: &str,
    base: &str,
    title: &str,
    body: &str,
) -> Result<String, AppError> {
    validate_branch_name(base)?;
    let title = title.trim();
    if title.is_empty()
        || title.chars().count() > MAX_PR_TITLE_CHARS
        || title.contains(['\n', '\r', '\0'])
    {
        return Err(AppError::GitError(
            "The pull request title must be one line of up to 256 characters.".into(),
        ));
    }
    if body.chars().count() > MAX_PR_BODY_CHARS || body.contains('\0') {
        return Err(AppError::GitError(
            "The pull request description is too long.".into(),
        ));
    }
    let branch_out = run_git(root, &["branch", "--show-current"])?;
    let branch = String::from_utf8_lossy(&branch_out.stdout)
        .trim()
        .to_string();
    if branch.is_empty() {
        return Err(AppError::GitError(
            "HEAD is detached; switch to a branch first.".into(),
        ));
    }
    if branch == base {
        return Err(AppError::GitError(format!(
            "You are on '{base}'. Create a feature branch before opening a pull request."
        )));
    }
    let head_out = run_git(root, &["rev-parse", "HEAD"])?;
    let head = String::from_utf8_lossy(&head_out.stdout).trim().to_string();
    if head != approved_sha.trim() {
        return Err(AppError::GitError(
            "HEAD is no longer the approved commit. Review the new changes first.".into(),
        ));
    }
    Ok(branch)
}

/// Pushes the approved commit's branch to `origin` (never forced) and opens a
/// pull request with the GitHub CLI. Only called from the user's click.
pub fn publish_approved_commit(
    root: &Path,
    approved_sha: &str,
    base: &str,
    title: &str,
    body: &str,
    draft: bool,
) -> Result<ReviewPublishResult, AppError> {
    let branch = check_publish(root, approved_sha, base, title, body)?;
    run_git(
        root,
        &["push", "-u", "origin", &format!("{branch}:{branch}")],
    )?;

    let gh = crate::platform::resolve_gh_binary().ok_or_else(|| {
        AppError::GitError("GitHub CLI (`gh`) was not found. The branch was pushed.".into())
    })?;
    let mut args = vec![
        "pr",
        "create",
        "--base",
        base,
        "--head",
        &branch,
        "--title",
        title.trim(),
        "--body-file",
        "-",
    ];
    if draft {
        args.push("--draft");
    }
    let mut child = Command::new(gh)
        .current_dir(root)
        .env("GH_PROMPT_DISABLED", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .args(&args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| AppError::GitError(format!("Failed to run gh: {e}")))?;
    if let Some(mut stdin) = child.stdin.take() {
        use std::io::Write;
        stdin.write_all(body.as_bytes())?;
    }
    let out = child
        .wait_with_output()
        .map_err(|e| AppError::GitError(format!("gh failed: {e}")))?;
    if !out.status.success() {
        return Err(AppError::GitError(format!(
            "The branch was pushed, but opening the pull request failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    let url = String::from_utf8_lossy(&out.stdout)
        .lines()
        .rev()
        .map(str::trim)
        .find(|l| l.starts_with("https://"))
        .unwrap_or_default()
        .to_string();
    Ok(ReviewPublishResult { branch, url })
}

#[cfg(test)]
mod tests {
    #[test]
    fn diff_file_stats_counts_hunks_and_untracked_files() {
        let diff = "diff --git a/src/a.rs b/src/a.rs\nindex 1..2 100644\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,3 +1,3 @@\n ctx\n-old\n--- not a header\n+new\n+more\ndiff --git a/img.png b/img.png\nBinary files a/img.png and b/img.png differ\ndiff --git a/new.txt b/new.txt\nnew file (untracked)\n--- /dev/null\n+++ b/new.txt\n+one\n+two\n\n(3 more untracked files omitted)\n";
        let stats = diff_file_stats(diff);
        assert_eq!(
            stats,
            vec![
                ReviewFileStat {
                    path: "src/a.rs".into(),
                    additions: 2,
                    deletions: 2
                },
                ReviewFileStat {
                    path: "img.png".into(),
                    additions: 0,
                    deletions: 0
                },
                ReviewFileStat {
                    path: "new.txt".into(),
                    additions: 2,
                    deletions: 0
                },
            ]
        );
        assert!(diff_file_stats("").is_empty());
    }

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
        let wt =
            git_review_diff(repo, ReviewDiffScope::WorkingTree, &excludes, None).expect("diff");
        assert_eq!(wt.branch.as_deref(), Some("main"));
        // Excluded files are still part of the change set a commit takes.
        assert_eq!(wt.unreviewed_files, vec!["Cargo.lock", "pnpm-lock.yaml"]);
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

        let staged =
            git_review_diff(repo, ReviewDiffScope::Staged, &excludes, None).expect("staged");
        assert_eq!(staged.files, vec!["staged.txt".to_string()]);
    }

    #[test]
    fn rejects_non_repo_and_matches_globs() {
        let dir = tempdir().expect("tempdir");
        assert!(git_review_diff(dir.path(), ReviewDiffScope::WorkingTree, &[], None).is_err());
        assert!(glob_matches("**/yarn.lock", "web/yarn.lock"));
        assert!(glob_matches("**/yarn.lock", "yarn.lock"));
        assert!(glob_matches("*.min.js", "dist/app.min.js"));
        assert!(glob_matches("vendor/**", "vendor/x/y.rs"));
        assert!(!glob_matches("vendor/**", "src/vendor.rs"));
    }

    #[test]
    fn concurrent_fingerprints_agree_and_never_touch_the_real_index() {
        let dir = tempdir().expect("tempdir");
        let repo = dir.path();
        git(repo, &["init", "-q", "-b", "main"]);
        git(repo, &["config", "user.name", "nostd-test"]);
        git(repo, &["config", "user.email", "test@nostd.local"]);
        git(repo, &["config", "commit.gpgsign", "false"]);
        fs::write(repo.join("a.txt"), "one\n").unwrap();
        git(repo, &["add", "a.txt"]);
        git(repo, &["commit", "-q", "-m", "init"]);
        fs::write(repo.join("a.txt"), "two\n").unwrap();
        git(repo, &["add", "a.txt"]);
        fs::write(repo.join("b.txt"), "untracked\n").unwrap();

        let index = index_path(repo).unwrap();
        let before = fs::read(&index).unwrap();
        let handles: Vec<_> = (0..8)
            .map(|i| {
                let repo = repo.to_path_buf();
                std::thread::spawn(move || {
                    let scope = if i % 2 == 0 {
                        ReviewDiffScope::WorkingTree
                    } else {
                        ReviewDiffScope::Staged
                    };
                    (scope, review_tree_id(&repo, scope).expect("fingerprint"))
                })
            })
            .collect();
        let results: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        let working: Vec<_> = results
            .iter()
            .filter(|(s, _)| *s == ReviewDiffScope::WorkingTree)
            .map(|(_, t)| t.clone())
            .collect();
        let staged: Vec<_> = results
            .iter()
            .filter(|(s, _)| *s == ReviewDiffScope::Staged)
            .map(|(_, t)| t.clone())
            .collect();
        assert!(working.windows(2).all(|w| w[0] == w[1]));
        assert!(staged.windows(2).all(|w| w[0] == w[1]));
        assert_ne!(
            working[0], staged[0],
            "untracked b.txt is only in the working-tree set"
        );
        assert_eq!(fs::read(&index).unwrap(), before, "real index unchanged");
        let leftovers = fs::read_dir(index.parent().unwrap())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().contains("nostd-review"))
            .count();
        assert_eq!(leftovers, 0, "temporary indexes are cleaned up");
    }

    #[test]
    fn approved_commit_is_bound_to_the_reviewed_tree() {
        let dir = tempdir().expect("tempdir");
        let repo = dir.path();
        git(repo, &["init", "-q", "-b", "main"]);
        git(repo, &["config", "user.name", "nostd-test"]);
        git(repo, &["config", "user.email", "test@nostd.local"]);
        git(repo, &["config", "commit.gpgsign", "false"]);
        fs::write(repo.join("a.txt"), "one\n").unwrap();
        git(repo, &["add", "a.txt"]);
        git(repo, &["commit", "-q", "-m", "init"]);

        fs::write(repo.join("a.txt"), "two\n").unwrap();
        fs::write(repo.join("new.txt"), "new\n").unwrap();
        let tree = review_tree_id(repo, ReviewDiffScope::WorkingTree).unwrap();
        // Fingerprinting must not stage anything.
        let staged = run_git(repo, &["diff", "--cached", "--name-only"]).unwrap();
        assert!(staged.stdout.is_empty());
        assert_eq!(
            tree,
            review_tree_id(repo, ReviewDiffScope::WorkingTree).unwrap()
        );

        fs::write(repo.join("a.txt"), "three\n").unwrap();
        let err =
            git_commit_approved(repo, ReviewDiffScope::WorkingTree, &tree, "msg").unwrap_err();
        assert!(err.to_string().contains("edited after the review"));

        fs::write(repo.join("a.txt"), "two\n").unwrap();
        let res = git_commit_approved(repo, ReviewDiffScope::WorkingTree, &tree, "Reviewed change")
            .unwrap();
        assert_eq!(res.sha.len(), 40);
        assert_eq!(res.branch.as_deref(), Some("main"));
        let status = run_git(repo, &["status", "--porcelain"]).unwrap();
        assert!(status.stdout.is_empty());
        assert!(git_commit_approved(repo, ReviewDiffScope::WorkingTree, "zz", "m").is_err());
    }

    #[test]
    fn branch_scope_diffs_against_the_fork_point() {
        let dir = tempdir().expect("tempdir");
        let repo = dir.path();
        git(repo, &["init", "-q", "-b", "main"]);
        fs::write(repo.join("a.txt"), "one\n").unwrap();
        git(repo, &["add", "a.txt"]);
        git(repo, &["commit", "-q", "-m", "init"]);
        git(repo, &["checkout", "-q", "-b", "feature"]);
        fs::write(repo.join("b.txt"), "feature\n").unwrap();
        git(repo, &["add", "b.txt"]);
        git(repo, &["commit", "-q", "-m", "feature"]);
        git(repo, &["checkout", "-q", "main"]);
        fs::write(repo.join("a.txt"), "main moved on\n").unwrap();
        git(repo, &["commit", "-q", "-am", "main"]);
        git(repo, &["checkout", "-q", "feature"]);

        let d = git_review_diff(repo, ReviewDiffScope::Branch, &[], Some("main")).unwrap();
        assert_eq!(d.files, vec!["b.txt".to_string()]);
        assert!(!d.diff.contains("main moved on"));
        assert!(git_review_diff(repo, ReviewDiffScope::Branch, &[], None).is_err());
        assert!(git_review_diff(repo, ReviewDiffScope::Branch, &[], Some("nope")).is_err());
        assert!(git_review_diff(repo, ReviewDiffScope::Branch, &[], Some("-x")).is_err());
        assert!(review_tree_id(repo, ReviewDiffScope::Branch).is_err());
    }

    #[test]
    fn publish_checks_branch_head_and_inputs_before_pushing() {
        let dir = tempdir().expect("tempdir");
        let repo = dir.path();
        git(repo, &["init", "-q", "-b", "main"]);
        fs::write(repo.join("a.txt"), "one\n").unwrap();
        git(repo, &["add", "a.txt"]);
        git(repo, &["commit", "-q", "-m", "init"]);
        let head = String::from_utf8_lossy(&run_git(repo, &["rev-parse", "HEAD"]).unwrap().stdout)
            .trim()
            .to_string();

        let on_base = check_publish(repo, &head, "main", "Title", "").unwrap_err();
        assert!(on_base.to_string().contains("feature branch"));
        git(repo, &["checkout", "-q", "-b", "feat/x"]);
        assert_eq!(
            check_publish(repo, &head, "main", "Title", "body").unwrap(),
            "feat/x"
        );
        assert!(check_publish(repo, &"0".repeat(40), "main", "Title", "").is_err());
        assert!(check_publish(repo, &head, "main", "two\nlines", "").is_err());
        assert!(check_publish(repo, &head, "main", "  ", "").is_err());
        assert!(check_publish(repo, &head, "-bad", "Title", "").is_err());
    }
}
