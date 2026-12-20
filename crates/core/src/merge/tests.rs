//! Copies of a Vault that Merge with each other in turn until nothing changes all end the same:
//! the same Groups and Entries where they are, the same Recycle Bin, the same
//! `RecycleBinChanged` and the same `DeletedObjects`. These compare what the Vault file holds,
//! which the public API doesn't show, so they live beside the Merge rather than in `tests/`.

use secrecy::{ExposeSecret, SecretString};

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

/// A seeded xorshift generator: random histories need no dependency, and a failing seed fails
/// the same way every run.
struct Random(u64);

impl Random {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn below(&mut self, bound: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % bound as u64) as usize
    }

    fn pick<T: Copy>(&mut self, items: &[T]) -> Option<T> {
        (!items.is_empty()).then(|| items[self.below(items.len())])
    }
}

/// How the edits of a random history are timed.
#[derive(Clone, Copy)]
enum Clock {
    /// A minute apart: no two edits at the same time.
    Minutes,
    /// Three edits a second, on one copy or across copies, so that moves can tie.
    Seconds,
}

fn all_groups(vault: &Vault) -> Vec<GroupId> {
    fn walk(group: &crate::Group, found: &mut Vec<GroupId>) {
        for child in group.groups() {
            found.push(child.id());
            walk(child, found);
        }
    }
    let mut found = vec![vault.root().id()];
    walk(vault.root(), &mut found);
    found
}

fn all_entries(vault: &Vault) -> Vec<EntryId> {
    vault.root().all_entries().map(|entry| entry.id()).collect()
}

/// Every Group and Entry below the root Group, by UUID: the Group holding it and when it was
/// moved there. A UUID held twice is listed twice.
fn places_in(vault: &Vault) -> Vec<(Uuid, Option<Uuid>, Option<Timestamp>)> {
    fn walk(group: &Element, lines: &mut Vec<(Uuid, Option<Uuid>, Option<Timestamp>)>) {
        for child in group.elements() {
            if child.name == "Entry" || child.name == "Group" {
                if let Some(me) = id(child) {
                    lines.push((me, id(group), time(child, "LocationChanged")));
                }
                if child.name == "Group" {
                    walk(child, lines);
                }
            }
        }
    }
    let mut lines = Vec::new();
    walk(vault.root_group(), &mut lines);
    lines
}

/// Merges `source` into `target` and checks what holds for any Merge: nothing is duplicated
/// or made up, what both held is still there, and every Group is where one of the two has it,
/// unless the Merge folded one Recycle Bin into another, which moves what the one held.
fn merge_checked(target: &mut Vault, source: &Vault) {
    let (ours, theirs) = (places_in(target), places_in(source));
    let folds = target.recycle_bin_path().is_some()
        && source.recycle_bin_path().is_some()
        && target.recycle_bin_uuid() != source.recycle_bin_uuid();
    let bins = [target.recycle_bin_uuid(), source.recycle_bin_uuid()];
    let summary = target.merge(source);
    let after = places_in(target);
    // The summary counts the target's Groups the Merge moved that end in another Group. Each
    // such Group is in another Group now, so that is the most it counts. It can count fewer:
    // folding a Recycle Bin moves what the one folded held into the one kept without counting
    // it, as nothing a user did. And it can't be told from here whether a Group the fold took
    // there had been moved by the Merge before, so the least it counts leaves out every Group
    // that went from the one folded straight into the one kept.
    let kept = target.recycle_bin_uuid();
    let folded = bins
        .into_iter()
        .flatten()
        .find(|&bin| folds && Some(bin) != kept);
    let (mut most, mut least) = (0, 0);
    for &(me, parent, _) in &after {
        let Some(&(_, was, _)) = ours.iter().find(|&&(other, ..)| other == me) else {
            continue;
        };
        if target.path_to(Kind::Group, me).is_err() || was == parent {
            continue;
        }
        most += 1;
        if !(was.is_some() && was == folded && parent == kept) {
            least += 1;
        }
    }
    assert!(
        (least..=most).contains(&summary.groups_moved),
        "{} Group moves counted, {least} to {most} Groups in another Group",
        summary.groups_moved
    );
    let mut seen = HashSet::new();
    for &(me, parent, _) in &after {
        assert!(seen.insert(me), "{me} is in the Vault twice");
        let held: Vec<Option<Uuid>> = ours
            .iter()
            .chain(&theirs)
            .filter(|(other, ..)| *other == me)
            .map(|&(_, parent, _)| parent)
            .collect();
        assert!(!held.is_empty(), "{me} is made up");
        let group = target.path_to(Kind::Group, me).is_ok();
        assert!(
            !group || folds || held.contains(&parent),
            "Group {me} is in {parent:?}, where neither version has it"
        );
    }
    for (me, ..) in &ours {
        if theirs.iter().any(|(other, ..)| other == me) {
            assert!(seen.contains(me), "{me}, which both held, is lost");
        }
    }
}

