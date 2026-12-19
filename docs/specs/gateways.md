# Spec: Gateway pairings — keefast as a source for agentes-chat's vault

Decisions: [ADR 0015](../adr/0015-gateways-resolve-values-for-another-vault.md), with updates to [ADR 0004](../adr/0004-threat-model.md), [ADR 0005](../adr/0005-browser-settings-live-in-the-vault.md) and [ADR 0012](../adr/0012-agents-reach-secrets-through-mcp.md). Builds on the Agents spec, [agents.md](agents.md). Terms: Gateway pairing and Resolve in the Agents section of [GLOSSARY.md](../../GLOSSARY.md).

**Update 2026-12-16 ([ADR 0016](../adr/0016-a-pairing-can-reach-the-whole-vault-and-work-unattended-under-standing-approvals.md), [#217](https://github.com/arthur-er/keefast/issues/217)):** a Gateway pairing takes the same Pairing scope as an Agent pairing: its own subgroup plus any Groups of the Vault, up to the whole Vault, never the Recycle Bin. Where this spec says "subgroups" a pairing reads, read "Groups of its scope". `pairing add --gateway --read` takes Group paths from the root Group (`--whole-vault` for all of it), and `whoami`'s `subgroups` keeps its name but holds those Groups' paths from the root, `/` for the whole Vault.

**Update 2026-12-16 ([ADR 0016](../adr/0016-a-pairing-can-reach-the-whole-vault-and-work-unattended-under-standing-approvals.md), [#218](https://github.com/arthur-er/keefast/issues/218)):** a Group or an Entry marked **Hidden from Agents** is out of a Gateway pairing's scope as it is out of every pairing's. The list leaves it out, and its ETag is the one the list would have without it; a resolve or a change of it answers `not_found`, audited as for an Entry that doesn't exist; `whoami` names no hidden Group; and a Gateway whose own subgroup is hidden is `read_only`.

**Update 2026-12-18 ([ADR 0016](../adr/0016-a-pairing-can-reach-the-whole-vault-and-work-unattended-under-standing-approvals.md), [#222](https://github.com/arthur-er/keefast/issues/222)):** a resolve is decided by the one decision Agent pairings' uses share. Each Group of a Gateway pairing's scope, and its own subgroup, carries a **Standing approval** with no end date and no shells box, for as long as it is in the scope, so a resolve of anything the pairing reaches needs no prompt, whatever the Default agent policy, and is logged as decided by a Standing approval (`standing_approval`; a host before this logged `gateway_groups`). Nothing is stored for those approvals: taking a Group out of the scope, or revoking the pairing, takes its approval away at once and leaves nothing a Merge could bring back. The exception is an Entry marked **Always ask**: its resolve prompts the host's Approvers and waits for the answer, up to 45 seconds, less than the minute agentes-chat waits for keefast, so the refusal reaches the gateway before it gives up; the Approver's countdown shows the time really left. An allow returns the value the Entry holds once the user has answered, never remembered, so the next resolve asks again. Anything else is the new refusal `not_approved`, which the gateway tells apart from `not_found`, `not_writable` and `locked`, with a `reason`: `denied` (`403`), or, worth trying again later, `unanswered`, `no_approver` and `too_many_waiting` (`429`). No Approver online is answered at once if none is connected when the resolve asks; if the last one disconnects while it waits, the resolve waits out its 45 seconds and is `unanswered`, as a desktop that reconnects within them is shown the prompt again. At most 4 of one Gateway pairing's resolves wait at once: past that, a resolve that would ask is refused at once as `too_many_waiting`, logged, and shown to nobody, so a gateway can't flood the Approver with prompts or hold the host's threads. A gateway that hangs up while its resolve waits withdraws the prompt: every Approver is told to dismiss it, a late answer to it is refused as gone, and nothing is read. An allow after the host locked, or the pairing was revoked, while the user was asked answers `locked` or `unauthorized`, and one after the Entry left the pairing's reach meanwhile (hidden, moved, recycled, or its Group taken out of the scope) `not_found`, none with the value; the log records each as the user's allow that handed out nothing, at the time it happened. The host doesn't hold the Vault while it waits, so it keeps serving every other request. A reverse proxy in front of the host needs a read timeout longer than the 45 seconds: nginx's default `proxy_read_timeout`, 60 seconds, is; Caddy's `reverse_proxy` has none by default. An Entry Hidden from Agents or out of scope is `not_found` and never asked about, Always ask or not. Where this spec says a resolve needs no prompt, or puts prompts for Gateway pairings out of scope, read "except an Entry marked Always ask".

**Update 2026-12-18 ([ADR 0016](../adr/0016-a-pairing-can-reach-the-whole-vault-and-work-unattended-under-standing-approvals.md), [#223](https://github.com/arthur-er/keefast/issues/223)):** a Gateway pairing with the create right may also be let **write in its scope**, a per-pairing switch off by default, set in Vault settings → Gateways → the pairing's **Access…** and stored as one timed item, `keefast_AGENT_WRITE_IN_SCOPE_<pairing id>`, that reads as on only when it is exactly `true`; without the create right it does nothing. With it, `POST /logins` takes a `group` (a Group's path from the root Group, or its UUID; `/` is the root Group, for a Whole Vault pairing) and creates the login there, and `PATCH /logins/{ref}` changes any login the pairing reaches. A `group` the pairing doesn't reach, Hidden from Agents, in the Recycle Bin or not there answers `404 not_found` alike; a path two reached Groups share is `400 invalid_input`; with no `group` the login goes in the own subgroup as before. These writes are decided like resolves: the Groups of the pairing's scope stand as its Standing approval, so they run unattended and are logged as decided by `standing_approval`; a write to a login marked Always ask asks the user, as its resolve does, in the own subgroup too and whether or not the switch is on, logged as decided by `always_ask` (see the review update below). Writes to the own subgroup log no deciding rule. `whoami` gains `canWriteInScope`, true only with both the create right and the switch. Without the switch, everything is as before: a Group given to `POST /logins` that the pairing reaches but may not write is `not_writable`, and a login it reads outside its own subgroup is `not_writable`. A pairing without the create right is still `read_only`, whatever the switch. Every change goes through Entry history; nothing is deleted. Story 27 holds: `not_writable` still means this pairing may not write this Entry, and is never answered for an Entry the pairing can't see.

**Update 2026-12-18 ([#223](https://github.com/arthur-er/keefast/issues/223), review):** a Gateway's write that asks now asks, through the resolve's mechanism ([#222](https://github.com/arthur-er/keefast/issues/222)), instead of being refused as `not_writable`: the same 45-second wait, the same cap of 4 of the pairing's prompts waiting at once (resolves and writes together), a hang-up withdrawing the prompt, and `not_approved` with its `reason` unless the user allows it. A write asks for a login marked Always ask, and, outside the pairing's own subgroup, for a change that would push a version out of the login's history (its 10 versions or 6 MiB), whatever the Standing approval; its prompt says how many versions go, and plainly when the version it replaces can't be kept either, and is never remembered. The Vault is read again once the user answers: if the login's title or its Group's path is no longer what the prompt showed, or the change would by then push more out of its history, nothing is written (`changed`); a login hidden or gone meanwhile is `not_found`; any other edit the user made meanwhile stays in its history and the write goes ahead. With the switch, a pairing writes nowhere under the Agent group but its own subgroup (`not_writable`). `PATCH /logins/{ref}` sets only the username and the password, ignoring anything else in its body. A login's title, once trimmed, must be one line without characters that show as nothing or reorder text, of at most 512 characters, and a new login outside the own subgroup may not have a `/`, or a character that reads as one, in its title (it would read as a path to another Group; in the own subgroup it still may, as before), nor take a title that reads like one already in its Group (compared after compatibility normalisation and case folding, so case, spaces, fullwidth letters and accents written as one character or two don't tell titles apart; letters of other scripts that look alike do), both `invalid_input`; each field, the username of a `PATCH` included, is at most 64 KiB. Every write and every refusal is logged with the login, or what the gateway named when there is none, why, and the rule that decided it.

## Problem Statement

My agents in agentes-chat sign in to sites and call APIs with logins and keys from agentes-chat's Vault. It can read them from 1Password or Bitwarden, but my secrets live in KeePass. To give an agentes-chat agent a login today I copy it into agentes-chat, and then it lives in two places, changes in one, and goes stale in the other. keefast's Agents design doesn't help: agentes-chat's runner needs the value itself, to type it into a browser or put it in a command's environment, and keefast hands values to nobody without asking each time.

## Solution

agentes-chat connects to a keefast Headless host as one of its Vault sources, as it connects to 1Password. On keefast's side that connection is a **Gateway pairing**: a pairing made by a person, given some Agent group subgroups, that lists their Entries as agentes-chat items and **resolves** a value whenever agentes-chat uses one, without a prompt. Every resolve is logged, with whom agentes-chat said it was for. Logins agentes-chat's agents make land in the pairing's own subgroup, in the KeePass Vault.

agentes-chat keeps its own rules: which of its agents and people may use an item, and that a value goes to its runner sealed and never to the model.

## User Stories

### Pairing a gateway

1. As an operator, I want to create a Gateway pairing with `keefast-agent pairing add --gateway <name>`, so that I can connect agentes-chat to a Headless host from ssh.
2. As a user, I want to create a Gateway pairing in the desktop app's Vault settings, so that I can do it without a terminal.
3. As a user, I want to choose which Agent group subgroups a Gateway pairing reads, so that agentes-chat gets only the secrets I put there.
4. As a user, I want to decide whether a Gateway pairing may create and change logins, so that a read-only connection stays read-only.
5. As a user, I want the Gateway pairing's token shown once and stored only as a hash, as for Agent pairings, so that the Vault file never holds a working token.
6. As a user, I want a Gateway pairing's token refused at the MCP endpoint, and an Agent pairing's at the gateway API, so that no model can be handed a tool that returns a value.
7. As a user, I want the OAuth flow never to produce a Gateway pairing, so that a gateway is always something I made by hand.
8. As a user, I want to revoke a Gateway pairing and have it stop at once, so that a leaked token is cut off.
9. As a user, I want Gateway pairings listed apart from Agent pairings, with what they read and whether they write, so that I can see what each connection reaches.

### Listing

10. As agentes-chat, I want to check a token and learn the Vault's name, the pairing's subgroups and whether it may write, so that the connection shows what it reads.
11. As agentes-chat, I want the Entries in my subgroups as logins and keys, never with a value, so that I can index them.
12. As a user, I want an Entry with an `https` URL and a password to become a login, with its `KP2A_URL*` URLs as further websites, so that one Entry fills every address of a site.
13. As a user, I want `http` URLs left out of a login's websites, so that a password is never typed into a page that isn't encrypted.
14. As a user, I want an Entry tagged `key`, or with no URL and an `UPPER_SNAKE` title, to become a key named by its title, so that my API keys reach agentes-chat's commands by name.
15. As a user, I want Entries that are neither, and every Entry's notes and custom fields, left out, so that agentes-chat sees only what it can use.
16. As agentes-chat, I want each item's ref to be its Entry's UUID, so that renaming or moving it keeps its history and access in agentes-chat.
17. As agentes-chat, I want a list to answer "not modified" when the Vault hasn't changed, so that polling every few minutes costs almost nothing.

### Resolving

18. As agentes-chat, I want to resolve the password of a login or the value of a key by its ref, so that my runner can type it or put it in a command.
19. As a user, I want a resolve to need no prompt for Entries in the pairing's subgroups, so that agentes-chat's routines work when I'm asleep.
20. As a user, I want every resolve logged with the Entry, the pairing, and the agent, person and run agentes-chat named, so that I can see what was used for whom.
21. As a user, I want the log to mark what agentes-chat said about who it was for as unverified, so that I don't mistake it for keefast's own knowledge.
22. As agentes-chat, I want a clear "not found" for an Entry gone from my subgroups, so that I mark its item missing.

### Writing

23. As agentes-chat, I want to create a login with a password I supply in the pairing's own subgroup, so that logins my agents make are kept in KeePass.
24. As agentes-chat, I want the new login returned as the list would show it, so that it is indexed at once.
25. As agentes-chat, I want to change the username or password of a login in the pairing's own subgroup, so that a password my agent changed on a site is changed in KeePass too.
26. As a user, I want each change kept in Entry history, so that I can see and undo it.
27. As agentes-chat, I want a change to an Entry outside my own subgroup refused as *not writable*, and a pairing without the right to write refused as *read only*, so that I keep the new password myself in the first case and stop trying in the second.
28. As a user, I want a gateway never to delete anything, so that a misbehaving gateway can't destroy my secrets.

### When things go wrong

29. As agentes-chat, I want every call to answer "locked" while the Headless host is locked, so that I tell people to unlock it rather than reporting keefast as broken.
30. As agentes-chat, I want errors as a code and keefast's own message, never a value, so that nothing secret ends up in my logs.
31. As an operator, I want the docs to recommend a Vault kept for Agents, with a subgroup kept for agentes-chat, unlocked unattended from a Key file by the NixOS module, and to say what that gives up, so that agentes-chat keeps working after a reboot and I know the risk.
32. As an operator running agentes-chat and keefast on the same server or tailnet, I want to list keefast's host in agentes-chat's `VAULT_KEEFAST_PRIVATE_HOSTS`, so that agentes-chat may reach it at a private address that its guard refuses for anything a workspace member types.

## Implementation Decisions

- **Pairing kind.** Agent pairings in the Vault's custom data gain `kind`: `agent` (the default, so pairings stored before this read as Agent pairings) or `gateway`. A Gateway pairing has the same name, readable subgroups, own subgroup, create right and token hash. It has no OAuth client, and Agent access decisions don't apply to it.
- **`GatewaySession`**, in the `agent` crate beside `AgentSession`, built for one Gateway pairing over a `Workspace`, with the same audit sink and clock. It handles `whoami`, `list`, `resolve`, `create_login` and `update_login`. Visibility (the Agent group, the pairing's subgroups, notes never exposed) is shared with `AgentSession`, not duplicated.
- **The Entry mapping** is a pure function from an Entry to an optional gateway item, in the `agent` crate:
  - **login**: an `https` URL and a non-empty password. Its websites are the URL and every `KP2A_URL*` field that is `https`, each `{ url, match: "exact" }`. Its username is the Entry's. An Entry tagged `login` (case-insensitive) with a non-empty password is a login too, with only its `https` websites, possibly none: that is what `POST /logins` without a `website` makes, so the login it answers is the one the next list shows.
  - **key**: a non-empty password, and tagged `key` (case-insensitive) or no URL, with a title matching `^[A-Z][A-Z0-9_]*$`. `keyName` is the title, which must match that pattern; a `key`-tagged Entry whose title doesn't is left out.
  - A login takes precedence over a key when both match. An Entry with a blank title is left out: agentes-chat drops it.
  - Every item has `ref` (the UUID, hyphenated lower case), `kind`, `title`, and `updatedAt` (the Entry's modification time, ISO 8601). A login has `username` and `websites`; a key has `keyName`. Nothing else.
- **The API**, served by `keefast-agent serve` under `/gateway/v1/`, JSON in and out, with `Authorization: Bearer <token>`:
  - `GET /whoami` → `{ vault, pairing, subgroups, canWrite, canWriteInScope }`.
  - `GET /items` → `{ items: [...] }`, with an `ETag` from the Vault's revision. `If-None-Match` with the current one answers `304`.
  - `POST /items/{ref}/resolve` with `{ field: "password" | "key", for?: { agent?, person?, run? } }` → `{ value }`. Both fields read the Entry's password. `for` is free text, length-capped, logged as the gateway's unverified claim.
  - `POST /logins` with `{ title, username?, password, website?, notes?, group?, for? }` → `201` and the item. Created in `Agent group/<pairing name>`, or, for a pairing that writes in its scope, in `group` (#223). A `website` must be `https`; without one, the Entry is tagged `login`.
  - `PATCH /logins/{ref}` with `{ username?, password?, for? }` → the item. Only Entries in the pairing's own subgroup, or any it reaches for a pairing that writes in its scope (#223). The change goes through Entry history.
- **Errors** are `{ code, message }`, the message keefast's own and never containing a value; `not_approved` adds `reason`, for the gateway to act on rather than the message:

  | Status | `code` | When |
  |---|---|---|
  | 400 | `invalid_input` | A malformed body, an `http` website, a missing password |
  | 401 | `unauthorized` | No token, an unknown or revoked one, or an Agent pairing's |
  | 403 | `read_only` | A write by a pairing without the create right |
  | 403 | `not_writable` | A change to an Entry outside the pairing's own subgroup, or a login created in a Group it reads, by a pairing that doesn't write in its scope; with the switch, a write anywhere under the Agent group but the pairing's own subgroup (#223) |
  | 403 | `not_approved`, `reason: "denied"` | A resolve of an Entry marked Always ask, or a write that asks (#223), that its user denied (update 2026-12-18). `reason: "withdrawn"`, a resolve or write whose gateway hung up while it waited, is answered to nobody |
  | 429 | `not_approved`, `reason: "unanswered"`, `"no_approver"`, `"too_many_waiting"` or `"changed"` | A resolve of an Entry marked Always ask, or a write that asks, that nobody answered within 45 seconds, that had no Approver online to ask, or that would have been the fifth of the pairing's resolves and writes waiting at once; `changed`, for a write only: the user allowed it, but by then the login's title or its Group's path was no longer what the prompt showed, another login had taken its place, or the change would push more out of its history than the prompt said, and nothing was written. Each may work later |
  | 404 | `not_found` | An Entry gone, or outside the pairing's subgroups; a `group` it doesn't reach (#223) |
  | 423 | `locked` | The Headless host is locked |

- **Routing by kind.** `serve`'s token check returns the pairing and its kind. `/mcp` and the `run` and `store` endpoints refuse a Gateway pairing's token, and `/gateway/v1/` refuses an Agent pairing's, both as `401` with no hint that the token is valid elsewhere.
- **Audit.** Each call is a record, as for Agents: time, pairing, kind, Entry, action (`list`, `resolve`, `create_login`, `update_login`), outcome, and the `for` claim under a field named so that nobody reads it as verified (`claimed_for`). A list is one record, not one per Entry.
- **Pairing commands.** `keefast-agent pairing add --gateway <name> [--read <subgroup>...] [--write]` prints the token once. `pairing list` shows the kind. The desktop app's Vault settings → Agents lists Gateway pairings in their own section, with the same create flow and a Gateway toggle.
- **Docs.** A page on connecting agentes-chat: making the Vault and subgroup, the pairing, unattended unlock and what it gives up, and the URL and token agentes-chat's connect form asks for.

### The agentes-chat side

It lives in agentes-chat (`arthur-forks/agentes-chat`), not here, and is listed so the two sides agree:

- A Vault source module, registered through `AgentesModule.adapters()` → `vaultSources`, kind `keefast`, implementing `VaultSource`. `connect` asks for the host's URL and the token, calls `whoami`, and labels the connection with the Vault and subgroups. `list`, `reveal`, `createLogin` and `updateLogin` are thin calls to the API above. Requests go through agentes-chat's guarded fetch (`publicHttpsFetch`, public HTTPS addresses only), except to hosts its server's operator lists in `VAULT_KEEFAST_PRIVATE_HOSTS`, which may resolve to loopback, private or tailnet addresses. Workspace members can't widen that list: only whoever runs agentes-chat's server sets it.
- Codes map onto `VaultSourceError`: `unauthorized` → `auth_failed`, `locked` → `unreachable` (in agentes-chat `locked` means a wrong master password and stops syncing until someone reconnects, while `unreachable` retries by itself; the message still says keefast is locked and how to unlock it), `not_found` → `not_found`, `read_only` → `read_only`, `not_writable` → `not_writable`, `invalid_input` → `invalid_input`, and anything unreachable → `unreachable`.
- `not_approved` (update 2026-12-18) refuses one use of one item, not the connection: the item is still there and the next resolve asks again. agentes-chat should map it by its `reason`: `denied` says keefast's user turned that use down; `unanswered` that nobody answered in time, worth asking again once they can; `no_approver` that keefast's user must open keefast on their desktop first; `too_many_waiting` that other resolves already wait for them. Each keeps the item and the connection as they are. Today's client (`packages/vault-keefast/src/source.ts`) doesn't know the code: it answers a `403` it doesn't know as `auth_failed`, "didn't accept this token. It may have been revoked: make a new Gateway pairing and connect again", which is what a `denied` reads as until it changes, and a `429` as `rate_limited`, "keefast asked us to wait before trying again", which `unanswered`, `no_approver` and `too_many_waiting` read as. Only the agent sees either, as the resolve's error; neither breaks the connection. Its deadline, 60 seconds per request (`TIMEOUT_MS`) and per source call (the engine's `VAULT_SOURCE_DEADLINE_MS`), is longer than keefast's 45-second wait, so the refusal arrives first; a proxy between them must not cut in sooner.
- One engine change: a `not_writable` code, which, unlike `read_only`, doesn't mark the whole connection read-only. On it, agentes-chat keeps the new password in its own Vault and tells the agent the keefast Entry still has the old one, as it does for a source without `updateLogin`.
- A failed list leaves the indexed items in place, and the next sync, every 10 minutes, picks up again once the host is unlocked.

## Testing Decisions

- **Good tests drive external behaviour**, as in the Agents spec: through the highest seam, asserting on what the gateway, the user or the log would see.
- **The Entry mapping** is tested as the pure function it is, with an Entry per rule: https and http URLs, `KP2A_URL*` fields, the `key` tag, `UPPER_SNAKE` titles, a `key`-tagged Entry with a bad title, an Entry matching both, an Entry matching neither, and notes and custom fields never appearing.
- **`GatewaySession`** is the main seam, with the same fakes as `AgentSession` (`FakeStorage`, `FakeClock`, an in-memory audit sink). It covers:
  - visibility limited to the pairing's subgroups, and notes never exposed;
  - resolve needing no decision and never consulting the Default agent policy;
  - create only in the own subgroup, change only there, `not_writable` elsewhere, `read_only` without the right;
  - Entry history recording a change;
  - a locked Vault;
  - audit records, with the `for` claim recorded as claimed, and a test that no value appears in any record;
  - the pairing kind surviving a save and a Merge, and a pairing without a kind reading as an Agent pairing.

  Prior art: the `AgentSession` tests.
- **`serve` in-process on loopback** with a plain HTTP client covers: tokens refused across kinds both ways, the `ETag` and `304`, `423` while locked, and each error's status and code. Prior art: the Agents spec's seam 2.
- **agentes-chat's side** runs agentes-chat's shared Vault source contract test against a fake keefast that speaks the API above.

## Out of Scope

- Gateway pairings on the desktop app, through its socket or agentes-chat's runner.
- Custom protected fields as keys of their own (`uuid#field`).
- Contacts, attachments, notes and TOTP seeds.
- Prompts or Agent access decisions for Gateway pairings.
- Verifying who a gateway says a resolve is for.
- Deleting or archiving anything through a gateway, and changing Entries outside the pairing's own subgroup.
- Gateways other than agentes-chat. The API is general, but nothing else is designed for or tested.

## Further Notes

- **Depends on** the Headless host (#153) and HTTP with bearer pairings (#155). The deployment the docs recommend uses the NixOS module (#154). Not Approvers (#157), OAuth (#158), or anything after them.
- **Design reference**: agentes-chat's ADR 0144, §3 (sources) and §9 (sources may write), and its `VaultSource` port, `packages/adapters/src/vault/source.ts`.
