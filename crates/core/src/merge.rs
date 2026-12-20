//! Merging another version of a Vault's Vault file into the Vault, such as one another device
//! saved, with KeePass's rules, so that every client Merging the same versions agrees:
//!
//! - Entries and Groups are matched by UUID, and the most recently modified version wins.
//! - The losing version of an Entry goes to its history, and the histories of both versions are
//!   united, with versions modified at the same time counted once.
//! - The most recent move of an Entry or Group (its `LocationChanged`) decides where it ends up.
//!   Where two versions each moved a Group into the other, or several in a ring, the later
//!   moves are kept, on equal times the move of the Group with the lower UUID, and a Group whose
//!   move would leave the Groups no longer one tree goes where the other version has it.
//! - `DeletedObjects` deletes what the other version deleted, unless it was modified after the
//!   deletion. A deleted Group that still holds anything is kept.
//! - When both versions have a Recycle Bin, as two copies that each deleted something before
//!   they first Merged do, one is kept: the one whose copy set its Recycle Bin last, as
//!   `RecycleBinChanged` records, or on a tie the one with the lower UUID. What the other holds
//!   moves into it, and the other is deleted.
//! - An Entry or Group moved at the same time in both versions, to different Groups, goes where
//!   it is in a Recycle Bin when only one place is: the two Groups were one Recycle Bin, kept on
//!   one side only. Otherwise it goes into the Group with the lower UUID, so that copies
//!   holding something in two places at one time agree (ADR 0002, update of 2026-12-20).
//!
//! There is no conflict to resolve by hand. Like edits, a Merge changes the Vault's XML document
//! in place and keeps everything keefast doesn't model (ADR 0002).

use std::collections::{HashMap, HashSet};

use uuid::Uuid;

use crate::attachment;
use crate::edit::{HistoryLimits, Kind, child_or_insert, insert_entry, push, set_time};
use crate::kdbx;
use crate::vault::{decode_uuid, encode_uuid};
use crate::xml::{Element, Node};
use crate::{OpenError, Timestamp, Vault};

/// A `Meta` setting stored with when it last changed.
struct TimedSetting {
    name: &'static str,
    changed: &'static str,
    /// The elements it goes after when the Vault has none, as KeePass orders `Meta`.
    after: &'static [&'static str],
}

/// The Vault's name, and whether its Recycle Bin is on.
const TIMED_SETTINGS: &[TimedSetting] = &[
    TimedSetting {
        name: "DatabaseName",
        changed: "DatabaseNameChanged",
        after: &["Generator"],
    },
    TimedSetting {
        name: "RecycleBinEnabled",
        changed: "RecycleBinChanged",
        after: &["CustomIcons", "MemoryProtection"],
    },
];

/// What a Merge changed in the Vault.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MergeSummary {
    pub entries_added: usize,
    pub entries_updated: usize,
    pub entries_moved: usize,
    pub entries_deleted: usize,
    pub groups_added: usize,
    pub groups_updated: usize,
    /// The Groups the Merge moved that end in another Group than the one they were in: a Group
    /// moved and then put back where it started, as settling the Groups' places again after
    /// folding one Recycle Bin into the other can make a Merge do, doesn't count.
    pub groups_moved: usize,
    pub groups_deleted: usize,
    changed: bool,
}

impl std::ops::AddAssign for MergeSummary {
    /// Adds up the changes of two Merges into one Vault.
    fn add_assign(&mut self, other: Self) {
        self.entries_added += other.entries_added;
        self.entries_updated += other.entries_updated;
        self.entries_moved += other.entries_moved;
        self.entries_deleted += other.entries_deleted;
        self.groups_added += other.groups_added;
        self.groups_updated += other.groups_updated;
        self.groups_moved += other.groups_moved;
        self.groups_deleted += other.groups_deleted;
        self.changed |= other.changed;
    }
}

impl MergeSummary {
    /// Whether the Merge changed the Vault at all, including what the counts leave out: Entry
    /// histories, deletion records, custom icons, Vault custom data and the Recycle Bin.
    pub fn changed(&self) -> bool {
        self.changed
    }
}

impl Vault {
    /// Decrypts another version of this Vault's Vault file, such as one saved by another
    /// device, with the Vault's key, or with a key it had before a change of key the Vault file
    /// may not have yet. Runs key derivation, so keep it off the UI thread.
    pub fn open_version(&self, bytes: &[u8]) -> Result<Vault, OpenError> {
        let mut read = kdbx::read(bytes, &self.key);
        // Newest first: the Vault file most likely has the key changed last.
        for previous in self.previous_keys.iter().rev() {
            if !matches!(read, Err(OpenError::WrongKey)) {
                break;
            }
            read = kdbx::read(bytes, previous);
        }
        Vault::from_file(read?, self.key.clone(), self.key_parts)
    }

