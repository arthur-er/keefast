# Strict KDBX round-trip fidelity, KDBX 4 writes only

keefast reads KDBX 3.1 and 4.x but always writes KDBX 4.x, and every save must preserve data we don't model ourselves (unknown XML, custom data, history, icons, attachments), so Vault files stay interchangeable with KeePassXC, KeePass2 and KeeWeb. KDBX handling starts on the `keepass` crate behind our own domain layer, and that layer is gated by a round-trip test corpus of real files. If the crate fails the corpus, we fork it or replace it.

## Update 2026-10-07: the `keepass` crate is replaced

The `keepass` crate (0.15) failed the round-trip corpus, so keefast reads and writes KDBX itself (`crates/core/src/kdbx/`, `xml.rs`). The crate maps the XML onto typed structs, which can't carry what they don't declare:

- It rejects Vault files with unknown XML outright (`unknown variant FutureGroupSetting`), so it can't even open them, let alone save them unchanged.
- Opening a KDBX 3.1 file with several attachments keeps only the last one, because every attachment gets ID 0.
- Saving rebuilds the XML from its structs, so any element or attribute it doesn't model would be dropped.

Forking wouldn't fix this cheaply, because the typed model is the crate's core. Instead keefast keeps the whole decrypted XML document as a tree and builds its domain model from it. Saving writes the tree back with fresh seeds, the same cipher, compression and KDF settings, and header fields passed through. Opening a KDBX 3.1 file converts it to KDBX 4 form in memory: attachments move into the binary pool, timestamps change encoding, and `HeaderHash` is dropped. The crypto comes from the RustCrypto crates and `rust-argon2`. Writes are KDBX 4 only.

The corpus (`fixtures/`, written by `scripts/make-fixtures.sh` with KeePassXC, KeePass2, KeeWeb's kdbxweb and pykeepass) covers KDBX 3.1/4.0/4.1, AES/ChaCha20, AES-KDF/Argon2d/Argon2id, attachments, history, custom icons, plugin custom data and unknown XML. KeePassXC's files then have their AES-KDF rounds cut from the millions it benchmarks to 1,000 (`scripts/fixtures/cheap_kdf.py`), which rewrites only the rounds and what the key changes, so the tests don't spend their time deriving keys. `crates/core/tests/round_trip.rs` gates it in CI, and still uses the `keepass` crate as an independent reader on the files it parses correctly. `scripts/check-interop.sh` checks keefast's saves with the real clients: KeePassXC, KeePass2 and KeeWeb each read every re-saved corpus file the same as the original. It needs those clients, so it doesn't run in CI.

One thing a save does not keep verbatim: characters XML 1.0 doesn't allow (an escape character pasted from a terminal into a note, say) are dropped when the document is written, as KeePassXC and KeePass2 drop them when they write. Their XML readers reject a document that holds one as corrupt, which would make the Vault file unreadable to them, so keeping such a character would break the interchange this ADR is for.

## Update 2026-10-08: unreferenced attachments go with the next edit

A plain open and save keeps the binary pool exactly as read. An edit that can drop attachment references (changing an Entry's attachments, trimming history, deleting for good) also drops pool contents nothing refers to any more, and references to contents the pool doesn't have, renumbering the rest. KeePass and KeePassXC do the same on every save. Without it, removed attachments would stay in the file for good, and a dangling reference would point at the next attachment added to the pool.

## Update 2026-12-16: moves record where an Entry came from; emptying the Recycle Bin records deletions

Moving an Entry now writes its `PreviousParentGroup` (KDBX 4.1), the UUID of the Group it left, placed after `Tags` as KeePass places it. KeePass writes it on every move, and KeePassXC and KeePass read it in any KDBX 4 file, so writing it keeps keefast's saves interchangeable and gives Restore somewhere to go: an Entry restored from the Recycle Bin goes back to that Group if it still exists outside the Recycle Bin, otherwise to the Vault's top Group. An Entry inside a deleted Group always goes to the top Group, since its own Group is in the Recycle Bin too. A Vault file written before this has no `PreviousParentGroup`, so its Entries restore to the top Group.

Emptying the Recycle Bin deletes every Entry and Group in it for good and records each in `DeletedObjects`, as deleting one does, so a Merge with an older copy of the Vault file does not bring them back. The Recycle Bin Group itself stays. Attachments that only those Entries referred to go with the same edit (see the update of 2026-10-08).

A duplicated Entry is a new Entry: a new UUID, fresh times, no history and no `PreviousParentGroup`. Everything else is kept, unknown XML included.

Which Groups are collapsed in the sidebar is a machine-local preference, kept by Group UUID in the app config (ADR 0005), not in the Group's `IsExpanded`. Collapsing a Group in the sidebar is not an edit of the Vault, so it neither marks the Vault changed nor adds to what a Merge has to reconcile.

## Update 2026-12-16: Deleting versions from an Entry's history

The user can delete versions from an Entry's history, one or every version older than one. The Entry itself, and its modification time, stay as they are, and attachments only those versions had leave the Vault file with them. Since the Entry's time doesn't change, a Merge with a copy of the Vault file that still has those versions can bring them back, as KeePassXC's Merge would.

## Update 2026-12-17: a Merge keeps one Recycle Bin

Two copies of a Vault without a Recycle Bin that each delete something before they Merge each make their own. A Merge used to keep the target's and bring the source's in as an ordinary Group named "Recycle Bin", deleted Entries and all. When both versions have a Recycle Bin, a Merge now keeps one: the one whose copy set its Recycle Bin last, as `Meta/RecycleBinChanged` records (KDBX times the Recycle Bin's UUID and whether it is on together), or on a tie the one with the lower UUID. The other's Entries and Groups move into it with their UUIDs, histories and times unchanged, since the two were one Recycle Bin all along and a move timed now would undo a restore made since on a copy that hasn't Merged. The other Recycle Bin Group is deleted and recorded in `DeletedObjects`, timed by the later `RecycleBinChanged` of the two or the Group's own modification time, so both ways round record the same and a copy that still has it lets it go once it is empty there. A Recycle Bin a user moved into the other is first moved to where the other was.

Copies Merging in any order settle on the same Recycle Bin, with the same contents, `RecycleBinChanged` and `DeletedObjects`. Three rules make that hold. The choice is made before deletions are applied, and the Recycle Bin chosen is not deleted by a record another copy made when it lost there. An Entry or Group moved at the same time in both versions, to different Groups, goes where it is in a Recycle Bin, which is how a copy that hasn't Merged since, or two copies an older keefast left each holding the other's Recycle Bin as an ordinary Group, catch up. And the later `RecycleBinChanged` is taken with the Recycle Bin setting, as before. One case doesn't settle, as before this change: two Groups each moved into the other on two copies, the Recycle Bin among them, stay nested each copy's way.

Nothing new is written: other KeePass applications read the result as any Vault file with one Recycle Bin. Only a Group a version names as its Recycle Bin is taken for one, so a Vault file another application already Merged into two "Recycle Bin" Groups keeps both, unless it is Merged with a copy that still names the second. KeePass 2 lets the user choose any Group as the Recycle Bin, and nothing in the file tells a chosen Group from one made for deleting into, so a Group one copy chose and another kept using is folded into the Recycle Bin kept, with what it holds.
