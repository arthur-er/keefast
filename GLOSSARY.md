# keefast

A fast, native password manager for KeePass (KDBX) vaults, with a companion browser extension.

## Language

### Vaults

**Vault**:
An opened, decrypted collection of Groups and Entries that the user is working with. Several Vaults can be open at once.
_Avoid_: Database, file, store

**Locked Vault**:
A Vault that is still open but whose decrypted contents have been dropped, until it is unlocked again with its key. Neither the app nor the browser can see into it.
_Avoid_: Closed Vault, sleeping Vault

**Close Vault**:
Forgetting an open Vault: locked or unlocked, it leaves the sidebar and its Vault file goes back to the recent list. A Vault with unsaved changes asks first, as locking does.
_Avoid_: Remove Vault, unmount

**Remembered Key file**:
The path of the Key file that last unlocked a Vault file, kept in the app config and offered the next time it is unlocked. Never its contents.
_Avoid_: Saved key, cached Key file

**Vault file**:
The encrypted KDBX file that a Vault is read from and saved to, wherever it is stored.
_Avoid_: Database file, kdbx

**Key file**:
A file whose contents unlock a Vault file, alone or together with the master password, in any of the formats KeePass clients use.
_Avoid_: Keyfile, key, token

**Master key**:
What unlocks a Vault file: its master password, its Key file, or both together. Changing it re-encrypts the Vault file on the next save.
_Avoid_: Credentials, passphrase

**Entry**:
A single stored credential or secret record inside a Vault (title, username, password, URL, notes, custom fields, attachments, history).
_Avoid_: Item, record, login

**Attachment**:
A file kept with an Entry, such as recovery codes or a key file. Its contents live once in the Vault file's binary pool, shared by every Entry and history version that has it.
_Avoid_: Binary, file (for the stored copy)

**Staged attachment**:
A file added to a new Entry before it is saved. keefast holds it on this machine until the Entry is saved, then attaches it, or drops it if the Entry is discarded.
_Avoid_: Pending upload, draft file

**Group**:
A folder-like container in a Vault that holds Entries and other Groups.
_Avoid_: Folder, category

**Recycle Bin**:
The Group that deleted Entries and Groups move to, when the Vault has it enabled, so a delete can be undone. Deleting from the Recycle Bin deletes for good, and emptying it deletes everything in it for good.
_Avoid_: Trash, deleted items

**Restore**:
Moving an Entry out of the Recycle Bin, back to the Group it was deleted from, or to the Vault's top Group when that Group is gone. Undo after a delete restores.
_Avoid_: Undelete, recover

**Smart list**:
A list in the sidebar of a Vault's Entries outside the Recycle Bin, picked by what they have rather than where they are: With TOTP, Recently modified (changed in the last 30 days, newest first) and Expired.
_Avoid_: Filter, saved search, view

**Password health**:
A Vault's check of its Entries outside the Recycle Bin, shown on a page of its own: the passwords two or more Entries share, weak ones, Entries with a username but no password, Entries expired or expiring within 30 days, and Cards their Plugin says have expired or expire soon. Worked out on this machine and never sent anywhere; the UI learns which Entries, never their passwords.
_Avoid_: Security audit, watchtower, password report

**Search operator**:
A word in the Entry list's search that says where to look or what to keep rather than what to find: `tag:`, `url:`, `user:` and `group:` look in one place, `has:totp` and `has:attachment` keep the Entries with one, `is:expired` the expired ones, a leading `-` drops the Entries matching the word, and quotes keep words together. Never matches a protected value.
_Avoid_: Filter, query syntax

**Large Type**:
A password shown across the window, every character in its own numbered cell and coloured by kind, to read across a room or type onto another device. Shows only when asked for, and closes on Escape, when the window loses focus or when the Vault locks.
_Avoid_: Big password, zoom

**Tag colour**:
The colour a tag is drawn in. The user can choose one per Vault, kept in the Vault file's custom data; a tag without one gets a colour picked from its name.
_Avoid_: Label colour, tag style

**Storage provider**:
Where a Vault file lives: the local filesystem or a remote service such as Dropbox.
_Avoid_: Backend, remote, cloud

**Merge**:
Reconciling a Vault with a newer version of its Vault file that was changed elsewhere, so that no changes from either side are lost. The user can also Merge another Vault file into a Vault by hand, such as a backup: that file is only read.
_Avoid_: Sync (sync is the overall process; merge is the reconciliation step)

