//! A search result's line, the same in both apps.

use std::ops::Range;

use crate::model::Direction;
use crate::search::{Hit, Query};

/// One line for a result: "You: " for a message sent, "File: " or "Folder: "
/// for a transfer; a long text starts a few words before the first match so
/// the match shows. With the matches' byte ranges in that line.
pub fn snippet(hit: &Hit, query: &Query) -> (String, Vec<Range<usize>>) {
    let prefix = match (hit.files, hit.direction) {
        (Some(n), _) if n > 1 => "Folder: ",
        (Some(_), _) => "File: ",
        (None, Direction::Outgoing) => "You: ",
        (None, Direction::Incoming) => "",
    };
    let text = hit.text.replace(['\n', '\r'], " ");
    let first = query.highlights(&text).first().map_or(0, |r| r.start);
    let text = if first > 60 {
        let from = text[..first]
            .char_indices()
            .rev()
            .nth(30)
            .map_or(0, |(i, _)| i);
        format!("…{}", &text[from..])
    } else {
        text
    };
    let line = format!("{prefix}{text}");
    let ranges = query
        .highlights(&text)
        .into_iter()
        .map(|r| r.start + prefix.len()..r.end + prefix.len())
        .collect();
    (line, ranges)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Local;

    fn hit(text: &str, direction: Direction, files: Option<usize>) -> Hit {
        Hit {
            id: "x".into(),
            created: Local::now(),
            direction,
            text: text.into(),
            files,
        }
    }

    #[test]
    fn says_whose_and_marks_the_words() {
        let q = Query::new("lunch");
        let (line, ranges) = snippet(&hit("Lunch at one?", Direction::Outgoing, None), &q);
        assert_eq!(line, "You: Lunch at one?");
        assert_eq!(&line[ranges[0].clone()], "Lunch");
        let (line, _) = snippet(
            &hit("menu.pdf", Direction::Incoming, Some(1)),
            &Query::new("menu"),
        );
        assert_eq!(line, "File: menu.pdf");
        let (line, _) = snippet(
            &hit("Photos", Direction::Incoming, Some(9)),
            &Query::new("photos"),
        );
        assert_eq!(line, "Folder: Photos");
    }

    #[test]
    fn a_late_match_is_brought_into_view() {
        let long = format!("{} the word here", "padding ".repeat(20));
        let q = Query::new("word");
        let (line, ranges) = snippet(&hit(&long, Direction::Incoming, None), &q);
        assert!(line.starts_with('…'));
        assert_eq!(&line[ranges[0].clone()], "word");
    }
}
