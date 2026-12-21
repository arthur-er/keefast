//! A Group copy: a Vault holding one Group of another and what is in it, to save as a Vault file
//! of its own, encrypted as the Vault is (ADR 0002, ADR 0004).
//!
//! The copy keeps that Group's subtree as the Vault file has it, its Entries' history and
//! attachments included, under the Vault's root Group, which KDBX needs. Nothing else of the
//! Vault goes with it: no other Entry or Group, no Recycle Bin, no record of what was deleted
//! elsewhere, no custom icon the copy doesn't use, and none of the Vault's custom data but its
//! tag colours. That custom data holds the Pairings, Agent pairings and Standing approvals the
//! user gave the whole Vault, and settings naming its other Groups.

use uuid::Uuid;

use crate::appearance::TAG_COLOR_PREFIX;
use crate::attachment;
use crate::edit::{Kind, NO_UUID, has_uuid};
use crate::vault::{decode_uuid, encode_uuid};
use crate::xml::{Element, Node};
use crate::{EditError, GroupId, Vault};

/// The `Meta` settings that name a Group: reset in a copy without it.
const GROUP_SETTINGS: [&str; 4] = [
    "RecycleBinUUID",
    "EntryTemplatesGroup",
    "LastSelectedGroup",
    "LastTopVisibleGroup",
];

impl Vault {
    /// A Vault holding only `group` and what is in it, with this Vault's Master key and
    /// encryption settings, for [`Vault::save`] to encrypt. The root Group's own copy is the
    /// whole Vault without its Recycle Bin. The Recycle Bin, and a Group in it, are refused.
    pub fn group_copy(&self, group: GroupId) -> Result<Vault, EditError> {
        let path = self.path_to(Kind::Group, group.0)?;
        if self
            .recycle_bin_path()
            .is_some_and(|bin| path.starts_with(&bin))
        {
            return Err(EditError::InRecycleBin);
        }
        let mut subtree = self.at(&path).clone();
        if let Some(bin) = self.recycle_bin_uuid() {
            remove_group(&mut subtree, bin);
        }

        let mut copy = self.clone();
        // Keys the Vault had before a change of its Master key only read its own Vault file.
        copy.previous_keys.clear();
        let root = copy.root_group_mut();
        if path.is_empty() {
            *root = subtree;
        } else {
            root.children.retain(
                |node| !matches!(node, Node::Element(e) if e.name == "Entry" || e.name == "Group"),
            );
            root.children.push(Node::Element(subtree));
        }

        let kept_groups = group_ids(copy.root_group());
        let document = &mut copy.file.document;
        if let Some(deleted) = document
            .child_mut("Root")
            .and_then(|root| root.child_mut("DeletedObjects"))
        {
            deleted.children.clear();
        }
        if let Some(meta) = document.child_mut("Meta") {
            for setting in GROUP_SETTINGS {
                let Some(element) = meta.child_mut(setting) else {
                    continue;
                };
                let names = decode_uuid(&element.text());
                if setting == "RecycleBinUUID" || !names.is_some_and(|id| kept_groups.contains(&id))
                {
                    element.set_text(encode_uuid(NO_UUID));
                }
            }
            if let Some(data) = meta.child_mut("CustomData") {
                data.children.retain(|node| match node {
                    Node::Element(item) if item.name == "Item" => item
                        .child("Key")
                        .is_some_and(|key| key.text().starts_with(TAG_COLOR_PREFIX)),
                    _ => false,
                });
            }
        }
        drop_unused_icons(&mut copy.file.document);
        attachment::drop_unused(&mut copy.file.document, &mut copy.file.binaries);
        copy.refresh();
        Ok(copy)
    }
}

/// Removes the Group `id`, wherever it is below `group`.
fn remove_group(group: &mut Element, id: Uuid) {
    group
        .children
        .retain(|node| !matches!(node, Node::Element(e) if e.name == "Group" && has_uuid(e, id)));
    for child in group.elements_mut().filter(|child| child.name == "Group") {
        remove_group(child, id);
    }
}

/// The UUIDs of `group` and every Group below it.
fn group_ids(group: &Element) -> Vec<Uuid> {
    let mut ids: Vec<Uuid> = group
        .child("UUID")
        .and_then(|uuid| decode_uuid(&uuid.text()))
        .into_iter()
        .collect();
    for child in group.children_named("Group") {
        ids.extend(group_ids(child));
    }
    ids
}

/// Drops the custom icons nothing in the Vault's Groups and Entries, history included, uses.
fn drop_unused_icons(document: &mut Element) {
    let mut used = Vec::new();
    if let Some(root) = document.child("Root") {
        icons_used(root, &mut used);
    }
    let Some(icons) = document
        .child_mut("Meta")
        .and_then(|meta| meta.child_mut("CustomIcons"))
    else {
        return;
    };
    icons.children.retain(|node| match node {
        Node::Element(icon) if icon.name == "Icon" => icon
            .child("UUID")
            .and_then(|uuid| decode_uuid(&uuid.text()))
            .is_some_and(|id| used.contains(&id)),
        _ => true,
    });
}

fn icons_used(element: &Element, used: &mut Vec<Uuid>) {
    for child in element.elements() {
        if child.name == "CustomIconUUID" {
            used.extend(decode_uuid(&child.text()));
        } else {
            icons_used(child, used);
        }
    }
}
