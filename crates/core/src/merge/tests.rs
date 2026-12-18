//! Copies of a Vault that Merge with each other in turn until nothing changes all end the same:
//! the same Groups and Entries where they are, the same Recycle Bin, the same
//! `RecycleBinChanged` and the same `DeletedObjects`. These compare what the Vault file holds,
//! which the public API doesn't show, so they live beside the Merge rather than in `tests/`.

use secrecy::SecretString;

use super::*;
use crate::{CompositeKey, Encryption, EntryFields, EntryId, GroupId};

fn at(minute: i64) -> Timestamp {
    Timestamp::from_unix_seconds(1_900_000_000 + minute * 60)
}

/// A Vault without a Recycle Bin, holding the Entries E0 to E3 at its top and the Group G0.
fn base() -> Vault {
    let mut vault = Vault::create(
        "Personal",
        &CompositeKey::password("pw"),
        &Encryption::default(),
        at(0),
    )
    .unwrap();
    let root = vault.root().id();
    for title in ["E0", "E1", "E2", "E3"] {
        let fields = EntryFields {
            title: title.into(),
            password: SecretString::from(format!("{title} password")),
            ..Default::default()
        };
        vault.create_entry(root, &fields, at(0)).unwrap();
    }
    vault.create_group(root, "G0", at(0)).unwrap();
    vault
}

fn entry(vault: &Vault, title: &str) -> EntryId {
    vault
        .root()
        .all_entries()
        .find(|entry| entry.title() == title)
        .unwrap_or_else(|| panic!("no Entry {title}"))
        .id()
}

fn delete(vault: &mut Vault, title: &str, minute: i64) {
    vault.delete_entry(entry(vault, title), at(minute)).unwrap();
}

/// What a Merge has to agree on, in no particular order: each Group and Entry with where it
/// is and its times, the Recycle Bin and when it was set, and the deletions recorded.
fn state(vault: &Vault) -> Vec<String> {
    fn walk(group: &Element, parent: Option<Uuid>, lines: &mut Vec<String>) {
        let me = id(group);
        lines.push(format!(
            "Group {me:?} in {parent:?} modified {:?} moved {:?}",
            modified(group),
            time(group, "LocationChanged"),
        ));
        for child in group.elements() {
            match child.name.as_str() {
                "Entry" => lines.push(format!(
                    "Entry {:?} in {me:?} modified {:?} moved {:?} history {}",
                    id(child),
                    modified(child),
                    time(child, "LocationChanged"),
                    history_of(child).len(),
                )),
                "Group" => walk(child, me, lines),
                _ => {}
            }
        }
    }
    let mut lines = Vec::new();
    walk(vault.root_group(), None, &mut lines);
    lines.push(format!(
        "Recycle Bin {:?} set {:?}",
        vault.recycle_bin_uuid(),
        recycle_bin_changed(vault)
    ));
    lines.extend(
        deletion_records(vault)
            .iter()
            .map(|(id, record)| format!("deleted {id:?} at {:?}", deleted_at(record))),
    );
    lines.sort();
    lines
}

/// Merges every copy into every other until a round changes nothing.
fn settle(copies: &mut [Vault]) {
    for _ in 0..8 {
        let mut changed = false;
        for i in 0..copies.len() {
            for j in 0..copies.len() {
                if i != j {
                    let source = copies[j].clone();
                    changed |= copies[i].merge(&source).changed();
                }
            }
        }
        if !changed {
            return;
        }
    }
    panic!("Merging round and round never stops changing");
}

/// The copies agree on everything a Merge reconciles, and have one Group that is or was a
/// Recycle Bin: the one they name.
fn assert_converged(copies: &[Vault], bins: &[GroupId]) {
    for (index, copy) in copies.iter().enumerate().skip(1) {
        assert_eq!(
            state(&copies[0]),
            state(copy),
            "copies 0 and {index} differ"
        );
    }
    for copy in copies {
        let bin = copy.recycle_bin().expect("a Recycle Bin");
        let left: Vec<&GroupId> = bins.iter().filter(|b| copy.group(**b).is_some()).collect();
        assert_eq!(left, [&bin], "one Recycle Bin left");
    }
}

/// Merges as keefast did before it kept one Recycle Bin: the source's Recycle Bin arrives as
/// an ordinary Group when the target has its own.
fn merge_as_before(target: &mut Vault, source: &Vault) {
    assert!(target.recycle_bin().is_some());
    let mut source = source.clone();
    let meta = child_or_insert(&mut source.file.document, "Meta", &[]);
    meta.take_child("RecycleBinUUID");
    target.merge(&source);
}

/// The Recycle Bin UUIDs are random and a tie goes by them, so each scenario runs a few times.
const RUNS: usize = 20;