    /// Merges `other`, another version of this Vault, into this one with KeePass's rules (see
    /// the module docs). Merging the same version again changes nothing, unless a Group or
    /// Entry is in different Groups with the same `LocationChanged` in the two: the Recycle Bin
    /// that tie goes by first is read on the target's tree, which the first Merge may have
    /// rearranged. Either way round gives the same tree, unless a Recycle Bin is folded out of
    /// a ring of moves; after a fold the two copies settle on one tree at their next Merge
    /// (ADR 0002, updates of 2026-12-19 and 2026-12-20).
    ///
    /// The Groups a Merge adds to a Group or moves into it end after the Groups the target
    /// already held there, in the order the other version's file has them. Copies that put
    /// Groups into one Group in different orders can still keep different orders (#275).
    pub fn merge(&mut self, other: &Vault) -> MergeSummary {
        let before = (self.file.document.clone(), self.file.binaries.len());
        // A Vault that was opened has a root Group with a valid UUID; with none there is
        // nothing to Merge into.
        let Some(root) = id(self.root_group()) else {
            return MergeSummary::default();
        };
        // References past the end of the pool go first, before the Merge adds to the pool and
        // they would point at contents added for another Entry.
        attachment::drop_dangling(&mut self.file.document, self.file.binaries.len());
        let mut merge = Merge {
            target: self,
            source: other,
            binaries: HashMap::new(),
            added: HashSet::new(),
            appended: HashSet::new(),
            chosen: None,
            folded: None,
            places: HashMap::new(),
            moved: HashSet::new(),
            summary: MergeSummary::default(),
        };
        merge.group_properties(other.root_group(), root);
        // The source's new Groups first, so that what goes in them has somewhere to go. Then
        // the Entries and Groups' properties, on the target's tree as it is, so that a tie
        // between two places of an Entry reads each version's own tree.
        // Where the target's Groups start, so that a Group the Merge puts back there isn't
        // counted as moved.
        let started = parents(merge.target.root_group(), root);
        let mut known = HashSet::from([root]);
        known.extend(started.keys());
        merge.add_groups(other.root_group(), root, &mut known);
        merge.group(other.root_group(), root);
        // Every Group's place, settled from both versions, then every Group put there.
        merge.places = merge.places(root);
        merge.arrange();
        // Before deletions: a Recycle Bin chosen over another stays even if a version recorded
        // it deleted when it lost an earlier Merge, so that copies choosing apart converge.
        merge.recycle_bins();
        // Folding one Recycle Bin into the other changes the tree the places were settled on:
        // they are settled again on the tree it left, so the same Merge again settles the same.
        if merge.folded.is_some() {
            merge.places = merge.places(root);
            merge.arrange();
        }
        // Before deletions, so that a Group moved and then deleted counts as both.
        let now = parents(merge.target.root_group(), root);
        let parent = |places: &HashMap<Uuid, Spot>, id| places.get(id).map(|&(parent, _)| parent);
        merge.summary.groups_moved = (merge.moved.iter())
            .filter(|id| parent(&started, id) != parent(&now, id))
            .count();
        merge.deletions();
        merge.meta();
        let mut summary = merge.summary;
        attachment::drop_unused(&mut self.file.document, &mut self.file.binaries);
        self.drop_revoked_pairings();
        summary.changed = (&self.file.document, self.file.binaries.len()) != (&before.0, before.1);
        self.refresh();
        summary
    }

    /// The UUID of the Group holding the element at `path`.
    fn parent_of(&self, path: &[usize]) -> Option<Uuid> {
        let (_, parent) = path.split_last()?;
        id(self.at(parent))
    }
}

/// Where a Group is: the UUID of the Group holding it, and when it was moved there, its
/// `LocationChanged`.
type Spot = (Uuid, Option<Timestamp>);

/// A Group the two versions hold in different Groups: `later` where the version that moved it
/// last has it, `earlier` where the other has it.
struct Place {
    id: Uuid,
    later: Spot,
    earlier: Spot,
}

struct Merge<'a> {
    target: &'a mut Vault,
    source: &'a Vault,
    /// Where each of the source's attachments went in the target's attachment pool.
    binaries: HashMap<usize, usize>,
    /// The Entries and Groups this Merge added, so deleting one again isn't counted twice.
    added: HashSet<Uuid>,
    /// The Groups this Merge added or moved, each last in the Group it went into until
    /// [`Self::arrange`] orders them.
    appended: HashSet<Uuid>,
    /// The Recycle Bin this Merge chose over another, which a deletion record doesn't delete.
    chosen: Option<Uuid>,
    /// The Recycle Bin this Merge folded into the one kept, and the one kept: where the
    /// source has something in the first, the target now has it in the second.
    folded: Option<(Uuid, Uuid)>,
    /// Where each Group goes, by [`Self::places`].
    places: HashMap<Uuid, Spot>,
    /// The target's Groups this Merge moved, which the summary counts where they end in
    /// another Group than the one they started in.
    moved: HashSet<Uuid>,
    summary: MergeSummary,
}

