//! Reading what can be read from a settings file that won't parse: a small scan for its
//! `name: value` entries that needs no valid document around them.
//!
//! Each entry's value is judged by the real parser afterward, in `settings`, so nothing here has to
//! understand RON's values. It only has to find where one ends, and to keep one bad line from
//! taking the lines after it. A new top-level name ends an entry even without a comma. Only an
//! unclosed group needs indentation to guess where the next field starts.
//!
//! The same scan tells two documents apart for a launch that couldn't read its settings: what it changed
//! ([`note_changes`]), and that alone over what the file holds ([`lay_over`]).

use std::collections::BTreeSet;

/// One `name: value` found in a file. The value is the raw text, and may be nonsense.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Entry<'a> {
    pub(crate) name: &'a str,
    pub(crate) value: &'a str,
}

/// The entries of the struct in a document's `data`. If there's no `data` to be found, the whole
/// text is scanned, so a file with a damaged envelope still gives its fields up.
pub(crate) fn data_entries(text: &str) -> Vec<Entry<'_>> {
    entries(data_body(text).unwrap_or(text))
}

/// Start after `data: (`. Reserve the closing pair of a whole envelope so an unclosed field
/// cannot borrow its parent's bracket. A stray closer inside still doesn't end the scan.
fn data_body(text: &str) -> Option<&str> {
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        if let Some(skip) = opaque_len(rest) {
            at += skip;
        } else if let Some(("data", after_colon)) = name_and_colon(rest) {
            let start = at + after_colon;
            let start = start + trivia_len(&text[start..]);
            if let Some(body) = text[start..].strip_prefix('(') {
                let inner = body
                    .trim_end()
                    .strip_suffix(')')
                    .and_then(|tail| tail.trim_end().trim_end_matches(',').trim_end().strip_suffix(')'));
                return Some(inner.unwrap_or(body));
            }
            at += after_colon;
        } else {
            let first = rest.chars().next()?;
            // Skip a complete name so a suffix such as `metadata` cannot become `data`.
            at += if is_name_char(first) {
                rest.find(|c| !is_name_char(c)).unwrap_or(rest.len())
            } else {
                first.len_utf8()
            };
        }
    }
    None
}

/// Every entry in `body`, in order. Whatever isn't one is passed over: separators, stray close
/// brackets, comments, and a line that doesn't start with a name and a colon.
fn entries(body: &str) -> Vec<Entry<'_>> {
    let mut found = Vec::new();
    let mut at = 0;
    while at < body.len() {
        let rest = &body[at..];
        let Some(first) = rest.chars().next() else { break };
        if first.is_whitespace() || matches!(first, ',' | ')' | ']' | '}') {
            at += first.len_utf8();
        } else if let Some(skip) = comment_len(rest) {
            at += skip;
        } else if let Some((name, after_colon)) = name_and_colon(rest) {
            let value_start = at + after_colon;
            let value_end = value_start + value_len(&body[value_start..], || column(body, at));
            found.push(Entry { name, value: body[value_start..value_end].trim() });
            at = value_end;
        } else {
            at += line_len(rest);
        }
    }
    found
}

/// Adds to `changed` where the documents `defaults` and `ours` differ: a field by its name, and in a field that
/// has [`rows`] in both, each row that differs or that only one of them has, as `subtitles/size` or
/// `remapped/"jump.keyboard"`.
pub(crate) fn note_changes(defaults: &str, ours: &str, changed: &mut BTreeSet<String>) {
    let (defaults, ours) = (data_entries(defaults), data_entries(ours));
    for field in differing(&defaults, &ours) {
        match distinct_rows(&defaults, field).zip(distinct_rows(&ours, field)) {
            Some((was, now)) => changed.extend(differing(&was, &now).map(|row| format!("{field}/{row}"))),
            None => _ = changed.insert(field.to_owned()),
        }
    }
}

