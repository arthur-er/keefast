# Spec: Agents — keefast as an MCP vault for agent secrets

Decisions: [ADR 0012](../adr/0012-agents-reach-secrets-through-mcp.md), with updates to [ADR 0004](../adr/0004-threat-model.md) and [ADR 0005](../adr/0005-browser-settings-live-in-the-vault.md). Terms: the Agents section of [GLOSSARY.md](../../GLOSSARY.md). Tracking issue: [#152](https://github.com/arthur-er/keefast/issues/152). Gateway pairings, for vaults like agentes-chat's that resolve values: [ADR 0015](../adr/0015-gateways-resolve-values-for-another-vault.md) and [gateways.md](gateways.md).

**Update 2026-12-16 ([ADR 0016](../adr/0016-a-pairing-can-reach-the-whole-vault-and-work-unattended-under-standing-approvals.md), [#217](https://github.com/arthur-er/keefast/issues/217)):** a pairing's **Pairing scope** is now its own subgroup of the Agent group plus any Groups of the Vault, up to the whole Vault (the root Group), never the Recycle Bin. The Agent group only holds the own subgroups; it no longer bounds what a pairing sees. Secret reference paths start at the Vault's root Group, with no fallback for paths relative to the Agent group. Where this spec says otherwise below, the update wins.

**Update 2026-12-16 ([ADR 0016](../adr/0016-a-pairing-can-reach-the-whole-vault-and-work-unattended-under-standing-approvals.md), [#218](https://github.com/arthur-er/keefast/issues/218)):** a Group or an Entry marked **Hidden from Agents** is out of every pairing's Pairing scope, Agent and Gateway, present and future, whatever the scope says; a Group so marked takes its subgroups and their Entries with it, at any depth. An Agent is told of a hidden Entry exactly what it is told of one that doesn't exist: `list_secrets` leaves it out, a Secret reference to it by path or UUID is unknown, it makes no path ambiguous, and the audit log records the same. Nothing a pairing writes changes it: a `store` or `create_entry` naming its path in the pairing's own subgroup creates a new Entry beside it, and a pairing whose own subgroup is hidden creates nothing, told what it is told once that subgroup is gone. An OAuth consent offers no hidden subgroup, and approving one with it is refused as `pairing add` refuses it. The mark is set in the app on a Group (its right-click menu) and in the Entry editor's Agents section.

**Update 2026-12-16 ([ADR 0016](../adr/0016-a-pairing-can-reach-the-whole-vault-and-work-unattended-under-standing-approvals.md), [#219](https://github.com/arthur-er/keefast/issues/219)):** an Agent pairing can work unattended under a **Standing approval**, given in Vault settings → Agents on a Group it reaches, covering its subgroups, with an optional end date and an "also shells and interpreters" box, unticked by default. A use of an Entry is decided by, in order: a remembered Agent access decision for the Entry and program or host; the Standing approval on the nearest Group, at or above the Entry and within the pairing's reach, that carries one for the pairing (ended, or not covering the shell or interpreter used, it leaves the use to the Default agent policy, and no approval further up answers); then the Default agent policy. It covers `run` and `http_request`, never `reveal_secret`. Each lives in the Vault's custom data as a timed item per pairing and Group (`keefast_AGENT_STANDING_<pairing id>_<Group UUID in lowercase hex>`, exactly `{"ends_at":<seconds since 1970 UTC, from 0 to 9999's end, or null for no end date>,"shells":<bool>}`, left empty once removed); a non-empty item this version can't read in full, such as one with a key it doesn't know, allows nothing and stops the search upward, and a change rewrites the item whole. Its end is an instant: it allows while the Workspace's clock is before it. Narrowing a pairing's scope empties its approvals on the Groups it no longer reaches; one whose Group is moved out of reach or to the Recycle Bin is kept and answers once the Group is back. A use that names an Entry allowed without asking and one asked about decides the first again once the user answers, and is refused if it is no longer allowed. The audit log names the deciding rule (`"decided_by":"standing_approval"`), and Activity and `keefast-agent log` say "by Standing approval".

**Update 2026-12-16 ([ADR 0016](../adr/0016-a-pairing-can-reach-the-whole-vault-and-work-unattended-under-standing-approvals.md), [#221](https://github.com/arthur-er/keefast/issues/221)):** the **Default agent policy** is ask or always deny, set in Vault settings → Agents; it never allows, so unattended use comes only from a Standing approval, and story 66's "always allow" is gone. A Vault an older keefast saved with always allow (`keefast_DEFAULT_AGENT_POLICY` = `allow`) becomes, when the desktop app unlocks it, keeps it open by cancelling a lock, or a Headless host loads it, and again after any Merge that brings `allow` back, a Standing approval with no end date and the shells box unticked for each Agent pairing that isn't revoked. Its candidate Groups are its own subgroup while it is in the Agent group and each Group of its Pairing scope it reaches (for a pairing still stored with a subgroup list, its subgroups still in the Agent group); a candidate Hidden from Agents is dropped, as no pairing reaches it, and so is a candidate inside another candidate, so the approval above it isn't narrowed (a Whole Vault pairing gets one, on the top Group), and each remaining Group gets an approval. Narrowing the scope later empties the approval on a Group it no longer reaches, and the own subgroup then asks. It adds one only where the pairing has no item at all for that Group, so an approval the user removed, ended or changed stays as they left it; Gateway pairings are left alone; there is no notice. The approvals are dated from the stored `allow` item's own time and the `ask` one second later, so a copy read before the migration and migrated later loses, in a Merge, to whatever the user changed since. A migrated approval doesn't cover shells and interpreters, by keefast's current list: a program listed since the older keefast stored always allow, such as `cargo`, which always allow let run unasked, now asks; an allow an older keefast remembered for one is ignored, and a deny remembered for one still denies. Until migrated, a stored `allow` reads as ask and allows nothing. The desktop app autosaves the migration, and a Headless host saves it at once; a Vault that can't be saved keeps the migrated settings in memory and decides uses by them, and a Headless host can't lock it until the Vault file is writable again. Uses it lets through are logged as decided by a Standing approval.

**Update 2026-12-17 ([ADR 0016](../adr/0016-a-pairing-can-reach-the-whole-vault-and-work-unattended-under-standing-approvals.md), [#225](https://github.com/arthur-er/keefast/issues/225)):** an AI tool on another machine is connected to a Headless host with `keefast-agent connect <tool> --host <url> [--ca <path>] [--name <name>]`, which asks the host for an Agent pairing rather than taking a token typed in. The CLI checks the tool's config can be read and changed, then sends `POST /connect/requests` with the tool, the name asked for and the SHA-256 of a verifier it made and never shows; the host answers with an id and a code, `ABCD-EFGH`, which the CLI prints. The host offers the request to its Approvers (a `pairing_request` event on `/approver/events`) with the tool, the name and the source address, marked as claims, and the Vault's Groups, those marked Hidden from Agents among them, but never the code (decided 2026-12-17: typing the code replaces comparing it by eye, which habit skips); one approves at `POST /approver/pairing-requests/<id>` with the code the CLI printed, as the user typed it, which the host compares with the request's own (`422` for a wrong one; the fifth denies the request, `409`, and the CLI is told it was denied), answering Connect's three questions: the Pairing scope (a Group Hidden from Agents is refused, `422`, as `pairing add` refuses it), Unattended (a Standing approval with no end date on each Group `unattended_scope` gives, as for the desktop's Connect: the own subgroup and the chosen Groups, the outermost only, none Hidden from Agents), and, with Unattended, the shells box, unticked by default. The approval is kept in the host's memory only; the pairing can't create Entries. The CLI long-polls `POST /connect/requests/<id>/wait` with its verifier and gets a new token once (a second ask gets nothing; a newer wait replaces an older one); the host keeps only its hash. The CLI writes the tool's config, then sends `POST /connect/requests/<id>/confirm` with the verifier, the token and, if the config held another token, that token's SHA-256 only, and only then does the host make the pairing: a pairing is in the Vault only once its requester has confirmed it holds the token, so a requester killed after approval, a dropped connection, a host restarted, or a write that fails leaves nothing to revoke. A confirmation keefast refuses (locked, a Group gone, or the save failed) makes the CLI put back the keefast server the config held before, or take its own out; any other answer is asked again, and if keefast never answers the config is left as written and the CLI says the pairing may or may not exist and how to check and revoke it. Denied, expired at the Approver timeout, refused because no Approver is online or the Vault is locked: the CLI says which, exits non-zero and writes nothing. Connecting over another keefast server, the CLI says that its pairing still exists, its token only in the backup, and how to revoke it. The host keeps at most four requests waiting, one per source address (meaningful only when the peer is the client or a proxy on loopback, and not over IPv6), takes JSON bodies of at most 4 KiB and no request with an `Origin` header, checks a request before anything of its own state, cuts each claim to 64 visible characters and never repeats one in an answer; the CLI follows no redirect. An Approver's answer and the pairing made are in the audit log (`pairing_request`, `pair`), never the token; requests refused at once or left unanswered are counted, written at once for the first, then once the hour is up, and whatever the hour on lock and when `serve` stops. `keefast-agent serve --no-pairing-requests` turns the endpoints off. An Approver's token can now make a Whole Vault, Unattended pairing on its own, so it is worth as much as that pairing. The desktop's Connect dialog can choose an Agent host it is an Approver for instead of a Vault on this computer, going through the same request, approved in the app, where it is marked as started there; approving a request it started sends that desktop's own code, with nothing to type, and takes a click; a request it didn't start asks for the code, and Enter in that field approves. `pairing add` on the host is unchanged.

**Update 2026-12-18 ([ADR 0016](../adr/0016-a-pairing-can-reach-the-whole-vault-and-work-unattended-under-standing-approvals.md), [#223](https://github.com/arthur-er/keefast/issues/223)):** a pairing may be let **write in its scope**: a per-pairing switch, off by default, set in Vault settings → Agents → the pairing's **Access…** (and → Gateways for a Gateway pairing), effective only with the create right and disabled in the app while that is off, so a pairing a pairing request made (which never creates) is unaffected until the user gives it the create right. It is stored as one timed item, `keefast_AGENT_WRITE_IN_SCOPE_<pairing id>`, `true` or `false`, so it survives a save and the newest wins a Merge; anything but an exact `true` reads as off. With it, `create_entry` takes a `group` (a Group's path from the root Group, its UUID, or `/` for the root Group) and `store` names an Entry anywhere in the scope, creating it when its Group is reached and the Entry isn't there; neither ever creates a Group. A `group` or a path is resolved only among the Groups the pairing reaches: one out of scope, Hidden from Agents, in the Recycle Bin or not there answers as unknown, never asked about; one two reached Groups share is refused as ambiguous; `..`, a leading `/` or an empty segment match no Group; a title with a `/` is refused; `create_entry` never replaces an Entry of the same title. Without `group`, it writes the own subgroup as before. A write is decided by one function, in this order (decided 2026-12-18 on #223): an Always ask Entry asks, even in the own subgroup and with the switch off; a write in the own subgroup goes ahead unasked with no deciding rule logged, as before the switch; a Standing approval in force on the nearest Group that has one lets it through unattended, whatever its shells box; otherwise the Default agent policy asks or denies. Remembered Agent access decisions are skipped, since a write names no program or host: a remembered allow doesn't let a write through and a remembered deny doesn't refuse it. This bends "a write is decided by the same function as a use": writes share the use's rules and their order, but not remembered decisions, and the own subgroup stays unasked. The write prompt is a `write` kind on the existing prompt (`write: { action, fields, new_in?, drops_history? }`), sent to Approvers as an event of its own, `write_prompt`, which an older Approver ignores, so the write waits unanswered and writes nothing rather than show as a use of the Entry (review of #223): it names the pairing, the action, the Entry's title and path or the new Entry's Group and title, the fields' names, and Always ask when it applies; never a value, and never an offer to remember. With no Approver online the write is refused at once. The Vault is read again once the answer comes: if the switch was turned off, the create right removed, the pairing revoked, the host locked, or the target changed while asked, nothing is written and the audit says why. Every change keeps the old version in Entry history; nothing is deleted; Hidden from Agents is never written. Without the switch, writes outside the own subgroup are refused as before, saying how to allow them, and a Group the pairing reads is not told apart from one that doesn't exist. Review of #223, decided 2026-12-18: whatever a Standing approval says, (1) outside its own subgroup a pairing never changes where an Entry is for, its `url` or a `KP2A_URL…` field, the fields browser filling and Gateways read as its websites (one definition, `keefast_core::names_a_website`); a new Entry may have them; (2) a change outside its own subgroup that would push a version out of the Entry's history (`HistoryMaxItems`, `HistoryMaxSize`) asks, its prompt says so, its answer is never remembered, and with nobody to ask it is refused; (3) "may write in its scope" never reaches the Agent group itself or another pairing's own subgroup, which it still reads; (4) every write and every refusal is logged with the Entry, or what the pairing named with no UUID, the field, why, and the deciding rule, and an allow that came to nothing says why; (5) a title or field name is one trimmed line without control, bidirectional or zero-width characters, at most 512 characters, refused rather than cleaned, and a new title that reads like one in its Group (case, spaces, fullwidth) is refused as the same title is (`EntryExists`, naming the one there), as is a field name that reads like the Entry's own or another of its fields; a value is at most 64 KiB and `create_entry` sets at most 32 custom fields. The switch can't be turned on without the create right, and taking the create right away turns it off. An allowed write is written only if it is still the one shown: a change whose Entry left the pairing's reach while asked never turns into a create (`ChangedWhileAsked`).

**Update 2026-12-18 (second review of [#223](https://github.com/arthur-er/keefast/issues/223)):** decided on review, replacing the parts of the update above they touch. (1) Inside its own subgroup a pairing keeps only the hygiene rules: a title and a new field's name are one line, without control, bidirectional or zero-width characters, at most 512 characters, and a title has no `/` as it reads; values are at most 64 KiB; `create_entry` sets at most 32 custom fields and 32 tags. The read-alike refusals, and `store`'s refusal of a title with spaces at either end, apply only outside the own subgroup, for both kinds of pairing; `create_entry` trims its title, as before the switch. (2) A field the Entry already has is always written by its exact name; the read-alike rule is only for a new field's name. (3) Names read alike when they are equal after compatibility composition (NFKC), full case folding and NFKC again, with whitespace collapsed (`icu_normalizer`, `icu_casemap`); the "no `/` in a title" rule looks at that form too, so a fullwidth `／` is refused. Confusables across scripts, such as a Cyrillic `і`, are told apart. (4) "May write in its scope" reaches nothing under the Agent group but the pairing's own subgroup: not the Agent group, another pairing's subgroup or a Group nested in one, a revoked pairing's subgroup, or a Group made there by hand. Reading is unchanged. (5) Core says what a change would drop from history: how many versions, and whether the version it replaces can be kept (`Vault::update_history_loss`, `HistoryLoss`); the prompt carries both (`drops_history: { versions, replaced }`) and, when the replaced version can't be kept, says plainly that the change can't be undone from history. (6) When the answer comes: if the Entry's title or its Group's path is no longer what the prompt showed, whether it was named by path or by UUID, nothing is written (`ChangedWhileAsked`, a gateway's `changed`), and the same if another Entry took its place or the change would by then drop more than the prompt said; any other edit the user made while asked stays in history and the allowed write goes ahead; an Entry hidden, binned or out of scope by then answers as unknown (`not_found`). (7) Giving a pairing the create right always writes the switch off at that moment, and the switch reads on only with the create right, so a Merge that brings back an old `true` can't turn writes on again when the right comes back. (8) Everything a pairing supplies that reaches the audit log, a message or a prompt is cut to one clean line first. (9) A generated passphrase's separator is at most 16 characters, so what generation produces stays within the 64 KiB cap.

**Update 2026-12-18 (third review of [#223](https://github.com/arthur-er/keefast/issues/223)):** (1) Under the Agent group, the nearest pairing's own subgroup at or above a Group decides who writes there: a pairing's own subgroup moved into another's (`Agents/claude/codex`) stays its own, closed to the pairing it sits in, and a pairing's own subgroup moved into another's stays writable by it. (2) Giving the create right stamps the switch's `false` with that moment's time even when the item already reads `false` (`Workspace::set_vault_custom_data_stamping`), so a copy that turned the switch on meanwhile loses the Merge. (3) What a change drops from history is computed for every change, so a prompt shown in the own subgroup for another reason (Always ask) says what goes, and the "more than the prompt said" check holds there too; in the own subgroup a loss alone still never asks. (4) A Gateway's login title outside its own subgroup may not have a `/` or a character that reads as one (`invalid_input`); in its own subgroup it may, as on `main`. (5) A `store` refused for its reference echoes it cut to one clean line. (6) Once answered, whether the Entry is still the one shown is checked before the new-title rules, so a rename to a read-alike title answers `changed`, not `EntryExists`.

**Update 2026-12-19 ([#266](https://github.com/arthur-er/keefast/issues/266)):** a new pairing, Agent or Gateway, however it is made (Vault settings → Agents or Gateways, Connect, a pairing request, an OAuth client's consent, `keefast-agent pairing add`), takes as its own subgroup the Group directly in the Agent group that has its name, if there is one, with the Entries in it, as one a revoked pairing left; otherwise it makes that Group. A Group with its name that is a live pairing's own subgroup is never taken: a pairing holds its own subgroup by id, so it stays that pairing's when the user renames it, and two pairings would then write in one subgroup. The new pairing is refused, with a message that names the Group by its path and the pairing that holds it, and no pairing and no Group is made; in particular no second Group under another name. Renaming that Group, or choosing another name, lets it through.

**Update 2026-12-19 ([#262](https://github.com/arthur-er/keefast/issues/262)):** at most 4 of one Agent pairing's prompts wait for the user at once, the limit Gateway pairings have had since [#222](https://github.com/arthur-er/keefast/issues/222) (`keefast_agent::MAX_WAITING_PROMPTS`, one constant for both kinds), counted by the Approver hub per pairing, on a Headless host and in the desktop app alike. Past it, a `run`, an `http_request`, a `reveal_secret` or a write that would ask is refused at once as `TooManyWaiting`, saying that too many of the pairing's prompts already wait and to try again once the user has answered; it is logged as denied, "not asked: too many of the pairing's prompts were waiting for an answer", by the rule it would have asked under, and shown to nobody. Against a Headless host, `keefast-agent run` and `store` get `429` with `too_many_waiting` from its HTTP endpoints; through the desktop app's local endpoint they get the error itself, `too_many_waiting`, and print its message. A `run` that names several Entries asks about them one after another, so it holds one prompt at a time. Another pairing's prompts, and a use that needs none (a Standing approval, a remembered allow), are unaffected. Pairing requests and OAuth consents keep their own limits.

## Problem Statement

AI agents I run (Claude Code, Codex, agents behind a gateway such as Executor) need API keys, tokens and passwords to do their work. Today I paste these into `.env` files, shell profiles or MCP configs, or straight into a chat. That leaves them on disk in plain text, in transcripts, and in the model provider's logs. A prompt-injected agent can read them and send them anywhere, and I can't see which agent used which secret.

My secrets already live in KeePass Vaults that I trust, but those Vaults reach only me and my browser. There is no safe way to let an agent use a secret, especially an agent on another machine than the one where I unlock keefast, and no way to keep a small set of secrets available to agents on an always-on server.

## Solution

keefast serves an MCP server that Agents connect to like any other. Agents see only what their **Agent pairing** reaches: its **Pairing scope** (originally the Vault's **Agent group**; any Groups since ADR 0016). They see metadata about secrets, and they *use* secrets in ways that mostly keep the value away from the model:

- **Agents with a shell** run `keefast-agent run --env NAME=<Secret reference> -- <program>`, which puts the value in that program's environment and redacts it from the output.
- **Agents with only MCP** call `http_request`, and keefast makes the HTTP call itself, sending the secret only to that Entry's allowed hosts.
- **Agents create secrets** they mint without seeing them (`create_entry` with a generated password, or `keefast-agent store` from stdin).
- **Revealing** a value to the model is possible only for Entries I mark "Agents may reveal", and it asks me every time.

Every use is checked against **Agent access decisions**, remembered per pairing, Entry, and program or host, and falls back to the **Default agent policy** (ask). Every use is logged, without the value.

The server runs in two places:
- **On a Headless host** (`keefast-agent serve`), a server that I unlock once after it starts. Agents anywhere reach it over HTTPS. A desktop keefast paired with it as an **Approver** shows its prompts and its activity.
- **In the desktop app**, for Agents on the same machine, over the same protected socket the browser integration uses.

Any MCP client can pair, with a bearer token or with MCP's own OAuth 2.1 flow, which I approve with a short code.

## User Stories

### Setting up a Headless host

1. As a keefast user, I want to run keefast without a window on a server, so that my Agents can use secrets while my laptop is closed.
2. As an operator, I want the Headless host to start locked and stay locked until I unlock it, so that a stolen disk or a reboot doesn't hand my secrets to anyone.
3. As an operator, I want to unlock the Headless host over ssh with a command that reads my Master key from the terminal, so that the Master key never travels through a web page or the MCP endpoint.
4. As an operator, I want to unlock with a Key file, a password, or both, so that I can use the same Master key as in my other KeePass clients.
5. As an operator, I want unlocking to tell a wrong Master key from a damaged Vault file, so that I know what to fix.
6. As an operator, I want to lock the Headless host and check its status from the command line, so that I can shut agents out at once.
7. As an operator who accepts the risk, I want to opt in to unlocking unattended from a Key file or the OS secret store, with a clear warning, so that the host recovers by itself after a reboot.
8. As an operator, I want the Headless host to open a Vault file from local disk or Dropbox, so that I can serve the same Vault my desktop uses.
9. As an operator, I want the Headless host to Merge changes made to its Vault file elsewhere, so that edits from my desktop and from Agents are never lost.
10. As an operator, I want to serve a Vault kept only for Agents, so that a compromised server gives up only Agent secrets.
11. As an operator, I want the Headless host to listen on loopback by default, so that nothing is exposed until I choose to expose it.
12. As an operator, I want the Headless host to refuse to listen beyond loopback without TLS, so that I can't expose secrets over plain HTTP by mistake.
13. As an operator, I want to give the Headless host my own TLS certificate, so that it works without Tailscale or a reverse proxy.
14. As an operator, I want documentation for putting the Headless host behind Tailscale or a reverse proxy, so that I can use what my network already has.
15. As a NixOS user, I want a `services.keefast-agent` module, so that I can declare the Headless host in my configuration.
16. As an operator, I want the Headless host to run as a user of its own, so that Agents running on the same server as my user can't read its memory or files.
17. As an operator, I want the Headless host's Dropbox token kept in the OS secret store, so that it never sits in a plain file.

### Pairing Agents

18. As a user, I want to choose a Vault's Agent group, so that Agents can never see anything outside it. *(Since ADR 0016 the Agent group holds own subgroups, and each pairing's scope bounds what it sees.)*
19. As a user, I want to create an Agent pairing from the desktop app, so that I can give one Agent access without a terminal.
20. As an operator, I want to create, list and revoke Agent pairings with `keefast-agent pairing` on the host, so that I can manage a Headless host from ssh.
21. As a user, I want a new pairing to get its own subgroup in the Agent group, so that what each Agent creates stays separate.
22. As a user, I want to give a pairing read access to other subgroups, such as a shared one, so that several Agents can use the same secret without copies. *(Since ADR 0016: any Groups of the Vault, or the Whole Vault.)*
23. As a user, I want to decide whether a pairing may create Entries, so that read-only Agents stay read-only.
24. As a user, I want a pairing's token to be shown only once and kept only as a hash, so that reading the Vault file doesn't reveal working tokens.
25. As a user, I want pairings to live in the Vault, so that a pairing I make on my desktop works on every Headless host that serves that Vault.
26. As a user, I want to revoke a pairing and have its access stop at once, so that a leaked token or a misbehaving Agent is cut off.
27. As a user, I want renaming or deleting a pairing to leave the Entries it created in place, so that I don't lose secrets by cleaning up.
28. As a user of Executor or claude.ai connectors, I want to add keefast by its URL and sign in with OAuth, so that it works like any other MCP server.
29. As a user approving an OAuth client, I want the consent page to show a short code that I confirm on my desktop or on the host, so that I never type my Master key into a web page.
30. As a user approving an OAuth client, I want to name the pairing and choose its subgroups and rights when I approve, so that new clients get only what I intend.
31. As a user, I want OAuth tokens to stop working when I revoke their pairing in the Vault, so that revoking is one action wherever the client connected.
32. As a user of a gateway such as Executor, I want the gateway to count as one pairing, so that prompts and the log are honest about who keefast is talking to.

### Seeing secrets

33. As an Agent, I want to list the secrets my pairing can read, with title, username, URL, tags and field names, so that I can pick the right one.
34. As an Agent, I want each secret listed with a Secret reference by UUID and by path, so that I can name it reliably and readably.
35. As a user, I want Agents never to see an Entry's notes, so that text planted in notes can't steer them and secrets kept in notes stay put.
36. As a user, I want text from Entries marked as untrusted when an Agent sees it, so that a malicious title is less likely to be taken as an instruction.
37. As an Agent, I want the MCP server's instructions to explain Secret references and `keefast-agent run`, so that I use secrets the safe way without being told.
38. As an Agent, I want a clear error when the Vault is locked, so that I can tell my user to unlock it instead of retrying.

### Using secrets in commands

39. As an Agent with a shell, I want to run a program with secrets in its environment, so that tools like `gh`, `aws` or `psql` work without the secret passing through me.
40. As an Agent, I want to name several secrets in one `run`, so that a program needing a key and a URL gets both.
41. As an Agent, I want the program's exit code passed through, so that I can tell success from failure.
42. As a user, I want secret values redacted from the program's output, so that a program printing its token doesn't put it in a transcript.
43. As a user, I want redaction to catch a value split across chunks of output, so that buffering doesn't defeat it.
44. As an Agent, I want a clear error for an unknown, ambiguous or unreachable Secret reference, so that I can correct it.
45. As an Agent on another machine, I want `keefast-agent run` to reach a Headless host by URL and token, so that I can use secrets on my laptop from a server.
46. As an Agent on Windows, I want `keefast-agent run` to work there as on Linux, so that my laptop's Agents can use secrets.

### Using secrets in HTTP calls

47. As an Agent with only MCP, I want to make an HTTP request with secrets filled into placeholders, so that I can call an API without ever seeing its key.
48. As a user, I want each Entry to list the hosts its secrets may be sent to, so that a GitHub token only ever goes to GitHub.
49. As a user, I want redirects checked against those hosts again, so that an allowed API can't bounce a secret elsewhere.
50. As an operator, I want requests to private, loopback and link-local addresses refused unless an Entry allows that host by name, so that Agents can't turn the Headless host against my network.
51. As a user, I want secrets redacted from the response, so that an API echoing a key doesn't hand it to the model.
52. As an operator, I want limits on request and response size and time, so that an Agent can't use the host to download or hang without end.

### Creating secrets

53. As an Agent, I want to create an Entry in my own subgroup, so that I can save credentials for something I set up.
54. As an Agent, I want keefast to generate a new Entry's password without returning it, so that a password I create is never in my context.
55. As an Agent, I want to pipe a minted token into `keefast-agent store`, so that I can save it without reading it.
56. As a user, I want Agents unable to edit or delete Entries they didn't create, so that an Agent can't destroy my secrets.
57. As a user, I want Agent changes recorded in Entry history, so that I can see and undo what they did.

### Revealing secrets

58. As a user, I want to mark an Entry "Agents may reveal", so that the rare secret that must go into a file can be handed over.
59. As a user, I want every reveal to ask me and never be remembered, so that a value enters a model's context only when I say so that time.
60. As an Agent, I want a reveal of an unmarked Entry refused without bothering my user, so that I know to use `run` or `http_request` instead.

### Approving

61. As a user, I want to be asked the first time a pairing uses an Entry with a program or host, so that nothing uses my secrets without my say.
62. As a user, I want the prompt to name the pairing, the Entry, and the full command line or request, so that I can judge what will happen.
63. As a user, I want to allow or deny once or for good, so that routine uses stop asking.
64. As a user, I want approving `gh` not to approve `curl`, so that an Agent can't reuse my approval for something else.
65. As a user, I want shells and interpreters to ask every time, so that "always allow" can't be turned into "run anything".
66. As a user, I want a per-Vault Default agent policy of ask, always allow or always deny, so that I can set how strict a Vault is.
67. As a user, I want an unanswered prompt denied after 60 seconds, so that a request doesn't wait forever or succeed while I'm away.
68. As a user, I want to see and change remembered Agent access decisions in the Entry editor, so that I can withdraw one.
69. As a user, I want to pair my desktop keefast with a Headless host as an Approver, so that its prompts reach me.
70. As a user, I want a Headless host to deny at once when no Approver is online, so that its Agents fail fast instead of hanging.
71. As a user with several desktops, I want the first answer from any Approver to win and the others to dismiss the prompt, so that I answer once.
72. As a user, I want decisions I remember on one Approver to reach every host serving that Vault, so that I approve once per use.

### Auditing

73. As a user, I want every list, use, create and reveal logged with time, pairing, Entry, program or host, and outcome, so that I can see what each Agent did.
74. As a user, I want the log never to contain a secret value, so that the log isn't a new place to steal from.
75. As a user, I want each Headless host's activity in my desktop app, so that I can review it without ssh.
76. As an operator, I want to read the log with `keefast-agent log` on the host, so that I can investigate from a terminal.
77. As an operator, I want the log rotated by size, with retention I can set, so that it doesn't fill the disk.

### Agents on the desktop's machine

78. As a user, I want local Agents to use my unlocked desktop keefast through a stdio MCP server, so that I need no Headless host for local work.
79. As a user, I want local Agents to get "keefast is locked" when the app is locked or closed, and not be able to unlock it, so that locking still means locked.
80. As a user, I want Agent activity not to keep my desktop Vault unlocked, so that auto-lock on idle still protects an unattended machine.
81. As a user, I want local prompts to show in the desktop app itself, so that approving works the same as for a Headless host.

### Packaging

82. As a Linux or Windows user, I want `keefast-agent` shipped with keefast in every package, so that I don't install it separately.
83. As an AppImage user, I want `keefast-agent` copied somewhere stable, as the native host is, so that Agent configs keep working between runs.

### Connecting AI tools (ADR 0016)

84. As a user, I want to connect Claude Code, Codex, Cursor, VS Code, Gemini CLI or Claude Desktop from Vault settings → Agents, so that keefast pairs the tool and writes its MCP config without me copying a token.
85. As a user connecting a tool, I want it to reach only its own subgroup and ask before each use unless I choose otherwise, so that one click never hands an agent my whole Vault.
86. As a user connecting a tool, I want to choose its Groups or the Whole Vault, and whether it works unattended, so that it can work without prompts where I decided it may.
87. As a user, I want keefast to back up a tool's config and leave everything else in it as it was, and to refuse a config it can't read, so that connecting never breaks my tool.
88. As a user, I want Disconnect to revoke the tool's pairing and take keefast out of its config, so that nothing is left holding a working token.
89. As a user of another tool, I want the config snippet to add by hand, so that any MCP client can connect.
90. As a user with a Headless host, I want to connect an AI tool on another machine with `keefast-agent connect`, approved on my Approver by typing the code it printed, so that no token is copied between machines and nothing is paired that I didn't approve.
91. As a user of the desktop app, I want Connect to offer an Agent host I approve for, so that a tool on this computer can use a Vault served elsewhere.

## Implementation Decisions

- **New `agent` crate** on top of `workspace`. It owns Agent pairings, the Agent group, Secret references, Agent access decisions and the Default agent policy, the tools, approvals and the audit log. `core` stays free of I/O. `workspace` stays the only owner of decrypted Vaults, and `agent` reaches Vaults only through it.
- **`AgentSession`** is the single entry point, shaped like `BrowserSession`. It is built for one Agent pairing and handles requests against a `Workspace`. It is given its collaborators: an `Approver` (prompt → allow/deny, once or remembered, or timeout), an HTTP transport, an audit sink, and the workspace's clock. Every host, whether `serve`, the in-app relay or the CLI's remote calls, translates its transport into `AgentSession` requests and back.
- **Requests the session handles**: `list_secrets`, `use_secrets` (for `run`: references plus program and arguments → values), `http_request`, `create_entry`, `store`, and `reveal_secret`.
- **Agent settings in the Vault's custom data** (ADR 0005 update). Stored there:
  - Agent pairings: id, name, readable subgroups, create right, token hash or OAuth client id. *(Since ADR 0016 each pairing's Pairing scope is an item of its own, `keefast_AGENT_SCOPE_<pairing id>`, holding Group UUIDs; a pairing stored with a subgroup list and no such item reaches those Groups while they are in the Agent group.)*
  - The Agent group.
  - Agent access decisions on each Entry, keyed by pairing and program or host.
  - The Default agent policy.
  - Each Entry's allowed hosts and its "Agents may reveal" flag.
  - *(Since ADR 0016.)* Each Group's and Entry's Hidden from Agents mark: `keefast_AGENT_HIDDEN_GROUP_<UUID>` and `keefast_AGENT_HIDDEN_ENTRY_<UUID>`, `true`, or empty once cleared. Read failing closed: any value but the empty one hides.
  - *(Since ADR 0016.)* Each Entry's Always ask mark: `keefast_AGENT_ALWAYS_ASK_<UUID>`, `true`, or `false` once cleared. Read failing closed: any value but `false` and the empty one asks. Every use by any pairing then asks, before any other rule, and the answer is never remembered.

  Items are timed so Merge keeps the newest, following the tag-colour precedent. Unknown keys survive other KeePass clients (ADR 0002).
- **Secret reference format**: an Entry UUID or a path from the Vault's root Group (relative to the Agent group before ADR 0016), followed by `#<field>` (`password`, `username`, `url`, or a custom field name). A path matching two Entries in the pairing's scope is an error.
- **Shell and interpreter list**: a fixed list of programs that allowing amounts to allowing any program, as part of their ordinary job: shells (`sh`, `bash`, `zsh`, `pwsh`, `cmd`, …), interpreters and their package runners (`python*`, `node`, `ruby`, `java`, `go`, `npx`, `pip`, …), programs that start another (`env`, `xargs`, `sudo`, `setsid`, `nix-shell`, …), remote and container launchers (`ssh`, `docker`, `kubectl`, …), task runners and build tools (`make`, `npm`, `cargo`, `just`, `gradle`, …), and editors and terminal multiplexers (`vim`, `emacs`, `tmux`, …). It is matched on the executable's basename, case-insensitive, and a listed name followed by a version (`ruby3.2`, `node-20`) is the same program. Decisions for these are never remembered. Programs with a narrow job and only an option to run another (`sed`, `rsync`, `curl`, `psql`, …) are not on it (ADR 0012, update 2026-12-17).
- **`keefast-agent` binary** with subcommands `mcp`, `run`, `store`, `serve`, `unlock`, `lock`, `status`, `pairing`, `log`. It is built on `rmcp` and never links Tauri or WebKit.
- **`serve`**:
  - **Transport:** Streamable-HTTP MCP, with rustls TLS required for any non-loopback address. It also serves the endpoints `run` and `store` use, and an SSE stream for Approvers.
  - **Admin socket:** for `unlock`, `lock`, `status`, `pairing` and `log`. It is a unix socket readable only by the service user and an operator group.
  - **Host state:** OAuth clients and hashed tokens, Approver credentials, and the audit log, in its own state directory.
- **Authorization**: bearer tokens (hashed in the Vault), plus the MCP authorization spec's OAuth 2.1. keefast is its own authorization server, with protected-resource and authorization-server metadata, Dynamic Client Registration and PKCE (S256). Consent works by a short code approved through an Approver or `keefast-agent pairing approve`.
- **Approver protocol**: a desktop keefast holds an authenticated SSE stream per host and receives prompts, and answers them over HTTP. The first answer wins. Remembered answers become Agent access decisions saved into the Vault, and the host picks them up through Merge or directly.
- **`run` and `store` clients** read `KEEFAST_AGENT_URL` and `KEEFAST_AGENT_TOKEN`. Without a URL, they reach the local desktop app over the native host's socket or pipe.
- **Redaction** is a streaming filter that holds back enough bytes to match a value spanning chunk boundaries. It is best effort, as ADR 0012 says.
- **`http_request` safety**:
  - **Hosts:** checked against the Entry's allowed hosts after placeholder expansion and on every redirect.
  - **Private addresses:** DNS-resolved addresses are checked against private, loopback and link-local ranges, unless the host is allowed by name.
  - **Limits:** size and time limits.
- **In-app host**: `keefast-agent mcp` relays to the desktop app like `keefast-native-host`, with the same peer checks. The app runs an `AgentSession` whose `Approver` is the app's own prompt. Agent calls don't reset the idle timer.
- **Connect** (ADR 0016): the agent crate's `connect` module adds, replaces and removes a `keefast` MCP server in each supported tool's config, under a home directory it is given, keeping every other byte (an edit-preserving JSON/JSONC parser, `toml_edit` for Codex). It backs a file up before changing it, reads the new text as the tool would and writes nothing if the tool wouldn't see its server, writes beside the file and renames, keeps the file's line endings and byte order mark, leaves a file it puts a token in readable by the user only (an existing one loses its group's and others' bits; Disconnect keeps the mode it finds), never follows a link out of the home directory, makes backups readable by the user only, refuses a config it can't parse, and never names a `keefast-agent` that isn't there (from the Nix store, the first on `PATH` outside it). The desktop app checks the config, pairs, then writes, revoking the new pairing if the write fails. Which pairing a config belongs to is read from the token it holds, so keefast keeps no list of connections. `keefast-agent connect` reuses the module (#225).
- **Desktop UI**:
  - Vault settings → Agents: the Agent group, the Default agent policy, pairings, and the AI tools card, with Connect and Disconnect.
  - The Entry editor's Agents section: decisions, added ahead of time or remembered at a prompt, allowed hosts, Always ask (ADR 0016), and "Agents may reveal".
  - Settings → Agent hosts: Approver pairing and the per-host Activity view.
  - The approval prompt.
- **NixOS module** `services.keefast-agent`: a system service with a dedicated user, a state directory and hardening. It has options for the Vault, the listen address, the TLS files, the admin group, unattended unlock, and log retention.

## Testing Decisions

- **Good tests drive external behaviour** through the highest seam available, and assert on what an Agent, the user or the log would see. They don't assert on internal structures. Fakes stand in only at process and network boundaries.
- **Seam 1, `AgentSession`, the main seam.** It runs against a `Workspace` with `FakeStorage` and `FakeClock`, a scripted `FakeApprover`, a fake HTTP transport and an in-memory audit sink. It covers:
  - visibility limited to the pairing's scope (the Agent group and the pairing's subgroups before ADR 0016);
  - notes never exposed;
  - Secret reference resolution and its errors;
  - decisions per pairing, Entry and program or host, and the Default agent policy;
  - shells and interpreters always asking, and the 60 s timeout;
  - create rights, and that edits and deletes outside the pairing's subgroup are refused;
  - the "Agents may reveal" check;
  - allowed hosts, redirects, and private-address blocking;
  - audit records, including a test that no secret value ever appears in a record;
  - a locked Vault;
  - Agent settings round-tripping through a Vault save and Merge.

  Prior art: `BrowserSession` tests with `FakeExtension` in the `workspace` crate's tests, and the `core` crate's round-trip and Merge tests.
- **Seam 2, `serve` in-process on loopback**, with a real `rmcp` client. It covers:
  - bearer auth and revocation;
  - the OAuth 2.1 flow end to end with consent-code approval;
  - refusing a non-loopback address without TLS;
  - `unlock`, `lock` and `status` over the admin socket;
  - the Approver SSE stream, including the first answer winning.
- **Seam 3, `keefast-agent run` as a process** against a fake host. It covers:
  - values reaching the child's environment;
  - redaction, including values split across chunks;
  - exit codes passed through.

  It runs on Linux and Windows. Prior art: the native host's relay tests.
- **Connect** is tested at two seams. The agent crate's `tests/connect.rs` runs the module against a fixture config per tool in a temporary home directory, on Linux and Windows, for the In-app host and a Headless host: what is written, that disconnecting gives back the fixture byte for byte, backups, file modes, links out of the home directory, and unparseable configs. The app's `commands::connect` tests run Connect and Disconnect against an unlocked Vault and a temporary home directory, and check that the agent can list and use secrets with the token the config holds, and what is undone when a step fails. No test touches the real home directory.
- **The in-app relay** reuses the native host's socket-pair test approach and adds no new seam.
- **A NixOS VM test** for the module boots the service, unlocks it over the admin socket, and checks it is locked again after a restart.

## Out of Scope

- Agents deleting Entries. *(Since #223, a pairing may be let write in its scope: create and change Entries anywhere in it.)*
- A proxy that intercepts TLS to put secrets into arbitrary requests.
- keefast running commands on an Agent's behalf (a `run_with_secrets` MCP tool).
- Sending approval prompts to phones or anything other than a desktop keefast Approver.
- Unlocking a Headless host from the desktop or any web page.
- Verifying the identity of individual agents behind a gateway.
- Handing values to another program's vault. That is a Gateway pairing's job, specced in [gateways.md](gateways.md).
- Secret leases, expiry or automatic rotation.
- Any unauthenticated mode.
- Exposing notes or attachments to Agents.
- A keefast-specific secret store for servers without an OS secret store (such as systemd credentials).

## Further Notes

- **Slices**: the work is split into eleven slices tracked as sub-issues of #152 (#153–#163), each blocked by the one before. The Headless host comes first, and the in-app host comes last.
- **Before Approvers land (#157)**, *ask* on a Headless host means deny, and uses are allowed ahead of time in the desktop app.
- **Design reference**: agentes-chat's vault (its ADR 0144). keefast keeps that vault's rule that the model rarely sees a value, but doesn't adopt its server-wide encryption key. A Vault opens only with its Master key. keefast is also one of that vault's sources, through a Gateway pairing ([gateways.md](gateways.md)).
