//! Validation for user-supplied prompt input (text + binary attachments).
//!
//! Images and PDFs travel from the webview as base64 so they never get decoded
//! as text (which corrupts them and smuggles NUL bytes into CLI arguments).
//! They are forwarded to providers as native image/document content blocks.
//! Text-like files (code, CSV, JSON, extracted DOCX text) are inlined into the
//! prompt text by the frontend instead.

use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::{Deserialize, Serialize};

use crate::error::AppError;

pub const MAX_PROMPT_ATTACHMENTS: usize = 10;
pub const MAX_PROMPT_IMAGE_BYTES: usize = 5 * 1024 * 1024;
pub const MAX_PROMPT_PDF_BYTES: usize = 10 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PromptAttachment {
    pub name: String,
    pub mime_type: String,
    /// Standard base64 (no `data:` prefix).
    pub data: String,
}

fn sniff_matches(mime: &str, bytes: &[u8]) -> bool {
    match mime {
        "image/png" => bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]),
        "image/jpeg" => bytes.starts_with(&[0xFF, 0xD8, 0xFF]),
        "image/gif" => bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a"),
        "image/webp" => bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP",
        "application/pdf" => bytes.starts_with(b"%PDF-"),
        _ => false,
    }
}

impl PromptAttachment {
    pub fn is_image(&self) -> bool {
        self.mime_type.starts_with("image/")
    }
}

/// Rejects text containing NUL bytes, which cannot be passed as a process
/// argument and indicates binary content was pasted/attached as text.
pub fn validate_prompt_text(text: &str) -> Result<(), AppError> {
    if text.contains('\0') {
        return Err(AppError::AgentError(
            "Prompt contains binary data (NUL bytes). Attach images as images, not text.".into(),
        ));
    }
    Ok(())
}

pub fn validate_prompt_attachments(attachments: &[PromptAttachment]) -> Result<(), AppError> {
    if attachments.len() > MAX_PROMPT_ATTACHMENTS {
        return Err(AppError::AgentError(format!(
            "Too many files attached ({} > {MAX_PROMPT_ATTACHMENTS})",
            attachments.len()
        )));
    }
    for att in attachments {
        let label = att.name.chars().take(80).collect::<String>();
        let max_bytes = match att.mime_type.as_str() {
            "image/png" | "image/jpeg" | "image/gif" | "image/webp" => MAX_PROMPT_IMAGE_BYTES,
            "application/pdf" => MAX_PROMPT_PDF_BYTES,
            other => {
                return Err(AppError::AgentError(format!(
                    "Unsupported attachment type for {label}: {other} (use PNG, JPEG, GIF, WebP, or PDF)"
                )));
            }
        };
        let too_large =
            || AppError::AgentError(format!("{label} exceeds {} MB", max_bytes / (1024 * 1024)));
        // Cheap upper bound before decoding.
        if att.data.len() > max_bytes.div_ceil(3) * 4 + 4 {
            return Err(too_large());
        }
        let bytes = STANDARD
            .decode(att.data.as_bytes())
            .map_err(|_| AppError::AgentError(format!("{label} is not valid base64")))?;
        if bytes.len() > max_bytes {
            return Err(too_large());
        }
        if !sniff_matches(&att.mime_type, &bytes) {
            return Err(AppError::AgentError(format!(
                "{label} content does not match its type {}",
                att.mime_type
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG_1PX: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D,
    ];

    fn img(mime: &str, bytes: &[u8]) -> PromptAttachment {
        PromptAttachment {
            name: "shot.png".into(),
            mime_type: mime.into(),
            data: STANDARD.encode(bytes),
        }
    }

    #[test]
    fn accepts_valid_png() {
        validate_prompt_attachments(&[img("image/png", PNG_1PX)]).expect("valid png");
    }

    #[test]
    fn rejects_mismatched_magic_and_bad_mime() {
        assert!(validate_prompt_attachments(&[img("image/jpeg", PNG_1PX)]).is_err());
        assert!(validate_prompt_attachments(&[img("image/svg+xml", b"<svg/>")]).is_err());
    }

    #[test]
    fn rejects_invalid_base64_and_too_many() {
        let mut bad = img("image/png", PNG_1PX);
        bad.data = "!!!".into();
        assert!(validate_prompt_attachments(&[bad]).is_err());
        let many = vec![img("image/png", PNG_1PX); MAX_PROMPT_ATTACHMENTS + 1];
        assert!(validate_prompt_attachments(&many).is_err());
    }

    #[test]
    fn accepts_pdf_and_rejects_fake_pdf() {
        validate_prompt_attachments(&[img("application/pdf", b"%PDF-1.7\n...")]).expect("pdf");
        assert!(validate_prompt_attachments(&[img("application/pdf", b"PK\x03\x04")]).is_err());
    }

    #[test]
    fn rejects_nul_in_text() {
        assert!(validate_prompt_text("hello\0world").is_err());
        validate_prompt_text("hello world").expect("plain text ok");
    }
}