/// The fields of the document `found`, with what's `changed` as the document `ours` has it. The changed rows of a
/// list come last, where a player's newest binding goes, and one that `ours` no longer has is gone.
pub(crate) fn lay_over(found: &str, ours: &str, changed: &BTreeSet<String>) -> Vec<(String, String)> {
    let (found, ours) = (data_entries(found), data_entries(ours));
    let touched = |field: &Entry<'_>| changed.iter().any(|path| path.split('/').next() == Some(field.name));
    let mut laid: Vec<_> = found
        .iter()
        .filter(|field| !touched(field))
        .map(|field| (field.name.to_owned(), field.value.to_owned()))
        .collect();
    for field in ours.iter().filter(|field| touched(field)) {
        let whole = changed.contains(field.name);
        let parts = rows_of(&found, field.name).zip(rows(field.value)).filter(|_| !whole);
        let value = parts.map_or_else(
            || field.value.to_owned(),
            |(theirs, ours)| {
                let is_changed = |row: &&Entry<'_>| changed.contains(&format!("{}/{}", field.name, row.name));
                let kept = theirs.iter().filter(|row| !is_changed(row));
                let laid = kept.chain(ours.iter().filter(is_changed));
                if field.value.starts_with('(') {
                    let laid: Vec<_> = laid.map(|row| format!("{}: {}", row.name, row.value)).collect();
                    format!("({})", laid.join(",\n"))
                } else {
                    let laid: Vec<_> = laid.map(|row| row.value).collect();
                    format!("[{}]", laid.join(",\n"))
                }
            },
        );
        laid.push((field.name.to_owned(), value));
    }
    laid
}

/// The names of the entries that only one of the two has, or that each has with a value of its own.
fn differing<'a>(a: &[Entry<'a>], b: &[Entry<'a>]) -> impl Iterator<Item = &'a str> {
    let only = |these: &[Entry<'a>], those: &[Entry<'a>]| -> Vec<&'a str> {
        these.iter().filter(|entry| !those.contains(entry)).map(|entry| entry.name).collect()
    };
    only(a, b).into_iter().chain(only(b, a))
}

/// [`rows_of`], if no two go by one name.
fn distinct_rows<'a>(entries: &[Entry<'a>], field: &str) -> Option<Vec<Entry<'a>>> {
    let rows = rows_of(entries, field)?;
    let names: BTreeSet<_> = rows.iter().map(|row| row.name).collect();
    (names.len() == rows.len()).then_some(rows)
}

/// The [`rows`] of the field of that name.
fn rows_of<'a>(entries: &[Entry<'a>], field: &str) -> Option<Vec<Entry<'a>>> {
    rows(entries.iter().find(|entry| entry.name == field)?.value)
}

/// What a value is made of, as the serializer writes it: a group's fields by their names, or a list's structs,
/// each by what its first field holds, as a binding goes by its name. `None` for a value that only goes whole.
fn rows(value: &str) -> Option<Vec<Entry<'_>>> {
    fields(value).or_else(|| {
        let mut rest = value.strip_prefix('[')?.strip_suffix(']')?.trim_start();
        let mut items = Vec::new();
        while !rest.is_empty() {
            let (item, after) = rest.split_at(value_len(rest, || 0));
            items.push(Entry { name: fields(item)?.first()?.value, value: item.trim() });
            rest = after.trim_start_matches(',').trim_start();
        }
        Some(items)
    })
}

/// The fields of a group, and nothing but those: a tuple has none.
fn fields(value: &str) -> Option<Vec<Entry<'_>>> {
    let mut rest = value.trim().strip_prefix('(')?.strip_suffix(')')?.trim_start();
    let mut fields = Vec::new();
    while !rest.is_empty() {
        let (name, colon) = name_and_colon(rest)?;
        let (value, after) = rest[colon..].split_at(value_len(&rest[colon..], || 0));
        fields.push(Entry { name, value: value.trim() });
        rest = after.trim_start_matches(',').trim_start();
    }
    Some(fields)
}

/// The length of what's left of the line, past its newline.
fn line_len(text: &str) -> usize {
    text.find('\n').map_or(text.len(), |newline| newline + 1)
}

