//! What a pairing may name in the user's Vault: the title of an Entry it creates and the name of
//! a field it sets (decided 2026-12-18 on #223). A name a pairing writes is refused, never
//! cleaned, unless it is one trimmed line of printable text no longer than [`MAX_NAME`], so that
//! what a prompt shows of it is exactly what is written: the prompt drops the same characters
//! ([`crate::approver::one_line`]), by the same rule ([`crate::pairing_request::hidden`]). A new
//! title that reads like one already in its Group, told apart only by case, spaces or the width
//! of its letters, is refused as the same title is.

use crate::pairing_request::hidden;

/// The longest name a pairing writes, in characters: what agentes-chat keeps of a title.
pub(crate) const MAX_NAME: usize = 512;

/// Why `name` can't be written as a title or a field's name, or `None` if it can.
pub(crate) fn refusal(name: &str) -> Option<&'static str> {
    if name.is_empty() {
        Some("it is empty")
    } else if name.trim() != name {
        Some("it starts or ends with a space, which KeePass clients trim")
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

/// `name` as it reads: in lower case, its spaces as single ones, and its fullwidth letters,
/// digits and signs as the ASCII ones they look like.
fn reads_as(name: &str) -> String {
    let folded: String = name
        .chars()
        .map(|c| match u32::from(c) {
            0xFF01..=0xFF5E => char::from_u32(u32::from(c) - 0xFEE0).unwrap_or(c),
            _ if c.is_whitespace() => ' ',
            _ => c,
        })
        .flat_map(char::to_lowercase)
        .collect();
    folded.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Whether `a` and `b` read as the same name, as [`reads_as`] folds them.
pub(crate) fn read_alike(a: &str, b: &str) -> bool {
    reads_as(a) == reads_as(b)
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
    }

    #[test]
    fn names_told_apart_only_by_case_spaces_or_width_read_alike() {
        assert!(read_alike("GitHub", "github"));
        assert!(read_alike("Fly io", "Fly  io"));
        assert!(read_alike("Fly io", "Fly\u{3000}io"));
        assert!(read_alike("ｐassword", "password"));
        assert!(read_alike("ＧｉｔＨｕｂ", "GitHub"));
        assert!(!read_alike("GitHub", "GitLab"));
        assert!(!read_alike("Fly.io", "Flyio"));
    }
}
