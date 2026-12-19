//! Where links start and end in text, the ways Fluxer's markdown writes them.

use std::ops::Range;

const SCHEMES: [&str; 2] = ["https://", "http://"];

/// Closing punctuation that ends a sentence rather than the URL.
const TRAILING: &[char] = &['.', ',', ':', ';', '!', '?', '\'', '"', '*'];
/// Marks that are part of a URL unless they close the same mark before it.
const MARKS: [char; 2] = ['_', '~'];

/// A `[label](url)` link, as byte ranges of the text it was found in.
#[derive(Debug, PartialEq)]
pub struct Masked {
    pub label: Range<usize>,
    pub url: Range<usize>,
    pub len: usize,
}

/// The length of the bare `http(s)://` URL that `text` starts with.
/// `before` is the character just before it: a `_` or `~` there opens a
/// mark that a run of the same character ending the URL closes.
pub fn bare(text: &str, before: Option<char>) -> Option<usize> {
    let scheme = scheme(text)?;
    let mut end = text
        .find(|c: char| c.is_whitespace() || c == '<')
        .unwrap_or(text.len());
    // Count parentheses once in O(N) instead of rescanning the URL on every
    // trailing `)` (which was O(N^2) on URLs with many closing parens).
    let (mut open_parens, mut close_parens) = (0usize, 0usize);
    for byte in text[..end].bytes() {
        match byte {
            b'(' => open_parens += 1,
            b')' => close_parens += 1,
            _ => {}
        }
    }
    loop {
        let url = &text[..end];
        let Some(last) = url.chars().next_back() else {
            break;
        };
        let unbalanced = last == ')' && close_parens > open_parens;
        let closes_mark = MARKS.contains(&last) && before == Some(last);
        if !TRAILING.contains(&last) && !unbalanced && !closes_mark {
            break;
        }
        if last == ')' {
            close_parens -= 1;
        } else if last == '(' {
            open_parens -= 1;
        }
        end -= last.len_utf8();
    }
    (end > scheme).then_some(end)
}

/// `<https://…>`: the URL's range, and the length with its brackets.
pub fn angle(text: &str) -> Option<(Range<usize>, usize)> {
    let inner = text.strip_prefix('<')?;
    let url = &inner[..inner.find('>')?];
    let scheme = scheme(url)?;
    let valid = url.len() > scheme && !url.contains(char::is_whitespace);
    valid.then(|| (1..1 + url.len(), url.len() + 2))
}

/// `[label](https://…)` at the start of `text`.
pub fn masked(text: &str) -> Option<Masked> {
    let label_end = closing(text, '[', ']')?;
    let after = &text[label_end + 1..];
    if !after.starts_with('(') {
        return None;
    }
    let url_end = label_end + 1 + closing(after, '(', ')')?;
    let mut url = label_end + 2..url_end;
    if text[url.clone()].starts_with('<') && text[url.clone()].ends_with('>') {
        url = url.start + 1..url.end - 1;
    }
    let target = &text[url.clone()];
    let valid = label_end > 1
        && scheme(target).is_some_and(|scheme| target.len() > scheme)
        && !target.contains(char::is_whitespace);
    valid.then_some(Masked {
        label: 1..label_end,
        url,
        len: url_end + 1,
    })
}

/// Every link in `text` as the byte range of its source: the bare URL, the
/// `<…>` with its brackets, or the whole `[label](…)`.
pub fn ranges(text: &str) -> Vec<Range<usize>> {
    let mut links = Vec::new();
    let mut index = 0;
    let mut previous: Option<char> = None;
    while let Some(c) = text[index..].chars().next() {
        let rest = &text[index..];
        let len = match c {
            '<' => angle(rest).map(|(_, len)| len),
            '[' => masked(rest).map(|link| link.len),
            'h' if !previous.is_some_and(char::is_alphanumeric) => bare(rest, previous),
            _ => None,
        };
        if let Some(len) = len {
            links.push(index..index + len);
        }
        let consumed = len.unwrap_or(c.len_utf8());
        previous = text[..index + consumed].chars().next_back();
        index += consumed;
    }
    links
}