/// Merges every copy into every other until a round changes nothing, and returns whether one
/// did within a few rounds.
fn settle_checked(copies: &mut [Vault]) -> bool {
    for _ in 0..8 {
        let mut changed = false;
        for i in 0..copies.len() {
            for j in 0..copies.len() {
                if i != j {
                    let source = copies[j].clone();
                    let before = copies[i].clone();
                    merge_checked(&mut copies[i], &source);
                    changed |= copies[i] != before;
                }
            }
        }
        if !changed {
            return true;
        }
    }
    false
}

/// Whether two copies edited one Entry differently in the same second. Versions saved in the
/// same second count once, as in KeePassXC, so which of the two a copy keeps in its history
/// depends on the order it Merged them in, and the copies can stay apart on that alone.
fn edited_apart_at_one_time(copies: &[Vault]) -> bool {
    let mut versions = HashMap::new();
    copies.iter().any(|vault| {
        vault.root().all_entries().any(|entry| {
            std::iter::once(entry)
                .chain(entry.history())
                .any(|version| {
                    let password = version.password().expose_secret().to_owned();
                    let seen = versions
                        .entry((entry.id(), version.last_modified()))
                        .or_insert_with(|| password.clone());
                    *seen != password
                })
        })
    })
}

/// [`state`], with the Recycle Bin the Vault has rather than the UUID it names: one that
/// names a Group no longer there has none, as when both copies' Recycle Bins were deleted.
fn settled_state(vault: &Vault) -> Vec<String> {
    let mut lines = state(vault);
    for line in &mut lines {
        if line.starts_with("Recycle Bin ") {
            *line = format!(
                "Recycle Bin {:?} set {:?}",
                vault.recycle_bin(),
                recycle_bin_changed(vault)
            );
        }
    }
    lines
}

/// A random history of two or three copies of one Vault, mostly moving Groups into each
/// other, with Entries edited, moved and deleted, Groups added and deleted, and copies
/// Merging each other now and then. Half the Vaults start with a Recycle Bin; in the other
/// half each copy that deletes something makes its own. About half the Groups and one Entry
/// in four start with no `LocationChanged`, as some other KeePass applications write them. `empty`
/// is a new Vault to start from, made once: making one derives its key, which takes a while.
fn random_history(empty: &Vault, seed: u64, clock: Clock) -> Vec<Vault> {
    let mut random = Random::new(seed);
    let mut vault = empty.clone();
    for index in 0..5 {
        let parent = random.pick(&all_groups(&vault)).unwrap();
        vault
            .create_group(parent, &format!("G{index}"), at(0))
            .unwrap();
    }
    for index in 0..4 {
        let group = random.pick(&all_groups(&vault)).unwrap();
        let fields = EntryFields {
            title: format!("E{index}"),
            password: SecretString::from(format!("E{index} first")),
            ..Default::default()
        };
        vault.create_entry(group, &fields, at(0)).unwrap();
    }
    if random.below(2) == 0 {
        let entry = random.pick(&all_entries(&vault)).unwrap();
        vault.delete_entry(entry, at(0)).unwrap();
    }
    for group in all_groups(&vault).into_iter().skip(1) {
        if random.below(2) == 0 {
            untimed(&mut vault, Kind::Group, group.0);
        }
    }
    for entry in all_entries(&vault) {
        if random.below(4) == 0 {
            untimed(&mut vault, Kind::Entry, entry.0);
        }
    }
    let mut copies = vec![vault.clone(); 2 + random.below(2)];
    for step in 1..=16 {
        let now = match clock {
            Clock::Minutes => at(step),
            Clock::Seconds => at(1).plus_seconds(step / 3),
        };
        let copy = random.below(copies.len());
        let groups = all_groups(&copies[copy]);
        let entries = all_entries(&copies[copy]);
        let vault = &mut copies[copy];
        match random.below(10) {
            // Moves into itself are refused, as in the app.
            0..=3 => {
                if let (Some(group), Some(to)) = (random.pick(&groups[1..]), random.pick(&groups)) {
                    let _ = vault.move_group(group, to, now);
                }
            }
            4 => {
                if let (Some(entry), Some(to)) = (random.pick(&entries), random.pick(&groups)) {
                    vault.move_entry(entry, to, now).unwrap();
                }
            }
            5 => {
                if let Some(entry) = random.pick(&entries) {
                    let mut fields = EntryFields::from(vault.entry(entry).unwrap());
                    fields.password = SecretString::from(format!("edited at {step}"));
                    vault.update_entry(entry, &fields, now).unwrap();
                }
            }
            6 => {
                if let Some(entry) = random.pick(&entries) {
                    vault.delete_entry(entry, now).unwrap();
                }
            }
            7 => {
                if let Some(group) = random.pick(&groups[1..]) {
                    vault.delete_group(group, now).unwrap();
                }
            }
            8 => {
                let parent = random.pick(&groups).unwrap();
                vault
                    .create_group(parent, &format!("New {step}"), now)
                    .unwrap();
            }
            _ => {
                let source = random.below(copies.len());
                if source != copy {
                    let source = copies[source].clone();
                    merge_checked(&mut copies[copy], &source);
                }
            }
        }
    }
    copies
}