/// The length of the comment `text` starts with. An unclosed block comment runs to the line's end,
/// not the file's, so it can't swallow what follows.
fn comment_len(text: &str) -> Option<usize> {
    if text.starts_with("//") {
        return Some(line_len(text));
    }
    if !text.starts_with("/*") {
        return None;
    }
    let mut depth = 1usize;
    let mut at = 2;
    while at + 1 < text.len() {
        match &text.as_bytes()[at..at + 2] {
            b"/*" => {
                depth += 1;
                at += 2;
            }
            b"*/" => {
                depth -= 1;
                at += 2;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => at += 1,
        }
    }
    Some(line_len(text))
}

/// Comments and quoted tokens hide punctuation and names. This is tolerant tokenization, not a
/// value parser: an unterminated token ends at its line so the next intact entry can be recovered.
fn opaque_len(text: &str) -> Option<usize> {
    if let Some(len) = comment_len(text) {
        return Some(len);
    }
    let token = text.strip_prefix('b').unwrap_or(text);
    let prefix = text.len() - token.len();
    if let Some(raw) = token.strip_prefix('r') {
        let hashes = raw.bytes().take_while(|byte| *byte == b'#').count();
        if raw.as_bytes().get(hashes) == Some(&b'"') {
            let start = prefix + 1 + hashes + 1;
            let closing = format!("\"{}", "#".repeat(hashes));
            return Some(
                text[start..]
                    .find(&closing)
                    .map_or_else(|| line_len(text), |end| start + end + closing.len()),
            );
        }
    }
    let quote = token.chars().next()?;
    if !matches!(quote, '\'' | '"') {
        return None;
    }
    let (mut escaped, mut crossed_line) = (false, false);
    for (at, c) in token[1..].char_indices() {
        if c == quote && !escaped {
            let end = 1 + at + c.len_utf8();
            // On a later line it may be the next string's opening quote: this one was left open.
            if crossed_line && !ends_a_value(&token[end..]) {
                break;
            }
            return Some(prefix + end);
        }
        crossed_line |= c == '\n';
        escaped = c == '\\' && !escaped;
    }
    Some(line_len(text))
}

/// Whether `text` could follow a whole value: a separator, a closing bracket, a comment or the line's end.
fn ends_a_value(text: &str) -> bool {
    text.trim_start_matches([' ', '\t', '\r'])
        .chars()
        .next()
        .is_none_or(|c| matches!(c, ',' | ':' | ')' | ']' | '}' | '/' | '\n'))
}

fn trivia_len(text: &str) -> usize {
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        if let Some(len) = comment_len(rest) {
            at += len;
        } else if let Some(c) = rest.chars().next().filter(|c| c.is_whitespace()) {
            at += c.len_utf8();
        } else {
            break;
        }
    }
    at
}

fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// The name `text` starts with, and where what follows its colon begins.
fn name_and_colon(text: &str) -> Option<(&str, usize)> {
    let name_len = text.find(|c| !is_name_char(c)).unwrap_or(text.len());
    let name = &text[..name_len];
    if name.is_empty() || name.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let after_name = &text[name_len..];
    let colon = trivia_len(after_name);
    let tail = after_name[colon..].strip_prefix(':')?;
    // A path such as `a::b` is no entry.
    (!tail.starts_with(':')).then_some((name, name_len + colon + 1))
}

/// How far `at` is along its line.
fn column(text: &str, at: usize) -> usize {
    text[..at].rsplit('\n').next().map_or(0, |line| line.chars().count())
}

/// Look for a delimiter or the next top-level field. If an opening delimiter never closes,
/// fall back to the first plausible field on a later line of the same or lesser indentation.
fn value_len(text: &str, indent: impl Fn() -> usize) -> usize {
    let mut closers = Vec::new();
    let mut fallback = None;
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        if let Some(skip) = opaque_len(rest) {
            // Keep a line comment's newline visible to recovery.
            let token = &rest[..skip];
            at += token.strip_suffix('\n').unwrap_or(token).len();
            continue;
        }
        let c = rest.chars().next().expect("within the text");
        match c {
            '(' => closers.push(')'),
            '[' => closers.push(']'),
            '{' => closers.push('}'),
            ')' | ']' | '}' => {
                if closers.pop() != Some(c) {
                    return fallback.unwrap_or(at);
                }
                if closers.is_empty() {
                    fallback = None;
                }
            }
            ',' if closers.is_empty() => return at,
            '\n' if !closers.is_empty()
                && fallback.is_none()
                && next_line_is_an_entry(&rest[1..], indent()) =>
            {
                fallback = Some(at);
            }
            _ if closers.is_empty() && is_name_char(c) => {
                if name_and_colon(rest).is_some() {
                    return at;
                }
                at += rest.find(|c| !is_name_char(c)).unwrap_or(rest.len());
                continue;
            }
            _ => {}
        }
        at += c.len_utf8();
    }
    fallback.unwrap_or(text.len())
}

