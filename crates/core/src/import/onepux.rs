//! 1Password's `.1pux` export: a zip archive whose `export.data` is JSON listing accounts, their
//! vaults, and each vault's items. An item's `overview` has its title, URLs and tags; its
//! `details` the login fields (marked as username and password by `designation`), the password
//! of a Password item, the notes, and sections of other fields, each value typed by its key
//! (`concealed`, `totp`, `string`, `email`…). Concealed values stay protected. When the export
//! holds more than one vault, each vault's items go in a Group named after it.
//!
//! `export.data` is read only up to [`MAX_IMPORT_BYTES`] inflated, whatever its header claims,
//! so a zip bomb fails as too large. Attachments in `files/` aren't imported.

use std::io::{Cursor, Read};

use serde_json::{Map, Value};
use zip::ZipArchive;

use super::{Collected, Draft, Import, ImportError, MAX_IMPORT_BYTES};

pub(super) fn parse(bytes: &[u8]) -> Result<Import, ImportError> {
    let data = export_data(bytes, MAX_IMPORT_BYTES)?;
    let export: Value = serde_json::from_slice(&data).map_err(|error| {
        ImportError::WrongFormat(format!("its export.data isn't JSON: {error}"))
    })?;
    let Some(accounts) = export.get("accounts").and_then(Value::as_array) else {
        return Err(ImportError::WrongFormat("it lists no accounts".into()));
    };
    let vaults: Vec<&Value> = accounts
        .iter()
        .filter_map(|account| account.get("vaults")?.as_array())
        .flatten()
        .collect();

    let mut collected = Collected::default();
    for vault in &vaults {
        let name = vault
            .get("attrs")
            .and_then(|attrs| attrs.get("name"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        for item in vault
            .get("items")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            // Early exports wrapped each item in `{"item": …}`.
            let item = item.get("item").unwrap_or(item);
            let Some(item) = item.as_object() else {
                collected.skip();
                continue;
            };
            let mut draft = draft(item);
            if vaults.len() > 1 {
                draft.folder(&name.replace('/', "-"));
            }
            collected.add(draft)?;
        }
    }
    Ok(collected.finish())
}

/// The archive's `export.data`, inflated, if that is at most `limit` bytes.
fn export_data(bytes: &[u8], limit: u64) -> Result<Vec<u8>, ImportError> {
    let mut archive = ZipArchive::new(Cursor::new(bytes))
        .map_err(|_| ImportError::WrongFormat("it isn't a zip archive".into()))?;
    let file = archive
        .by_name("export.data")
        .map_err(|_| ImportError::WrongFormat("it has no export.data".into()))?;
    if file.size() > limit {
        return Err(ImportError::TooLarge);
    }
    // The size in the header is the archive's word only: what inflates is counted too.
    let mut data = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut data)
        .map_err(|error| {
            ImportError::WrongFormat(format!("its export.data can't be read: {error}"))
        })?;
    if data.len() as u64 > limit {
        return Err(ImportError::TooLarge);
    }
    Ok(data)
}

fn draft(item: &Map<String, Value>) -> Draft {
    let mut draft = Draft::default();
    let empty = Value::Null;
    let overview = item.get("overview").unwrap_or(&empty);
    let details = item.get("details").unwrap_or(&empty);

    draft.title(text(overview, "title"));
    draft.url(text(overview, "url"));
    for url in overview
        .get("urls")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        draft.url(text(url, "url"));
    }
    for tag in overview
        .get("tags")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        draft.tag(tag.as_str().unwrap_or_default());
    }
    if item.get("favIndex").and_then(Value::as_u64).unwrap_or(0) > 0 {
        draft.tag("Favorite");
    }
    if item.get("state").and_then(Value::as_str) == Some("archived") {
        draft.tag("Archived");
    }

    for field in details
        .get("loginFields")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        match text(field, "designation") {
            "username" => draft.username(text(field, "value")),
            "password" => draft.password(text(field, "value")),
            _ => {}
        }
    }
    // A Password item keeps its password here rather than in a login field.
    if let Some(password) = details.get("password").and_then(Value::as_str)
        && !password.is_empty()
    {
        draft.password(password);
    }
    draft.notes(text(details, "notesPlain"));

    let mut totp_taken = false;
    for section in details
        .get("sections")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        for field in section
            .get("fields")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let name = match text(field, "title") {
                "" => text(field, "id"),
                title => title,
            };
            let Some((kind, value)) = field
                .get("value")
                .and_then(Value::as_object)
                .and_then(|value| value.iter().next())
            else {
                continue;
            };
            let Some(shown) = value_text(value) else {
                continue;
            };
            match kind.as_str() {
                "totp" if !totp_taken && !shown.is_empty() => {
                    draft.totp(&shown);
                    totp_taken = true;
                }
                "concealed" | "creditCardNumber" | "totp" | "sshKey" => {
                    draft.field(name, &shown, true);
                }
                _ => draft.field(name, &shown, false),
            }
        }
    }
    draft
}

/// A text value of a JSON object, or nothing.
fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

/// A field's value as text: a text or number as it is, an email's address, an address's parts
/// joined, an SSH key's private key.
fn value_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(yes) => Some(yes.to_string()),
        Value::Object(object) => {
            if let Some(text) = ["email_address", "privateKey"]
                .iter()
                .find_map(|key| object.get(*key).and_then(Value::as_str))
            {
                return Some(text.to_owned());
            }
            let parts: Vec<&str> = ["street", "city", "state", "zip", "country"]
                .iter()
                .filter_map(|key| object.get(*key).and_then(Value::as_str))
                .filter(|part| !part.is_empty())
                .collect();
            Some(parts.join(", "))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    use super::*;

    fn archive(name: &str, contents: &[u8]) -> Vec<u8> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        zip.start_file(name, options).unwrap();
        zip.write_all(contents).unwrap();
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn export_data_that_inflates_past_the_limit_is_too_large() {
        let bomb = archive("export.data", &vec![b' '; 64 * 1024]);
        assert!(bomb.len() < 1024);
        assert_eq!(export_data(&bomb, 4096), Err(ImportError::TooLarge));
        assert_eq!(
            export_data(&bomb, 64 * 1024).map(|data| data.len()),
            Ok(64 * 1024)
        );
    }

    #[test]
    fn an_archive_without_export_data_is_not_a_1pux() {
        let other = archive("readme.txt", b"hello");
        assert!(matches!(parse(&other), Err(ImportError::WrongFormat(_))));
        assert!(matches!(
            parse(b"not a zip"),
            Err(ImportError::WrongFormat(_))
        ));
    }
}