/// Random histories with Group moves, as the crossed Group moves were found by, after which
/// the copies Merge each other until a round changes nothing. Every Merge is checked as
/// [`merge_checked`] does: nothing lost, duplicated or made up, and every Group where one
/// version has it. Every history settles: a round comes where no copy Merging any other changes
/// anything, so a further Merge of the same version changes nothing. And the copies then end
/// alike, even where some Group or Entry is in two places at one time. With equal times the
/// last is excused only where an Entry was edited two ways in one second, which can hold the
/// copies apart on its own; with distinct times that can't happen, and nothing is excused.
fn random_histories_settle_on_one_tree(seeds: std::ops::Range<u64>, clock: Clock) {
    let empty = Vault::create(
        "Personal",
        &CompositeKey::password("pw"),
        &Encryption::default(),
        at(0),
    )
    .unwrap();
    for seed in seeds {
        let result = std::panic::catch_unwind(|| {
            let mut copies = random_history(&empty, seed, clock);
            assert!(
                settle_checked(&mut copies),
                "Merging round and round never stops changing"
            );
            let excused = matches!(clock, Clock::Seconds) && edited_apart_at_one_time(&copies);
            if !excused {
                for (index, copy) in copies.iter().enumerate().skip(1) {
                    assert_eq!(
                        settled_state(&copies[0]),
                        settled_state(copy),
                        "copies 0 and {index}"
                    );
                }
            }
        });
        if let Err(panic) = result {
            eprintln!("seed {seed}");
            std::panic::resume_unwind(panic);
        }
    }
}

/// Before Groups were placed by their latest move, 14 of these histories ended with copies
/// apart, the first at seed 30.
#[test]
fn random_histories_with_group_moves_settle_on_one_tree() {
    random_histories_settle_on_one_tree(0..200, Clock::Minutes);
}

/// Before one item's two places at one time went by the Recycle Bin and then the lower UUID,
/// 10 of these histories didn't settle on one tree, the first at seed 12.
#[test]
fn random_histories_with_moves_in_the_same_second_settle_on_one_tree() {
    random_histories_settle_on_one_tree(0..200, Clock::Seconds);
}

/// As many histories as the crossed Group moves were found in. A Merge takes milliseconds in
/// a debug build, so these run for a few minutes.
#[test]
#[ignore = "runs for minutes; run with --ignored"]
fn thousands_of_random_histories_settle_on_one_tree() {
    random_histories_settle_on_one_tree(0..3_000, Clock::Minutes);
    random_histories_settle_on_one_tree(0..3_000, Clock::Seconds);
}

/// Takes `LocationChanged` out of the Group's `Times`, as some other tools write it.
fn without_location_changed(vault: &mut Vault, group: GroupId) {
    untimed(vault, Kind::Group, group.0);
}

/// Takes `LocationChanged` out of the Group's or Entry's `Times`.
fn untimed(vault: &mut Vault, kind: Kind, id: Uuid) {
    let path = vault.path_to(kind, id).unwrap();
    let times = vault.at_mut(&path).child_mut("Times").unwrap();
    times.take_child("LocationChanged");
    vault.refresh();
}

/// A Group with no `LocationChanged` that one copy moved and then renamed: the source's later
/// properties came with its move time, and the target then looked as if it had moved the
/// Group at that time too, so it kept the Group where it was, for good.
#[test]
fn a_group_without_location_changed_moved_and_renamed_on_one_copy_moves_on_the_other() {
    let mut start = base();
    let root = start.root().id();
    let a = start.create_group(root, "A", at(0)).unwrap();
    let b = start.create_group(root, "B", at(0)).unwrap();
    without_location_changed(&mut start, a);
    for rename in [false, true] {
        let mut one = start.clone();
        let mut two = start.clone();
        two.move_group(a, b, at(100)).unwrap();
        if rename {
            two.rename_group(a, "A renamed", at(101)).unwrap();
        }
        let summary = one.merge(&two);
        assert_eq!(summary.groups_moved, 1, "rename {rename}");
        let place = places_in(&one).into_iter().find(|&(id, ..)| id == a.0);
        assert_eq!(
            place.map(|(_, parent, _)| parent),
            Some(Some(b.0)),
            "rename {rename}"
        );
        assert!(!one.clone().merge(&two).changed(), "rename {rename}");
        let mut copies = [one, two];
        settle(&mut copies);
        assert_eq!(state(&copies[0]), state(&copies[1]), "rename {rename}");
    }
}