impl Merge<'_> {
    /// Merges what the source Group holds into the target Group with UUID `into`, parents
    /// before children. The target has every Group by then, by [`Self::add_groups`]; where
    /// they go is settled after, by [`Self::places`].
    fn group(&mut self, source: &Element, into: Uuid) {
        for child in source.elements() {
            match child.name.as_str() {
                "Entry" => self.entry(child, into),
                "Group" => {
                    if let Some(id) = id(child)
                        && self.group_properties(child, id)
                    {
                        self.group(child, id);
                    }
                }
                _ => {}
            }
        }
    }

    fn entry(&mut self, source: &Element, parent: Uuid) {
        let Some(id) = id(source) else {
            return;
        };
        let Ok(mut path) = self.target.path_to(Kind::Entry, id) else {
            let Some(group) = self.group_path(parent) else {
                return;
            };
            let entry = self.import(source);
            insert_entry(self.target.at_mut(&group), entry);
            self.added.insert(id);
            self.summary.entries_added += 1;
            return;
        };

        if self.moved_later(source, &path, parent)
            && let Some(group) = self.group_path(parent)
        {
            let entry = self.target.take(&path);
            // Taking the Entry out shifted what came after it.
            let group = self.group_path(parent).unwrap_or(group);
            insert_entry(self.target.at_mut(&group), entry);
            path = self.target.path_to(Kind::Entry, id).expect("just moved");
            self.summary.entries_moved += 1;
        }

        let target = self.target.at(&path);
        let location = time(source, "LocationChanged").max(time(target, "LocationChanged"));
        if modified(source) > modified(target) {
            // The source version wins; the target's goes to history.
            let mut loser = target.clone();
            let mut versions = history_of(&loser);
            loser.take_child("History");
            versions.push(loser);
            let mut current = self.import(source);
            let limits = self.target.history_limits();
            let history = child_or_insert(&mut current, "History", &[]);
            add_versions(history, versions, modified(source), &limits);
            *self.target.at_mut(&path) = current;
            self.summary.entries_updated += 1;
        } else {
            let mut versions = history_of(source);
            if modified(source) < modified(target) {
                let mut loser = source.clone();
                loser.take_child("History");
                versions.push(loser);
            }
            let current = modified(target);
            let known: HashSet<Option<Timestamp>> = target
                .child("History")
                .into_iter()
                .flat_map(|history| history.children_named("Entry"))
                .map(modified)
                .chain([current])
                .collect();
            versions.retain(|version| !known.contains(&modified(version)));
            if !versions.is_empty() {
                let versions = versions
                    .iter()
                    .map(|version| self.import(version))
                    .collect();
                let limits = self.target.history_limits();
                let target = self.target.at_mut(&path);
                let history = child_or_insert(target, "History", &[]);
                add_versions(history, versions, current, &limits);
            }
        }
        set_location(self.target.at_mut(&path), location);
    }

    /// Adds the Groups below the source Group that the target doesn't have, `known` being
    /// those it has, under the target Group with UUID `into`, parents before children, without
    /// what they hold.
    fn add_groups(&mut self, source: &Element, into: Uuid, known: &mut HashSet<Uuid>) {
        for child in source.children_named("Group") {
            let Some(id) = id(child) else {
                continue;
            };
            if !known.contains(&id) {
                let Some(to) = self.group_path(into) else {
                    continue;
                };
                let mut group = child.clone();
                group.children.retain(|node| !is_item(node));
                push(self.target.at_mut(&to), group);
                known.insert(id);
                self.added.insert(id);
                self.appended.insert(id);
                self.summary.groups_added += 1;
            }
            self.add_groups(child, id, known);
        }
    }

    /// Where each Group of either version goes, so that the Groups form one tree that both
    /// ways round of the Merge agree on, even when two versions each moved a Group into the
    /// other, or several in a ring.
    ///
    /// A Group both versions hold in different Groups goes where the version that moved it
    /// last has it, as [`Self::moved_later`] decides, unless the Groups moved later than it
    /// leave no way then to put every Group in one tree: then it goes where the other version
    /// has it, timed as there, as if its move had not happened. Groups are taken latest move
    /// first, by their `LocationChanged`, and on equal times the lower UUID first, so where
    /// moves cross the later move is kept. Every Group ends up where one version has it.
    ///
    /// After [`Self::recycle_bins`] folded one Recycle Bin into the other, what the source
    /// holds in the one folded counts as held in the one kept, as the target now holds it, and
    /// the one folded is gone; only the tie of two places at one time still reads the source's
    /// own tree.
    fn places(&self, root: Uuid) -> HashMap<Uuid, Spot> {
        let ours = parents(self.target.root_group(), root);
        let mut theirs = parents(self.source.root_group(), root);
        // The source's own parents, for the tie rule, which reads the source's tree.
        let their_parents: HashMap<Uuid, Uuid> = theirs
            .iter()
            .map(|(&id, &(parent, _))| (id, parent))
            .collect();
        if let Some((folded, kept)) = self.folded {
            let folded_spot = theirs.remove(&folded);
            for (&id, spot) in theirs.iter_mut() {
                if spot.0 == folded {
                    spot.0 = kept;
                }
                // The source held the Recycle Bin kept inside the one folded: the target moved
                // it to where that one was.
                if spot.0 == id
                    && let Some((parent, _)) = folded_spot
                {
                    spot.0 = parent;
                }
            }
        }
        let mut places = HashMap::new();
        let mut open: Vec<Place> = Vec::new();
        let only_theirs = theirs.keys().filter(|id| !ours.contains_key(id));
        for &id in ours.keys().chain(only_theirs) {
            if id == root {
                continue;
            }
            match (ours.get(&id), theirs.get(&id)) {
                (Some(&(our_parent, ours_moved)), Some(&(their_parent, theirs_moved)))
                    if our_parent != their_parent =>
                {
                    let (ours, theirs) = ((our_parent, ours_moved), (their_parent, theirs_moved));
                    let theirs_later = self.target.path_to(Kind::Group, id).is_ok_and(|target| {
                        self.source.path_to(Kind::Group, id).is_ok_and(|source| {
                            let parent = their_parents[&id];
                            self.moved_later(self.source.at(&source), &target, parent)
                        })
                    });
                    let (later, earlier) = if theirs_later {
                        (theirs, ours)
                    } else {
                        (ours, theirs)
                    };
                    open.push(Place { id, later, earlier });
                }
                (Some(&(parent, ours_moved)), Some(&(_, theirs_moved))) => {
                    places.insert(id, (parent, ours_moved.max(theirs_moved)));
                }
                (Some(&spot), None) | (None, Some(&spot)) => {
                    places.insert(id, spot);
                }
                (None, None) => {}
            }
        }
        open.sort_by(|a, b| b.later.1.cmp(&a.later.1).then(a.id.cmp(&b.id)));
        // Each version's own tree is one, so there is a way at the start, and each Group taken
        // keeps one.
        for (index, place) in open.iter().enumerate() {
            places.insert(place.id, place.later);
            if !one_tree(root, &places, &open[index + 1..]) {
                places.insert(place.id, place.earlier);
            }
        }
        places
    }

    /// Moves every Group of the target that isn't where `places` puts it there, with what it
    /// holds, and times each as its place is. Groups go in order of how deep they end up, so
    /// the Group each goes into is in its own place by then and never inside the one moving.
    /// Each Group moved goes last in the Group it goes into, and [`Self::order_appended`] then
    /// orders it among the others this Merge put there.
    fn arrange(&mut self) {
        let places = &self.places;
        // Bounded, so that a ring, which `places` never makes, can't spin here.
        let depth = |id: Uuid| {
            std::iter::successors(Some(id), |at| places.get(at).map(|&(parent, _)| parent))
                .take(places.len() + 1)
                .count()
        };
        let now = parents(
            self.target.root_group(),
            id(self.target.root_group()).unwrap_or_default(),
        );
        let mut moves: Vec<(usize, Uuid, Uuid)> = places
            .iter()
            .map(|(&id, &(parent, _))| (id, parent))
            .filter(|(id, parent)| now.get(id).is_some_and(|&(at, _)| at != *parent))
            .map(|(id, parent)| (depth(id), id, parent))
            .collect();
        moves.sort();
        for (_, id, parent) in moves {
            let (Some(from), Some(to)) = (self.group_path(id), self.group_path(parent)) else {
                continue;
            };
            if from.is_empty() || to.starts_with(&from) {
                continue;
            }
            let group = self.target.take(&from);
            // Taking the Group out shifted what came after it.
            let to = self
                .group_path(parent)
                .expect("the Group moved into is still there");
            push(self.target.at_mut(&to), group);
            self.appended.insert(id);
            // A Group the Merge added is where the source has it, which is its only place, so
            // every Group moved here was the target's.
            self.moved.insert(id);
        }
        self.order_appended();
        for (&id, &(_, moved)) in &self.places {
            if now.get(&id).is_some_and(|&(_, at)| at != moved)
                && let Some(path) = self.group_path(id)
            {
                set_location(self.target.at_mut(&path), moved);
            }
        }
    }

    /// Puts the Groups this Merge added to or moved into each Group in the order the source's
    /// file has them, in the places they took there, which are after the Groups that Group
    /// already held: so the Groups one copy put in a Group, new or moved, show in the sidebar in
    /// the order they do on that copy, as when a Merge added and moved them in one walk of the
    /// source. They all go where the source has them, so the source has an order for each,
    /// after a fold too, where what the source holds in the Recycle Bin folded counts as held
    /// in the one kept. Should one the source lacks be among them, it goes after, by UUID.
    /// Nothing else moves: not the Groups the target held there, nor the Entries.
    fn order_appended(&mut self) {
        fn walk(group: &mut Element, appended: &HashSet<Uuid>, order: &HashMap<Uuid, usize>) {
            let slots: Vec<usize> = (0..group.children.len())
                .filter(|&slot| {
                    matches!(&group.children[slot], Node::Element(child)
                        if child.name == "Group" && id(child).is_some_and(|id| appended.contains(&id)))
                })
                .collect();
            if slots.len() > 1 {
                let mut groups: Vec<Node> = slots
                    .iter()
                    .map(|&slot| {
                        std::mem::replace(&mut group.children[slot], Node::Text(String::new()))
                    })
                    .collect();
                // A Group the source lacks sorts after every one it has.
                groups.sort_by_key(|node| match node {
                    Node::Element(child) => id(child).map(|id| {
                        let order = order.get(&id);
                        (order.is_none(), order.copied(), id)
                    }),
                    _ => None,
                });
                for (slot, child) in slots.into_iter().zip(groups) {
                    group.children[slot] = child;
                }
            }
            for child in &mut group.children {
                if let Node::Element(child) = child
                    && child.name == "Group"
                {
                    walk(child, appended, order);
                }
            }
        }
        if self.appended.len() < 2 {
            return;
        }
        let order = file_order(self.source.root_group());
        walk(self.target.at_mut(&[]), &self.appended, &order);
    }

    /// Takes the source Group's name, icon and other properties if it was modified later,
    /// keeping what the target Group holds, and returns whether the target has the Group. A
    /// Group keeps the target's `LocationChanged` as it was, none if it had none, since
    /// [`Self::places`] reads it as the target's move and [`Self::arrange`] then sets it; the
    /// root Group, which never moves, takes the later.
    fn group_properties(&mut self, source: &Element, id: Uuid) -> bool {
        let Some(path) = self.group_path(id) else {
            return false;
        };
        let target = self.target.at(&path);
        let ours = time(target, "LocationChanged");
        let location = if path.is_empty() {
            time(source, "LocationChanged").max(ours)
        } else {
            ours
        };
        if modified(source) > modified(target) {
            let target = self.target.at_mut(&path);
            // The Group stays the Group it is. A Group matched by UUID has the same one in
            // both versions; only the root Group of an unrelated Vault differs, and taking
            // the other's UUID would lose it for everything that looks it up afterwards.
            let uuid = target.child("UUID").cloned();
            let items: Vec<Node> = target.children.drain(..).filter(is_item).collect();
            target.children = source
                .children
                .iter()
                .filter(|node| !is_item(node))
                .map(|node| match (node, &uuid) {
                    (Node::Element(element), Some(uuid)) if element.name == "UUID" => {
                        Node::Element(uuid.clone())
                    }
                    _ => node.clone(),
                })
                .chain(items)
                .collect();
            if !path.is_empty() {
                self.summary.groups_updated += 1;
            }
        }
        // The source's properties came with its move time, which isn't the target's.
        set_location(self.target.at_mut(&path), location);
        true
    }

    /// Whether the source has the element at `path` in another Group, `parent`, and moved it
    /// there after the target last moved it. Moved at the same time, it goes where it is in a Recycle Bin when only one place is: a
    /// Merge moves what one Recycle Bin held into the other without timing it, so a version
    /// that hasn't Merged since, or that an older keefast left holding the other Recycle Bin as
    /// an ordinary Group, holds it elsewhere with the same time. Otherwise, both places in a
    /// Recycle Bin or neither, it goes into the Group with the lower UUID, which either way
    /// round of the Merge picks alike, so copies holding it in two places at one time agree.
    /// Both places are read as each version has them: after a fold, the source's place in the
    /// Recycle Bin folded goes by that one's UUID, not the kept one's, so that both ways round
    /// compare the same two Groups.
    fn moved_later(&self, source: &Element, path: &[usize], parent: Uuid) -> bool {
        let Some(ours) = self.target.parent_of(path) else {
            return false;
        };
        if ours == parent {
            return false;
        }
        let (theirs_moved, ours_moved) = (
            time(source, "LocationChanged"),
            time(self.target.at(path), "LocationChanged"),
        );
        if theirs_moved != ours_moved {
            return theirs_moved > ours_moved;
        }
        let theirs_binned = self.source.recycle_bin_path().is_some_and(|bin| {
            self.source
                .path_to(Kind::Group, parent)
                .is_ok_and(|group| group.starts_with(&bin))
        });
        let ours_binned = self.target.in_recycle_bin(path);
        if theirs_binned != ours_binned {
            return theirs_binned;
        }
        parent < ours
    }

    /// Where the target's Group `id` is. Groups are merged before what they hold, so it is
    /// there; if it somehow isn't, whatever was to go in it is left out of the Merge rather
    /// than the Merge failing.
    fn group_path(&self, id: Uuid) -> Option<Vec<usize>> {
        self.target.path_to(Kind::Group, id).ok()
    }

    /// A copy of a source element for the target, its attachments added to the target's pool.
    /// References to contents the source's pool doesn't have are left out: in the target they
    /// would point at another Entry's attachment.
    fn import(&mut self, element: &Element) -> Element {
        let mut element = element.clone();
        attachment::drop_dangling(&mut element, self.source.file.binaries.len());
        self.import_binaries(&mut element);
        element
    }

    fn import_binaries(&mut self, element: &mut Element) {
        if element.name == "Binary"
            && let Some(value) = element.child_mut("Value")
            && let Some((_, reference)) = value.attributes.iter_mut().find(|(k, _)| k == "Ref")
            && let Ok(index) = reference.trim().parse::<usize>()
            && let Some(binary) = self.source.file.binaries.get(index)
        {
            let pool = &mut self.target.file.binaries;
            let moved = *self.binaries.entry(index).or_insert_with(|| {
                pool.iter()
                    .position(|kept| kept == binary)
                    .unwrap_or_else(|| {
                        pool.push(binary.clone());
                        pool.len() - 1
                    })
            });
            *reference = moved.to_string();
        }
        for child in element.elements_mut() {
            self.import_binaries(child);
        }
    }

    /// Unites both versions' `DeletedObjects`, and deletes what they list unless it was
    /// modified after its deletion, or is a Group that still holds something. The record of a
    /// deletion that didn't happen is dropped, so the other version keeps it too.
    fn deletions(&mut self) {
        let target_records = deletion_records(self.target);
        let mut records: Vec<(Uuid, Element)> = Vec::new();
        for (id, record) in target_records
            .iter()
            .cloned()
            .chain(deletion_records(self.source))
        {
            match records.iter_mut().find(|(known, _)| *known == id) {
                Some((_, kept)) if deleted_at(&record) > deleted_at(kept) => *kept = record,
                Some(_) => {}
                None => records.push((id, record)),
            }
        }

        // Each record kept stays where it is among the others, so that a Group the source
        // brings back and this Merge deletes again leaves the records as they were.
        let mut kept: Vec<Option<Element>> = Vec::new();
        let mut groups = Vec::new();
        for (id, record) in records {
            if let Ok(path) = self.target.path_to(Kind::Entry, id) {
                if modified(self.target.at(&path)) > deleted_at(&record) {
                    continue;
                }
                self.target.take(&path);
                self.count_deletion(id, Kind::Entry);
            } else if self.chosen == Some(id) {
                // The Recycle Bin kept, which another Merge recorded deleted when it lost
                // there: the record of a deletion that didn't happen is dropped.
                continue;
            } else if let Ok(path) = self.target.path_to(Kind::Group, id)
                && !path.is_empty()
            {
                groups.push((path.len(), id, kept.len()));
                kept.push(Some(record));
                continue;
            }
            kept.push(Some(record));
        }
        // Subgroups first, so a Group whose subgroups all go is empty by its turn.
        groups.sort_by_key(|&(depth, ..)| std::cmp::Reverse(depth));
        for (_, id, slot) in groups {
            let Some(path) = self.group_path(id) else {
                continue;
            };
            let record = kept[slot]
                .as_ref()
                .expect("each Group's record has its slot");
            let group = self.target.at(&path);
            if modified(group) > deleted_at(record) || group.children.iter().any(is_item) {
                kept[slot] = None;
                continue;
            }
            self.target.take(&path);
            self.count_deletion(id, Kind::Group);
        }
        let kept: Vec<Element> = kept.into_iter().flatten().collect();

        let unchanged = kept.len() == target_records.len()
            && kept
                .iter()
                .zip(&target_records)
                .all(|(kept, (_, record))| kept == record);
        if !unchanged {
            let root = child_or_insert(&mut self.target.file.document, "Root", &[]);
            let objects = child_or_insert(root, "DeletedObjects", &["Group"]);
            objects.children = kept.into_iter().map(Node::Element).collect();
        }
    }

    fn count_deletion(&mut self, id: Uuid, kind: Kind) {
        let summary = &mut self.summary;
        let (added, deleted) = match kind {
            Kind::Group => (&mut summary.groups_added, &mut summary.groups_deleted),
            Kind::Entry => (&mut summary.entries_added, &mut summary.entries_deleted),
        };
        if self.added.remove(&id) {
            *added -= 1;
        } else {
            *deleted += 1;
        }
    }

    /// Leaves the target with one Recycle Bin. With only the source's, the target takes it. When
    /// both versions have one, the one kept doesn't depend on which way round the Merge runs:
    /// the one whose version set its Recycle Bin last, as `RecycleBinChanged` records (KDBX
    /// times the Recycle Bin's UUID and whether it is on together), or on a tie the one with the
    /// lower UUID. [`Self::meta`] then takes the later `RecycleBinChanged` with the Recycle Bin
    /// setting, and a further Merge chooses the same.
    fn recycle_bins(&mut self) {
        let exists = |bin: &Uuid| self.group_path(*bin).is_some_and(|path| !path.is_empty());
        let ours = self.target.recycle_bin_uuid().filter(exists);
        let theirs = self.source.recycle_bin_uuid().filter(exists);
        let kept = match (ours, theirs) {
            (_, None) => return,
            (Some(ours), Some(theirs)) if ours == theirs => return,
            (None, Some(theirs)) => theirs,
            (Some(ours), Some(theirs)) => {
                let ours_set_last = recycle_bin_changed(self.target)
                    .cmp(&recycle_bin_changed(self.source))
                    .then(theirs.cmp(&ours))
                    .is_gt();
                let (kept, other) = if ours_set_last {
                    (ours, theirs)
                } else {
                    (theirs, ours)
                };
                self.empty_into(other, kept);
                self.chosen = Some(kept);
                self.folded = Some((other, kept));
                kept
            }
        };
        if self.target.recycle_bin_uuid() != Some(kept) {
            let meta = child_or_insert(&mut self.target.file.document, "Meta", &[]);
            child_or_insert(meta, "RecycleBinUUID", &["RecycleBinEnabled"])
                .set_text(encode_uuid(kept));
        }
    }

    /// Moves what the Recycle Bin `other` holds into the Recycle Bin `kept`, and deletes
    /// `other`, recording the deletion so that a version that still has it lets it go too once
    /// it is empty there. What moves keeps its times: the two were one Recycle Bin all along,
    /// and a move timed now would undo a restore made since on a version that hasn't Merged
    /// yet; a Merge with such a version brings it in by [`Self::moved_later`]'s tie. The
    /// deletion is timed by what both versions hold, so either way round records the same.
    ///
    /// None of it is something the user did, so the summary doesn't count the moves, and a
    /// Recycle Bin this Merge added in place of the target's, or added only to go, counts as
    /// neither added nor deleted. When both were already here, one of two Groups the user
    /// could see goes, and counts as deleted.
    fn empty_into(&mut self, other: Uuid, kept: Uuid) {
        let (Some(from), Some(to)) = (self.group_path(other), self.group_path(kept)) else {
            return;
        };
        if to.starts_with(&from) {
            self.lift(kept, &from);
        }
        let from = self
            .group_path(other)
            .expect("the other Recycle Bin is still there");
        let mut bin = self.target.take(&from);
        let to = self
            .group_path(kept)
            .expect("the Recycle Bin kept is outside the other");
        let (items, properties): (Vec<Node>, Vec<Node>) = bin.children.drain(..).partition(is_item);
        bin.children = properties;
        for item in items {
            let Node::Element(item) = item else {
                continue;
            };
            if item.name == "Entry" {
                insert_entry(self.target.at_mut(&to), item);
            } else {
                push(self.target.at_mut(&to), item);
            }
        }
        let deleted = [
            recycle_bin_changed(self.target),
            recycle_bin_changed(self.source),
            modified(&bin),
        ]
        .into_iter()
        .flatten()
        .max();
        if let Some(deleted) = deleted {
            self.target.record_deletion(&bin, deleted);
        }
        if self.added.remove(&other) || self.added.remove(&kept) {
            self.summary.groups_added -= 1;
        } else {
            self.summary.groups_deleted += 1;
        }
    }

    /// Moves the Recycle Bin `kept`, which a user moved into the other Recycle Bin at `other`
    /// or into a Group in it, to where the other is, so that it can take in what the other
    /// holds. The move is timed a second after the latest move of either Recycle Bin in either
    /// version, so that a version where it is still inside follows. The target's times are
    /// read after [`Self::arrange`], which gives a Group it put back where the source has it
    /// the source's time: when that Group is `kept`, the target's own later move of it is no
    /// longer read, and the two ways round can time the lift apart. Copies then take the later
    /// time at their next Merge.
    fn lift(&mut self, kept: Uuid, other: &[usize]) {
        let Some(path) = self.group_path(kept) else {
            return;
        };
        let moved_in = |vault: &Vault, id: Option<Uuid>| {
            let path = vault.path_to(Kind::Group, id?).ok()?;
            time(vault.at(&path), "LocationChanged")
        };
        let other_id = id(self.target.at(other));
        let moved = [
            moved_in(self.target, Some(kept)),
            moved_in(self.target, other_id),
            moved_in(self.source, Some(kept)),
            moved_in(self.source, other_id),
        ]
        .into_iter()
        .flatten()
        .max()
        .map(|time| time.plus_seconds(1));
        let mut bin = self.target.take(&path);
        if let Some(moved) = moved {
            set_time(&mut bin, "LocationChanged", moved);
        }
        let (_, parent) = other
            .split_last()
            .expect("a Recycle Bin is never the root Group");
        push(self.target.at_mut(parent), bin);
        if !self.added.contains(&kept) {
            self.moved.insert(kept);
        }
    }

    /// Adds the source's custom icons and Vault custom data the target doesn't have, and takes
    /// the settings it changed later.
    fn meta(&mut self) {
        let Some(source) = self.source.meta() else {
            return;
        };
        let target = self.target.meta();
        let icon_ids: HashSet<Option<Uuid>> = target
            .and_then(|meta| meta.child("CustomIcons"))
            .into_iter()
            .flat_map(|icons| icons.children_named("Icon"))
            .map(id)
            .collect();
        let icons: Vec<Element> = source
            .child("CustomIcons")
            .into_iter()
            .flat_map(|icons| icons.children_named("Icon"))
            .filter(|icon| !icon_ids.contains(&id(icon)))
            .cloned()
            .collect();

        let target_items: Vec<&Element> = target
            .and_then(|meta| meta.child("CustomData"))
            .into_iter()
            .flat_map(|data| data.children_named("Item"))
            .collect();
        // Items the target lacks, and those changed later in the source (KDBX 4.1 times them).
        let items: Vec<(Option<usize>, Element)> = source
            .child("CustomData")
            .into_iter()
            .flat_map(|data| data.children_named("Item"))
            .filter_map(|item| {
                let index = target_items
                    .iter()
                    .position(|known| item_key(known) == item_key(item));
                // Timed alike, as two changes made after the same value with clocks behind it
                // are, the lower value wins, so either way round agrees and an emptied item,
                // which undoes a setting, wins.
                let newer = index.is_none_or(|index| {
                    let known = target_items[index];
                    known != item
                        && (modified_item(item), item_value(known))
                            > (modified_item(known), item_value(item))
                });
                newer.then(|| (index, item.clone()))
            })
            .collect();

        // The settings the source changed later, as KeePass Merges them.
        let changed = |meta: Option<&Element>, name: &str| {
            meta.and_then(|meta| meta.child(name))
                .and_then(|time| Timestamp::decode(&time.text()))
        };
        let settings: Vec<(&TimedSetting, Element, Element)> = TIMED_SETTINGS
            .iter()
            .filter(|setting| {
                changed(Some(source), setting.changed) > changed(target, setting.changed)
            })
            .filter_map(|setting| {
                let value = source.child(setting.name)?.clone();
                Some((setting, value, source.child(setting.changed)?.clone()))
            })
            .collect();

        let meta = child_or_insert(&mut self.target.file.document, "Meta", &[]);
        for (setting, value, time) in settings {
            *child_or_insert(meta, setting.name, setting.after) = value;
            *child_or_insert(meta, setting.changed, &[setting.name]) = time;
        }
        if !icons.is_empty() {
            let custom_icons = child_or_insert(meta, "CustomIcons", &["MemoryProtection"]);
            custom_icons
                .children
                .extend(icons.into_iter().map(Node::Element));
        }
        if !items.is_empty() {
            let data = child_or_insert(meta, "CustomData", &[]);
            for (index, item) in items {
                match index
                    .and_then(|index| data.elements_mut().filter(|e| e.name == "Item").nth(index))
                {
                    Some(known) => *known = item,
                    None => push(data, item),
                }
            }
        }
    }
}

