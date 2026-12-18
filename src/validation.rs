use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextError {
    Empty,
    TooLarge,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabelError {
    TooLong,
    ControlCharacter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilenameError {
    TooLong,
}

pub fn validate_text(text: &str, max_bytes: u64) -> Result<(), TextError> {
    if text.len() as u64 > max_bytes {
        return Err(TextError::TooLarge);
    }
    if text.trim().is_empty() {
        return Err(TextError::Empty);
    }
    Ok(())
}

pub fn normalize_label(input: Option<&str>, max_chars: u64) -> Result<Option<String>, LabelError> {
    let Some(input) = input else {
        return Ok(None);
    };
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed.chars().count() as u64 > max_chars {
        return Err(LabelError::TooLong);
    }
    if trimmed.chars().any(is_disallowed_label_character) {
        return Err(LabelError::ControlCharacter);
    }
    Ok(Some(trimmed.to_owned()))
}

fn is_disallowed_label_character(character: char) -> bool {
    character.is_control() || matches!(character, '\u{2028}' | '\u{2029}')
}

/// Reduce an upload filename to a safe display name.
///
/// The raw empty string is rejected by the HTTP layer before this function is
/// called; a name that becomes empty after sanitization falls back to "file".
pub fn sanitize_filename(raw: &str, max_chars: u64) -> Result<String, FilenameError> {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or(raw);
    let cleaned: String = base
        .chars()
        .filter(|character| !character.is_ascii_control())
        .collect();
    let name = if cleaned.is_empty() {
        "file".to_owned()
    } else {
        cleaned
    };
    if name.chars().count() as u64 > max_chars {
        return Err(FilenameError::TooLong);
    }
    Ok(name)
}

/// Return the sniffed MIME type and whether it may be previewed inline.
pub fn sniff_file_type(bytes: &[u8]) -> (String, bool) {
    let Some(kind) = infer::get(bytes) else {
        return ("application/octet-stream".to_owned(), false);
    };
    let mime = kind.mime_type();
    let previewable = matches!(
        mime,
        "image/jpeg" | "image/png" | "image/gif" | "image/webp"
    );
    (mime.to_owned(), previewable)
}

/// Build a header-safe Content-Disposition value with an RFC 5987 filename.
pub fn content_disposition(name: &str, inline: bool) -> String {
    let fallback: String = name
        .chars()
        .map(|character| {
            if character.is_ascii()
                && !character.is_ascii_control()
                && !matches!(character, '"' | '\\' | '/' | '%')
            {
                character
            } else {
                '_'
            }
        })
        .collect();
    let fallback = if fallback.is_empty() {
        "_".to_owned()
    } else {
        fallback
    };
    let encoded = utf8_percent_encode(name, NON_ALPHANUMERIC).to_string();
    format!(
        "{}; filename=\"{}\"; filename*=UTF-8''{}",
        if inline { "inline" } else { "attachment" },
        fallback,
        encoded
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn text_validation_preserves_semantics() {
        assert_eq!(validate_text("", 16), Err(TextError::Empty));
        assert_eq!(validate_text("   \n", 16), Err(TextError::Empty));
        assert_eq!(validate_text("ok", 16), Ok(()));
        assert_eq!(validate_text("123456789", 8), Err(TextError::TooLarge));
        // Byte length, not character count.
        assert_eq!(validate_text("你好", 4), Err(TextError::TooLarge));
        assert_eq!(validate_text("你好", 6), Ok(()));
    }

    #[test]
    fn labels_are_trimmed_and_checked() {
        assert_eq!(normalize_label(None, 32), Ok(None));
        assert_eq!(normalize_label(Some("  "), 32), Ok(None));
        assert_eq!(
            normalize_label(Some("  Alice  "), 32),
            Ok(Some("Alice".to_owned()))
        );
        assert_eq!(
            normalize_label(Some("a\nb"), 32),
            Err(LabelError::ControlCharacter)
        );
        assert_eq!(
            normalize_label(Some("a\u{2028}b"), 32),
            Err(LabelError::ControlCharacter)
        );
        assert_eq!(normalize_label(Some("123456"), 5), Err(LabelError::TooLong));
    }

    #[test]
    fn filenames_take_basename_and_drop_controls() {
        assert_eq!(
            sanitize_filename("C:\\fakepath\\report.pdf", 255),
            Ok("report.pdf".to_owned())
        );
        assert_eq!(
            sanitize_filename("../../etc/passwd", 255),
            Ok("passwd".to_owned())
        );
        assert_eq!(
            sanitize_filename("bad\u{0}name.txt", 255),
            Ok("badname.txt".to_owned())
        );
        assert_eq!(sanitize_filename("///", 255), Ok("file".to_owned()));
        assert_eq!(sanitize_filename("123456", 5), Err(FilenameError::TooLong));
        assert_eq!(
            sanitize_filename("报告.pdf", 255),
            Ok("报告.pdf".to_owned())
        );
    }

    #[test]
    fn mime_sniffing_only_previews_whitelisted_images() {
        let png = b"\x89PNG\r\n\x1a\nrest";
        let (mime, previewable) = sniff_file_type(png);
        assert_eq!(mime, "image/png");
        assert!(previewable);

        let html = b"<!DOCTYPE html><html></html>";
        let (mime, previewable) = sniff_file_type(html);
        assert!(!previewable);
        assert_ne!(mime, "image/png");

        let (mime, previewable) = sniff_file_type(b"");
        assert_eq!(mime, "application/octet-stream");
        assert!(!previewable);
    }

    #[test]
    fn content_disposition_is_header_safe() {
        let value = content_disposition("报告.pdf", false);
        assert!(value.starts_with("attachment; filename=\""));
        assert!(value.contains("filename*=UTF-8''"));
        assert!(value.is_ascii());
        assert!(!value.contains('\r'));
        assert!(!value.contains('\n'));
        assert!(content_disposition("a.png", true).starts_with("inline;"));
    }

    proptest! {
        #[test]
        fn sanitized_filenames_are_always_safe(raw in any::<String>(), max in 1_u64..1000) {
            if let Ok(name) = sanitize_filename(&raw, max) {
                prop_assert!(!name.is_empty());
                prop_assert!(!name.contains('/'));
                prop_assert!(!name.contains('\\'));
                prop_assert!(!name.chars().any(|character| character.is_ascii_control()));
                prop_assert!(name.chars().count() as u64 <= max);
            }
        }

        #[test]
        fn normalized_labels_never_contain_control_characters(
            input in any::<Option<String>>(),
            max in 1_u64..100,
        ) {
            if let Ok(Some(label)) = normalize_label(input.as_deref(), max) {
                prop_assert!(!label.chars().any(is_disallowed_label_character));
                prop_assert!(label.chars().count() as u64 <= max);
                prop_assert_eq!(label.trim(), label.as_str());
            }
        }
    }
}
