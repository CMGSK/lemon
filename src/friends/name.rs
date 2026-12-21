//! Reads what was typed into the add-friend field: a username, or a full tag
//! such as `lemon#1234`.

/// The username and, for a full tag, its number. `Err` says what is wrong.
pub(super) fn parse(typed: &str) -> Result<Option<(String, Option<String>)>, &'static str> {
    let typed = typed.trim();
    if typed.is_empty() {
        return Ok(None);
    }
    match typed.split_once('#') {
        None => Ok(Some((typed.to_owned(), None))),
        Some((username, number))
            if !username.is_empty()
                && (1..=4).contains(&number.len())
                && number.bytes().all(|byte| byte.is_ascii_digit()) =>
        {
            Ok(Some((username.to_owned(), Some(number.to_owned()))))
        }
        Some(_) => Err("Enter a username, or a full tag like lemon#1234."),
    }
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn reads_a_username_or_a_full_tag() {
        assert_eq!(parse("  "), Ok(None));
        assert_eq!(parse(" lemon "), Ok(Some(("lemon".into(), None))));
        assert_eq!(
            parse("lemon#0042"),
            Ok(Some(("lemon".into(), Some("0042".into()))))
        );
    }

    #[test]
    fn refuses_a_broken_tag() {
        for typed in ["#1234", "lemon#", "lemon#12345", "lemon#12a4"] {
            assert!(parse(typed).is_err(), "{typed}");
        }
    }
}