/// Adds earlier versions of an Entry to its history, oldest first, leaving out those modified
/// when one already there or the current version was, and trims it to the Vault's limits.
/// Versions already there modified at the same time are counted once too.
fn add_versions(
    history: &mut Element,
    versions: Vec<Element>,
    current: Option<Timestamp>,
    limits: &HistoryLimits,
) {
    let mut entries: Vec<Element> = Vec::new();
    let mut others = Vec::new();
    for node in history.children.drain(..) {
        match node {
            Node::Element(entry) if entry.name == "Entry" => entries.push(entry),
            other => others.push(other),
        }
    }
    for version in versions {
        let time = modified(&version);
        if time != current && entries.iter().all(|kept| modified(kept) != time) {
            entries.push(version);
        }
    }
    // Versions modified at the same time count once, the later listed kept, as in KeePassXC.
    entries.sort_by_key(modified);
    entries.reverse();
    entries.dedup_by_key(|entry| modified(entry));
    entries.reverse();
    history.children = others
        .into_iter()
        .chain(entries.into_iter().map(Node::Element))
        .collect();
    limits.trim(history);
}

/// Every Group below `group`, with the UUID of the Group holding it and when it was moved
/// there. `group` counts as the Group `root`: a version's root Group is the target's. A Group
/// without a valid UUID is left out with what it holds, as a Merge leaves it out.
fn parents(group: &Element, root: Uuid) -> HashMap<Uuid, Spot> {
    fn walk(group: &Element, parent: Uuid, found: &mut HashMap<Uuid, Spot>) {
        for child in group.children_named("Group") {
            if let Some(id) = id(child) {
                found
                    .entry(id)
                    .or_insert((parent, time(child, "LocationChanged")));
                walk(child, id, found);
            }
        }
    }
    let mut found = HashMap::new();
    walk(group, root, &mut found);
    found
}