fn scheme(text: &str) -> Option<usize> {
    SCHEMES
        .iter()
        .find(|scheme| text.starts_with(*scheme))
        .map(|scheme| scheme.len())
}

/// The index of the `close` matching the `open` that `text` starts with,
/// skipping backslash escapes.
fn closing(text: &str, open: char, close: char) -> Option<usize> {
    let mut chars = text.char_indices();
    if chars.next()?.1 != open {
        return None;
    }
    let mut depth = 0;
    while let Some((index, c)) = chars.next() {
        match c {
            '\\' => {
                chars.next();
            }
            '\n' => return None,
            c if c == open => depth += 1,
            c if c == close && depth == 0 => return Some(index),
            c if c == close => depth -= 1,
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bare_url(text: &str) -> Option<&str> {
        bare(text, None).map(|len| &text[..len])
    }

    #[test]
    fn underscores_and_tildes_stay_in_the_url_unless_they_close_a_mark() {
        assert_eq!(
            bare_url("https://a.test/account_name_"),
            Some("https://a.test/account_name_")
        );
        assert_eq!(
            bare_url("https://a.test/file~"),
            Some("https://a.test/file~")
        );
        let text = "https://a.test/x_y__ after";
        assert_eq!(
            bare(text, Some('_')).map(|len| &text[..len]),
            Some("https://a.test/x_y")
        );
        let text = "https://a.test/x~~";
        assert_eq!(
            bare(text, Some('~')).map(|len| &text[..len]),
            Some("https://a.test/x")
        );
        let text = "https://a.test/x_.";
        assert_eq!(
            bare(text, Some('~')).map(|len| &text[..len]),
            Some("https://a.test/x_")
        );
    }

    #[test]
    fn bare_urls_leave_sentence_punctuation_out() {
        assert_eq!(bare_url("https://a.test/x."), Some("https://a.test/x"));
        assert_eq!(bare_url("https://a.test/x?!"), Some("https://a.test/x"));
        assert_eq!(bare_url("https://a.test/x, then"), Some("https://a.test/x"));
        assert_eq!(bare_url("https://a.test/x) end"), Some("https://a.test/x"));
        assert_eq!(
            bare_url("https://en.wiki.test/Rust_(language))."),
            Some("https://en.wiki.test/Rust_(language)")
        );
        assert_eq!(bare_url("http://a.test<b>"), Some("http://a.test"));
        assert_eq!(bare_url("https://"), None);
        assert_eq!(bare_url("https://."), None);
        assert_eq!(bare_url("ftp://a.test"), None);
    }

    #[test]
    fn angle_brackets_hold_the_whole_url() {
        let text = "<https://a.test/x.>!";
        let (url, len) = angle(text).expect("angle");
        assert_eq!(
            (&text[url], &text[..len]),
            ("https://a.test/x.", "<https://a.test/x.>")
        );
        assert_eq!(angle("<https://a b>"), None);
        assert_eq!(angle("<@123>"), None);
    }

    #[test]
    fn masked_links_need_a_label_and_a_web_url() {
        let text = "[the docs](https://a.test/(v2)) after";
        let link = masked(text).expect("masked");
        assert_eq!(&text[link.label], "the docs");
        assert_eq!(&text[link.url], "https://a.test/(v2)");
        assert_eq!(&text[..link.len], "[the docs](https://a.test/(v2))");

        let escaped = r"[a \] b](<https://a.test>)";
        let link = masked(escaped).expect("escaped");
        assert_eq!(&escaped[link.label], r"a \] b");
        assert_eq!(&escaped[link.url], "https://a.test");

        assert_eq!(masked("[](https://a.test)"), None);
        assert_eq!(masked("[x](javascript:alert(1))"), None);
        assert_eq!(masked("[x] (https://a.test)"), None);
    }

    #[test]
    fn ranges_cover_each_link_as_written() {
        let text = "see https://a.test/x, <https://b.test> and [docs](https://c.test). \
                    nothttps://d.test <@1>";
        let found: Vec<_> = ranges(text).into_iter().map(|r| &text[r]).collect();
        assert_eq!(
            found,
            [
                "https://a.test/x",
                "<https://b.test>",
                "[docs](https://c.test)"
            ]
        );
    }
}