**Encrypted copy**:
A Vault file saved from a Vault, or from one Group of it, to a file the user picks, encrypted with the Vault's Master key. The Vault keeps its own Vault file; a Group's copy holds that Group and nothing else of the Vault.
_Avoid_: Backup file, snapshot, export

**Unencrypted export**:
A Vault's Entries written in the clear, as a CSV in Bitwarden's layout or as a printable emergency sheet, only after the user accepts a warning that anyone who reads the file reads every password in it.
_Avoid_: Plain export, dump, backup

**Import**:
Adding to a Group of a Vault the credentials another password manager or a browser exported (a CSV, JSON, 1PUX or KeePass XML file), after showing how many Entries it will add. keefast reads the file, and its passwords never reach the window; rows it can't read are counted and reported.
_Avoid_: Migrate, restore (a Vault file is Merged, not imported)

**Local cache**:
The copy of a Dropbox Vault file kept on this machine, still encrypted, with the revision it was last synced at. It lets the Vault open offline, and holds saves made offline until they are uploaded.
_Avoid_: Offline copy, mirror

**Sync status**:
Where a Dropbox Vault stands with its Vault file in Dropbox: synced, syncing, offline or error.
_Avoid_: Connection state

**Save trouble**:
Why a Vault's last save or sync didn't go through, in keefast's own words for the kind of failure, such as "Dropbox no longer lets keefast in". It never carries a provider's message. It clears once a save or sync goes through.
_Avoid_: Sync error message, error detail

### Browser integration

**Companion extension**:
The browser extension. It holds no secrets and gets credentials only from the running desktop app.
_Avoid_: Plugin, add-on

**Pairing**:
The trust relationship between one browser profile's Companion extension and one Vault, created by the user and stored in that Vault.
_Avoid_: Association, connection, link

**Hidden from browsers**:
A mark on an Entry, or on a Group for everything in it, that keeps it from ever being offered to a site or picked in the browser's Command palette: KeePassXC's `BrowserHideEntry`.
_Avoid_: Excluded, browser-disabled

**Access decision**:
The user's allow or deny answer to a site asking for a specific Entry, remembered on that Entry. It always overrides the Vault's Default access policy.
_Avoid_: Permission, consent, grant

**Default access policy**:
A per-Vault setting (ask, always allow, or always deny) applied when an Entry has no Access decision for the requesting site.
_Avoid_: Global permission, auto-allow

**Browser group**:
The Group in each Vault where sign-ins captured by the Companion extension are saved as Entries by default.
_Avoid_: Inbox, new logins folder

**Field icon**:
keefast's icon in a page's sign-in, 2FA, new password and payment fields, shown by the Companion extension once the user turns it on. Clicking it fills the site's only Entry or its Main Entry, or opens the Command palette; Shift+click, and any click in a payment field, always opens the Command palette.
_Avoid_: Autofill button, inline menu

**Command palette** (browser):
The palette the Companion extension opens over a page to pick an Entry to fill, the site's or any found by searching the paired Vaults, to fill a generated password, or to pick an Entry with a Card to fill a payment form. Not the desktop app's command palette.
_Avoid_: Inline menu, overlay

**Main Entry**:
The Entry the Companion extension fills for a site that has several, when its Field icon is clicked or the shortcut pressed, instead of opening the Command palette: the first one the user picks there, or the one they pin. Remembered by the extension on this machine only, as the Entry's UUID for the site's origin, and filled only while keefast still gives the site that Entry. Never a Card.
_Avoid_: Default login, primary account, favourite

### The desktop app

**Tray**:
The icon keefast keeps in the desktop's system tray (the notification area on Windows, a StatusNotifierItem on Linux) while Close to tray is on, so it runs with its window closed. It says how many Vaults are unlocked and locked and how many requests wait, never their names, and is greyed while none is unlocked. Its menu shows keefast, locks all Vaults, clears the clipboard while keefast still has something there to clear, or quits.
_Avoid_: System tray icon, status icon, menu bar

**Start on boot**:
keefast registered with the OS to start, hidden, when the user logs in: in the Tray when Close to tray is on and there is a Tray, else minimized. It never unlocks a Vault.
_Avoid_: Autostart, launch at login, run at startup

**Global shortcut**:
Keys that run something in keefast from any app, even with its window hidden in the Tray: Show / hide keefast, and Lock all Vaults. Off until the user turns one on in General Settings. Registered with the OS on Windows, macOS and X11, and asked of the desktop portal on Wayland, where the desktop decides the keys. Never unlocks a Vault, and never has the keys of keefast's own shortcuts, which work only in its window.
_Avoid_: Hotkey, system shortcut, global hotkey