fn second(seconds: i64) -> Timestamp {
    Timestamp::from_unix_seconds(1_900_000_000 + seconds)
}

/// Names `group` the Vault's Recycle Bin, set at `when`, as KeePass 2 lets a user choose any
/// Group.
fn choose_recycle_bin(vault: &mut Vault, group: GroupId, when: Timestamp) {
    let meta = child_or_insert(&mut vault.file.document, "Meta", &[]);
    child_or_insert(meta, "RecycleBinUUID", &["RecycleBinEnabled"]).set_text(encode_uuid(group.0));
    child_or_insert(meta, "RecycleBinChanged", &["RecycleBinUUID"]).set_text(when.encode());
    vault.refresh();
}

/// Where the Group is and when it was moved there.
fn place_of(vault: &Vault, group: GroupId) -> (Option<Uuid>, Option<Timestamp>) {
    places_in(vault)
        .into_iter()
        .find(|&(id, ..)| id == group.0)
        .map(|(_, parent, moved)| (parent, moved))
        .expect("the Group is in the Vault")
}

/// `t` deletes K into its Recycle Bin F and then moves X into K; `s` names K its Recycle Bin,
/// later than F, and moves K into X. Merging `s` into `t` keeps X's move, the later, so K
/// stays in F where `t` has it, and K, the Recycle Bin kept, is lifted out of F, timed a
/// second after `s` moved it, the latest move of either Recycle Bin in either version.
#[test]
fn a_recycle_bin_lifted_out_of_the_other_is_timed_after_either_versions_latest_move_of_it() {
    let mut start = base();
    let root = start.root().id();
    let k = start.create_group(root, "K", second(0)).unwrap();
    let x = start.create_group(root, "X", second(0)).unwrap();
    let (mut t, mut s) = (start.clone(), start);
    delete(&mut t, "E0", 0);
    let f = t.recycle_bin().unwrap();
    // E0 went at minute 0; F was set then, before `s` names K.
    t.delete_group(k, second(5)).unwrap();
    t.move_group(x, k, second(20)).unwrap();
    choose_recycle_bin(&mut s, k, second(8));
    s.move_group(k, x, second(10)).unwrap();

    let mut merged = t.clone();
    merged.merge(&s);

    assert_eq!(merged.recycle_bin(), Some(k));
    assert!(merged.group(f).is_none());
    assert_eq!(place_of(&merged, k), (Some(root.0), Some(second(11))));
    assert_eq!(place_of(&merged, x).0, Some(k.0));
    let mut copies = [merged, s];
    settle(&mut copies);
    assert_eq!(state(&copies[0]), state(&copies[1]));
    assert_eq!(place_of(&copies[0], k), (Some(root.0), Some(second(11))));
}

/// The names of what the Group's `Times` holds, in order.
fn times_of(vault: &Vault, group: GroupId) -> Vec<String> {
    let path = vault.path_to(Kind::Group, group.0).unwrap();
    let times = vault.at(&path).child("Times").unwrap();
    times.elements().map(|time| time.name.clone()).collect()
}

/// A Group with no `LocationChanged` that a Merge leaves where it was is written as it was
/// read, with none, even when it takes the other version's name; a Group a Merge moves keeps
/// `LocationChanged` where it was among `Times`.
#[test]
fn a_merge_writes_location_changed_only_where_a_group_has_a_time() {
    let mut start = base();
    let root = start.root().id();
    let a = start.create_group(root, "A", at(0)).unwrap();
    let b = start.create_group(root, "B", at(0)).unwrap();
    without_location_changed(&mut start, a);
    let (a_times, b_times) = (times_of(&start, a), times_of(&start, b));
    assert!(!a_times.contains(&"LocationChanged".to_string()));
    let mut theirs = start.clone();
    theirs.rename_group(a, "A renamed", at(100)).unwrap();
    theirs.move_group(b, a, at(101)).unwrap();

    let mut ours = start.clone();
    ours.merge(&theirs);

    assert_eq!(ours.group(a).unwrap().name(), "A renamed");
    assert_eq!(times_of(&ours, a), a_times);
    assert_eq!(times_of(&ours, b), b_times);
    assert_eq!(place_of(&ours, b), (Some(a.0), Some(at(101))));
}
