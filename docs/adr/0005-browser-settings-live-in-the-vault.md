# Browser-integration settings live inside the Vault file

Pairings, the Default access policy, remembered Access decisions and the Browser group are stored in the Vault file's custom data, using KeePassXC-compatible keys where they exist, not in keefast's app config. This lets them travel with the Vault across machines and stay compatible with KeePassXC. The app config (TOML) holds only machine-local preferences, such as recent Vault files, theme, lock timings and the browser integration toggle. It never holds secrets: Dropbox tokens go in the OS secret store.

## Update 2026-10-29: Tag colours live there too

KDBX tags are plain text, so the colour chosen for a tag needs a place of its own. It goes in the Vault file's custom data, like the settings above, so it travels with the Vault: one item per tag, `keefast_TAG_COLOR_<tag>`, holding the `#RRGGBB` keefast writes for an Entry's colour. KeePassXC, KeePass2 and KeeWeb keep custom data items they don't know (ADR 0002) and show tags as they always have. Each item is timed, so a Merge keeps the newest choice per tag; undoing a choice leaves the item empty rather than removing it, so a Merge with an older Vault file doesn't bring the choice back. One item per tag rather than one map means choices made for different tags on two machines both survive a Merge.

## Update 2026-11-16: Agent settings live there too

Agent pairings (with their token hashes), Agent access decisions, the Default agent policy, each Entry's allowed hosts for `http_request`, and the "Agents may reveal" flag go in the Vault file's custom data, for the same reason as Pairings: approving on a desktop must reach a Headless host that serves the same Vault (ADR 0012). OAuth access and refresh tokens are the exception. They rotate on every refresh, and keeping them in the Vault would make each refresh a save and a Merge, so they stay hashed in the Headless host's own state. The audit log stays on the machine that wrote it.

## Update 2026-11-17: How the Agent settings are kept

Every Agent setting is a Vault-level custom data item of keefast's own, timed like a tag colour, so a Merge keeps the newest of each (crates/agent/src/settings.rs):

- `keefast_AGENT_GROUP`: the Agent group's UUID. `keefast_DEFAULT_AGENT_POLICY`: `ask`, `allow` or `deny`; a value keefast doesn't know asks.
- `keefast_AGENT_PAIRING_<id>`: one Agent pairing as JSON (name, own subgroup, readable subgroups, create right, and the SHA-256 of its token or its OAuth client). The id is random and never reused, so a rename rewrites the value under the same key. JSON keys a later keefast adds are kept when this one rewrites it.
- `keefast_AGENT_REVOKED_PAIRING_<id>`: marks a pairing revoked, for good. The pairing's own item is left as it is, so a Merge with a copy of the Vault that still has the pairing can't bring it back.
- `keefast_AGENT_DECISION_<Entry UUID>_<pairing id>_<program:name | host:name>`: one Agent access decision, `allow` or `deny`, left empty once forgotten.
- `keefast_AGENT_HOSTS_<Entry UUID>`: an Entry's allowed hosts, as a JSON array, `[]` once emptied. One item per Entry rather than per host: the list is edited as a whole, and the newest list wins a Merge.
- `keefast_AGENT_REVEAL_<Entry UUID>`: an Entry's "Agents may reveal" mark, `true`, or `false` once taken off.

Agent access decisions are "on each Entry" as far as the user sees them, but they are not kept in the Entry's own custom data, as KeePassXC-Browser's Access decisions are. An Entry is Merged whole, newest version winning, so two Approvers remembering decisions on the same Entry at once would lose one of them to Entry history. One timed Vault-level item per decision keeps both, and remembering a decision doesn't add an Entry history version.

## Update 2026-11-17: Gateway pairings live there too

Agent pairings gain a kind, `agent` or `gateway` (ADR 0015). Gateway pairings are stored beside Agent pairings, with their token hash, for the same reason: one made on a desktop must reach the Headless host that serves the Vault. A pairing stored before kinds existed is an Agent pairing.

## Update 2026-12-16: Pairing scopes have items of their own

A pairing's Pairing scope (ADR 0016), the Group UUIDs it reaches besides its own subgroup, is a timed item of its own, `keefast_AGENT_SCOPE_<pairing id>`, rather than a key in the pairing's JSON, so that a scope changed on one copy of the Vault and the pairing's create right changed on another both survive a Merge. Emptying a scope leaves the item as an empty list, which a Merge keeps. A pairing stored with a list of the Agent group's subgroups and no scope item reaches those Groups while they are in the Agent group, as it always did, so existing pairings keep their reach. An older keefast ignores the scope item and reads that list, so when a scope is saved for a pairing that has one, the Groups the scope no longer holds leave the list too, and none are added: an older keefast never reaches more than the user left.

## Update 2026-12-16: a duplicated Entry starts without Access decisions

Duplicating an Entry copies its custom data, except the remembered Access decisions (`KeePassXC-Browser Settings`): a site allowed the original has not been allowed the copy, so the Companion extension asks again. Whether an Entry is hidden from the browser is a property of the Entry and is copied. Agent access decisions and other Agent settings are kept in the Vault by Entry UUID (see the update of 2026-11-17), so the copy, with a new UUID, has none either.

The Groups collapsed in the sidebar are a machine-local preference and live in the app config, by Group UUID, with the other window state.

## Update 2026-12-16: Renamed Pairings and Entries hidden from browsers

A Pairing can be renamed. The Companion extension keeps saying who it is by the name it was paired with, so the new name is a label, kept beside the Pairing in the Vault's custom data (`keefast_PAIRING_LABEL_<name>`): the extension keeps working, and the Pairing keeps its key, when it was made and when it was last used. Names and labels stay unique within a Vault. KeePassXC shows the name it was paired with.

An Entry can be hidden from browsers in keefast, as KeePassXC's `BrowserHideEntry` custom data has it. Showing it again writes `false` rather than removing the item, as a Merge never removes custom data. Hiding an Entry takes back a login a page was given from it.

## Update 2026-12-17: a change to a timed setting wins over the value it replaced

A Merge keeps whichever copy of a Vault custom data item has the later `LastModificationTime`, so an item stamped with the changing machine's clock lost to the value it replaced whenever that clock was behind the one that wrote the value: a Standing approval removed on a laptop came back from a Headless host whose copy had it, because the desktop that granted it had a clock running fast. A change is now timed with the later of the clock's time and the previous time plus one second, so it always wins a Merge against the value it replaced. The rule covers every Vault custom data item, an item emptied to undo a setting included (tag colours, Pairings and their labels, the Browser group, the Default access policy, every Agent setting), a revoked Pairing's record, which is timed after the Pairing it revokes, a Pairing made again after its key was revoked, which is timed after the revocation, and the Vault's name and Recycle Bin setting (`DatabaseNameChanged`, `RecycleBinChanged`).

A time can run ahead of the clock that wrote it: by however far ahead the clock that wrote the replaced value was, plus a second for each further change made before this clock catches up. Two changes made on machines that never saw each other's value still go by their clocks. Two changes made after the same value by clocks behind it are timed alike; a Merge then keeps the lower value, as text, so both copies agree and an emptied item, which undoes a setting, wins. The items and times are as KDBX 4.1 has them, so other KeePass applications read and Merge them as before.