**Update**:
A newer keefast release, offered to the user once keefast finds it in GitHub's latest published release and installed only when they say so. It is signed with keefast's update key; the AppImage and the Windows installer's install update themselves and restart, other installs are pointed at the release's page. keefast checks for one daily only once the user has agreed to it.
_Avoid_: Upgrade, auto-update, patch

### Plugins

**Plugin**:
A package of code from keefast or a third party that teaches the desktop app a kind of data kept on Entries, such as payment cards, installed by the user. Not a KeePass2 plugin and not the Companion extension.
_Avoid_: Extension, add-on, module

**Plugin capability**:
Something a Plugin may do, granted by the user when installing it: the fields it owns, revealing protected values, copying, filling in the browser. A Plugin can do nothing it wasn't granted.
_Avoid_: Permission, grant, scope

**Owned field**:
A custom field a Plugin declared as its own. It is still an ordinary custom field in the Vault file, shown as one when the Plugin is missing.
_Avoid_: Plugin field, plugin data

**Card**:
Payment card details kept on an Entry by the Card Plugin, beside anything else the Entry holds: number, cardholder, expiry, CVV and PIN.
_Avoid_: Credit card, payment method

### Agents

**Agent**:
An AI agent, or a gateway relaying for several, that reaches a Vault's secrets through keefast's MCP server or the `keefast-agent` command line. keefast knows it only by its Agent pairing.
_Avoid_: Client, bot, integration, AI

**Agent pairing**:
The trust relationship between one Agent and one Vault: a name, the Groups it may read, whether it may create Entries, whether it may write anywhere in its scope or only in its own subgroup, and how it proves itself (a token, or an OAuth client). Created by the user and stored in that Vault. A gateway such as Executor is one Agent pairing, however many agents sit behind it. Connect makes one for an AI tool. When a Merge leaves two live pairings made with one own subgroup, the later one **needs a new subgroup**: it reaches nothing in that Group until the user renames it into one in Vault settings → Agents. When it leaves two with one name, the later one **needs a new name**, and keeps its access.
_Avoid_: Token, API key, connection, grant

**Connect**:
Pairing an AI tool, such as Claude Code or Codex, with a Vault and writing keefast into the tool's MCP config, in one step, from Vault settings → Agents or with `keefast-agent connect`. It makes an Agent pairing named after the tool, with the Pairing scope the user chose (its own subgroup by default), Unattended if they said so; it is not a new kind of pairing. Disconnect revokes that pairing and takes keefast out of the config. A tool whose config keefast can't write is paired all the same, and given the config to add by hand.
_Avoid_: Install, integrate, link, set up, add an MCP server

**Gateway pairing**:
A pairing for another program's vault, such as agentes-chat's, that resolves values for its own agents and keeps them from its models. It reaches only a Headless host, through `/gateway/v1/` rather than MCP, and every Group it was given carries a Standing approval, so it resolves their values without a prompt, except an Entry marked Always ask. Made only by a person, never through OAuth. An Agent pairing and a Gateway pairing are the two kinds of pairing a Vault holds for Agents.
_Avoid_: Connector, integration, service account, source

**Resolve**:
What a Gateway pairing does with a value: keefast returns one field of one Entry to the gateway, logs it, and keeps nothing. Not a reveal: a reveal puts a value in a model's context, a resolve hands it to a gateway that promises not to.
_Avoid_: Fetch, get secret, reveal

**Agent group**:
The Group in a Vault that holds each pairing's own subgroup, `Agent group/<pairing name>`, where that pairing's Entries are written. It doesn't decide what Agents may see: the Pairing scope does.
_Avoid_: Agent folder, shared secrets

**Pairing scope**:
What one pairing, an Agent pairing or a Gateway pairing, can reach in a Vault: the Entries in its own subgroup of the Agent group and in the Groups it was given, anywhere in the Vault and up to the whole Vault, and in their subgroups, never in the Recycle Bin and never Hidden from Agents. Entries outside it don't exist as far as that pairing can tell. It writes to Entries directly in its own subgroup, and elsewhere in its scope only when its pairing may write in its scope, and then nowhere under the Agent group but its own subgroup. Its own subgroup is known by the Group itself, not by its name or path, since two subgroups may share a name.
_Avoid_: Permissions, ACL, access list