/// Whether the next nonblank line starts an entry no deeper than this one.
fn next_line_is_an_entry(text: &str, indent: usize) -> bool {
    let start = text.len() - text.trim_start().len();
    let line = &text[start..];
    let column = text[..start].rsplit('\n').next().map_or(0, |spaces| spaces.chars().count());
    column <= indent && name_and_colon(line).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(text: &str) -> Vec<(&str, &str)> {
        data_entries(text).into_iter().map(|entry| (entry.name, entry.value)).collect()
    }

    #[test]
    fn a_pretty_document_gives_its_top_level_fields() {
        let text = "(\n    type: \"x::Settings\",\n    version: 1,\n    data: (\n        volume: 0.5,\n        name: \"a, (b\",\n        keys: (\n            jump: Space,\n        ),\n        list: [\n            1,\n            2,\n        ],\n    ),\n)\n";
        assert_eq!(
            pairs(text),
            [
                ("volume", "0.5"),
                ("name", "\"a, (b\""),
                ("keys", "(\n            jump: Space,\n        )"),
                ("list", "[\n            1,\n            2,\n        ]"),
            ]
        );
    }

    /// What's changed between `(data: (field: was))` and the same with `now`, and that over `found`.
    fn laid_over(was: &str, now: &str, found: &str) -> (Vec<String>, String) {
        let document = |value: &str| format!("(data: (field: {value}))");
        let mut changed = BTreeSet::new();
        note_changes(&document(was), &document(now), &mut changed);
        let mut laid = lay_over(&document(found), &document(now), &changed);
        assert_eq!(laid.len(), 1, "{laid:?}");
        (changed.into_iter().collect(), laid.remove(0).1.replace('\n', " "))
    }

    #[test]
    fn a_group_or_a_list_of_structs_changes_row_by_row() {
        for (was, now, found, changed, laid) in [
            ("(a: 1, b: 2)", "(a: 1, b: 3)", "(a: 7, b: 8)", vec!["field/b"], "(a: 7, b: 3)"),
            (
                "[(n: 1, v: 1)]",
                "[(n: 1, v: 2)]",
                "[(n: 3), (n: 1)]",
                vec!["field/1"],
                "[(n: 3), (n: 1, v: 2)]",
            ),
            // One that was there and is gone, among the player's own of the same name.
            ("[(n: 1)]", "[]", "[(n: 1, v: 5), (n: 2), (n: 1)]", vec!["field/1"], "[(n: 2)]"),
            ("[]", "[(n: 1)]", "[]", vec!["field/1"], "[(n: 1)]"),
            ("(a: 1)", "(a: 1)", "(a: 2)", vec![], "(a: 2)"),
        ] {
            let changed = changed.into_iter().map(str::to_owned).collect();
            assert_eq!(laid_over(was, now, found), (changed, laid.to_owned()), "{was} to {now} over {found}");
        }
    }

    /// A tuple, a list of anything but structs, one with two structs of one name, a variant's fields: nothing tells
    /// what of those the player meant, so all of it goes.
    #[test]
    fn what_has_no_rows_changes_whole() {
        for (was, now, found) in [
            ("1", "2", "3"),
            ("(1, 2)", "(1, 3)", "(4, 5)"),
            ("((a: 1), 2)", "((a: 1), 3)", "((a: 4), 5)"),
            ("[1, 2]", "[1]", "[3]"),
            ("[(1, 2)]", "[(1, 3)]", "[(4, 2)]"),
            ("[[(a: 1)]]", "[[(a: 2)]]", "[[(a: 3)]]"),
            ("[]", "[(a: 1, b: 1), (a: 1, b: 2)]", "[(a: 3)]"),
            ("Sized(w: 1)", "Sized(w: 2)", "Sized(w: 3)"),
            ("None", "Some((a: 1))", "Some((a: 2))"),
            ("{\"a\": 1}", "{\"a\": 2}", "{\"b\": 1}"),
        ] {
            assert_eq!(laid_over(was, now, found), (vec!["field".to_owned()], now.to_owned()), "{was}");
        }
        // A field whose name begins as a changed one's does is another field.
        let changed = BTreeSet::from(["size".to_owned(), "text/size".to_owned()]);
        let laid =
            lay_over("(data: (size_of: 1, text_size: 1))", "(data: (size_of: 2, text_size: 2))", &changed);
        assert!(laid.iter().all(|(_, value)| value == "1"), "{laid:?}");
    }

    #[test]
    fn a_missing_comma_costs_nothing() {
        let text = "(data: (\n    a: 1\n    b: 2,\n    c: 3\n))";
        assert_eq!(pairs(text), [("a", "1"), ("b", "2"), ("c", "3")]);
    }

    #[test]
    fn a_field_after_a_missing_comma_can_be_anywhere_on_the_line_or_below() {
        for (space, value) in [(" ", "75"), ("\n        ", "75"), (" /* gap */ ", "75 /* gap */")] {
            let text = format!("(data: (\tshake: 75{space}flashes: Reduced, flash_notice_read: true))");
            assert_eq!(
                pairs(&text),
                [("shake", value), ("flashes", "Reduced"), ("flash_notice_read", "true")]
            );
        }
    }

    #[test]
    fn balanced_nested_values_and_multiline_strings_hide_field_names() {
        let text = "(data: (\nkeys: (\njump: \"a\\\"\nvolume: 1\",\ndodge: \"b\",\n),\nvolume: bad,\n))";
        assert_eq!(
            pairs(text),
            [("keys", "(\njump: \"a\\\"\nvolume: 1\",\ndodge: \"b\",\n)"), ("volume", "bad")]
        );
    }

    #[test]
    fn a_line_of_junk_is_passed_over() {
        let text = "(data: (\n    a: 1,\n    %%% what\n    b: 2,\n))";
        assert_eq!(pairs(text), [("a", "1"), ("b", "2")]);
    }

    #[test]
    fn a_bracket_left_open_ends_at_the_next_entry() {
        let text = "(data: (\n    a: (1, 2,\n    b: 2,\n    c: [\n    d: 4,\n))";
        assert_eq!(pairs(text), [("a", "(1, 2,"), ("b", "2"), ("c", "["), ("d", "4")]);
    }

    #[test]
    fn a_stray_close_bracket_doesnt_end_the_scan() {
        let text = "(data: (\n    a: 1),\n    b: 2,\n))";
        assert_eq!(pairs(text), [("a", "1"), ("b", "2")]);
    }

    #[test]
    fn a_string_left_open_ends_at_its_line() {
        let text = "(data: (\n    a: \"open,\n    b: 2,\n))";
        assert_eq!(pairs(text), [("a", "\"open,"), ("b", "2")]);
        // The next string's opening quote doesn't close it.
        let text = "(data: (\n    a: \"open,\n    b: 2,\n    c: \"x\",\n    d: (\"y\", 3),\n))";
        assert_eq!(pairs(text), [("a", "\"open,"), ("b", "2"), ("c", "\"x\""), ("d", "(\"y\", 3)")]);
    }

    #[test]
    fn comments_hide_what_they_hold() {
        let text = "(data: (\n    // z: 1,\n    a: /* , */ 1, // (\n    /* y: 2, */ b: 2,\n))";
        assert_eq!(pairs(text), [("a", "/* , */ 1"), ("b", "2")]);
    }

    #[test]
    fn a_comment_doesnt_hide_a_missing_comma() {
        let text = "(data: (\n    a: 1 // note\n    b: 2,\n))";
        assert_eq!(pairs(text), [("a", "1 // note"), ("b", "2")]);
    }

    #[test]
    fn a_damaged_envelope_still_gives_the_fields() {
        let text = "garbage\n    volume: 0.5,\n    music: 0.25,\n";
        assert_eq!(pairs(text), [("volume", "0.5"), ("music", "0.25")]);
    }

    #[test]
    fn data_is_only_the_field_of_that_name() {
        let text = "(metadata: (a: 1), data: (b: 2))";
        assert_eq!(pairs(text), [("b", "2")]);
    }

    #[test]
    fn nothing_at_all_gives_nothing() {
        assert_eq!(pairs(""), []);
        assert_eq!(pairs("\u{fffd}\u{fffd}\n)))"), []);
    }

    #[test]
    fn a_cut_off_file_gives_what_came_before() {
        let text = "(data: (\n    a: 1,\n    b: 2";
        assert_eq!(pairs(text), [("a", "1"), ("b", "2")]);
    }
}

