//! Bitwarden's CSV export: `folder,favorite,type,name,notes,fields,reprompt,login_uri,
//! login_username,login_password,login_totp`, one row per login or secure note. An
//! organisation's export has `collections` in place of `folder`. Columns are found by name, in
//! any order. Custom fields are one per line of `fields`, as `name: value`, the name ending at the
//! first `": "`; a line without one continues the value above it, so a value of several lines
//! reads back whole (Bitwarden's own importer drops those lines). Several URIs are joined with
//! commas in `login_uri`. A folder `Work/Email` is the Group `Email` inside `Work`.

use super::csv::{self, Row};
use super::{Collected, Draft, Import, ImportError};

/// The custom fields in a `fields` cell, as names and values.
fn custom_fields(cell: &str) -> Vec<(String, String)> {
    let mut fields: Vec<(String, String)> = Vec::new();
    for line in cell.lines() {
        match (line.split_once(": "), fields.last_mut()) {
            (None, Some((_, value))) => {
                value.push('\n');
                value.push_str(line);
            }
            (None, None) if line.trim().is_empty() => {}
            (None, None) => fields.push((line.to_owned(), String::new())),
            (Some((name, value)), _) => fields.push((name.to_owned(), value.to_owned())),
        }
    }
    fields
}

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
    for row in table.rows {
        let cells = match row {
            Row::Fields(cells) => cells,
            Row::Unreadable(rows) => {
                collected.skip(rows);
                continue;
            }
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
        for (name, value) in custom_fields(cell(fields)) {
            draft.field(&name, &value, false);
        }
        collected.add(draft)?;
    }
    Ok(collected.finish())
}

#[cfg(test)]
mod tests {
    use super::custom_fields;

    #[test]
    fn a_line_without_a_name_continues_the_value_above_it() {
        let fields = custom_fields("PIN: 1234\nAddress: 1 Main St\nSpringfield\n\nNote: a: b");
        let fields: Vec<(&str, &str)> = fields
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect();
        assert_eq!(
            fields,
            [
                ("PIN", "1234"),
                ("Address", "1 Main St\nSpringfield\n"),
                ("Note", "a: b"),
            ]
        );
    }
}
