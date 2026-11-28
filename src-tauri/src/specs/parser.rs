//! Read-only `spec.md` parser (SC-04, `docs/spec-driven.md` §7).
//!
//! Extraction never changes the source: the caller keeps the raw bytes and
//! this module only reports what it found. Sections are `## ` headings
//! (matched case-insensitively against the native template), requirements
//! are `- REQ-001: text` items, acceptance criteria `- AC-001 (REQ-001): …`
//! items and clarifications `- Q-001: question` items (with an optional
//! nested `- Answer: …`) under "Assumptions and open questions". Front
//! matter, fenced code and unknown sections are skipped, never rewritten.
//! Problems (duplicates, unknown references, malformed ids) are diagnostics,
//! never errors.

use std::collections::HashSet;

use serde::Serialize;

/// Bumped whenever extraction rules change (stored on artifact bindings).
pub const PARSER_VERSION: i64 = 1;
/// Longest requirement / criterion / question / answer text kept.
pub const MAX_ITEM_CHARS: usize = 2_000;
/// Most items of one kind extracted from one file.
pub const MAX_ITEMS: usize = 2_000;
/// Most diagnostics reported for one file.
pub const MAX_DIAGNOSTICS: usize = 200;
const MAX_OPTIONS: usize = 20;
const MAX_TITLE_CHARS: usize = 200;

/// Template headings (lower case), in template order.
pub const TEMPLATE_SECTIONS: [&str; 10] = [
    "problem and desired outcome",
    "scope and non-goals",
    "user stories",
    "functional requirements",
    "nonfunctional requirements",
    "constraints and dependencies",
    "assumptions and open questions",
    "acceptance criteria",
    "risks and rollout considerations",
    "decisions and revision history",
];
const QUESTIONS_SECTION: &str = "assumptions and open questions";
/// Sections whose absence is reported (the others are optional prose).
const EXPECTED_SECTIONS: [&str; 2] = ["functional requirements", "acceptance criteria"];

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Info,
    Warning,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Diagnostic {
    pub severity: Severity,
    /// Stable machine code, e.g. `duplicate_id`.
    pub code: &'static str,
    pub message: String,
    /// 1-based line in the file, when there is one.
    pub line: Option<u32>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Section {
    /// Heading text as written.
    pub heading: String,
    /// Whether it is one of the template headings.
    pub known: bool,
    pub line: u32,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Requirement {
    pub key: String,
    pub text: String,
    pub line: u32,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AcceptanceCriterion {
    pub key: String,
    pub requirement_key: Option<String>,
    pub text: String,
    pub mandatory: bool,
    pub line: u32,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Clarification {
    pub key: String,
    pub question: String,
    pub options: Vec<String>,
    /// From a nested `- Answer: …` item.
    pub answer: Option<String>,
    pub line: u32,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ParsedSpec {
    /// First `# ` heading.
    pub title: Option<String>,
    pub has_front_matter: bool,
    pub sections: Vec<Section>,
    pub requirements: Vec<Requirement>,
    pub acceptance: Vec<AcceptanceCriterion>,
    pub clarifications: Vec<Clarification>,
    pub diagnostics: Vec<Diagnostic>,
}

impl ParsedSpec {
    fn diag(&mut self, severity: Severity, code: &'static str, message: String, line: Option<u32>) {
        if self.diagnostics.len() < MAX_DIAGNOSTICS {
            self.diagnostics.push(Diagnostic {
                severity,
                code,
                message,
                line,
            });
        } else if self.diagnostics.len() == MAX_DIAGNOSTICS {
            self.diagnostics.push(Diagnostic {
                severity: Severity::Info,
                code: "too_many_diagnostics",
                message: format!("More than {MAX_DIAGNOSTICS} diagnostics; the rest are hidden"),
                line: None,
            });
        }
    }
}

/// Splits `text` into lines without their `\n` / `\r\n` terminators.
fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l))
}

/// Number of leading columns (tab = 4) and the rest of the line.
fn indent(line: &str) -> (usize, &str) {
    let mut cols = 0;
    for (i, c) in line.char_indices() {
        match c {
            ' ' => cols += 1,
            '\t' => cols += 4,
            _ => return (cols, &line[i..]),
        }
    }
    (cols, "")
}

/// Content of a `-`, `*` or `+` list item.
fn list_item(rest: &str) -> Option<&str> {
    let mut chars = rest.chars();
    match chars.next() {
        Some('-' | '*' | '+') => {}
        _ => return None,
    }
    let after = &rest[1..];
    if after.starts_with([' ', '\t']) {
        Some(after.trim())
    } else {
        None
    }
}

/// `## Heading ##` → `Heading` for headings of exactly `level` `#`s.
fn heading(rest: &str, level: usize) -> Option<&str> {
    let hashes = rest.bytes().take_while(|b| *b == b'#').count();
    if hashes != level {
        return None;
    }
    let after = &rest[level..];
    if !after.is_empty() && !after.starts_with([' ', '\t']) {
        return None;
    }
    let t = after.trim();
    let t = t.trim_end_matches('#');
    Some(t.trim_end())
}

fn normalize_heading(h: &str) -> String {
    let lower = h.trim().to_lowercase();
    // Accept the common hyphenated spelling of the template heading.
    if lower == "non-functional requirements" {
        return "nonfunctional requirements".into();
    }
    lower
}

/// `PREFIX-` + 3..=6 ASCII digits at the start of `s`: the key and the rest.
fn split_key<'a>(s: &'a str, prefix: &str) -> Option<(&'a str, &'a str)> {
    let body = s.strip_prefix(prefix)?;
    let digits = body.bytes().take_while(u8::is_ascii_digit).count();
    if !(3..=6).contains(&digits) {
        return None;
    }
    let end = prefix.len() + digits;
    // `REQ-0012x` is not a key.
    if s[end..]
        .chars()
        .next()
        .is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '-')
    {
        return None;
    }
    Some((&s[..end], &s[end..]))
}

