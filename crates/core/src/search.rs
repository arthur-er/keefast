//! Finding Entries: a query fuzzily matched (see `fuzzy`) against the fields the user remembers
//! an Entry by, and the orders the Entry list sorts in.
//!
//! Passwords, protected custom fields and TOTP secrets are never searched: whether a query
//! finds an Entry would otherwise tell what they hold. The desktop's search also takes operators
//! (`tag:`, `url:`, `user:`, `group:`, `has:totp`, `has:file`, `is:expired`, `-` to leave out),
//! which only narrow what those fields already find, and says where each word was found, naming
//! the place (a tag, a custom field) and never printing what it holds.

use std::cmp::{Ordering, Reverse};

use secrecy::ExposeSecret;

use crate::fuzzy::{self, Found, Word};
use crate::totp::TOTP_FIELDS;
use crate::vault::ADDITIONAL_URL_PREFIX;
use crate::{Entry, Timestamp};

/// What the Entry list is sorted by. Text sorts A to Z ignoring case, dates newest first; Entries
/// without the value come last.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum EntrySort {
    #[default]
    Title,
    Username,
    Url,
    Created,
    Modified,
}

/// How the Entry list is sorted: by what, and whether the other way round (Z to A, oldest
/// first). Entries without the value come last either way.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EntryOrder {
    pub by: EntrySort,
    pub reversed: bool,
}

impl From<EntrySort> for EntryOrder {
    fn from(by: EntrySort) -> Self {
        Self {
            by,
            reversed: false,
        }
    }
}

impl EntrySort {
    pub const ALL: [EntrySort; 5] = [
        EntrySort::Title,
        EntrySort::Username,
        EntrySort::Url,
        EntrySort::Created,
        EntrySort::Modified,
    ];
}

impl EntryOrder {
    fn key(self, entry: &Entry) -> SortKey {
        let text = |text: &str| (text.is_empty(), SortValue::Text(text.to_lowercase()));
        let time = |time: Option<Timestamp>| (time.is_none(), SortValue::Time(time.map(Reverse)));
        let (missing, value) = match self.by {
            EntrySort::Title => text(entry.title()),
            EntrySort::Username => text(entry.username()),
            EntrySort::Url => text(entry.url()),
            EntrySort::Created => time(entry.created()),
            EntrySort::Modified => time(entry.last_modified()),
        };
        SortKey {
            missing,
            value,
            reversed: self.reversed,
        }
    }
}

/// What an Entry sorts by: Entries without the value last, then the value, the other way round
/// when the order is reversed.
#[derive(PartialEq, Eq)]
struct SortKey {
    missing: bool,
    value: SortValue,
    reversed: bool,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum SortValue {
    Text(String),
    Time(Option<Reverse<Timestamp>>),
}

impl Ord for SortKey {
    fn cmp(&self, other: &Self) -> Ordering {
        let value = self.value.cmp(&other.value);
        self.missing.cmp(&other.missing).then(if self.reversed {
            value.reverse()
        } else {
            value
        })
    }
}

impl PartialOrd for SortKey {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// A search through Entries. Every word of the query must match one of an Entry's fields,
/// though not all the same one; an empty query matches every Entry. The command palette matches
/// commands with it too, as if they were Entries' titles.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EntrySearch {
    terms: Vec<Term>,
    /// The desktop's search, with operators: attachments' names are searched too, and
    /// `is:expired` is judged at this time.
    desktop: Option<Timestamp>,
}

/// A part of a query: a word, or an operator, that an Entry must match, or with `-` must not.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Term {
    negated: bool,
    test: Test,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Test {
    /// A word, in any field searched, or only in `only`'s.
    Word { word: Word, only: Option<Place> },
    /// `has:totp`, `has:file`.
    Has(Feature),
    /// `is:expired`.
    Expired,
}

/// The fields an operator looks a word up in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    /// `tag:`
    Tag,
    /// `url:`, the URL and the other URLs.
    Url,
    /// `user:`
    Username,
    /// `group:`, the name of the Group the Entry is in.
    Group,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Feature {
    Totp,
    Attachment,
}

/// An Entry as a search sees it: the Entry, and the name of the Group it is in when the caller
/// knows it, which is searched too.
#[derive(Debug, Clone, Copy)]
pub struct Searched<'a> {
    pub entry: &'a Entry,
    pub group: Option<&'a str>,
}

impl<'a> From<&'a Entry> for Searched<'a> {
    fn from(entry: &'a Entry) -> Self {
        Self { entry, group: None }
    }
}

