//! Bitwarden's CSV export: `folder,favorite,type,name,notes,fields,reprompt,login_uri,
//! login_username,login_password,login_totp`, one row per login or secure note. An
//! organisation's export has `collections` in place of `folder`. Custom fields are one per line
//! of `fields`, as `name: value`; several URIs are joined with commas in `login_uri`. A folder
//! `Work/Email` is the Group `Email` inside `Work`.

use super::csv::{self, Row};
use super::{Collected, Draft, Import, ImportError};

pub(super) fn parse(text: &str) -> Result<Import, ImportError> {
    let table = csv::table(text)?;
    let (Some(name), Some(kind)) = (table.column(&["name"]), table.column(&["type"])) else {
        return Err(ImportError::WrongFormat(
            "it has no name and type columns".into(),
        ));
    };
    let folder = table.column(&["folder"]);
    let collections = table.column(&["collections"]);
    let favorite = table.column(&["favorite"]);
    let notes = table.column(&["notes"]);
    let fields = table.column(&["fields"]);
    let uri = table.column(&["login_uri"]);
    let username = table.column(&["login_username"]);
    let password = table.column(&["login_password"]);
    let totp = table.column(&["login_totp"]);

    let mut collected = Collected::default();
    for row in &table.rows {
        let Row::Fields(cells) = row else {
            collected.skip();
            continue;
        };
        let cell = |column: Option<usize>| column.map_or("", |column| cells[column].as_str());
        let mut draft = Draft::default();
        // A folder's name is kept whole, commas and all; an organisation's item in several
        // collections goes in the first.
        match folder {
            Some(_) => draft.folder(cell(folder)),
            None => draft.folder(cell(collections).split(',').next().unwrap_or_default()),
        }
        draft.title(cell(Some(name)));
        draft.notes(cell(notes));
        if cell(favorite) == "1" {
            draft.tag("Favorite");
        }
        if cell(Some(kind)) != "note" {
            for uri in cell(uri).split(',') {
                draft.url(uri);
            }
            draft.username(cell(username));
            draft.password(cell(password));
            draft.totp(cell(totp));
        }
        for line in cell(fields).lines().filter(|line| !line.trim().is_empty()) {
            let (field, value) = line.split_once(": ").unwrap_or((line, ""));
            draft.field(field, value, false);
        }
        collected.add(draft)?;
    }
    Ok(collected.finish())
}