/// Whether `s` starts like an id of this kind (`REQ-…`), well formed or not.
fn looks_like(s: &str, prefix: &str) -> bool {
    s.starts_with(prefix)
}

/// Bounds item text by characters (never splitting a code point).
fn bounded(parsed: &mut ParsedSpec, text: &str, line: u32) -> String {
    if text.chars().count() <= MAX_ITEM_CHARS {
        return text.to_string();
    }
    parsed.diag(
        Severity::Warning,
        "text_truncated",
        format!("Text longer than {MAX_ITEM_CHARS} characters is shortened in the index"),
        Some(line),
    );
    text.chars().take(MAX_ITEM_CHARS).collect()
}

struct Fence {
    marker: char,
    len: usize,
}

fn fence_open(rest: &str) -> Option<Fence> {
    let marker = rest.chars().next()?;
    if marker != '`' && marker != '~' {
        return None;
    }
    let len = rest.chars().take_while(|c| *c == marker).count();
    (len >= 3).then_some(Fence { marker, len })
}

/// Parses `spec.md` text. Pure and total: any input yields a result.
pub fn parse_spec(source: &str) -> ParsedSpec {
    let text = source.strip_prefix('\u{feff}').unwrap_or(source);
    let all: Vec<&str> = lines(text).collect();
    let mut p = ParsedSpec::default();

    // Front matter: `---` on the first line up to the next `---` / `...`.
    let mut start = 0;
    if all.first().is_some_and(|l| l.trim_end() == "---") {
        if let Some(end) = all
            .iter()
            .skip(1)
            .position(|l| matches!(l.trim_end(), "---" | "..."))
        {
            p.has_front_matter = true;
            start = end + 2;
        }
    }

    let mut section: Option<String> = None;
    let mut fence: Option<(Fence, u32)> = None;
    let mut req_keys: HashSet<String> = HashSet::new();
    let mut ac_keys: HashSet<String> = HashSet::new();
    let mut q_keys: HashSet<String> = HashSet::new();
    // Index into `p.clarifications` of the question nested items attach to.
    let mut open_q: Option<usize> = None;
    let mut over_limit: HashSet<&'static str> = HashSet::new();

    for (i, raw) in all.iter().enumerate().skip(start) {
        let line_no = (i + 1) as u32;
        let (cols, rest) = indent(raw);

        if let Some((f, _)) = &fence {
            if cols <= 3 {
                if let Some(close) = fence_open(rest) {
                    let tail = rest.trim_start_matches(close.marker);
                    if close.marker == f.marker && close.len >= f.len && tail.trim().is_empty() {
                        fence = None;
                    }
                }
            }
            continue;
        }
        if cols <= 3 {
            if let Some(f) = fence_open(rest) {
                fence = Some((f, line_no));
                open_q = None;
                continue;
            }
        }
        if rest.is_empty() {
            continue;
        }

        if cols <= 3 {
            if let Some(h) = heading(rest, 1) {
                if p.title.is_none() && !h.is_empty() {
                    p.title = Some(h.chars().take(MAX_TITLE_CHARS).collect());
                }
                open_q = None;
                continue;
            }
            if let Some(h) = heading(rest, 2) {
                let norm = normalize_heading(h);
                p.sections.push(Section {
                    heading: h.to_string(),
                    known: TEMPLATE_SECTIONS.contains(&norm.as_str()),
                    line: line_no,
                });
                section = Some(norm);
                open_q = None;
                continue;
            }
            // Deeper headings (`###`) stay inside the current section.
        }

        let Some(item) = list_item(rest) else {
            continue;
        };

        // Nested items (answers / options) belong to the open question.
        if cols >= 2 {
            if let Some(qi) = open_q {
                let lower = item.to_lowercase();
                if lower.starts_with("answer:") {
                    let ans = item["answer:".len()..].trim();
                    let ans = bounded(&mut p, ans, line_no);
                    if p.clarifications[qi].answer.is_some() {
                        let key = p.clarifications[qi].key.clone();
                        p.diag(
                            Severity::Warning,
                            "duplicate_answer",
                            format!("{key} has more than one answer; the first is used"),
                            Some(line_no),
                        );
                    } else if !ans.is_empty() {
                        p.clarifications[qi].answer = Some(ans);
                    }
                } else if lower.starts_with("options:") {
                    let opts: Vec<String> = item["options:".len()..]
                        .split('|')
                        .map(str::trim)
                        .filter(|o| !o.is_empty())
                        .take(MAX_OPTIONS)
                        .map(|o| o.chars().take(200).collect())
                        .collect();
                    p.clarifications[qi].options = opts;
                }
            }
            continue;
        }
        open_q = None;

        if looks_like(item, "REQ-") {
            match split_key(item, "REQ-").and_then(|(k, r)| r.strip_prefix(':').map(|t| (k, t))) {
                None => p.diag(
                    Severity::Warning,
                    "malformed_id",
                    "Expected `- REQ-NNN: text` (three to six digits, then a colon)".into(),
                    Some(line_no),
                ),
                Some((key, body)) => {
                    if !req_keys.insert(key.to_string()) {
                        p.diag(
                            Severity::Warning,
                            "duplicate_id",
                            format!("{key} is defined more than once; the first is used"),
                            Some(line_no),
                        );
                    } else if p.requirements.len() >= MAX_ITEMS {
                        if over_limit.insert("REQ") {
                            p.diag(
                                Severity::Warning,
                                "too_many_items",
                                format!("Only the first {MAX_ITEMS} requirements are indexed"),
                                Some(line_no),
                            );
                        }
                    } else {
                        let body = body.trim();
                        if body.is_empty() {
                            p.diag(
                                Severity::Warning,
                                "empty_text",
                                format!("{key} has no text"),
                                Some(line_no),
                            );
                        }
                        let text = bounded(&mut p, body, line_no);
                        p.requirements.push(Requirement {
                            key: key.to_string(),
                            text,
                            line: line_no,
                        });
                    }
                }
            }
            continue;
        }

        if looks_like(item, "AC-") {
            let Some((key, after)) = split_key(item, "AC-") else {
                p.diag(
                    Severity::Warning,
                    "malformed_id",
                    "Expected `- AC-NNN (REQ-NNN): text`".into(),
                    Some(line_no),
                );
                continue;
            };
            let after = after.trim_start();
            let (req, after) = if let Some(inner) = after.strip_prefix('(') {
                let Some(close) = inner.find(')') else {
                    p.diag(
                        Severity::Warning,
                        "malformed_id",
                        format!("{key}: unclosed requirement reference"),
                        Some(line_no),
                    );
                    continue;
                };
                let r = inner[..close].trim();
                match split_key(r, "REQ-") {
                    Some((rk, "")) => (Some(rk.to_string()), inner[close + 1..].trim_start()),
                    _ => {
                        p.diag(
                            Severity::Warning,
                            "malformed_id",
                            format!("{key}: `({r})` is not a single REQ-NNN reference"),
                            Some(line_no),
                        );
                        continue;
                    }
                }
            } else {
                (None, after)
            };
            let Some(body) = after.strip_prefix(':') else {
                p.diag(
                    Severity::Warning,
                    "malformed_id",
                    format!("{key}: expected a colon before the criterion text"),
                    Some(line_no),
                );
                continue;
            };
            if !ac_keys.insert(key.to_string()) {
                p.diag(
                    Severity::Warning,
                    "duplicate_id",
                    format!("{key} is defined more than once; the first is used"),
                    Some(line_no),
                );
                continue;
            }
            if p.acceptance.len() >= MAX_ITEMS {
                if over_limit.insert("AC") {
                    p.diag(
                        Severity::Warning,
                        "too_many_items",
                        format!("Only the first {MAX_ITEMS} acceptance criteria are indexed"),
                        Some(line_no),
                    );
                }
                continue;
            }
            let body = body.trim();
            if body.is_empty() {
                p.diag(
                    Severity::Warning,
                    "empty_text",
                    format!("{key} has no text"),
                    Some(line_no),
                );
            }
            let text = bounded(&mut p, body, line_no);
            p.acceptance.push(AcceptanceCriterion {
                key: key.to_string(),
                requirement_key: req,
                text,
                mandatory: true,
                line: line_no,
            });
            continue;
        }

        if section.as_deref() == Some(QUESTIONS_SECTION) && looks_like(item, "Q-") {
            match split_key(item, "Q-").and_then(|(k, r)| r.strip_prefix(':').map(|t| (k, t))) {
                None => p.diag(
                    Severity::Warning,
                    "malformed_id",
                    "Expected `- Q-NNN: question`".into(),
                    Some(line_no),
                ),
                Some((key, body)) => {
                    if !q_keys.insert(key.to_string()) {
                        p.diag(
                            Severity::Warning,
                            "duplicate_id",
                            format!("{key} is defined more than once; the first is used"),
                            Some(line_no),
                        );
                    } else if p.clarifications.len() >= MAX_ITEMS {
                        if over_limit.insert("Q") {
                            p.diag(
                                Severity::Warning,
                                "too_many_items",
                                format!("Only the first {MAX_ITEMS} questions are indexed"),
                                Some(line_no),
                            );
                        }
                    } else {
                        let question = bounded(&mut p, body.trim(), line_no);
                        p.clarifications.push(Clarification {
                            key: key.to_string(),
                            question,
                            options: Vec::new(),
                            answer: None,
                            line: line_no,
                        });
                        open_q = Some(p.clarifications.len() - 1);
                    }
                }
            }
        }
    }

    if let Some((_, line)) = fence {
        p.diag(
            Severity::Info,
            "unclosed_code_fence",
            "A code block is not closed; items after it are not indexed".into(),
            Some(line),
        );
    }

    // Cross-reference checks.
    let unknown: Vec<(String, String, u32)> = p
        .acceptance
        .iter()
        .filter_map(|ac| match &ac.requirement_key {
            Some(r) if !req_keys.contains(r) => Some((ac.key.clone(), r.clone(), ac.line)),
            _ => None,
        })
        .collect();
    for (ac, r, line) in unknown {
        p.diag(
            Severity::Warning,
            "unknown_requirement",
            format!("{ac} references {r}, which is not defined"),
            Some(line),
        );
    }
    let unlinked: Vec<(String, u32)> = p
        .acceptance
        .iter()
        .filter(|ac| ac.requirement_key.is_none())
        .map(|ac| (ac.key.clone(), ac.line))
        .collect();
    for (ac, line) in unlinked {
        p.diag(
            Severity::Info,
            "missing_requirement_link",
            format!("{ac} does not name a requirement"),
            Some(line),
        );
    }
    let covered: HashSet<&str> = p
        .acceptance
        .iter()
        .filter_map(|ac| ac.requirement_key.as_deref())
        .collect();
    let uncovered: Vec<(String, u32)> = p
        .requirements
        .iter()
        .filter(|r| !covered.contains(r.key.as_str()))
        .map(|r| (r.key.clone(), r.line))
        .collect();
    for (r, line) in uncovered {
        p.diag(
            Severity::Info,
            "requirement_without_criteria",
            format!("{r} has no acceptance criterion"),
            Some(line),
        );
    }
    for expected in EXPECTED_SECTIONS {
        if !p
            .sections
            .iter()
            .any(|s| normalize_heading(&s.heading) == expected)
        {
            let mut name = expected.to_string();
            if let Some(c) = name.get_mut(0..1) {
                c.make_ascii_uppercase();
            }
            p.diag(
                Severity::Info,
                "missing_section",
                format!("No \"## {name}\" section"),
                None,
            );
        }
    }
    p
}

