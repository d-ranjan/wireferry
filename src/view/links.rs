//! The web addresses in a message, which open in the browser when clicked.
//! Anyone on the network can send a message, so only web addresses count (no
//! files, no other programs' links), and what is shown is where it goes.

use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    /// Bytes of the message.
    pub range: Range<usize>,
    /// To open: as in the message, with `https://` before a bare `www.`.
    pub url: String,
}

/// In the order they appear.
pub fn links(text: &str) -> Vec<Link> {
    let mut found = Vec::new();
    let mut at = 0;
    let mut before = None;
    while let Some(ch) = text[at..].chars().next() {
        // Not in the middle of a word ("xhttps://…").
        let starts = !before.is_some_and(char::is_alphanumeric);
        if starts && let Some(link) = link_at(text, at) {
            at = link.range.end;
            before = text[..at].chars().next_back();
            found.push(link);
        } else {
            at += ch.len_utf8();
            before = Some(ch);
        }
    }
    found
}

fn link_at(text: &str, start: usize) -> Option<Link> {
    let rest = &text[start..];
    let has = |prefix: &str| {
        rest.get(..prefix.len())
            .is_some_and(|p| p.eq_ignore_ascii_case(prefix))
    };
    let scheme = ["https://", "http://"].into_iter().find(|s| has(s));
    if scheme.is_none() && !has("www.") {
        return None;
    }
    let shown = trim_end(&rest[..rest.find(ends_link).unwrap_or(rest.len())]);
    let address = shown.get(scheme.map_or(0, str::len)..)?;
    let host = &address[..address.find(['/', '?', '#', '\\']).unwrap_or(address.len())];
    // "https://bank.com@other.com" goes to other.com: left as plain text.
    if host.contains('@') || !host.starts_with(|c: char| c.is_alphanumeric() || c == '[') {
        return None;
    }
    // "www." needs a name and an ending after it.
    if scheme.is_none()
        && !host
            .get(4..)
            .and_then(|h| h.split_once('.'))
            .is_some_and(|(name, end)| !name.is_empty() && !end.is_empty())
    {
        return None;
    }
    Some(Link {
        range: start..start + shown.len(),
        url: match scheme {
            Some(_) => shown.into(),
            None => format!("https://{shown}"),
        },
    })
}

/// Also characters that aren't seen or turn the text around, which could make
/// an address look like another.
fn ends_link(c: char) -> bool {
    c.is_whitespace()
        || c.is_control()
        || matches!(c, '<' | '>' | '"' | '`')
        || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

/// Without the sentence's punctuation after it, or a bracket opened before it.
fn trim_end(mut s: &str) -> &str {
    while let Some(last) = s.chars().next_back() {
        let open = match last {
            ')' => Some('('),
            ']' => Some('['),
            '}' => Some('{'),
            _ => None,
        };
        let drop = match open {
            Some(open) => s.matches(last).count() > s.matches(open).count(),
            None => ".,;:!?'*_~|…。，、！？）”’»".contains(last),
        };
        if !drop {
            break;
        }
        s = &s[..s.len() - last.len_utf8()];
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn urls(text: &str) -> Vec<String> {
        links(text).into_iter().map(|l| l.url).collect()
    }

    #[test]
    fn finds_web_addresses() {
        let text = "héllo https://a.com/x?y=1&z=2#t and www.b.org/é, HTTP://192.168.1.1:8080";
        let found = links(text);
        assert_eq!(
            urls(text),
            [
                "https://a.com/x?y=1&z=2#t",
                "https://www.b.org/é",
                "HTTP://192.168.1.1:8080"
            ]
        );
        assert_eq!(&text[found[1].range.clone()], "www.b.org/é");
        assert_eq!(
            urls("http://localhost:3000/a_b_"),
            ["http://localhost:3000/a_b"]
        );
        assert_eq!(
            urls("a\nhttps://a.com\nhttps://b.com"),
            ["https://a.com", "https://b.com"]
        );
    }

    #[test]
    fn leaves_the_sentence_around_it() {
        assert_eq!(urls("See (https://a.com/b)."), ["https://a.com/b"]);
        assert_eq!(urls("https://a.com/b_(c)!"), ["https://a.com/b_(c)"]);
        assert_eq!(urls("\"https://a.com\", really?"), ["https://a.com"]);
        assert_eq!(urls("[text](https://a.com)"), ["https://a.com"]);
    }

    #[test]
    fn everything_else_stays_text() {
        for text in [
            "",
            "hello",
            "a.com",
            "https://",
            "https:// a.com",
            "www.",
            "www.a",
            "www...",
            "xhttps://a.com",
            "file:///C:/Windows/notepad.exe",
            "javascript:alert(1)",
            "\\\\server\\share",
            "https://bank.com@evil.com/",
            "https://\u{202e}moc.a",
        ] {
            assert_eq!(urls(text), [""; 0], "{text:?}");
        }
        assert_eq!(urls("https://a.com\u{202e}/gpj.exe"), ["https://a.com"]);
    }
}
