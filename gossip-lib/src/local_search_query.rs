use nostr_types::EventKind;

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct LocalSearchQuery {
    pub(crate) text: String,
    pub(crate) kind: Option<EventKind>,
}

impl LocalSearchQuery {
    pub(crate) fn parse(mut input: &str) -> Result<Self, String> {
        let mut query = Self::default();
        let mut text = Vec::new();
        input = input.trim_start();
        while !input.is_empty() {
            let (token, rest) = take_token(input)?;
            match token {
                Token::Text(value) if !value.is_empty() => text.push(value),
                Token::Text(_) => (),
                Token::Modifier { name, value } => query.apply_modifier(name, value)?,
            }
            input = rest.trim_start();
        }
        query.text = text.join(" ");
        Ok(query)
    }

    fn apply_modifier(&mut self, name: &str, value: &str) -> Result<(), String> {
        match name.to_ascii_lowercase().as_str() {
            "kind" => {
                if self.kind.is_some() {
                    return Err("Use only one kind: modifier per search.".to_owned());
                }
                let kind = value
                    .parse::<u32>()
                    .map_err(|_| "The kind: modifier needs a number, such as kind:3063.")?;
                self.kind = Some(kind.into());
                Ok(())
            }
            _ => Err(format!(
                "Unknown search modifier {name}:. Quote the text to search for a literal colon."
            )),
        }
    }
}

enum Token<'a> {
    Text(&'a str),
    Modifier { name: &'a str, value: &'a str },
}

fn take_token(input: &str) -> Result<(Token<'_>, &str), String> {
    if let Some((value, rest)) = take_quoted(input)? {
        return Ok((Token::Text(value), rest));
    }

    let end = input
        .find(|ch: char| ch == ':' || ch.is_whitespace())
        .unwrap_or(input.len());
    let (name, rest) = input.split_at(end);
    let Some(value_input) = rest.strip_prefix(':') else {
        return Ok((Token::Text(name), rest));
    };
    if name.is_empty() {
        return Err("Quote the text to search for a literal colon.".to_owned());
    }

    let (value, rest) = if let Some(quoted) = take_quoted(value_input)? {
        quoted
    } else {
        let end = value_input
            .find(char::is_whitespace)
            .unwrap_or(value_input.len());
        let (value, rest) = value_input.split_at(end);
        if value.contains(':') {
            return Err("Quote search modifier values that contain a colon.".to_owned());
        }
        (value, rest)
    };
    if value.is_empty() {
        return Err(format!("Enter a value immediately after {name}:"));
    }
    Ok((Token::Modifier { name, value }, rest))
}

fn take_quoted(input: &str) -> Result<Option<(&str, &str)>, String> {
    let Some(quote @ ('\'' | '"')) = input.chars().next() else {
        return Ok(None);
    };
    let (value, rest) = input[quote.len_utf8()..]
        .split_once(quote)
        .ok_or("Close the quoted text before searching.")?;
    if rest.starts_with(|ch: char| !ch.is_whitespace()) {
        return Err("Separate quoted text from the next token with whitespace.".to_owned());
    }
    Ok(Some((value, rest)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modifier_can_appear_anywhere() {
        for input in [
            "kind:3063 build result",
            "build\tKIND:3063\nresult",
            "build result kind:3063",
            "  build kind:'3063' result  ",
        ] {
            let query = LocalSearchQuery::parse(input).unwrap();
            assert_eq!(query.kind, Some(EventKind::Other(3063)), "{input}");
            assert_eq!(query.text, "build result", "{input}");
        }
        let query = LocalSearchQuery::parse("kind:\"3063\"").unwrap();
        assert_eq!(query.kind, Some(EventKind::Other(3063)));
        assert!(query.text.is_empty());
    }

    #[test]
    fn quoted_colons_are_literal() {
        for input in [r#""kind:3063""#, "'kind:3063'"] {
            let query = LocalSearchQuery::parse(input).unwrap();
            assert_eq!(query.kind, None);
            assert_eq!(query.text, "kind:3063");
        }
        let query =
            LocalSearchQuery::parse(r#"don't "version:  1.0" kind:3063 'https://example.org'"#)
                .unwrap();
        assert_eq!(query.kind, Some(EventKind::Other(3063)));
        assert_eq!(query.text, "don't version:  1.0 https://example.org");
    }

    #[test]
    fn invalid_modifiers_and_quotes_are_not_silently_ignored() {
        for input in [
            "unknown:value",
            ":value",
            "kind:",
            "kind: 3063",
            "kind:not-a-number",
            "kind:1:2",
            "kind:1 kind:3063",
            "'unfinished",
            "\"kind:3063\"build",
        ] {
            assert!(LocalSearchQuery::parse(input).is_err(), "{input}");
        }
    }
}
