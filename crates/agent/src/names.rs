//! What a pairing may name in the user's Vault: the title of an Entry it creates and the name of
//! a field it sets (decided 2026-12-18 on #223). A name a pairing writes is refused, never
//! cleaned, unless it is one trimmed line of printable text no longer than [`MAX_NAME`], so that
//! what a prompt shows of it is exactly what is written: the prompt drops the same characters
//! ([`crate::approver::one_line`]), by the same rule ([`crate::pairing_request::hidden`]). Outside
//! a pairing's own subgroup, a new name that reads like one already there is refused as the same
//! name is: two names read alike when Unicode's compatibility normalisation and case folding make
//! them the same, so case, spacing, the width of letters and accents written as one character or
//! two never tell them apart. Letters of other scripts that only look alike (a Cyrillic і in
//! GіtHub) are told apart: telling those would take a table of confusables, which keefast doesn't
//! keep.

use icu_casemap::CaseMapper;
use icu_normalizer::ComposingNormalizerBorrowed;

use crate::pairing_request::hidden;

/// The longest name a pairing writes, in characters: what agentes-chat keeps of a title.
pub(crate) const MAX_NAME: usize = 512;

/// Why `name` can't be written as a title or a field's name, or `None` if it can.
pub(crate) fn refusal(name: &str) -> Option<&'static str> {
    if !name.is_empty() && name.trim() != name {
        return Some("it starts or ends with a space, which KeePass clients trim");
    }
    unclean(name)
}

/// Why `name` can't be written even in a pairing's own subgroup, where a title may start or end
/// with a space as it always could: it is empty, more than one line, hides characters, or is
/// longer than [`MAX_NAME`].
pub(crate) fn unclean(name: &str) -> Option<&'static str> {
    if name.is_empty() {
        Some("it is empty")
    } else if name.chars().any(hidden) {
        Some(
            "it has a line break, or a character that shows as nothing or reorders the text \
             around it",
        )
    } else if name.chars().count() > MAX_NAME {
        Some("it is longer than 512 characters")
    } else {
        None
    }
}

/// `name` as it reads: compatibility-normalised (NFKC), so fullwidth letters, ligatures and
/// accents written as a letter and a combining mark read as their plain forms, then case-folded,
/// then normalised again, as Unicode's NFKC_Casefold does, with its spaces as single ones.
pub(crate) fn reads_as(name: &str) -> String {
    let nfkc = ComposingNormalizerBorrowed::new_nfkc();
    let folded = CaseMapper::new()
        .fold_string(&nfkc.normalize(name))
        .into_owned();
    let folded = nfkc.normalize(&folded);
    folded.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Whether `a` and `b` read as the same name, as [`reads_as`] has them.
pub(crate) fn read_alike(a: &str, b: &str) -> bool {
    reads_as(a) == reads_as(b)
}

/// Whether `title` has a `/` in it as it reads: a fullwidth ／ reads as one.
pub(crate) fn has_slash(title: &str) -> bool {
    reads_as(title).contains('/')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_one_trimmed_printable_line_of_at_most_512_characters() {
        for good in [
            "GitHub",
            "Fly.io deploy",
            "ｐassword",
            "名前",
            &"T".repeat(512),
        ] {
            assert_eq!(refusal(good), None, "{good}");
        }
        for bad in [
            "",
            "GitHub ",
            " GitHub",
            "GitHub\u{200b}",
            "Git\u{202e}buH",
            "x\ny",
            "a\tb",
            "pass\u{200b}word",
            &"T".repeat(513),
        ] {
            assert!(refusal(bad).is_some(), "{bad:?}");
        }
        // Only spaces around it are let through in a pairing's own subgroup.
        assert_eq!(unclean(" GitHub "), None);
        assert!(unclean("Git\u{202e}buH").is_some());
        assert!(unclean(&"T".repeat(513)).is_some());
    }

    #[test]
    fn names_told_apart_only_by_case_spaces_width_or_how_an_accent_is_written_read_alike() {
        assert!(read_alike("GitHub", "github"));
        assert!(read_alike("Fly io", "Fly  io"));
        assert!(read_alike("Fly io", "Fly\u{3000}io"));
        assert!(read_alike("ｐassword", "password"));
        assert!(read_alike("ＧｉｔＨｕｂ", "GitHub"));
        // An accent as one character or as a letter and a combining mark.
        assert!(read_alike("Cafe\u{301}", "Café"));
        assert!(read_alike("CAFE\u{301}", "café"));
        // Full case folding, and compatibility forms.
        assert!(read_alike("Straße", "STRASSE"));
        assert!(read_alike("ﬁle", "file"));
        assert!(read_alike("𝐆𝐢𝐭𝐇𝐮𝐛", "GitHub"));
        assert!(!read_alike("GitHub", "GitLab"));
        assert!(!read_alike("Fly.io", "Flyio"));
        assert!(!read_alike("Cafe", "Café"));
        // Other scripts' look-alikes are out of reach without a table of confusables.
        assert!(!read_alike("G\u{456}tHub", "GitHub"));
    }

    #[test]
    fn a_fullwidth_solidus_reads_as_a_slash() {
        assert!(has_slash("CI/npm"));
        assert!(has_slash("CI\u{ff0f}npm"));
        assert!(!has_slash("CI npm"));
    }
}
