//! Searching a conversation: message texts and the names of transfers (the
//! file or folder name). Everything the user typed must appear, as whole
//! words or parts of words, in any order and ignoring case.
//!
//! Matching is done by [`Query::matches`], also for history (registered as
//! an SQLite function), so case is ignored for every language, not only for
//! ASCII (as SQLite's `LIKE` does).

use std::collections::HashSet;
use std::ops::Range;

use chrono::{DateTime, Local};

use crate::model::{Direction, Shared, lock};

/// What the user typed, split into lowercase words.
#[derive(Clone, Debug, Default)]
pub struct Query {
    words: Vec<String>,
}

impl Query {
    pub fn new(text: &str) -> Self {
        Self {
            words: text.split_whitespace().map(str::to_lowercase).collect(),
        }
    }

    /// Already lowercase words, as [`Self::words`] returns them.
    pub fn from_words<'a>(words: impl Iterator<Item = &'a str>) -> Self {
        Self {
            words: words.filter(|w| !w.is_empty()).map(String::from).collect(),
        }
    }

    /// The lowercase words.
    pub fn words(&self) -> &[String] {
        &self.words
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    /// Every word occurs in `text`.
    pub fn matches(&self, text: &str) -> bool {
        let text = text.to_lowercase();
        !self.words.is_empty() && self.words.iter().all(|w| text.contains(w.as_str()))
    }

    /// Where the words occur in `text` (byte ranges, sorted, merged), for
    /// highlighting. Empty when lowercasing changes the text's length (rare
    /// letters), since positions then no longer line up.
    pub fn highlights(&self, text: &str) -> Vec<Range<usize>> {
        let lower = text.to_lowercase();
        if lower.len() != text.len() {
            return Vec::new();
        }
        let mut ranges: Vec<Range<usize>> = Vec::new();
        for word in &self.words {
            let mut from = 0;
            while let Some(at) = lower[from..].find(word.as_str()) {
                let start = from + at;
                ranges.push(start..start + word.len());
                from = start + word.len().max(1);
            }
        }
        ranges.sort_by_key(|r| r.start);
        let mut merged: Vec<Range<usize>> = Vec::new();
        for r in ranges {
            match merged.last_mut() {
                Some(last) if r.start <= last.end => last.end = last.end.max(r.end),
                _ => merged.push(r),
            }
        }
        merged
    }
}

/// One search result.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    /// Id of the message or transfer.
    pub id: String,
    pub created: DateTime<Local>,
    pub direction: Direction,
    /// The message text, or the transfer's file or folder name.
    pub text: String,
    /// For a transfer, how many files it has; `None` for a message.
    pub files: Option<usize>,
}

/// The newest `limit` items of the conversation with `peer` that match, from
/// memory and from history, newest first; and whether there were more.
pub fn search(shared: &Shared, peer: &str, query: &Query, limit: usize) -> (Vec<Hit>, bool) {
    if query.is_empty() {
        return (Vec::new(), false);
    }
    // In memory: this run's items (some not stored yet) and loaded history.
    let mut hits: Vec<Hit> = Vec::new();
    for t in lock(&shared.transfers)
        .iter()
        .filter(|t| t.peer_uuid == peer)
    {
        let s = t.snapshot();
        if query.matches(&s.title) {
            hits.push(Hit {
                id: t.id.clone(),
                created: t.created,
                direction: t.direction,
                text: s.title,
                files: Some(s.files),
            });
        }
    }
    for m in lock(&shared.messages)
        .iter()
        .filter(|m| m.peer_uuid == peer)
    {
        if !m.is_deleted() && query.matches(&m.text()) {
            hits.push(Hit {
                id: m.id.clone(),
                created: m.created,
                direction: m.direction,
                text: m.text(),
                files: None,
            });
        }
    }
    // One more than shown, so it's known whether there are more.
    if let Some(history) = shared.history.get()
        && let Ok(stored) = history.search(peer, query, limit + 1)
    {
        let mut have: HashSet<String> = hits.iter().map(|h| h.id.clone()).collect();
        hits.extend(stored.into_iter().filter(|h| have.insert(h.id.clone())));
    }
    hits.sort_by_key(|h| std::cmp::Reverse(h.created));
    let more = hits.len() > limit;
    hits.truncate(limit);
    (hits, more)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_word_must_appear_in_any_order_and_case() {
        let q = Query::new("  PDF q3 ");
        assert!(q.matches("Q3-report.pdf"));
        assert!(!q.matches("Q4-report.pdf"));
        assert!(Query::new("ÉTÉ").matches("Photos de l'été"));
        assert!(!Query::new("   ").matches("anything"));
    }

    #[test]
    fn highlights_are_merged_byte_ranges() {
        let q = Query::new("rep report");
        assert_eq!(q.highlights("Q3 Report and REPairs"), [3..9, 14..17]);
        // Overlapping matches merge into one range.
        let merged: Vec<Range<usize>> = std::iter::once(0..4).collect();
        assert_eq!(Query::new("aa").highlights("aaaa"), merged);
    }
}