#[cfg(test)]
mod lexical_tests {
    use super::*;

    #[test]
    fn envelope_discovery_ignores_every_quoted_and_commented_data_token() {
        for prefix in [
            "// data: (fake: 1)\n",
            "/* outer /* data: (fake: 1) */ still data: (fake: 2) */",
            r#"(type: "data: (fake: 1)", "#,
            r###"r##"data: (fake: 1)"## "###,
            "'\"' /* data: (fake: 1) */ ",
            r#"b"data: (fake: 1)" "#,
        ] {
            let text = format!("{prefix}(metadata: (fake: 9), data: (a: 7, b: broken))");
            let entries = data_entries(&text);
            assert_eq!(
                entries,
                [Entry { name: "a", value: "7" }, Entry { name: "b", value: "broken" }],
                "{text}"
            );
        }
    }

    #[test]
    fn punctuation_in_characters_raw_strings_and_nested_comments_stays_in_its_value() {
        let text = r###"(data: (a: ',', b: r#"a, ) // text"#, c: /* one /* , ) */ two */ 3, d: 4))"###;
        let values: Vec<_> = data_entries(text).into_iter().map(|entry| entry.value).collect();
        assert_eq!(values, ["','", r##"r#"a, ) // text"#"##, "/* one /* , ) */ two */ 3", "4"]);
    }
}
