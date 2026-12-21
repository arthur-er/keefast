//! How strong a password is: an estimate of its entropy in bits, and a score from it.
//!
//! The estimate is the bits an attacker would need to guess, counted per character from the
//! kinds of character the password uses, with what is easy to guess counting next to nothing: a
//! character repeating the one before it or one step from it (`aaa`, `abc`, `321`), and the
//! fragments every guessing list starts with (`password`, `qwerty`, `123`). A passphrase the
//! generator could have made, of words from its word list joined by one separator or run
//! together, with at most one digit after a word, counts as the generator counts it. A word of four letters or more
//! from that list inside any other password (`Football2024`) counts as one word, or less if its
//! letters are easy to guess: guessing lists try words before letters. It is no zxcvbn: a word
//! the list hasn't got, or one with letters swapped for digits, still scores higher than it
//! deserves.

use std::collections::HashSet;
use std::ops::Range;
use std::sync::OnceLock;

use crate::generator::WORD_LIST;

/// How strong a password is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PasswordStrength {
    bits: f64,
}

/// What [`PasswordStrength::bits`] amounts to, weakest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum StrengthScore {
    /// Under 45 bits: guessed offline in moments.
    Weak,
    /// Under 64 bits.
    Fair,
    /// Under 90 bits.
    Good,
    Strong,
}

/// Fragments at the top of every guessing list, lowercase. A password that has one gains next
/// to nothing from its characters.
const COMMON: &[&str] = &[
    "password", "passw0rd", "qwerty", "azerty", "asdf", "zxcv", "letmein", "welcome", "admin",
    "login", "iloveyou", "monkey", "dragon", "master", "secret", "abc", "123", "111", "000",
];

/// Bits for a character that follows from the one before it, or is part of a common fragment.
const PREDICTABLE_BITS: f64 = 1.0;

impl PasswordStrength {
    /// The strength of `password`, as typed by a person or made by any generator.
    pub fn estimate(password: &str) -> Self {
        if let Some(bits) = passphrase_bits(password) {
            return Self::from_bits(bits);
        }
        let chars: Vec<char> = password.chars().collect();
        let common = common_positions(&chars);
        let per_char = pool_size(&chars).log2();
        let char_bits: Vec<f64> = chars
            .iter()
            .enumerate()
            .map(|(index, &char)| {
                let follows = index > 0 && (char as i64 - chars[index - 1] as i64).abs() <= 1;
                match follows || common[index] {
                    true => PREDICTABLE_BITS,
                    false => per_char,
                }
            })
            .collect();
        let mut bits: f64 = char_bits.iter().sum();
        // A list word counts as one word, unless its letters count for less (`password`).
        for word in list_words(&chars) {
            let letters: f64 = char_bits[word].iter().sum();
            bits -= letters - letters.min(word_bits());
        }
        Self::from_bits(bits)
    }

    pub(crate) fn from_bits(bits: f64) -> Self {
        Self {
            bits: bits.max(0.0),
        }
    }

    /// The estimated entropy, in whole bits.
    pub fn bits(&self) -> u32 {
        self.bits.round() as u32
    }

    pub fn score(&self) -> StrengthScore {
        match self.bits {
            bits if bits < 45.0 => StrengthScore::Weak,
            bits if bits < 64.0 => StrengthScore::Fair,
            bits if bits < 90.0 => StrengthScore::Good,
            _ => StrengthScore::Strong,
        }
    }
}

/// The bits one word of the generator's word list gives.
pub(crate) fn word_bits() -> f64 {
    (list_words_set().len() as f64).log2()
}

/// The generator's word list, read into a set once, as Password health estimates every password
/// of a Vault.
fn list_words_set() -> &'static HashSet<&'static str> {
    static WORDS: OnceLock<HashSet<&'static str>> = OnceLock::new();
    WORDS.get_or_init(|| WORD_LIST.lines().collect())
}

/// Whether `word`, in any case, is on the generator's word list.
fn is_list_word(word: &str) -> bool {
    list_words_set().contains(word.to_ascii_lowercase().as_str())
}

/// Where `chars` has a word of the word list: a run of four ASCII letters or more, in any case,
/// that is one word.
fn list_words(chars: &[char]) -> Vec<Range<usize>> {
    let mut words = Vec::new();
    let mut start = 0;
    while start < chars.len() {
        let end = start
            + chars[start..]
                .iter()
                .take_while(|c| c.is_ascii_alphabetic())
                .count();
        if end - start >= 4 && is_list_word(&chars[start..end].iter().collect::<String>()) {
            words.push(start..end);
        }
        start = end + 1;
    }
    words
}

