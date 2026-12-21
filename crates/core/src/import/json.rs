//! A cheap count of the values in a JSON document, taken before it is parsed: a parsed
//! document takes many times the memory of its text (an object `{"a":1}` of 7 bytes takes a
//! map node of several hundred), so a file within [`MAX_IMPORT_BYTES`] could otherwise take
//! gigabytes. A document holding more than an export of about [`MAX_IMPORT_ENTRIES`] items
//! would hold is refused as too large before anything is built; one within the limits takes
//! some 350 MB at most.
//!
//! [`MAX_IMPORT_BYTES`]: super::MAX_IMPORT_BYTES
//! [`MAX_IMPORT_ENTRIES`]: super::MAX_IMPORT_ENTRIES

use serde_json::Value;

use super::ImportError;

/// The most objects a document may hold: those of about 100,000 Bitwarden logins, or fewer
/// 1Password items, which nest more. Each takes up to some 650 bytes parsed.
pub(super) const MAX_OBJECTS: usize = 500_000;
/// The most values (objects, arrays, keys, strings, numbers and literals) it may hold.
pub(super) const MAX_VALUES: usize = 4_000_000;

/// Parses a document that holds at most [`MAX_OBJECTS`] objects and [`MAX_VALUES`] values.
/// `what` names it in the reason a document that isn't JSON gives.
pub(super) fn parse(json: &[u8], what: &str) -> Result<Value, ImportError> {
    check(json)?;
    serde_json::from_slice(json)
        .map_err(|error| ImportError::WrongFormat(format!("{what} isn't JSON: {error}")))
}

/// Counts the document's values without parsing it. Text that isn't JSON is counted as well
/// as it can be, for the parser to refuse.
fn check(json: &[u8]) -> Result<(), ImportError> {
    let mut objects = 0usize;
    let mut values = 0usize;
    let mut at = 0;
    while let Some(&byte) = json.get(at) {
        at += 1;
        match byte {
            b'"' => {
                values += 1;
                // To the closing quote, past escaped characters.
                while let Some(offset) = json[at..].iter().position(|b| matches!(b, b'"' | b'\\')) {
                    at += offset;
                    if json[at] == b'"' {
                        break;
                    }
                    at += 2;
                }
                at += 1;
            }
            b'{' => {
                objects += 1;
                values += 1;
            }
            b'[' => values += 1,
            b'-' | b'0'..=b'9' | b't' | b'f' | b'n' => {
                values += 1;
                // To the token's end.
                at += json[at..]
                    .iter()
                    .position(
                        |b| !matches!(b, b'0'..=b'9' | b'a'..=b'z' | b'.' | b'+' | b'-' | b'E'),
                    )
                    .unwrap_or(json.len() - at);
            }
            _ => {}
        }
        if objects > MAX_OBJECTS || values > MAX_VALUES {
            return Err(ImportError::TooLarge);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(json: &str) -> Result<(), ImportError> {
        check(json.as_bytes())
    }

    #[test]
    fn values_in_strings_and_escapes_are_not_counted() {
        let many = format!("[\"{}\\\"{{\"]", "{".repeat(MAX_OBJECTS + 1));
        assert_eq!(count(&many), Ok(()));
    }

    #[test]
    fn a_document_with_too_many_objects_or_values_is_too_large() {
        let objects = format!("[{}]", "{},".repeat(MAX_OBJECTS + 1));
        assert_eq!(count(&objects), Err(ImportError::TooLarge));
        let numbers = format!("[{}]", "1,".repeat(MAX_VALUES));
        assert_eq!(count(&numbers), Err(ImportError::TooLarge));
        let literals = format!("[{}]", "true,".repeat(MAX_VALUES / 2));
        assert_eq!(count(&literals), Ok(()));
    }
}
