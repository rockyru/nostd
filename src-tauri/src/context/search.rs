//! Basic lexical search over the index (development aid; SC-08 adds the
//! real retrieval pipeline).

use serde::Serialize;

use crate::context::chunk::estimate_tokens;
use crate::context::db::{ContextDb, SearchRow};
use crate::error::AppError;

pub const MAX_QUERY_CHARS: usize = 512;
pub const MAX_QUERY_TERMS: usize = 16;
const MAX_TERM_CHARS: usize = 64;
pub const MAX_SEARCH_LIMIT: usize = 50;
pub const DEFAULT_SEARCH_LIMIT: usize = 20;
/// Snippet: the first matching line with this many lines of context each side.
const SNIPPET_CONTEXT_LINES: usize = 2;
pub const MAX_SNIPPET_CHARS: usize = 600;

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ContextSearchHit {
    pub repo_id: String,
    pub relative_path: String,
    pub start_line: i64,
    pub end_line: i64,
    /// First line of `snippet` in the file.
    pub snippet_start_line: i64,
    pub snippet: String,
    /// SQLite FTS5 bm25: lower (more negative) is a better match.
    pub bm25: f64,
    /// Whole chunk, characters / 4. An estimate, not a tokenizer count.
    pub estimated_tokens: usize,
}

/// Lower-cased alphanumeric terms (FTS5 `unicode61` splits on everything
/// else, including `_`), deduplicated and bounded.
pub fn query_terms(query: &str) -> Vec<String> {
    let mut terms: Vec<String> = Vec::new();
    for raw in query.split(|c: char| !c.is_alphanumeric()) {
        if raw.is_empty() {
            continue;
        }
        let t: String = raw.to_lowercase().chars().take(MAX_TERM_CHARS).collect();
        if !terms.contains(&t) {
            terms.push(t);
        }
        if terms.len() >= MAX_QUERY_TERMS {
            break;
        }
    }
    terms
}

/// An FTS5 expression that cannot inject operators: every term is a
/// quoted string, joined with OR (ranking is left to bm25).
pub fn fts_expression(terms: &[String]) -> String {
    terms
        .iter()
        .map(|t| format!("\"{}\"", t.replace('"', "")))
        .collect::<Vec<_>>()
        .join(" OR ")
}

/// BM25 search over the enabled roots of `repo_ids` in `workspace_id`
/// (shared by the app and the context CLI).
pub fn search_db(
    db: &ContextDb,
    workspace_id: &str,
    repo_ids: &[String],
    query: &str,
    limit: usize,
) -> Result<Vec<ContextSearchHit>, AppError> {
    let terms = query_terms(query);
    if terms.is_empty() {
        return Ok(Vec::new());
    }
    let mut root_ids = Vec::new();
    for repo in repo_ids {
        if let Some(r) = db.root(workspace_id, repo)? {
            if r.enabled {
                root_ids.push(r.id);
            }
        }
    }
    let rows = db.search(
        workspace_id,
        &root_ids,
        &fts_expression(&terms),
        limit.clamp(1, MAX_SEARCH_LIMIT),
    )?;
    // The index holds raw text: secret-looking snippets are withheld
    // (SC-17 hardening; retrieval and preview already scan bodies).
    Ok(rows
        .into_iter()
        .map(|r| {
            let mut h = to_hit(r, &terms);
            if crate::context::retrieve::contains_secret(&h.snippet) {
                h.snippet = WITHHELD_SNIPPET.into();
            }
            h
        })
        .collect())
}

pub const WITHHELD_SNIPPET: &str = "[withheld: possible secret]";

pub fn to_hit(row: SearchRow, terms: &[String]) -> ContextSearchHit {
    let lines: Vec<&str> = row.body.lines().collect();
    let first = lines
        .iter()
        .position(|l| {
            let lower = l.to_lowercase();
            terms.iter().any(|t| lower.contains(t.as_str()))
        })
        .unwrap_or(0);
    let from = first.saturating_sub(SNIPPET_CONTEXT_LINES);
    let to = (first + SNIPPET_CONTEXT_LINES + 1).min(lines.len());
    let mut snippet = String::new();
    for line in &lines[from..to] {
        if !snippet.is_empty() {
            snippet.push('\n');
        }
        snippet.push_str(line);
    }
    if snippet.chars().count() > MAX_SNIPPET_CHARS {
        snippet = snippet.chars().take(MAX_SNIPPET_CHARS).collect::<String>() + "…";
    }
    ContextSearchHit {
        repo_id: row.repo_id,
        relative_path: row.relative_path,
        start_line: row.start_line,
        end_line: row.end_line,
        snippet_start_line: row.start_line + from as i64,
        snippet,
        bm25: row.score,
        estimated_tokens: estimate_tokens(row.body.chars().count()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terms_are_bounded_and_operators_are_neutralised() {
        assert_eq!(
            query_terms("parse_config OR \"x\" NEAR(a b) parse"),
            vec!["parse", "config", "or", "x", "near", "a", "b"]
        );
        let many = (0..40)
            .map(|i| format!("t{i}"))
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(query_terms(&many).len(), MAX_QUERY_TERMS);
        assert_eq!(fts_expression(&query_terms("a* b")), "\"a\" OR \"b\"");
        assert!(query_terms("  -- ** ").is_empty());
    }

    #[test]
    fn snippet_is_centred_on_the_first_match_and_bounded() {
        let body = (1..=20)
            .map(|i| {
                if i == 10 {
                    "fn Needle() {}".into()
                } else {
                    format!("l{i}")
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        let hit = to_hit(
            SearchRow {
                repo_id: "r".into(),
                relative_path: "a.rs".into(),
                start_line: 101,
                end_line: 120,
                body,
                score: -1.0,
            },
            &["needle".into()],
        );
        assert_eq!(hit.snippet_start_line, 108);
        assert_eq!(hit.snippet.lines().count(), 5);
        assert!(hit.snippet.contains("Needle"));
        let long = to_hit(
            SearchRow {
                repo_id: "r".into(),
                relative_path: "a.rs".into(),
                start_line: 1,
                end_line: 1,
                body: "z".repeat(5_000),
                score: -1.0,
            },
            &["q".into()],
        );
        assert!(long.snippet.chars().count() <= MAX_SNIPPET_CHARS + 1);
        assert_eq!(long.estimated_tokens, 1_250);
    }
}
