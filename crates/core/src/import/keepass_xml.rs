//! The XML export of KeePass 2 and KeePassXC: the document a Vault file holds inside, with
//! protected values in plain text, marked `ProtectInMemory="True"`. Every Group below the root
//! comes along as a Group of its own, and every field of an Entry: custom fields, more URLs
//! (`KP2A_URL…`) and TOTP settings (`otp`, `TimeOtp-…`) keep their names, so they read as they
//! did. The Recycle Bin and Entries' history are left behind, as are attachments.
//!
//! The document is checked for nesting deeper than [`MAX_DEPTH`] before it is parsed, as the
//! parsed tree is walked and dropped recursively.

use quick_xml::Reader;
use quick_xml::events::Event;

use super::{Collected, Draft, Import, ImportError};
use crate::parse_tags;
use crate::xml::{self, Element};

/// How deep elements may nest: far deeper than any real Group tree, well short of the stack.
const MAX_DEPTH: usize = 256;

pub(super) fn parse(text: &str) -> Result<Import, ImportError> {
    check_depth(text)?;
    let document = xml::parse(text)
        .map_err(|error| ImportError::WrongFormat(format!("it isn't XML: {error}")))?;
    if document.name != "KeePassFile" {
        return Err(ImportError::WrongFormat(
            "it isn't a KeePass XML file".into(),
        ));
    }
    let Some(top) = document.child("Root").and_then(|root| root.child("Group")) else {
        return Err(ImportError::WrongFormat("it has no Groups".into()));
    };
    let recycle_bin = document
        .child("Meta")
        .and_then(|meta| meta.child("RecycleBinUUID"))
        .map(|uuid| uuid.text().trim().to_owned())
        .filter(|uuid| !uuid.is_empty() && uuid != "AAAAAAAAAAAAAAAAAAAAAA==");

    let mut collected = Collected::default();
    read_group(top, &[], recycle_bin.as_deref(), &mut collected)?;
    Ok(collected.finish())
}

/// Fails when elements nest deeper than [`MAX_DEPTH`]; anything else wrong with the document
/// is for the parser to find.
fn check_depth(text: &str) -> Result<(), ImportError> {
    let mut reader = Reader::from_str(text);
    let mut depth = 0usize;
    loop {
        match reader.read_event() {
            Ok(Event::Start(_)) => {
                depth += 1;
                if depth > MAX_DEPTH {
                    return Err(ImportError::TooDeep);
                }
            }
            Ok(Event::End(_)) => depth = depth.saturating_sub(1),
            Ok(Event::Eof) | Err(_) => return Ok(()),
            Ok(_) => {}
        }
    }
}

fn read_group(
    group: &Element,
    path: &[String],
    recycle_bin: Option<&str>,
    collected: &mut Collected,
) -> Result<(), ImportError> {
    for entry in group.children_named("Entry") {
        collected.add(draft(entry, path))?;
    }
    for child in group.children_named("Group") {
        let uuid = child.child("UUID").map(Element::text);
        if uuid.is_some() && uuid.as_deref().map(str::trim) == recycle_bin {
            continue;
        }
        let mut path = path.to_vec();
        path.push(child.child("Name").map(Element::text).unwrap_or_default());
        read_group(child, &path, recycle_bin, collected)?;
    }
    Ok(())
}

fn draft(entry: &Element, path: &[String]) -> Draft {
    let mut draft = Draft {
        group: path.to_vec(),
        ..Draft::default()
    };
    for string in entry.children_named("String") {
        let key = string.child("Key").map(Element::text).unwrap_or_default();
        let value = string.child("Value");
        let text = value.map(Element::text).unwrap_or_default();
        match key.as_str() {
            "Title" => draft.title(&text),
            "UserName" => draft.username(&text),
            "Password" => draft.password(&text),
            "URL" => draft.url(&text),
            "Notes" => draft.notes(&text),
            _ => {
                let protected = value.is_some_and(|value| {
                    ["ProtectInMemory", "Protected"].iter().any(|attribute| {
                        value
                            .attribute(attribute)
                            .is_some_and(|yes| yes.eq_ignore_ascii_case("true"))
                    })
                });
                draft.field(&key, &text, protected);
            }
        }
    }
    if let Some(tags) = entry.child("Tags") {
        draft.tags = parse_tags(&tags.text());
    }
    draft
}