/// The native template for a new spec (`docs/spec-driven.md` §7). `title`
/// must already be validated (one line, no control characters).
pub fn spec_template(title: &str) -> String {
    format!(
        "# {title}

## Problem and desired outcome

## Scope and non-goals

## User stories

## Functional requirements

- REQ-001: Describe the first requirement.

## Nonfunctional requirements

## Constraints and dependencies

## Assumptions and open questions

## Acceptance criteria

- AC-001 (REQ-001): Given …, when …, then …

## Risks and rollout considerations

## Decisions and revision history
"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn codes(p: &ParsedSpec) -> Vec<&'static str> {
        p.diagnostics.iter().map(|d| d.code).collect()
    }

    #[test]
    fn template_parses_cleanly() {
        let src = spec_template("Login rate limit");
        let p = parse_spec(&src);
        assert_eq!(p.title.as_deref(), Some("Login rate limit"));
        assert_eq!(p.sections.len(), TEMPLATE_SECTIONS.len());
        assert!(p.sections.iter().all(|s| s.known));
        assert_eq!(p.requirements.len(), 1);
        assert_eq!(p.requirements[0].key, "REQ-001");
        assert_eq!(p.acceptance.len(), 1);
        assert_eq!(p.acceptance[0].requirement_key.as_deref(), Some("REQ-001"));
        assert!(p.diagnostics.is_empty(), "{:?}", p.diagnostics);
    }

    #[test]
    fn parsing_never_touches_the_source() {
        let src = spec_template("T");
        let before = src.clone();
        let _ = parse_spec(&src);
        assert_eq!(src.as_bytes(), before.as_bytes());
    }

    #[test]
    fn headings_match_case_insensitively_and_unknown_sections_are_kept() {
        let src = "# T\n\n## FUNCTIONAL Requirements ##\n- REQ-001: a\n\n## Glossary\nfoo\n### Sub\n- REQ-002: b\n";
        let p = parse_spec(src);
        assert_eq!(p.sections.len(), 2);
        assert!(p.sections[0].known);
        assert_eq!(p.sections[0].heading, "FUNCTIONAL Requirements");
        assert!(!p.sections[1].known);
        assert_eq!(p.sections[1].heading, "Glossary");
        // Items are extracted from any section, including unknown ones.
        assert_eq!(p.requirements.len(), 2);
    }

    #[test]
    fn front_matter_is_skipped() {
        let src =
            "---\ntitle: x\nitems:\n- REQ-999: not a requirement\n---\n# Real\n- REQ-001: yes\n";
        let p = parse_spec(src);
        assert!(p.has_front_matter);
        assert_eq!(p.title.as_deref(), Some("Real"));
        assert_eq!(p.requirements.len(), 1);
        assert_eq!(p.requirements[0].key, "REQ-001");
        // An unclosed `---` is a rule, not front matter.
        let p = parse_spec("---\n- REQ-001: a\n");
        assert!(!p.has_front_matter);
        assert_eq!(p.requirements.len(), 1);
    }

    #[test]
    fn code_fences_are_skipped() {
        let src = "```md\n- REQ-001: in code\n```\n- REQ-002: out\n~~~~\n- REQ-003: x\n~~~\n- REQ-004: still code\n~~~~\n";
        let p = parse_spec(src);
        let keys: Vec<_> = p.requirements.iter().map(|r| r.key.as_str()).collect();
        assert_eq!(keys, ["REQ-002"]);
        let p = parse_spec("```\n- REQ-001: a\n");
        assert!(p.requirements.is_empty());
        assert!(codes(&p).contains(&"unclosed_code_fence"));
    }

    #[test]
    fn duplicates_and_unknown_references_are_diagnostics() {
        let src = "## Functional requirements\n- REQ-001: a\n- REQ-001: again\n## Acceptance criteria\n- AC-001 (REQ-001): ok\n- AC-002 (REQ-009): dangling\n- AC-002 (REQ-001): dup\n- AC-003: no link\n";
        let p = parse_spec(src);
        assert_eq!(p.requirements.len(), 1);
        assert_eq!(p.requirements[0].text, "a");
        assert_eq!(p.acceptance.len(), 3);
        let c = codes(&p);
        assert_eq!(c.iter().filter(|c| **c == "duplicate_id").count(), 2);
        assert!(c.contains(&"unknown_requirement"));
        assert!(c.contains(&"missing_requirement_link"));
        let unknown = p
            .diagnostics
            .iter()
            .find(|d| d.code == "unknown_requirement")
            .unwrap();
        assert_eq!(unknown.line, Some(6));
    }

    #[test]
    fn malformed_ids_are_diagnostics() {
        let src = "- REQ-1: short\n- REQ-0001x: suffix\n- REQ-002 no colon\n- AC-001 (REQ-1): bad ref\n- AC-002 (REQ-001, REQ-002): two\n- AC-003 (REQ-001 missing close\n- REQ-003: fine\n";
        let p = parse_spec(src);
        assert_eq!(p.requirements.len(), 1);
        assert!(p.acceptance.is_empty());
        assert_eq!(
            codes(&p).iter().filter(|c| **c == "malformed_id").count(),
            6
        );
        // Words that merely start with the letters are not ids.
        let p = parse_spec("- ACME support\n- REQUIRED: yes\n");
        assert!(p.diagnostics.iter().all(|d| d.code != "malformed_id"));
    }

    #[test]
    fn clarifications_with_answers_and_options() {
        let src = "## Assumptions and open questions\n- Q-001: Which IdP?\n  - Options: Okta | Entra | Google\n  - Answer: Okta\n  - Answer: second\n- Q-002: Rate per IP?\n- Q-001: dup\n## Other\n- Q-003: not in the section\n";
        let p = parse_spec(src);
        assert_eq!(p.clarifications.len(), 2);
        assert_eq!(p.clarifications[0].answer.as_deref(), Some("Okta"));
        assert_eq!(p.clarifications[0].options, ["Okta", "Entra", "Google"]);
        assert_eq!(p.clarifications[1].answer, None);
        let c = codes(&p);
        assert!(c.contains(&"duplicate_answer"));
        assert!(c.contains(&"duplicate_id"));
    }

    #[test]
    fn unicode_text_is_handled() {
        let src = "# Überblick 🚀\n- REQ-001: Benutzer können sich anmelden — schnell ✓\n- AC-001 (REQ-001): Given 日本語, when …, then ok\n";
        let p = parse_spec(src);
        assert_eq!(p.title.as_deref(), Some("Überblick 🚀"));
        assert_eq!(
            p.requirements[0].text,
            "Benutzer können sich anmelden — schnell ✓"
        );
        assert_eq!(p.acceptance[0].text, "Given 日本語, when …, then ok");
        // Long multibyte text is truncated on a character boundary.
        let long = format!("- REQ-002: {}\n", "é".repeat(MAX_ITEM_CHARS + 10));
        let p = parse_spec(&long);
        assert_eq!(p.requirements[0].text.chars().count(), MAX_ITEM_CHARS);
        assert!(codes(&p).contains(&"text_truncated"));
    }

    #[test]
    fn crlf_and_bom_are_handled() {
        let src = "\u{feff}# T\r\n\r\n## Functional requirements\r\n- REQ-001: a\r\n## Assumptions and open questions\r\n- Q-001: q\r\n  - Answer: yes\r\n## Acceptance criteria\r\n- AC-001 (REQ-001): b\r\n";
        let p = parse_spec(src);
        assert_eq!(p.title.as_deref(), Some("T"));
        assert_eq!(p.requirements[0].text, "a");
        assert_eq!(p.acceptance[0].text, "b");
        assert_eq!(p.clarifications[0].answer.as_deref(), Some("yes"));
        assert!(p.diagnostics.is_empty(), "{:?}", p.diagnostics);
        // CRLF front matter.
        let p = parse_spec("---\r\na: b\r\n---\r\n- REQ-001: x\r\n");
        assert!(p.has_front_matter);
        assert_eq!(p.requirements.len(), 1);
    }

    #[test]
    fn missing_sections_and_uncovered_requirements_are_info() {
        let p = parse_spec("# T\n- REQ-001: a\n");
        let c = codes(&p);
        assert_eq!(c.iter().filter(|c| **c == "missing_section").count(), 2);
        assert!(c.contains(&"requirement_without_criteria"));
        assert!(p.diagnostics.iter().all(|d| d.severity == Severity::Info));
    }

    #[test]
    fn diagnostics_and_items_are_bounded() {
        let mut src = String::new();
        for _ in 0..(MAX_DIAGNOSTICS + 50) {
            src.push_str("- REQ-1: bad\n");
        }
        let p = parse_spec(&src);
        assert_eq!(p.diagnostics.len(), MAX_DIAGNOSTICS + 1);
        let mut src = String::new();
        for i in 0..(MAX_ITEMS + 5) {
            src.push_str(&format!("- REQ-{:04}: r\n", i + 1));
        }
        let p = parse_spec(&src);
        assert_eq!(p.requirements.len(), MAX_ITEMS);
    }

    #[test]
    fn arbitrary_input_never_panics() {
        for s in [
            "",
            "\n",
            "#",
            "##",
            "- ",
            "-",
            "- REQ-",
            "- AC-001 (",
            "- AC-001 ()",
            "\u{feff}",
            "---",
            "```",
            "  - Answer: x",
            "\t- REQ-001: tab",
            "## Assumptions and open questions\n  - Answer: orphan",
        ] {
            let _ = parse_spec(s);
        }
    }
}
