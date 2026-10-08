//! What each PC does with a file, from three facts: what it has now, what
//! the other PC has, and the version both last agreed on.
//!
//! Both PCs run the same function on mirrored input, so they reach the same
//! decision without asking each other.

/// The id of a directory in place of a content hash.
pub const DIR_ID: &str = "<dir>";

/// Whether an id from the other PC is one: a BLAKE3 hash in lowercase hex,
/// or [`DIR_ID`]. Ids name files in the incoming folder, so nothing else
/// may pass.
pub fn valid_id(id: &str) -> bool {
    id == DIR_ID || (id.len() == 64 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
}

/// A file as one PC has it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    /// BLAKE3 of the contents (hex), or [`DIR_ID`] for a folder.
    pub id: String,
    /// Modified time, in milliseconds since 1970.
    pub mtime: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Same on both, or the other PC's turn to act.
    Nothing,
    /// Fetch the other PC's version.
    Take,
    /// The other PC deleted it and this PC didn't change it: delete too.
    Delete,
    /// Changed on both PCs. The version that doesn't keep the name is
    /// renamed on its own PC.
    Conflict { keep_mine: bool },
}

/// `local` / `remote`: `None` when the file doesn't exist there. `agreed` is
/// the id both last agreed on (`None` = never, or agreed to be gone).
/// `win_ties`: whether this PC keeps the name when both saves have the same
/// time (the PC with the lower key does).
pub fn decide(
    local: Option<&Version>,
    remote: Option<&Version>,
    agreed: Option<&str>,
    win_ties: bool,
) -> Verdict {
    let (l, r) = (local.map(|v| v.id.as_str()), remote.map(|v| v.id.as_str()));
    if l == r {
        return Verdict::Nothing;
    }
    match (l == agreed, r == agreed) {
        // Only the other PC changed it.
        (true, false) => {
            if remote.is_some() {
                Verdict::Take
            } else {
                Verdict::Delete
            }
        }
        // Only this PC changed it; the other PC takes it.
        (false, true) => Verdict::Nothing,
        // Both changed it, differently.
        _ => match (local, remote) {
            // Deleted on one side, changed on the other: the change wins.
            (None, Some(_)) => Verdict::Take,
            (Some(_), None) => Verdict::Nothing,
            (Some(a), Some(b)) => Verdict::Conflict {
                keep_mine: a.mtime > b.mtime || (a.mtime == b.mtime && win_ties),
            },
            (None, None) => Verdict::Nothing,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(id: &str, mtime: i64) -> Version {
        Version {
            id: id.into(),
            mtime,
        }
    }

    #[test]
    fn only_hashes_and_folders_are_ids() {
        assert!(valid_id(&blake3::hash(b"x").to_hex()));
        assert!(valid_id(DIR_ID));
        let upper = blake3::hash(b"x").to_hex().to_ascii_uppercase();
        for bad in [
            "",
            "00",
            "..\\..\\planted",
            "C:\\x",
            &upper,
            &"a".repeat(65),
        ] {
            assert!(!valid_id(bad), "{bad:?}");
        }
    }

    #[test]
    fn the_decision_table() {
        let (a, b) = (v("a", 1), v("b", 2));
        // Same on both.
        assert_eq!(decide(Some(&a), Some(&a), None, true), Verdict::Nothing);
        assert_eq!(decide(None, None, Some("a"), true), Verdict::Nothing);
        // Unchanged here, changed there.
        assert_eq!(decide(Some(&a), Some(&b), Some("a"), true), Verdict::Take);
        // Changed here, unchanged there.
        assert_eq!(
            decide(Some(&b), Some(&a), Some("a"), true),
            Verdict::Nothing
        );
        // Never agreed on: a new file on one side only.
        assert_eq!(decide(None, Some(&a), None, true), Verdict::Take);
        assert_eq!(decide(Some(&a), None, None, true), Verdict::Nothing);
        // Deleted there, unchanged here: delete too.
        assert_eq!(decide(Some(&a), None, Some("a"), true), Verdict::Delete);
        // Deleted here, unchanged there: the other PC deletes.
        assert_eq!(decide(None, Some(&a), Some("a"), true), Verdict::Nothing);
        // Deleted here, changed there: the change wins.
        assert_eq!(decide(None, Some(&b), Some("a"), true), Verdict::Take);
        // Changed here, deleted there: it stays and comes back there.
        assert_eq!(decide(Some(&b), None, Some("a"), true), Verdict::Nothing);
    }

    #[test]
    fn conflicts_keep_the_newer_save_and_break_ties_by_key() {
        let agreed = Some("a");
        let (older, newer) = (v("x", 10), v("y", 20));
        assert_eq!(
            decide(Some(&newer), Some(&older), agreed, false),
            Verdict::Conflict { keep_mine: true }
        );
        assert_eq!(
            decide(Some(&older), Some(&newer), agreed, true),
            Verdict::Conflict { keep_mine: false }
        );
        let (x, y) = (v("x", 10), v("y", 10));
        assert_eq!(
            decide(Some(&x), Some(&y), agreed, true),
            Verdict::Conflict { keep_mine: true }
        );
        assert_eq!(
            decide(Some(&y), Some(&x), agreed, false),
            Verdict::Conflict { keep_mine: false }
        );
    }

    #[test]
    fn both_pcs_decide_the_same_way() {
        // Exactly one side keeps the name in every conflict.
        for (ma, mb) in [(1, 2), (2, 1), (5, 5)] {
            let (a, b) = (v("x", ma), v("y", mb));
            let one = decide(Some(&a), Some(&b), Some("o"), true);
            let two = decide(Some(&b), Some(&a), Some("o"), false);
            match (one, two) {
                (Verdict::Conflict { keep_mine: p }, Verdict::Conflict { keep_mine: q }) => {
                    assert_ne!(p, q)
                }
                other => panic!("{other:?}"),
            }
        }
    }
}