/// Where in an Entry a word of a search was found. The place is named, never what it holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source<'a> {
    Title,
    Username,
    Url,
    /// One of the Entry's other URLs (`KP2A_URL…` fields).
    AdditionalUrl,
    Notes,
    Tag(&'a str),
    /// The custom field of this name: its name, or its value when that isn't protected.
    CustomField(&'a str),
    /// The Group the Entry is in, by its name.
    Group(&'a str),
    /// The attachment of this name.
    Attachment(&'a str),
}

impl Source<'_> {
    fn is_in(self, place: Place) -> bool {
        matches!(
            (place, self),
            (Place::Tag, Source::Tag(_))
                | (Place::Url, Source::Url | Source::AdditionalUrl)
                | (Place::Username, Source::Username)
                | (Place::Group, Source::Group(_))
        )
    }
}

/// What of an Entry the list shows a search found: the characters matched in its title and
/// username, as byte offsets in order, and where else words were found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Hits<'a> {
    pub title: Vec<usize>,
    pub username: Vec<usize>,
    /// Where the words not best found in the title or username were, in the query's order,
    /// each place once.
    pub elsewhere: Vec<Source<'a>>,
}

/// The fields searched, most telling first, with how much a match in each counts.
#[derive(Clone, Copy)]
enum Field {
    Title = 4,
    UsernameOrUrl = 3,
    Tag = 2,
    Other = 1,
}

/// How a name matched a search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameMatch {
    /// Higher is better, on the same scale as [`EntrySearch::relevance`].
    pub score: u32,
    /// The byte offsets in the name of the characters matched, in order, to highlight them.
    pub positions: Vec<usize>,
}

impl EntrySearch {
    /// A search for the words of `query`, with no operators: what the Companion extension's
    /// palette searches with.
    pub fn new(query: &str) -> Self {
        Self {
            terms: fuzzy::words(query)
                .into_iter()
                .map(|word| Term {
                    negated: false,
                    test: Test::Word { word, only: None },
                })
                .collect(),
            desktop: None,
        }
    }

    /// The Entry list's and the command palette's search: words, phrases in double quotes, and
    /// operators. `tag:`, `url:`, `user:` and `group:` look a word up in those fields only;
    /// `has:totp`, `has:file` and `is:expired` (at `now`) pick Entries by what they have; `-`
    /// before any of them leaves out the Entries it finds, a word only where it is as typed.
    /// Attachments' names are searched too. An operator without a value, as while it is being
    /// typed, is left out; an unknown one is searched as a word.
    pub fn with_operators(query: &str, now: Timestamp) -> Self {
        Self {
            terms: tokens(query)
                .iter()
                .filter_map(|token| term(token))
                .collect(),
            desktop: Some(now),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.terms.is_empty()
    }

    /// The words that may be found anywhere, which commands' names and titles are matched with.
    fn free_words(&self) -> impl Iterator<Item = &Word> {
        self.terms.iter().filter_map(|term| match term {
            Term {
                negated: false,
                test: Test::Word { word, only: None },
            } => Some(word),
            _ => None,
        })
    }

    /// The words that must be found, with the place they must be in, if one.
    fn wanted_words(&self) -> impl Iterator<Item = (&Word, Option<Place>)> {
        self.terms.iter().filter_map(|term| match term {
            Term {
                negated: false,
                test: Test::Word { word, only },
            } => Some((word, *only)),
            _ => None,
        })
    }

    /// How well the Entry matches, higher being better, or `None` if it doesn't. Every Entry
    /// matches an empty search equally.
    ///
    /// A word found as typed, or as the starts of a field's words, counts by the field it is in
    /// and then by where in it: the whole field, its start, a word's start, anywhere, the
    /// starts of words. A word found only allowing for a typo counts less than any of those.
    /// Operators that pick Entries by what they have count nothing.
    pub fn relevance<'a>(&self, entry: impl Into<Searched<'a>>) -> Option<u32> {
        let searched = entry.into();
        let fields = self.searched_fields(searched);
        let mut total = 0;
        for term in &self.terms {
            let holds = match &term.test {
                Test::Word { word, only } => {
                    let mut places = fields
                        .iter()
                        .filter(|(_, source, _)| only.is_none_or(|place| source.is_in(place)));
                    if term.negated {
                        places.any(|(_, _, text)| word.is_in(text))
                    } else {
                        total += places
                            .filter_map(|(field, _, text)| {
                                Some(score(*field, word.find(text)?.found))
                            })
                            .max()?;
                        true
                    }
                }
                Test::Has(Feature::Totp) => searched.entry.totp().is_some(),
                Test::Has(Feature::Attachment) => !searched.entry.attachments().is_empty(),
                Test::Expired => self
                    .desktop
                    .is_some_and(|now| searched.entry.is_expired(now)),
            };
            if holds == term.negated {
                return None;
            }
        }
        Some(total)
    }

