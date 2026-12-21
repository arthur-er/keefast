//! The XML export of KeePass 2 and KeePassXC: the document a Vault file holds inside, with
//! protected values in plain text, marked `ProtectInMemory="True"`. Every Group below the root
//! comes along as a Group of its own. An Entry brings its fields, tags, expiry time, colour and
//! standard icon: custom fields, more URLs (`KP2A_URL…`) and TOTP settings (`otp`,
//! `TimeOtp-…`) keep their names, so they read as they did. The Recycle Bin, Entries' history,
//! attachments, custom icons (whose images the file keeps apart) and auto-type settings are
//! left behind.
//!
//! Before the document is parsed, it is checked for nesting deeper than [`MAX_DEPTH`], as the
//! parsed tree is walked and dropped recursively, and for more than [`MAX_NODES`] elements
//! and texts, as each takes many times the memory of its text.

use quick_xml::Reader;
use quick_xml::events::Event;

use super::{Collected, Draft, Import, ImportError};
use crate::xml::{self, Element};
use crate::{EntryIcon, STANDARD_ICON_COUNT, Timestamp, parse_tags, vault};

/// How deep elements may nest: far deeper than any real Group tree, well short of the stack.
const MAX_DEPTH: usize = 256;
/// The most elements and texts the document may hold: about as many as fit in
/// [`MAX_IMPORT_BYTES`](super::MAX_IMPORT_BYTES) of a real export, and some hundreds of
/// megabytes parsed.
const MAX_NODES: usize = 2_000_000;

pub(super) fn parse(text: &str) -> Result<Import, ImportError> {
    check(text)?;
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

/// Fails when elements nest deeper than [`MAX_DEPTH`], or the document holds more than
/// [`MAX_NODES`] elements and texts; anything else wrong with it is for the parser to find.
fn check(text: &str) -> Result<(), ImportError> {
    let mut reader = Reader::from_str(text);
    let mut depth = 0usize;
    let mut nodes = 0usize;
    loop {
        match reader.read_event() {
            Ok(Event::Start(_)) => {
                depth += 1;
                if depth > MAX_DEPTH {
                    return Err(ImportError::TooDeep);
                }
            }
            Ok(Event::End(_)) => {
                depth = depth.saturating_sub(1);
                continue;
            }
            Ok(Event::Eof) | Err(_) => return Ok(()),
            Ok(_) => {}
        }
        nodes += 1;
        if nodes > MAX_NODES {
            return Err(ImportError::TooLarge);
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
    draft.expires = expires(entry);
    draft.color = vault::color(entry);
    // Only a standard icon: a custom one's image is in the file's `Meta`, which isn't imported.
    if let Some(icon) = entry
        .child("IconID")
        .and_then(|id| id.text().trim().parse().ok())
        .filter(|id| *id < STANDARD_ICON_COUNT)
    {
        draft.icon = EntryIcon::Standard(icon);
    }
    draft
}

/// When the Entry expires, if it does. KeePass 2 writes the time in ISO 8601, KDBX 4 in
/// Base64; either is read.
fn expires(entry: &Element) -> Option<Timestamp> {
    let times = entry.child("Times")?;
    let expires = times.child("Expires")?.text();
    if !expires.trim().eq_ignore_ascii_case("true") {
        return None;
    }
    let time = times.child("ExpiryTime")?.text();
    Timestamp::from_iso_8601(&time).or_else(|| Timestamp::decode(&time))
}