/// Every Group below `group` by UUID, numbered in the order the file has them, parents before
/// what they hold.
fn file_order(group: &Element) -> HashMap<Uuid, usize> {
    fn walk(group: &Element, found: &mut HashMap<Uuid, usize>) {
        for child in group.children_named("Group") {
            if let Some(id) = id(child) {
                let next = found.len();
                found.entry(id).or_insert(next);
                walk(child, found);
            }
        }
    }
    let mut found = HashMap::new();
    walk(group, &mut found);
    found
}

/// Whether every Group can hang from the root Group in one tree, with the Groups in `places`
/// where it says and those `open` in either of their two places.
fn one_tree(root: Uuid, places: &HashMap<Uuid, Spot>, open: &[Place]) -> bool {
    let mut children: HashMap<Uuid, Vec<Uuid>> = HashMap::new();
    let spots = places.iter().map(|(&id, &(parent, _))| (id, parent));
    let either = open
        .iter()
        .flat_map(|place| [(place.id, place.later.0), (place.id, place.earlier.0)]);
    for (id, parent) in spots.chain(either) {
        children.entry(parent).or_default().push(id);
    }
    let mut reached = HashSet::from([root]);
    let mut queue = vec![root];
    while let Some(group) = queue.pop() {
        for &child in children.get(&group).into_iter().flatten() {
            if reached.insert(child) {
                queue.push(child);
            }
        }
    }
    reached.len() == places.len() + open.len() + 1
}