    /// What of the Entry the search found, to show why the Entry is listed: what it matched in
    /// the title and username, and where else words were best found. Nothing for a search
    /// without words.
    pub fn hits<'a>(&self, entry: impl Into<Searched<'a>>) -> Hits<'a> {
        let searched = entry.into();
        let fields = self.searched_fields(searched);
        let mut hits = Hits::default();
        for (word, only) in self.wanted_words() {
            let mut best: Option<(u32, Source<'a>)> = None;
            for (field, source, text) in &fields {
                if only.is_some_and(|place| !source.is_in(place)) {
                    continue;
                }
                let Some(found) = word.find(text) else {
                    continue;
                };
                match source {
                    Source::Title => hits.title.extend(&found.positions),
                    Source::Username => hits.username.extend(&found.positions),
                    _ => {}
                }
                let score = score(*field, found.found);
                if best.is_none_or(|(kept, _)| score > kept) {
                    best = Some((score, *source));
                }
            }
            if let Some((_, source)) = best
                && !matches!(source, Source::Title | Source::Username)
                && !hits.elsewhere.contains(&source)
            {
                hits.elsewhere.push(source);
            }
        }
        for positions in [&mut hits.title, &mut hits.username] {
            positions.sort_unstable();
            positions.dedup();
        }
        hits
    }

    /// How `name` matches, scored as an Entry with it as its title would be, so commands and
    /// Entries rank together; or `None` if a word of the query doesn't match it, or the query
    /// has operators, which only Entries answer. Every name matches an empty search equally.
    pub fn match_name(&self, name: &str) -> Option<NameMatch> {
        if self.free_words().count() != self.terms.len() {
            return None;
        }
        let mut score_total = 0;
        let mut positions = Vec::new();
        for word in self.free_words() {
            let found = word.find(name)?;
            score_total += score(Field::Title, found.found);
            positions.extend(found.positions);
        }
        positions.sort_unstable();
        positions.dedup();
        Some(NameMatch {
            score: score_total,
            positions,
        })
    }

    /// The byte offsets of the characters of `text` the query's words match, in order, to
    /// highlight them; words that don't match it, or that operators keep to other fields, are
    /// left out.
    pub fn highlights(&self, text: &str) -> Vec<usize> {
        let mut positions: Vec<usize> = self
            .free_words()
            .filter_map(|word| word.find(text))
            .flat_map(|found| found.positions)
            .collect();
        positions.sort_unstable();
        positions.dedup();
        positions
    }

    /// The items whose Entry matches, best match first and equally good ones in `sort`
    /// order. Items that tie on both keep the order they came in.
    pub fn rank<T>(
        &self,
        items: impl IntoIterator<Item = T>,
        entry: impl Fn(&T) -> &Entry,
        sort: impl Into<EntryOrder>,
    ) -> Vec<T> {
        self.rank_searched(items, |item| Searched::from(entry(item)), sort)
    }

    /// As [`Self::rank`], for items that know the Group their Entry is in.
    pub fn rank_searched<T>(
        &self,
        items: impl IntoIterator<Item = T>,
        searched: impl Fn(&T) -> Searched<'_>,
        sort: impl Into<EntryOrder>,
    ) -> Vec<T> {
        let order = sort.into();
        let mut ranked: Vec<(Reverse<u32>, SortKey, T)> = items
            .into_iter()
            .filter_map(|item| {
                let found = searched(&item);
                let relevance = self.relevance(found)?;
                let key = order.key(found.entry);
                Some((Reverse(relevance), key, item))
            })
            .collect();
        ranked.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
        ranked.into_iter().map(|(_, _, item)| item).collect()
    }

    /// The Entry's fields a search looks in, with where each is. Protected custom fields and
    /// those holding TOTP settings are searched by name only; the other URLs by their value
    /// only, at a URL's weight, unless protected.
    fn searched_fields<'a>(&self, searched: Searched<'a>) -> Vec<(Field, Source<'a>, &'a str)> {
        let entry = searched.entry;
        let mut fields = vec![
            (Field::Title, Source::Title, entry.title()),
            (Field::UsernameOrUrl, Source::Username, entry.username()),
            (Field::UsernameOrUrl, Source::Url, entry.url()),
            (Field::Other, Source::Notes, entry.notes()),
        ];
        for tag in entry.tags() {
            fields.push((Field::Tag, Source::Tag(tag), tag.as_str()));
        }
        for field in entry.custom_fields() {
            let name = field.name.as_str();
            if name.starts_with(ADDITIONAL_URL_PREFIX) {
                if !field.protected {
                    let url = field.value.expose_secret();
                    fields.push((Field::UsernameOrUrl, Source::AdditionalUrl, url));
                }
                continue;
            }
            fields.push((Field::Other, Source::CustomField(name), name));
            if !field.protected && !TOTP_FIELDS.contains(&name) {
                let value = field.value.expose_secret();
                fields.push((Field::Other, Source::CustomField(name), value));
            }
        }
        if let Some(group) = searched.group {
            fields.push((Field::Other, Source::Group(group), group));
        }
        if self.desktop.is_some() {
            for attachment in entry.attachments() {
                let name = attachment.name.as_str();
                fields.push((Field::Other, Source::Attachment(name), name));
            }
        }
        fields.retain(|(_, _, text)| !text.is_empty());
        fields
    }
}

