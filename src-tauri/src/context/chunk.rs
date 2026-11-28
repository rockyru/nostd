//! Line-based chunking (CE §6 fallback; no Tree-sitter by ADR 0003 §6).

/// A chunk closes at the first blank line once it has this many lines...
pub const CHUNK_MIN_LINES: usize = 60;
/// ...and always closes at this many lines.
pub const CHUNK_MAX_LINES: usize = 120;
/// Also closes at about 1200 estimated tokens (CE §6 initial chunk cap).
pub const CHUNK_MAX_CHARS: usize = 4_800;
/// A trailing remainder shorter than this is merged into the previous chunk
/// when that stays within the caps.
const CHUNK_TAIL_MERGE_LINES: usize = 10;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    /// 1-based, inclusive.
    pub start_line: u32,
    pub end_line: u32,
    pub body: String,
}

/// Estimated tokens: characters / 4, rounded up. An estimate, never exact.
pub fn estimate_tokens(chars: usize) -> usize {
    chars.div_ceil(4)
}

pub fn chunk_text(text: &str) -> Vec<Chunk> {
    let mut out: Vec<Chunk> = Vec::new();
    let mut cur: Vec<&str> = Vec::new();
    let mut cur_chars = 0usize;
    let mut start = 1usize;

    let flush = |out: &mut Vec<Chunk>, cur: &mut Vec<&str>, start: usize, chars: &mut usize| {
        if !cur.is_empty() && cur.iter().any(|l| !l.trim().is_empty()) {
            out.push(Chunk {
                start_line: start as u32,
                end_line: (start + cur.len() - 1) as u32,
                body: cur.join("\n"),
            });
        }
        cur.clear();
        *chars = 0;
    };

    for (idx, raw) in text.lines().enumerate() {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if cur.is_empty() {
            start = idx + 1;
        }
        cur.push(line);
        cur_chars += line.len() + 1;
        let at_blank = line.trim().is_empty();
        if cur.len() >= CHUNK_MAX_LINES
            || cur_chars >= CHUNK_MAX_CHARS
            || (cur.len() >= CHUNK_MIN_LINES && at_blank)
        {
            flush(&mut out, &mut cur, start, &mut cur_chars);
        }
    }

    // Merge a short tail into the previous chunk when it fits.
    if !cur.is_empty() && cur.len() < CHUNK_TAIL_MERGE_LINES {
        if let Some(prev) = out.last_mut() {
            let lines = (prev.end_line - prev.start_line + 1) as usize + cur.len();
            if prev.end_line as usize + 1 == start
                && lines <= CHUNK_MAX_LINES
                && prev.body.len() + cur_chars <= CHUNK_MAX_CHARS
            {
                prev.body.push('\n');
                prev.body.push_str(&cur.join("\n"));
                prev.end_line = (start + cur.len() - 1) as u32;
                cur.clear();
            }
        }
    }
    flush(&mut out, &mut cur, start, &mut cur_chars);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn numbered(n: usize, blank_every: usize) -> String {
        (1..=n)
            .map(|i| {
                if blank_every > 0 && i % blank_every == 0 {
                    String::new()
                } else {
                    format!("line {i}")
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn breaks_at_blank_lines_within_bounds_and_keeps_line_numbers() {
        let text = numbered(300, 25);
        let chunks = chunk_text(&text);
        assert!(chunks.len() >= 3);
        let mut expected_start = 1;
        for c in &chunks {
            let lines = (c.end_line - c.start_line + 1) as usize;
            assert!(lines <= CHUNK_MAX_LINES);
            assert_eq!(c.start_line, expected_start);
            assert_eq!(c.body.split('\n').count(), lines);
            expected_start = c.end_line + 1;
        }
        // First chunk closes at the first blank line at or after line 60.
        assert_eq!(chunks[0].end_line, 75);
        // Line 300 is a trailing empty line, which `lines()` does not yield.
        assert_eq!(chunks.last().unwrap().end_line, 299);
    }

    #[test]
    fn forces_a_break_without_blank_lines_and_merges_short_tail() {
        let chunks = chunk_text(&numbered(245, 0));
        assert_eq!(chunks[0].end_line, 120);
        assert_eq!(chunks[1].start_line, 121);
        // 5-line tail would exceed 120 when merged, so it stays separate.
        assert_eq!(chunks.len(), 3);
        let merged = chunk_text(&numbered(65, 0));
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].end_line, 65);
    }

    #[test]
    fn caps_chunk_size_by_estimated_tokens() {
        let long = (0..200)
            .map(|_| "y".repeat(200))
            .collect::<Vec<_>>()
            .join("\n");
        for c in chunk_text(&long) {
            assert!(c.body.len() <= CHUNK_MAX_CHARS + 201);
            assert!(estimate_tokens(c.body.len()) <= 1_300);
        }
        assert!(chunk_text("\n\n  \n").is_empty());
        assert_eq!(estimate_tokens(9), 3);
    }
}
