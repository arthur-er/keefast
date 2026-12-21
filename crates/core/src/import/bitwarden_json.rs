//! Bitwarden's unencrypted JSON export: `folders` (or an organisation's `collections`) by id,
//! and `items`, each a login (type 1), secure note (2), card (3), identity (4) or SSH key (5),
//! with its notes and custom `fields`. A card's, identity's or SSH key's details become custom
//! fields, protected where they are secret. An encrypted export is refused: Bitwarden must
//! export it unencrypted. An item that isn't an object is skipped and counted.

use serde_json::{Map, Value};

use super::{Collected, Draft, Import, ImportError, Names};

/// Card, identity and SSH key details that are secret, so kept protected.
const SECRET_DETAILS: &[&str] = &[
    "number",
    "code",
    "ssn",
    "passportNumber",
    "licenseNumber",
    "privateKey",
];

pub(super) fn parse(text: &str) -> Result<Import, ImportError> {
    let export: Value = serde_json::from_str(text)
        .map_err(|error| ImportError::WrongFormat(format!("it isn't JSON: {error}")))?;
    if export.get("encrypted").and_then(Value::as_bool) == Some(true) {
        return Err(ImportError::Encrypted);
    }
    let Some(items) = export.get("items").and_then(Value::as_array) else {
        return Err(ImportError::WrongFormat("it has no items".into()));
    };
    let folders = names(export.get("folders"));
    let collections = names(export.get("collections"));

    let mut collected = Collected::default();
    for item in items {
        match item.as_object() {
            Some(item) => collected.add(draft(item, &folders, &collections))?,
            None => collected.skip(),
        }
    }
    Ok(collected.finish())
}

/// Folders' or collections' names by id.
fn names(list: Option<&Value>) -> Names {
    list.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|named| {
            Some((
                text(named, "id")?.to_owned(),
                text(named, "name")?.to_owned(),
            ))
        })
        .collect()
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn draft(item: &Map<String, Value>, folders: &Names, collections: &Names) -> Draft {
    let item_text = |key: &str| item.get(key).and_then(Value::as_str).unwrap_or_default();
    let mut draft = Draft::default();
    let folder = item
        .get("folderId")
        .and_then(Value::as_str)
        .and_then(|id| folders.get(id))
        .or_else(|| {
            let ids = item.get("collectionIds").and_then(Value::as_array)?;
            collections.get(ids.first()?.as_str()?)
        });
    if let Some(folder) = folder {
        draft.folder(folder);
    }
    draft.title(item_text("name"));
    draft.notes(item_text("notes"));
    if item.get("favorite").and_then(Value::as_bool) == Some(true) {
        draft.tag("Favorite");
    }
    if let Some(login) = item.get("login") {
        draft.username(text(login, "username").unwrap_or_default());
        draft.password(text(login, "password").unwrap_or_default());
        draft.totp(text(login, "totp").unwrap_or_default());
        for uri in login
            .get("uris")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            draft.url(text(uri, "uri").unwrap_or_default());
        }
    }
    for details in ["card", "identity", "sshKey"] {
        let Some(details) = item.get(details).and_then(Value::as_object) else {
            continue;
        };
        for (key, value) in details {
            if let Some(value) = scalar(value) {
                draft.field(
                    &field_name(key),
                    &value,
                    SECRET_DETAILS.contains(&key.as_str()),
                );
            }
        }
    }
    for field in item
        .get("fields")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        // Type 1 is hidden; type 3 is linked to another field and holds no value of its own.
        let kind = field.get("type").and_then(Value::as_u64);
        if kind == Some(3) {
            continue;
        }
        let value = field.get("value").and_then(scalar).unwrap_or_default();
        draft.field(
            text(field, "name").unwrap_or_default(),
            &value,
            kind == Some(1),
        );
    }
    draft
}

/// A text, number or true/false value as text.
fn scalar(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(yes) => Some(yes.to_string()),
        _ => None,
    }
}

/// A detail's key as a field name: `cardholderName` as "Cardholder name".
fn field_name(key: &str) -> String {
    let mut name = String::new();
    for (index, ch) in key.chars().enumerate() {
        if index == 0 {
            name.extend(ch.to_uppercase());
        } else if ch.is_uppercase() {
            name.push(' ');
            name.extend(ch.to_lowercase());
        } else {
            name.push(ch);
        }
    }
    name
}

#[cfg(test)]
mod tests {
    use super::field_name;

    #[test]
    fn details_are_named_in_words() {
        assert_eq!(field_name("cardholderName"), "Cardholder name");
        assert_eq!(field_name("code"), "Code");
    }
}