/// The parts of a query, split at whitespace outside double quotes, the quotes taken out:
/// `tag:"two words"` is one.
fn tokens(query: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut token = String::new();
    let mut quoted = false;
    for ch in query.chars() {
        match ch {
            '"' => quoted = !quoted,
            ch if ch.is_whitespace() && !quoted => {
                if !token.is_empty() {
                    tokens.push(std::mem::take(&mut token));
                }
            }
            ch => token.push(ch),
        }
    }
    if !token.is_empty() {
        tokens.push(token);
    }
    tokens
}

/// The term a token of the query is, or `None` for an operator still without its value.
fn term(token: &str) -> Option<Term> {
    let (negated, rest) = match token.strip_prefix('-') {
        Some(rest) if !rest.is_empty() => (true, rest),
        _ => (false, token),
    };
    let word = |text: &str, only| {
        let word = Word::new(text.trim());
        (!word.is_empty()).then_some(Test::Word { word, only })
    };
    let test = match rest.split_once(':') {
        Some((operator, value)) => match (
            operator.to_lowercase().as_str(),
            value.to_lowercase().as_str(),
        ) {
            ("tag", _) => word(value, Some(Place::Tag))?,
            ("url", _) => word(value, Some(Place::Url))?,
            ("user" | "username", _) => word(value, Some(Place::Username))?,
            ("group", _) => word(value, Some(Place::Group))?,
            ("has" | "is", "") => return None,
            ("has", "totp" | "otp" | "2fa") => Test::Has(Feature::Totp),
            ("has", "file" | "files" | "attachment" | "attachments") => {
                Test::Has(Feature::Attachment)
            }
            ("is", "expired") => Test::Expired,
            _ => word(rest, None)?,
        },
        None => word(rest, None)?,
    };
    Some(Term { negated, test })
}

/// What a word found in a field scores. A word found as typed or at word starts scores above
/// every typo, which scores at most `Field::Title`; and by its field first, as the best `Found`
/// adds less than a field's step.
fn score(field: Field, found: Found) -> u32 {
    const FOUND: u32 = 10;
    const FIELD_STEP: u32 = 5;
    let weight = field as u32;
    match found {
        Found::Typo => weight,
        found => FOUND + weight * FIELD_STEP + found as u32 - Found::WordStarts as u32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_score_as_titles() {
        let search = EntrySearch::new("copy pass");
        let found = search.match_name("Copy Password").unwrap();
        assert_eq!(found.positions, [0, 1, 2, 3, 5, 6, 7, 8]);
        assert_eq!(
            found.score,
            score(Field::Title, Found::Start) + score(Field::Title, Found::WordStart)
        );
        assert_eq!(search.match_name("Copy username"), None);
        assert_eq!(
            EntrySearch::new("").match_name("Save all Vaults"),
            Some(NameMatch {
                score: 0,
                positions: vec![]
            })
        );
    }

    #[test]
    fn highlights_the_words_a_text_matches() {
        let search = EntrySearch::new("github octocat");
        assert_eq!(search.highlights("GitHub"), [0, 1, 2, 3, 4, 5]);
        assert!(search.highlights("Bank").is_empty());
    }

    #[test]
    fn word_starts_score_after_matches_as_typed_but_before_typos_in_a_field() {
        let inside = score(Field::Title, Found::Inside);
        let word_starts = score(Field::Title, Found::WordStarts);
        assert!(word_starts < inside);
        assert!(word_starts > score(Field::UsernameOrUrl, Found::Whole));
        assert!(score(Field::Other, Found::WordStarts) > score(Field::Title, Found::Typo));
    }
}
