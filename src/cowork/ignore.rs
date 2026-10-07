//! Files that never sync, and Office's "someone has this open" owner files.

use super::paths::{META_DIR, name};

/// Whether a relative path is left out of syncing.
pub fn is_ignored(rel: &str) -> bool {
    if rel
        .split('/')
        .next()
        .is_some_and(|top| top.eq_ignore_ascii_case(META_DIR))
    {
        return true;
    }
    let name = name(rel).to_lowercase();
    name.starts_with("~$")
        || name.ends_with(".tmp")
        || name == "thumbs.db"
        || name == "desktop.ini"
        || (name.starts_with(".~lock.") && name.ends_with('#'))
        || (name.len() == 8 && name.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// For an Office owner file name (`~$Report.docx`), the end of the name of
/// the document it belongs to. Office replaces the first characters of long
/// names, so a document matches when its name ends with this.
pub fn owner_rest(file_name: &str) -> Option<&str> {
    file_name.strip_prefix("~$").filter(|rest| !rest.is_empty())
}

/// Whether the owner file with this ending belongs to the document `doc_name`.
pub fn owner_matches(doc_name: &str, rest: &str) -> bool {
    !doc_name.starts_with("~$")
        && !rest.is_empty()
        && doc_name.to_lowercase().ends_with(&rest.to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn office_temporary_files_are_ignored() {
        for ignored in [
            "~$Report.docx",
            "sub/~$ook.xlsx",
            "~WRL0001.tmp",
            "~WRD0002.tmp",
            "a/b/anything.TMP",
            "1A2B3C4D",
            "dir/e9f0a1b2",
            "Thumbs.db",
            "x/THUMBS.DB",
            "desktop.ini",
            ".~lock.Budget.ods#",
            ".lanshare/history/a",
            ".LanShare",
        ] {
            assert!(is_ignored(ignored), "{ignored}");
        }
        for kept in [
            "Report.docx",
            "1A2B3C4",
            "1A2B3C4D5",
            "1A2B3C4G",
            "1A2B3C4D.txt",
            "notes.tmpl",
            ".~lock.Budget.ods",
            "dir/.lanshare",
        ] {
            assert!(!is_ignored(kept), "{kept}");
        }
    }

    #[test]
    fn owner_files_match_their_documents_even_for_long_names() {
        assert_eq!(owner_rest("~$Report.docx"), Some("Report.docx"));
        assert_eq!(owner_rest("Report.docx"), None);
        assert_eq!(owner_rest("~$"), None);
        assert!(owner_matches("Report.docx", "Report.docx"));
        assert!(owner_matches("REPORT.DOCX", "report.docx"));
        // Office swaps the first characters of a long name.
        assert!(owner_matches(
            "Quarterly sales review 2026.xlsx",
            "arterly sales review 2026.xlsx"
        ));
        assert!(!owner_matches("Other.docx", "Report.docx"));
        assert!(!owner_matches("~$Report.docx", "Report.docx"));
    }
}