/// The bits the generator gives `password` when it could have made it: words of its word list,
/// in any case, joined by one separator of at most [`PassphraseRecipe::MAX_SEPARATOR`]
/// characters that aren't ASCII letters, or run together, with at most one digit, right after a
/// word. That is its recipe's [`PasswordRecipe::strength`]: the words' bits, and for a digit which
/// digit and which word it follows. Where it could be read more than one way, the reading with
/// the most bits is taken, so a passphrase the generator made is never estimated below its
/// recipe. A separator with letters in it isn't told apart from the words, so such a passphrase
/// is estimated by its characters.
///
/// [`PassphraseRecipe::MAX_SEPARATOR`]: crate::PassphraseRecipe::MAX_SEPARATOR
/// [`PasswordRecipe::strength`]: crate::PasswordRecipe::strength
fn passphrase_bits(password: &str) -> Option<f64> {
    // Runs of letters, and what follows each, which for the last is empty or the digit.
    let mut runs = Vec::new();
    let mut rest = password;
    while !rest.is_empty() {
        let run_end = rest
            .find(|c: char| !c.is_ascii_alphabetic())
            .unwrap_or(rest.len());
        let gap_end = run_end
            + rest[run_end..]
                .find(|c: char| c.is_ascii_alphabetic())
                .unwrap_or(rest.len() - run_end);
        runs.push((&rest[..run_end], &rest[run_end..gap_end]));
        rest = &rest[gap_end..];
    }
    let bits = |words: usize, digit: bool| {
        let words = words as f64;
        words * word_bits()
            + match digit {
                true => 10f64.log2() + words.log2(),
                false => 0.0,
            }
    };
    let separated = separated_words(&runs).map(|(words, digit)| bits(words, digit));
    let run_together = run_together_words(&runs).map(|(words, digit)| bits(words, digit));
    match (separated, run_together) {
        (Some(one), Some(other)) => Some(one.max(other)),
        (one, other) => one.or(other),
    }
}

/// What follows a digit starting `text`.
fn after_digit(text: &str) -> Option<&str> {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|first| first.is_ascii_digit())
        .then_some(chars.as_str())
}

/// How many words, and whether a digit, `runs` of letters with what follows each have, when
/// each run is one list word and all but the last are followed by one separator, one of them
/// or the last word perhaps with a digit before it.
fn separated_words(runs: &[(&str, &str)]) -> Option<(usize, bool)> {
    let ((last_word, last), runs) = runs.split_last()?;
    if !is_list_word(last_word) || !runs.iter().all(|(run, _)| is_list_word(run)) {
        return None;
    }
    let gaps: Vec<&str> = runs.iter().map(|(_, gap)| *gap).collect();
    let separated_by = |separator: &str, digit: Option<usize>| {
        separator.chars().count() <= crate::PassphraseRecipe::MAX_SEPARATOR
            && gaps.iter().enumerate().all(|(index, gap)| match digit {
                Some(at) if at == index => after_digit(gap) == Some(separator),
                _ => *gap == separator,
            })
    };
    let unbroken = || separated_by(gaps.first().copied().unwrap_or(""), None);
    let digit = if last.is_empty() {
        // A digit starting one gap, the others the separator. Taken whenever it fits, as a
        // digit starting the separator may be the generator's.
        let digit = (0..gaps.len()).any(|at| {
            after_digit(gaps[at]).is_some_and(|separator| separated_by(separator, Some(at)))
        });
        if !digit && !unbroken() {
            return None;
        }
        digit
    } else if after_digit(last) == Some("") && unbroken() {
        true
    } else {
        return None;
    };
    Some((gaps.len() + 1, digit))
}

/// How many words, and whether a digit, `runs` of letters with what follows each have, when
/// they are list words run together, with at most one digit between two of them or after the
/// last: the most words each run splits into.
fn run_together_words(runs: &[(&str, &str)]) -> Option<(usize, bool)> {
    let digit = |gap: &str| after_digit(gap) == Some("");
    let has_digit = match runs {
        [(_, "")] => false,
        [(_, last)] if digit(last) => true,
        [(_, between), (_, "")] if digit(between) => true,
        _ => return None,
    };
    let words = runs
        .iter()
        .map(|(run, _)| most_words(run))
        .sum::<Option<usize>>()?;
    Some((words, has_digit))
}

/// The most list words `run`, ASCII letters, splits into, if it splits into any.
fn most_words(run: &str) -> Option<usize> {
    if run.is_empty() {
        return None;
    }
    let run = run.to_ascii_lowercase();
    // The most words the first `end` letters split into.
    let mut most: Vec<Option<usize>> = vec![None; run.len() + 1];
    most[0] = Some(0);
    for end in 1..=run.len() {
        most[end] = (end.saturating_sub(LONGEST_WORD)..end)
            .filter_map(|start| {
                let before = most[start]?;
                list_words_set()
                    .contains(&run[start..end])
                    .then_some(before + 1)
            })
            .max();
    }
    most[run.len()]
}

