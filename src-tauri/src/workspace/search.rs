use std::fs;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};

use crate::error::AppError;
use crate::workspace::{path_to_slash, MAX_FILE_BYTES};

const ALLOWED_RG_BINARIES: &[&str] = &["/opt/homebrew/bin/rg", "/usr/local/bin/rg", "/usr/bin/rg"];

const IGNORED_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "dist",
    ".pnpm-store",
    "vendor",
];

const MAX_LINE_CHARS: usize = 240;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SearchMatch {
    pub relative_path: String,
    pub line_number: usize,
    pub column: usize,
    pub line_text: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SearchResponse {
    pub matches: Vec<SearchMatch>,
    pub truncated: bool,
    pub engine: String,
}

#[derive(Debug, Deserialize)]
struct RgEvent {
    #[serde(rename = "type")]
    event_type: String,
    data: Option<RgMatchData>,
}

#[derive(Debug, Deserialize)]
struct RgMatchData {
    path: RgText,
    lines: RgText,
    line_number: Option<usize>,
    #[serde(default)]
    submatches: Vec<RgSubmatch>,
}

#[derive(Debug, Deserialize)]
struct RgText {
    text: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RgSubmatch {
    start: usize,
}

pub fn search_workspace(
    root: &Path,
    query: &str,
    case_sensitive: bool,
    max_results: usize,
) -> Result<SearchResponse, AppError> {
    if query.contains('\0') {
        return Err(AppError::InvalidPath(
            "Search query cannot contain NUL bytes".into(),
        ));
    }
    if query.trim().is_empty() {
        return Ok(SearchResponse {
            matches: Vec::new(),
            truncated: false,
            engine: if find_allowlisted_rg().is_some() {
                "ripgrep".into()
            } else {
                "builtin".into()
            },
        });
    }

    let limit = max_results.clamp(1, 500);
    if let Some(rg_bin) = find_allowlisted_rg() {
        return search_with_rg(rg_bin, root, query, case_sensitive, limit);
    }

    search_fallback(root, query, case_sensitive, limit)
}

fn find_allowlisted_rg() -> Option<&'static str> {
    ALLOWED_RG_BINARIES
        .iter()
        .copied()
        .find(|path| Path::new(path).is_file())
}

fn search_with_rg(
    rg_bin: &str,
    root: &Path,
    query: &str,
    case_sensitive: bool,
    limit: usize,
) -> Result<SearchResponse, AppError> {
    let mut cmd = Command::new(rg_bin);
    cmd.current_dir(root)
        .args([
            "--json",
            "--fixed-strings",
            "--max-count",
            "50",
            "--max-filesize",
            "2M",
            "--no-messages",
            "--glob",
            "!.git/*",
            "--glob",
            "!node_modules/*",
            "--glob",
            "!target/*",
            "--glob",
            "!dist/*",
            "--glob",
            "!.pnpm-store/*",
            "--glob",
            "!vendor/*",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    if !case_sensitive {
        cmd.arg("--ignore-case");
    }

    cmd.arg("--").arg(query).arg(".");

    let mut child = cmd
        .spawn()
        .map_err(|e| AppError::SearchError(format!("Failed spawning {rg_bin}: {e}")))?;

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| AppError::SearchError("Missing ripgrep stdout handle".into()))?;

    let reader = BufReader::new(stdout);
    let mut matches = Vec::new();
    let mut truncated = false;

    for line_res in reader.lines() {
        let line = match line_res {
            Ok(l) => l,
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(AppError::SearchError(format!(
                    "Failed reading ripgrep output: {e}"
                )));
            }
        };

        let Ok(event) = serde_json::from_str::<RgEvent>(&line) else {
            continue;
        };
        if event.event_type != "match" {
            continue;
        }
        let Some(data) = event.data else {
            continue;
        };
        let (Some(raw_path), Some(raw_line), Some(line_number)) =
            (data.path.text, data.lines.text, data.line_number)
        else {
            continue;
        };

        if matches.len() >= limit {
            truncated = true;
            let _ = child.kill();
            break;
        }

        let clean_path = raw_path.strip_prefix("./").unwrap_or(&raw_path).to_string();
        let column = data.submatches.first().map(|s| s.start + 1).unwrap_or(1);

        matches.push(SearchMatch {
            relative_path: clean_path,
            line_number,
            column,
            line_text: truncate_line(&raw_line),
        });
    }

    let status = child
        .wait()
        .map_err(|e| AppError::SearchError(format!("Failed waiting for ripgrep: {e}")))?;

    // rg exits 0 on matches found, 1 on no matches, 2 on error (unless we killed it on limit).
    if !truncated && !matches!(status.code(), Some(0) | Some(1)) {
        return Err(AppError::SearchError(format!(
            "ripgrep exited with status {:?}",
            status.code()
        )));
    }

    Ok(SearchResponse {
        matches,
        truncated,
        engine: "ripgrep".into(),
    })
}

fn search_fallback(
    root: &Path,
    query: &str,
    case_sensitive: bool,
    limit: usize,
) -> Result<SearchResponse, AppError> {
    let canonical_root = fs::canonicalize(root)?;
    let mut matches = Vec::new();
    let mut truncated = false;
    let needle_lower = if case_sensitive {
        String::new()
    } else {
        query.to_lowercase()
    };

    walk_dir(
        &canonical_root,
        &canonical_root,
        query,
        &needle_lower,
        case_sensitive,
        limit,
        &mut matches,
        &mut truncated,
    )?;

    Ok(SearchResponse {
        matches,
        truncated,
        engine: "builtin".into(),
    })
}

#[allow(clippy::too_many_arguments)]
fn walk_dir(
    root: &Path,
    dir: &Path,
    query: &str,
    query_lower: &str,
    case_sensitive: bool,
    limit: usize,
    matches: &mut Vec<SearchMatch>,
    truncated: &mut bool,
) -> Result<(), AppError> {
    if *truncated {
        return Ok(());
    }

    let mut entries = fs::read_dir(dir)?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .collect::<Vec<_>>();
    entries.sort();

    for path in entries {
        if *truncated {
            return Ok(());
        }

        let Some(name_os) = path.file_name() else {
            continue;
        };
        let name = name_os.to_string_lossy();
        if IGNORED_DIRS.contains(&name.as_ref())
            || name == ".DS_Store"
            || name.starts_with(".nostd-tmp-")
        {
            continue;
        }

        let Ok(sym_meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        let target = if sym_meta.file_type().is_symlink() {
            let Ok(canon) = fs::canonicalize(&path) else {
                continue;
            };
            if !canon.starts_with(root) {
                continue;
            }
            canon
        } else {
            path.clone()
        };

        let Ok(meta) = fs::metadata(&target) else {
            continue;
        };
        if meta.is_dir() {
            walk_dir(
                root,
                &target,
                query,
                query_lower,
                case_sensitive,
                limit,
                matches,
                truncated,
            )?;
            continue;
        }

        if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
            continue;
        }

        let Ok(bytes) = fs::read(&target) else {
            continue;
        };
        if bytes.contains(&0) {
            continue;
        }
        let Ok(text) = String::from_utf8(bytes) else {
            continue;
        };

        let rel = match path.strip_prefix(root) {
            Ok(r) => path_to_slash(r),
            Err(_) => continue,
        };

        for (idx, line) in text.lines().enumerate() {
            let col_opt = if case_sensitive {
                line.find(query).map(|pos| pos + 1)
            } else {
                line.to_lowercase().find(query_lower).map(|pos| pos + 1)
            };

            if let Some(column) = col_opt {
                if matches.len() >= limit {
                    *truncated = true;
                    return Ok(());
                }
                matches.push(SearchMatch {
                    relative_path: rel.clone(),
                    line_number: idx + 1,
                    column,
                    line_text: truncate_line(line),
                });
            }
        }
    }

    Ok(())
}

fn truncate_line(raw: &str) -> String {
    let trimmed = raw.trim_end_matches(['\r', '\n']);
    let mut out = String::new();
    for (idx, ch) in trimmed.chars().enumerate() {
        if idx >= MAX_LINE_CHARS {
            out.push_str("...");
            break;
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn searches_literals_ignores_excluded_dirs_and_caps_results() {
        let dir = tempdir().expect("tempdir");
        fs::create_dir_all(dir.path().join("src")).expect("src dir");
        fs::create_dir_all(dir.path().join(".git")).expect(".git dir");
        fs::create_dir_all(dir.path().join("node_modules/pkg")).expect("node_modules dir");

        fs::write(
            dir.path().join("src/app.ts"),
            "const alpha = 1;\nconst AlphaBeta = 2;\nconst flagLike = '--files';\n",
        )
        .expect("write app.ts");
        fs::write(dir.path().join(".git/HEAD"), "alpha inside git\n").expect("write git HEAD");
        fs::write(
            dir.path().join("node_modules/pkg/index.js"),
            "const alpha = 'ignored';\n",
        )
        .expect("write node_modules");

        // Case-insensitive search skips .git and node_modules
        let ci = search_workspace(dir.path(), "alpha", false, 50).expect("ci search");
        assert_eq!(ci.matches.len(), 2);
        assert!(ci.matches.iter().all(|m| m.relative_path == "src/app.ts"));
        assert!(!ci.truncated);

        // Case-sensitive search matches only lowercase alpha
        let cs = search_workspace(dir.path(), "alpha", true, 50).expect("cs search");
        assert_eq!(cs.matches.len(), 1);
        assert_eq!(cs.matches[0].line_number, 1);

        // Flag-like literal does not act as a CLI option
        let flag = search_workspace(dir.path(), "--files", true, 50).expect("flag literal search");
        assert_eq!(flag.matches.len(), 1);
        assert_eq!(flag.matches[0].line_number, 3);

        // max_results truncates properly
        let many_lines = (1..=10)
            .map(|i| format!("needle line {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        fs::write(dir.path().join("src/many.txt"), many_lines).expect("write many.txt");
        let capped = search_workspace(dir.path(), "needle", true, 3).expect("capped search");
        assert_eq!(capped.matches.len(), 3);
        assert!(capped.truncated);
    }
}
