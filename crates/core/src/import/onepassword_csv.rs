//! 1Password's CSV export. 1Password 8 writes `Title,Url,Username,Password,OTPAuth,Favorite,
//! Archived,Tags,Notes`; older versions name some columns otherwise (`website`, `notesPlain`…)
//! and add others. Columns are found by name; any other column is kept as a custom field.

use super::csv::{self, Row};
use super::{Collected, Draft, Import, ImportError};

const TITLE: &[&str] = &["title"];
const URL: &[&str] = &["url", "website", "urls"];
const USERNAME: &[&str] = &["username"];
const PASSWORD: &[&str] = &["password"];
const TOTP: &[&str] = &["otpauth", "one-time password", "totp"];
const NOTES: &[&str] = &["notes", "notesplain", "note"];
const TAGS: &[&str] = &["tags"];
const FAVORITE: &[&str] = &["favorite"];
const ARCHIVED: &[&str] = &["archived"];

pub(super) fn parse(text: &str) -> Result<Import, ImportError> {
    let table = csv::table(text)?;
    let Some(title) = table.column(TITLE) else {
        return Err(ImportError::WrongFormat("it has no title column".into()));
    };
    let url = table.column(URL);
    let username = table.column(USERNAME);
    let password = table.column(PASSWORD);
    let totp = table.column(TOTP);
    let notes = table.column(NOTES);
    let tags = table.column(TAGS);
    let favorite = table.column(FAVORITE);
    let archived = table.column(ARCHIVED);
    let known = [
        Some(title),
        url,
        username,
        password,
        totp,
        notes,
        tags,
        favorite,
        archived,
    ];
    let others: Vec<usize> = (0..table.names.len())
        .filter(|column| !known.contains(&Some(*column)))
        .collect();

    let mut collected = Collected::default();
    for row in table.rows {
        let cells = match row {
            Row::Fields(cells) => cells,
            Row::Unreadable(rows) => {
                collected.skip(rows);
                continue;
            }
        };
        let cell = |column: Option<usize>| column.map_or("", |column| cells[column].as_str());
        let yes = |column| matches!(cell(column).trim(), "true" | "TRUE" | "True" | "1");
        let mut draft = Draft::default();
        draft.title(cell(Some(title)));
        draft.url(cell(url));
        draft.username(cell(username));
        draft.password(cell(password));
        draft.totp(cell(totp));
        draft.notes(cell(notes));
        draft.tag(cell(tags));
        if yes(favorite) {
            draft.tag("Favorite");
        }
        if yes(archived) {
            draft.tag("Archived");
        }
        for &column in &others {
            draft.field(&table.names[column], &cells[column], false);
        }
        collected.add(draft)?;
    }
    Ok(collected.finish())
}
