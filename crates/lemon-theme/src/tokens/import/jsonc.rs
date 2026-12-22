pub(super) fn strip_jsonc(input: &str) -> String {
    let input = input.strip_prefix('\u{feff}').unwrap_or(input);
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(c) = rest.chars().next() {
        let taken = if c == '"' {
            let end = string_end(rest);
            out.push_str(&rest[..end]);
            end
        } else if rest.starts_with("//") {
            rest.find('\n').unwrap_or(rest.len())
        } else if let Some(comment) = rest.strip_prefix("/*") {
            comment.find("*/").map_or(rest.len(), |end| end + 4)
        } else {
            if matches!(c, '}' | ']') {
                drop_trailing_comma(&mut out);
            }
            out.push(c);
            c.len_utf8()
        };
        rest = &rest[taken..];
    }
    out
}

fn string_end(quoted: &str) -> usize {
    let mut escaped = false;
    for (index, byte) in quoted.bytes().enumerate().skip(1) {
        match byte {
            _ if escaped => escaped = false,
            b'\\' => escaped = true,
            b'"' => return index + 1,
            _ => {}
        }
    }
    quoted.len()
}

fn drop_trailing_comma(out: &mut String) {
    let kept = out.trim_end_matches(|c: char| c.is_ascii_whitespace());
    if kept.ends_with(',') {
        out.remove(kept.len() - 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drops_comments_and_trailing_commas() {
        let raw = "\u{feff}{ // note\n \"a\": [1, 2, /* last */ ], }";
        assert_eq!(strip_jsonc(raw), "{ \n \"a\": [1, 2  ] }");
    }

    #[test]
    fn leaves_strings_alone() {
        let raw = r#"{"url": "https://example.com//path", "b": "\",}/*é*/"}"#;
        assert_eq!(strip_jsonc(raw), raw);
    }

    #[test]
    fn survives_unfinished_input() {
        assert_eq!(strip_jsonc("{ /* open"), "{ ");
        assert_eq!(strip_jsonc("\"open \\"), "\"open \\");
    }
}
