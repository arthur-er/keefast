//! The passwords CSV browsers export. Chrome and Edge write `name,url,username,password,note`,
//! Firefox `url,username,password,httpRealm,formActionOrigin,guid,timeCreated,…` with no title,
//! and Safari `Title,URL,Username,Password,Notes,OTPAuth`. Columns are found by name, so each
//! is read; a credential without a title is named after its site.

use super::csv::{self, Row};
use super::{Collected, Draft, Import, ImportError};

pub(super) fn parse(text: &str) -> Result<Import, ImportError> {
    let table = csv::table(text)?;
    let (Some(url), Some(password)) = (table.column(&["url"]), table.column(&["password"])) else {
        return Err(ImportError::WrongFormat(
            "it has no url and password columns".into(),
        ));
    };
    let title = table.column(&["name", "title"]);
    let username = table.column(&["username"]);
    let notes = table.column(&["note", "notes"]);
    let totp = table.column(&["otpauth"]);

    let mut collected = Collected::default();
    for row in table.rows {
        let fields = match row {
            Row::Fields(fields) => fields,
            Row::Unreadable(rows) => {
                collected.skip(rows);
                continue;
            }
        };
        let cell = |column: Option<usize>| column.map_or("", |column| fields[column].as_str());
        let mut draft = Draft::default();
        draft.title(cell(title));
        draft.url(cell(Some(url)));
        draft.username(cell(username));
        draft.password(cell(Some(password)));
        draft.notes(cell(notes));
        draft.totp(cell(totp));
        collected.add(draft)?;
    }
    Ok(collected.finish())
}
