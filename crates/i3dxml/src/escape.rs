//! XML attribute escaping as GE does it: `&amp; &lt; &quot;` – `>` stays unescaped.

use std::borrow::Cow;

/// Escape a value for a `"`-quoted attribute (`&` `<` `"`; no `&gt;`, like GE).
pub fn escape(s: &str) -> Cow<'_, str> {
    escape_quoted(s, b'"')
}

/// Escape for an attribute quoted with `quote` (`"` or `'`). For `'` the apostrophe becomes `&apos;`.
pub fn escape_quoted(s: &str, quote: u8) -> Cow<'_, str> {
    let needs = |c: char| c == '&' || c == '<' || (c == '"' && quote == b'"') || (c == '\'' && quote == b'\'');
    if !s.chars().any(needs) {
        return Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '"' if quote == b'"' => out.push_str("&quot;"),
            '\'' if quote == b'\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    Cow::Owned(out)
}

/// Resolve entity references: `&amp; &lt; &gt; &quot; &apos; &#N; &#xN;`. Unknown/invalid references stay literal.
pub fn unescape(s: &str) -> Cow<'_, str> {
    if !s.contains('&') {
        return Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let decoded = rest.find(';').filter(|&j| j <= 12).and_then(|j| {
            let ent = &rest[1..j];
            let c = match ent {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ if ent.starts_with("#x") || ent.starts_with("#X") => {
                    u32::from_str_radix(&ent[2..], 16).ok().and_then(char::from_u32)
                }
                _ if ent.starts_with('#') => ent[1..].parse::<u32>().ok().and_then(char::from_u32),
                _ => None,
            };
            c.map(|c| (c, j + 1))
        });
        match decoded {
            Some((c, len)) => {
                out.push(c);
                rest = &rest[len..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let s = "a&b<c>\"d'e";
        assert_eq!(escape(s), "a&amp;b&lt;c>&quot;d'e");
        assert_eq!(unescape(&escape(s)), s);
        assert_eq!(escape_quoted(s, b'\''), "a&amp;b&lt;c>\"d&apos;e");
        assert_eq!(unescape("&amp;lt; &#65;&#x42; &bogus; & x"), "&lt; AB &bogus; & x");
    }
}