/// The earlier versions in an Entry's history.
fn history_of(entry: &Element) -> Vec<Element> {
    entry
        .child("History")
        .into_iter()
        .flat_map(|history| history.children_named("Entry"))
        .cloned()
        .collect()
}

fn deletion_records(vault: &Vault) -> Vec<(Uuid, Element)> {
    vault
        .file
        .document
        .child("Root")
        .and_then(|root| root.child("DeletedObjects"))
        .into_iter()
        .flat_map(|objects| objects.children_named("DeletedObject"))
        .filter_map(|record| Some((id(record)?, record.clone())))
        .collect()
}

fn deleted_at(record: &Element) -> Option<Timestamp> {
    Timestamp::decode(&record.child("DeletionTime")?.text())
}

/// Entries and subgroups, as opposed to a Group's own properties.
fn is_item(node: &Node) -> bool {
    matches!(node, Node::Element(element) if element.name == "Entry" || element.name == "Group")
}

fn id(element: &Element) -> Option<Uuid> {
    decode_uuid(&element.child("UUID")?.text())
}

fn time(element: &Element, name: &str) -> Option<Timestamp> {
    Timestamp::decode(&element.child("Times")?.child(name)?.text())
}

fn modified(element: &Element) -> Option<Timestamp> {
    time(element, "LastModificationTime")
}

