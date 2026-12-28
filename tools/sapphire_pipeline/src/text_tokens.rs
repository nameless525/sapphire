//! Strings and comments common to RON sidecars and Rust source files.

/// Past the whitespace and comments (`//` to the line's end, `/* */` nested) from `at`.
pub(crate) fn trivia(text: &str, mut at: usize) -> usize {
    let bytes = text.as_bytes();
    loop {
        while bytes.get(at).is_some_and(u8::is_ascii_whitespace) {
            at += 1;
        }
        let Some(end) = comment_end(text, at) else { return at };
        at = end;
    }
}

/// Past one line or nested block comment starting at `at`, if any.
pub(crate) fn comment_end(text: &str, mut at: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    match (bytes.get(at), bytes.get(at + 1)) {
        (Some(b'/'), Some(b'/')) => Some(text[at..].find('\n').map_or(text.len(), |newline| at + newline)),
        (Some(b'/'), Some(b'*')) => {
            let mut depth = 1;
            at += 2;
            while at < bytes.len() && depth > 0 {
                match (bytes[at], bytes.get(at + 1)) {
                    (b'/', Some(b'*')) => (depth, at) = (depth + 1, at + 2),
                    (b'*', Some(b'/')) => (depth, at) = (depth - 1, at + 2),
                    _ => at += 1,
                }
            }
            Some(at)
        }
        _ => None,
    }
}

/// Past the string or character whose opening quote is at `at`, its escapes skipped.
pub(crate) fn string_end(text: &str, at: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let quote = *bytes.get(at)?;
    let mut at = at + 1;
    while at < bytes.len() {
        match bytes[at] {
            b'\\' => at += 2,
            byte if byte == quote => return Some(at + 1),
            _ => at += 1,
        }
    }
    None
}

/// Past the raw string (`r"…"`, `r#"…"#`) starting at `at`.
pub(crate) fn raw_string_end(text: &str, at: usize) -> Option<usize> {
    let hashes = text[at + 1..].bytes().take_while(|byte| *byte == b'#').count();
    let open = at + 1 + hashes;
    (text.as_bytes().get(open) == Some(&b'"')).then_some(())?;
    let close = format!("\"{}", "#".repeat(hashes));
    text[open + 1..].find(&close).map(|found| open + 1 + found + close.len())
}
