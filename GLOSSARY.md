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

**Group**:
A folder-like container in a Vault that holds Entries and other Groups.
_Avoid_: Folder, category

**Recycle Bin**:
The Group that deleted Entries and Groups move to, when the Vault has it enabled, so a delete can be undone. Deleting from the Recycle Bin deletes for good.
_Avoid_: Trash, deleted items

**Smart list**:
A list in the sidebar of a Vault's Entries outside the Recycle Bin, picked by what they have rather than where they are: With TOTP, Recently modified (changed in the last 30 days, newest first) and Expired.
_Avoid_: Filter, saved search, view

**Tag colour**:
The colour a tag is drawn in. The user can choose one per Vault, kept in the Vault file's custom data; a tag without one gets a colour picked from its name.
_Avoid_: Label colour, tag style

**Storage provider**:
Where a Vault file lives: the local filesystem or a remote service such as Dropbox.
_Avoid_: Backend, remote, cloud

**Merge**:
Reconciling a Vault with a newer version of its Vault file that was changed elsewhere, so that no changes from either side are lost.
_Avoid_: Sync (sync is the overall process; merge is the reconciliation step)

**Local cache**:
The copy of a Dropbox Vault file kept on this machine, still encrypted, with the revision it was last synced at. It lets the Vault open offline, and holds saves made offline until they are uploaded.
_Avoid_: Offline copy, mirror

**Sync status**:
Where a Dropbox Vault stands with its Vault file in Dropbox: synced, syncing, offline or error.
_Avoid_: Connection state

### Browser integration

**Companion extension**:
The browser extension. It holds no secrets and gets credentials only from the running desktop app.
_Avoid_: Plugin, add-on

**Pairing**:
The trust relationship between one browser profile's Companion extension and one Vault, created by the user and stored in that Vault.
_Avoid_: Association, connection, link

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
The icon keefast keeps in the desktop's system tray (the notification area on Windows, a StatusNotifierItem on Linux) while Close to tray is on, so it runs with its window closed. Its menu shows keefast, locks all Vaults, or quits.
_Avoid_: System tray icon, status icon, menu bar

**Start on boot**:
keefast registered with the OS to start, hidden, when the user logs in: in the Tray when Close to tray is on and there is a Tray, else minimized. It never unlocks a Vault.
_Avoid_: Autostart, launch at login, run at startup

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
The trust relationship between one Agent and one Vault: a name, the Agent group subgroups it may read, whether it may create Entries, and how it proves itself (a token, or an OAuth client). Created by the user and stored in that Vault. A gateway such as Executor is one Agent pairing, however many agents sit behind it.
_Avoid_: Token, API key, connection, grant

**Gateway pairing**:
A pairing for another program's vault, such as agentes-chat's, that resolves values for its own agents and keeps them from its models. It reaches only a Headless host, through `/gateway/v1/` rather than MCP, and resolves any value in its subgroups without a prompt: the subgroups it was given are the approval. Made only by a person, never through OAuth. An Agent pairing and a Gateway pairing are the two kinds of pairing a Vault holds for Agents.
_Avoid_: Connector, integration, service account, source

**Resolve**:
What a Gateway pairing does with a value: keefast returns one field of one Entry to the gateway, logs it, and keeps nothing. Not a reveal: a reveal puts a value in a model's context, a resolve hands it to a gateway that promises not to.
_Avoid_: Fetch, get secret, reveal

**Agent group**:
The Group in a Vault whose Entries Agents may see. Each Agent pairing writes to a subgroup of its own, `Agent group/<pairing name>`, and may be given others to read. Entries outside it don't exist as far as Agents can tell.
_Avoid_: Agent folder, shared secrets

**Pairing scope**:
What one pairing, an Agent pairing or a Gateway pairing, can reach in a Vault: the Entries in its own subgroup of the Agent group and in the subgroups it reads, and in their subgroups, never in the Recycle Bin. It writes only to Entries directly in its own subgroup, which is known by the Group itself, not by its name or path, since two subgroups may share a name.
_Avoid_: Permissions, ACL, access list

**Agent access decision**:
The user's allow or deny answer to an Agent pairing using a specific Entry with a specific program or host, remembered on that Entry. Shells and interpreters are never remembered: they ask every time, as a reveal does.
_Avoid_: Permission, grant, scope

**Allowed hosts**:
The hosts an Entry's secrets may be sent to by `http_request`: host names, IP addresses, or `*.` and a domain for its subdomains. Empty until the user adds one, so a secret goes nowhere by default. A host named exactly is *allowed by name*, and only then may it be at a private, loopback or link-local address.
_Avoid_: Allow-list, whitelist, domains

**Agents may reveal**:
A mark on an Entry, set in its Agents section, that lets `reveal_secret` hand one of its values to an Agent, and so to the model behind it, for a secret that must be written somewhere. Each reveal asks the user and is never remembered; an unmarked Entry is never revealed.
_Avoid_: Exposable, readable, show secret

**Default agent policy**:
A per-Vault setting (ask, always allow or always deny) applied when an Entry has no Agent access decision for the request. Starts as ask.
_Avoid_: Global permission, auto-allow

**Secret reference**:
How an Agent names a value to use: an Entry's UUID or its path under the Agent group, and a field, such as `GitHub/token#password`. A path that matches two Entries is refused.
_Avoid_: Secret ID, handle, placeholder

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