**Hidden from Agents**:
A mark on a Group or an Entry that keeps it, and everything in it, out of every pairing's reach, whatever its Pairing scope says. It is how a user who gives a pairing the whole Vault keeps some of it back.
_Avoid_: Excluded, private, secret Group

**Agent access decision**:
The user's allow or deny answer to an Agent pairing using a specific Entry with a specific program or host, remembered on that Entry. Shells and interpreters are never remembered: they ask every time, as a reveal does, unless a Standing approval covers them.
_Avoid_: Permission, grant, scope

**Allowed hosts**:
The hosts an Entry's secrets may be sent to by `http_request`: host names, IP addresses, or `*.` and a domain for its subdomains. Empty until the user adds one, so a secret goes nowhere by default. A host named exactly is *allowed by name*, and only then may it be at a private, loopback or link-local address.
_Avoid_: Allow-list, whitelist, domains

**Standing approval**:
A pairing's approval to use the Entries in one Group of its Pairing scope, and in its subgroups, without asking. An Agent pairing's is given by the user ahead of time and lasts until they remove it or until a date they chose; a Gateway pairing's isn't given or stored, as every Group of its scope, and its own subgroup, carries one for as long as it is in the scope, with no end date. It covers only uses and writes that keep the value from the model, never a reveal, and covers shells and interpreters only when the user said so. A remembered Agent access decision for the Entry, or Always ask, wins over it. A pairing with one in force is Unattended there.
_Avoid_: Auto-allow, trusted subgroup, pre-authorization

**Unattended**:
What an Agent pairing is in the Groups where it has a Standing approval in force: its uses there aren't asked about, except of an Entry marked Always ask. It is the switch in Connect that gives that approval, and what the pairing's row in Vault settings says; it is a way of saying the pairing has a Standing approval, not a setting or a state of its own.
_Avoid_: Always allow, auto-allow, trusted, autonomous

**Handle**:
What an Agent gets for a value the user typed into a prompt for one use, in place of a value the Vault doesn't hold. It stands for that value in one `run`, once, within 10 minutes, for the same pairing at the same host. The value is never kept in the Vault.
_Avoid_: Token, secret ref, placeholder

**Always ask**:
A mark on an Entry, set in its Agents section, that makes every use of it, and every write to it, by any pairing ask the user, whatever a Standing approval or an Agent access decision would allow, even in the pairing's own subgroup. With no Approver online, such a use or write is denied.
_Avoid_: Protected, sensitive, locked Entry

**Agents may reveal**:
A mark on an Entry, set in its Agents section, that lets `reveal_secret` hand one of its values to an Agent, and so to the model behind it, for a secret that must be written somewhere. Each reveal asks the user and is never remembered; an unmarked Entry is never revealed.
_Avoid_: Exposable, readable, show secret

**Default agent policy**:
A per-Vault setting, ask or always deny, applied when nothing else answers a request: no Always ask, Agent access decision or Standing approval. Starts as ask. It never allows: a pairing is Unattended only under a Standing approval.
_Avoid_: Global permission, auto-allow

**Secret reference**:
How an Agent names a value to use: an Entry's UUID or its path from the Vault's root group, and a field, such as `Dev/GitHub/token#password`. A path that matches two Entries is refused.
_Avoid_: Secret ID, placeholder (a Handle is not a Secret reference)

**Headless host**:
`keefast-agent serve`: keefast with no window, keeping one Vault unlocked on a server and serving it to Agents over HTTP. Someone has to unlock it after it starts.
_Avoid_: Daemon, server mode, agent server

**In-app host**:
The desktop app serving its unlocked Vaults to Agents on the same machine, which reach it through `keefast-agent mcp`, `run` and `store` over a socket or pipe only the user can open. Its prompts show in the app, as from "this computer", and each Vault's log is that Vault's Activity.
_Avoid_: Local server, desktop server

**Approver**:
A desktop keefast paired with a Headless host, which shows that host's approval prompts and its activity. With no Approver online, a request that would ask is denied. The desktop lists the hosts it approves for under Settings → Agent hosts.
_Avoid_: Admin, controller, remote UI

_Note_: the Headless host's **admin socket** (`keefast-agent pairing …`, `--admin-group`, `KEEFAST_AGENT_ADMIN_SOCKET`, `services.keefast-agent.adminGroup`) is not an Approver. It is a local Unix socket for the host's operator, who unlocks the Vault and makes pairings from a shell on the server; an Approver is a desktop keefast that answers prompts over HTTPS. "Admin" stays wrong for an Approver, and is fine for the socket.