/// The longest word on the generator's word list, in letters.
const LONGEST_WORD: usize = 9;

/// How many characters each one of `chars` could have been, from the kinds it uses.
fn pool_size(chars: &[char]) -> f64 {
    let has = |test: fn(&char) -> bool| chars.iter().any(test);
    [
        (has(char::is_ascii_lowercase), 26.0),
        (has(char::is_ascii_uppercase), 26.0),
        (has(char::is_ascii_digit), 10.0),
        (has(|c| c.is_ascii_punctuation() || *c == ' '), 33.0),
        // Letters beyond ASCII: a generous guess at an alphabet's worth.
        (has(|c| !c.is_ascii()), 100.0),
    ]
    .into_iter()
    .filter(|(used, _)| *used)
    .map(|(_, size)| size)
    .sum::<f64>()
    .max(1.0)
}

/// Which of `chars` are inside a [`COMMON`] fragment, in any case.
fn common_positions(chars: &[char]) -> Vec<bool> {
    let lower: Vec<char> = chars.iter().map(char::to_ascii_lowercase).collect();
    let mut inside = vec![false; lower.len()];
    for fragment in COMMON {
        let fragment: Vec<char> = fragment.chars().collect();
        for start in 0..lower.len().saturating_sub(fragment.len() - 1) {
            if lower[start..start + fragment.len()] == fragment[..] {
                inside[start..start + fragment.len()].fill(true);
            }
        }
    }
    inside
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bits(password: &str) -> u32 {
        PasswordStrength::estimate(password).bits()
    }

    fn score(password: &str) -> StrengthScore {
        PasswordStrength::estimate(password).score()
    }

    #[test]
    fn counts_bits_from_the_kinds_of_character_used() {
        // 12 lowercase letters with nothing predictable: 12 × log2(26).
        assert_eq!(bits("kxqmwrtzjvnh"), 56);
        // The same with every kind of ASCII character: 12 × log2(95).
        assert_eq!(bits("k7Q;w%Tz9vN~"), 79);
        assert_eq!(bits(""), 0);
    }

    #[test]
    fn repeats_and_runs_count_next_to_nothing() {
        assert_eq!(bits("aaaaaaaaaaaa"), bits("a") + 11);
        assert!(bits("abcdefghijkl") < 20);
        assert!(bits("98765432") < bits("97531864"));
    }

    #[test]
    fn common_fragments_count_next_to_nothing() {
        assert_eq!(score("Password123!"), StrengthScore::Weak);
        assert_eq!(score("qwerty"), StrengthScore::Weak);
        assert!(bits("letmein") < 10);
    }

    #[test]
    fn a_list_word_inside_a_password_counts_as_one_word() {
        assert_eq!(score("Football2024"), StrengthScore::Weak);
        assert!(bits("Football2024") < bits("Fqbtxlzk2024"));
        // The word's bits, and the 26 + 33 characters "!" could have been.
        assert_eq!(
            bits("princess!"),
            (word_bits() + 59f64.log2()).round() as u32
        );
        // Words of three letters, and letters around a word, are still letters.
        assert_eq!(bits("art9!"), bits("aqt9!"));
        // Letters with the same repeats and runs as "xfootballx".
        assert_eq!(bits("xfootballx"), bits("xgeemqrwwk"));
        // A list word that is a common fragment counts as the fragment: a bit a letter.
        assert_eq!(
            bits("Password2024"),
            (8.0 + 4.0 * 62f64.log2()).round() as u32
        );
    }

    #[test]
    fn a_passphrase_of_list_words_counts_its_words() {
        let six = 6.0 * word_bits();
        assert_eq!(
            bits("anchor-willow-falcon-velvet-pebble-harbor"),
            six.round() as u32
        );
        assert_eq!(
            bits("Anchor.Willow.Falcon.Velvet.Pebble.Harbor"),
            six.round() as u32
        );
        assert_eq!(bits("tulip"), word_bits().round() as u32);
        // Mixed separators, or words not on the list, are just characters.
        assert_ne!(
            bits("anchor-willow_falcon"),
            (3.0 * word_bits()).round() as u32
        );
        assert_ne!(bits("anchor-willowz"), (2.0 * word_bits()).round() as u32);
    }

    #[test]
    fn a_passphrase_with_a_digit_after_a_word_counts_it_as_the_generator_does() {
        // Which digit, and which of the 3 words it follows.
        let three = (3.0 * word_bits() + 10f64.log2() + 3f64.log2()).round() as u32;
        assert_eq!(bits("anchor-willow7-falcon"), three);
        assert_eq!(bits("Anchor7.Willow.Falcon"), three);
        assert_eq!(bits("anchor  willow  falcon7"), three);
        let two = (2.0 * word_bits() + 10f64.log2() + 1.0).round() as u32;
        assert_eq!(bits("anchor7willow"), two);
        assert_eq!(bits("anchor-:-:-:-:-:-:-:-willow7"), two);
        assert_eq!(bits("tulip1"), (word_bits() + 10f64.log2()).round() as u32);
        // Two digits, a number, two separators, or one past 16 characters, aren't the
        // generator's. (`anchor7-willow7-falcon` is: its separator is `7-`.)
        for not_generated in [
            "anchor7-willow-falcon7",
            "anchor-willow-falcon12",
            "anchor-willow7_falcon",
            "anchor-:-:-:-:-:-:-:-:-willow",
        ] {
            assert!(bits(not_generated) > three, "{not_generated}");
        }
    }

    #[test]
    fn words_run_together_count_as_words() {
        let two = (2.0 * word_bits()).round() as u32;
        assert_eq!(bits("tutuswoop"), two);
        assert_eq!(bits("TutuSwoop"), two);
        let digit = (2.0 * word_bits() + 10f64.log2() + 1.0).round() as u32;
        assert_eq!(bits("tutu5swoop"), digit);
        assert_eq!(bits("tutuswoop5"), digit);
        assert_eq!(
            bits("anchorwillowfalconvelvetpebbleharbor"),
            (6.0 * word_bits()).round() as u32
        );
        // Letters left over aren't the generator's.
        assert!(bits("tutuswoopx") > two);
    }

    #[test]
    fn the_word_list_splits_words_run_together_one_way() {
        // No word starts another, so words run together split one way only: the generator's.
        let mut words: Vec<&str> = WORD_LIST.lines().collect();
        words.sort_unstable();
        for pair in words.windows(2) {
            assert!(!pair[1].starts_with(pair[0]), "{pair:?}");
        }
        assert_eq!(
            words.iter().map(|word| word.len()).max(),
            Some(LONGEST_WORD)
        );
    }

    /// A number in `0..n` from a xorshift generator seeded with `seed`, so that a test sees the
    /// same passphrases every run.
    fn seeded(seed: u64) -> impl FnMut(usize) -> usize {
        let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        move |n| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % n as u64) as usize
        }
    }

    #[test]
    fn a_generated_passphrase_is_never_estimated_below_its_recipe() {
        use crate::generator::{PassphraseRecipe, PasswordRecipe};
        let separators = [
            "-".to_owned(),
            ".".to_owned(),
            " ".to_owned(),
            "_".to_owned(),
            "--".to_owned(),
            "1".to_owned(),
            "4-".to_owned(),
            String::new(),
            "é".repeat(PassphraseRecipe::MAX_SEPARATOR),
        ];
        for seed in 0..4 {
            let mut draw = seeded(seed);
            for words in [1, 2, 3, 4, 6, 8, PassphraseRecipe::MAX_WORDS] {
                for separator in &separators {
                    for (capitalize, digit) in
                        [(false, false), (true, false), (false, true), (true, true)]
                    {
                        let recipe = PassphraseRecipe {
                            words,
                            separator: separator.clone(),
                            capitalize,
                            digit,
                        };
                        let strength = PasswordRecipe::Passphrase(recipe.clone())
                            .strength()
                            .unwrap();
                        for _ in 0..4 {
                            let passphrase = recipe.generate_with(&mut draw).unwrap();
                            let estimate = PasswordStrength::estimate(&passphrase);
                            assert!(estimate.bits >= strength.bits, "{}", *passphrase);
                            // A separator starting with a digit, between two words, may be
                            // the digit, and is estimated higher.
                            let digit_first = separator.starts_with(|c: char| c.is_ascii_digit());
                            if !(words == 2 && digit_first) {
                                assert_eq!(estimate, strength, "{}", *passphrase);
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn scores_rise_with_the_bits() {
        assert_eq!(score("kxqmwrt"), StrengthScore::Weak);
        assert_eq!(score("kxqmwrtzjvnh"), StrengthScore::Fair);
        assert_eq!(score("k7Q;w%Tz9vN~"), StrengthScore::Good);
        assert_eq!(score("k7Q;w%Tz9vN~xP4!rL"), StrengthScore::Strong);
        assert!(StrengthScore::Weak < StrengthScore::Strong);
    }
}
