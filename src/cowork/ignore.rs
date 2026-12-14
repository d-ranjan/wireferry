//! See `docs/cowork.md#ignored-files`.

use super::paths::{META_DIR, name};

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

/// The file an office program keeps next to a document while it's open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner<'a> {
    /// `~$Report.docx`: the end of its document's name. Office replaces the
    /// first characters of long names, so a document matches when its name
    /// ends with this.
    Office(&'a str),
    /// `.~lock.Budget.ods#`: LibreOffice's, with the document's whole name.
    LibreOffice(&'a str),
}

pub fn owner(file_name: &str) -> Option<Owner<'_>> {
    if let Some(rest) = file_name.strip_prefix("~$").filter(|r| !r.is_empty()) {
        return Some(Owner::Office(rest));
    }
    file_name
        .strip_prefix(".~lock.")
        .and_then(|r| r.strip_suffix('#'))
        .filter(|r| !r.is_empty())
        .map(Owner::LibreOffice)
}

impl Owner<'_> {
    pub fn matches(self, doc_name: &str) -> bool {
        match self {
            Owner::Office(rest) => owner_matches(doc_name, rest),
            Owner::LibreOffice(name) => doc_name == name,
        }
    }
}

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
        assert_eq!(owner("~$Report.docx"), Some(Owner::Office("Report.docx")));
        assert_eq!(owner("Report.docx"), None);
        assert_eq!(owner("~$"), None);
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

    #[test]
    fn libreoffice_lock_files_name_their_whole_document() {
        let owner = owner(".~lock.Budget 2026.ods#").unwrap();
        assert_eq!(owner, Owner::LibreOffice("Budget 2026.ods"));
        assert!(owner.matches("Budget 2026.ods"));
        assert!(!owner.matches("Old Budget 2026.ods"));
        assert!(!owner.matches("budget 2026.ods"));
        assert_eq!(super::owner(".~lock.#"), None);
        assert_eq!(super::owner(".~lock.Budget.ods"), None);
        assert!(
            super::owner("~$Report.docx")
                .unwrap()
                .matches("Report.docx")
        );
    }
}