#[test]
fn three_copies_one_of_which_deleted_its_own_recycle_bin_settle_on_one() {
    for _ in 0..RUNS {
        let start = base();
        let (mut c0, mut c1, mut c2) = (start.clone(), start.clone(), start);
        delete(&mut c1, "E0", 1);
        delete(&mut c0, "E1", 2);
        delete(&mut c2, "E2", 3);
        let bins = [c0.recycle_bin(), c1.recycle_bin(), c2.recycle_bin()].map(Option::unwrap);
        c2.delete_group(bins[2], at(4)).unwrap();
        c0.merge(&c2);
        c2.merge(&c1);
        let mut copies = [c0, c1, c2];

        settle(&mut copies);

        assert_converged(&copies, &bins);
    }
}

#[test]
fn a_copy_that_turned_its_recycle_bin_off_and_on_settles_with_the_others_on_one() {
    for _ in 0..RUNS {
        let start = base();
        let mut a = start.clone();
        delete(&mut a, "E0", 1);
        let mut c = a.clone();
        let mut b = start;
        delete(&mut b, "E1", 2);
        a.set_recycle_bin_enabled(false, at(3));
        a.set_recycle_bin_enabled(true, at(3));
        let bins = [a.recycle_bin().unwrap(), b.recycle_bin().unwrap()];
        c.merge(&b);
        a.merge(&c);
        c.merge(&a);
        let mut copies = [a, c, b];

        settle(&mut copies);

        assert_converged(&copies, &bins);
    }
}

#[test]
fn a_copy_merged_by_an_older_keefast_settles_with_one_from_before() {
    for _ in 0..RUNS {
        let start = base();
        let mut a = start.clone();
        delete(&mut a, "E0", 1);
        let c = a.clone();
        let mut b = start;
        delete(&mut b, "E1", 2);
        let bins = [a.recycle_bin().unwrap(), b.recycle_bin().unwrap()];
        merge_as_before(&mut a, &b);
        let mut c = c;
        c.merge(&b);
        let mut copies = [a, b, c];

        settle(&mut copies);

        assert_converged(&copies, &bins);
    }
}

#[test]
fn two_copies_that_merged_each_other_under_an_older_keefast_heal_on_both_sides() {
    for _ in 0..RUNS {
        let start = base();
        let mut a = start.clone();
        delete(&mut a, "E0", 1);
        let mut b = start;
        delete(&mut b, "E1", 2);
        let bins = [a.recycle_bin().unwrap(), b.recycle_bin().unwrap()];
        let (a_before, b_before) = (a.clone(), b.clone());
        merge_as_before(&mut a, &b_before);
        merge_as_before(&mut b, &a_before);
        let mut copies = [a, b];

        settle(&mut copies);

        assert_converged(&copies, &bins);
    }
}

#[test]
fn a_copy_holding_the_other_recycle_bin_as_a_group_lets_it_go_after_a_merge() {
    let start = base();
    let mut a = start.clone();
    delete(&mut a, "E0", 1);
    let mut b = start;
    delete(&mut b, "E1", 2);
    let (other, kept) = (a.recycle_bin().unwrap(), b.recycle_bin().unwrap());
    // An older keefast left B naming its own Recycle Bin and holding A's as a Group.
    let mut b_before = b.clone();
    merge_as_before(&mut b_before, &a);
    // This keefast kept B's, and recorded A's deleted.
    b.merge(&a);

    b_before.merge(&b);

    assert!(
        b_before.group(other).is_none(),
        "the other Recycle Bin is gone"
    );
    assert_eq!(b_before.recycle_bin(), Some(kept));
    assert_eq!(state(&b_before), state(&b));
}

#[test]
fn an_empty_recycle_bin_chosen_again_stays_though_an_earlier_merge_recorded_it_deleted() {
    for _ in 0..RUNS {
        let start = base();
        let mut a = start.clone();
        delete(&mut a, "E0", 1);
        let mut b = start;
        delete(&mut b, "E1", 2);
        let bins = [a.recycle_bin().unwrap(), b.recycle_bin().unwrap()];
        // C kept B's Recycle Bin and recorded A's deleted, then emptied it.
        let mut c = a.clone();
        c.merge(&b);
        c.empty_recycle_bin(at(3)).unwrap();
        // A emptied its own and turned it off and on after, so A's is set last.
        a.empty_recycle_bin(at(3)).unwrap();
        a.set_recycle_bin_enabled(false, at(4));
        a.set_recycle_bin_enabled(true, at(4));

        c.merge(&a);

        assert_eq!(c.recycle_bin(), Some(bins[0]));
        let mut copies = [a, c];
        settle(&mut copies);
        assert_converged(&copies, &bins);
    }
}