/// Sets the element's `LocationChanged` to `location`, where it is among `Times` if it has
/// one, or takes it out for none: a Group put where a version holds it with no time, as some
/// other KeePass applications write Groups, is left with none, not with the time of a move
/// undone, which would hold it at one time in two places, one on copies still holding the move.
fn set_location(element: &mut Element, location: Option<Timestamp>) {
    match location {
        Some(location) => {
            if time(element, "LocationChanged") != Some(location) {
                set_time(element, "LocationChanged", location);
            }
        }
        None => {
            if let Some(times) = element.child_mut("Times") {
                times.take_child("LocationChanged");
            }
        }
    }
}

/// When the Vault's Recycle Bin was last set: which Group it is, or whether it is on.
fn recycle_bin_changed(vault: &Vault) -> Option<Timestamp> {
    Timestamp::decode(&vault.meta()?.child("RecycleBinChanged")?.text())
}

fn item_key(item: &Element) -> Option<String> {
    item.child("Key").map(Element::text)
}

fn item_value(item: &Element) -> String {
    item.child("Value").map(Element::text).unwrap_or_default()
}

fn modified_item(item: &Element) -> Option<Timestamp> {
    Timestamp::decode(&item.child("LastModificationTime")?.text())
}

#[cfg(test)]
mod tests;
