# Running a Headless host

A Headless host is keefast with no window, serving one Vault to Agents from a server
(ADR 0012, [the Agents spec](specs/agents.md)). It is the `keefast-agent serve` command.

## Serving and unlocking

```sh
keefast-agent serve --vault /srv/agents.kdbx          # or --vault dropbox:/Vaults/agents.kdbx
```

Without NixOS, run it as a service of your own (a systemd unit, say) under a user kept for it,
who can read and write the Vault file and its directory. On NixOS, the module below does that.

The host starts **locked**, and stays locked until someone unlocks it with the Master key:

```sh
keefast-agent unlock                      # asks for the Master password
keefast-agent unlock --key-file ~/agents.keyx           # password and Key file
keefast-agent unlock --key-file ~/agents.keyx --no-password   # Key file alone
keefast-agent status
keefast-agent lock                        # saves unsaved changes, then locks
```

`unlock` reads the password from the terminal without echoing it (or a line of input when
it isn't a terminal), and reads the Key file as you, so the host's user needn't be able to read
it. It says whether the Master key is wrong or the Vault file is damaged.

`lock` saves the Vault's unsaved changes before it locks, and never throws them away. If they
can't be saved (the Vault file's directory is read-only, say), `lock` fails and the host is left
**locking**: Agents are shut out at once, and it locks as soon as a save goes through. While it is
locking, `unlock` with the Master key calls the lock off instead: the Vault is unlocked again, its
unsaved changes still in memory and still to be saved, and the service log says the lock was
called off. The Master key is checked against the Vault file just as for a locked host, so a wrong
one calls nothing off. If the save goes through while `unlock` checks the key, the host locks, and
`unlock` then unlocks it as usual.

These commands reach the host over its **admin socket**, a unix socket that only the host's
user can open (mode 0600). With `--admin-group <group>`, members of that group can open it too
(mode 0660), so an operator can unlock a host that runs as a user of its own. The socket is
`--admin-socket <path>` on every command, or `$KEEFAST_AGENT_ADMIN_SOCKET`, or else
`$XDG_RUNTIME_DIR/keefast/agent-admin.sock`.

## Where Agents reach it

Agents reach the host at `--listen`, an IP address and port: `127.0.0.1:7807` unless you say
otherwise. On loopback it needs no TLS, since only this machine can connect. Any other address
carries Agents' tokens across the network, so `serve` refuses to start there without TLS:

```sh
keefast-agent serve --vault /srv/agents.kdbx --listen '[::]:7807' \
    --tls-cert /etc/ssl/agents/fullchain.pem --tls-key /etc/ssl/agents/key.pem
```

Agents talk MCP (Streamable HTTP) to `/mcp` on that address, as
`http://127.0.0.1:7807/mcp`, or `https://…/mcp` with TLS. Every request needs an Agent pairing's
token as `Authorization: Bearer <token>`: one without, or with a token no pairing has (or a
revoked one), gets 401. While the Vault is locked, the host can't check tokens, since it keeps
their hashes in the Vault: any bearer token then gets only the answer that keefast is locked (no MCP
session opens), and Agents tell their user to unlock it. The host doesn't check the `Host` header, so a proxy can forward its own name.

Three ways to publish the host:

- **Tailscale**: keep the host on loopback and let `tailscale serve` give it a tailnet name
  and a certificate: `tailscale serve --bg --https=443 http://127.0.0.1:7807`. Agents on your
  tailnet use `https://<machine>.<tailnet>.ts.net/mcp`.
- **A reverse proxy** (Caddy, nginx, …) on the same machine: keep the host on loopback and
  proxy `https://agents.example.com/` to `http://127.0.0.1:7807`. Don't buffer responses: the
  MCP endpoint streams them (SSE).
- **Built-in TLS**: listen on the network with `--tls-cert` and `--tls-key`, PEM files of a
  certificate chain and its private key, from ACME or your own CA. A certificate the public
  roots don't vouch for (self-signed, or from your own CA) works too, once each client is told
  to trust it: see [Self-signed certificates](#self-signed-certificates).

## Pairing Agents

An Agent needs an **Agent pairing** to reach the host: a name, its own subgroup of the Vault's
Agent group, its **Pairing scope** (the Groups of the Vault it may read besides that subgroup,
anywhere up to the whole Vault), and a bearer token. Make one on the host, with the Vault
unlocked:

```sh
keefast-agent pairing add claude --agent-group Agents   # the first time: makes Agents the Agent group
keefast-agent pairing add codex --read Dev/GitHub       # also reads the Group Dev/GitHub and its subgroups
keefast-agent pairing add helper --whole-vault          # reads every Group (same as --read /)
keefast-agent pairing add ci --write                    # may create Entries in Agents/ci
keefast-agent pairing list
keefast-agent pairing revoke codex                      # its token stops working at once
```

`add` makes the subgroup `Agents/claude` and prints the token, **once**: the Vault keeps only
its hash. If `Agents` already holds a Group called `claude`, such as one a revoked pairing left,
the new pairing takes it as its own subgroup, with the Entries in it. One that is another live
pairing's own subgroup, renamed to `claude`, is never taken: `add` is refused, naming that
pairing, and makes no pairing and no Group; choose another name, or rename that Group first.
Each `--read` names a Group by its path from the Vault's root Group, such as `Dev/GitHub` or
`Agents/shared`; a path that no Group has, that two Groups share, or that is empty, as an unset
variable gives, is refused: only `/` and `--whole-vault` mean the whole Vault. The Recycle Bin
is never in a scope, even with `--whole-vault`, and neither is a Group or an Entry marked
**Hidden from Agents** in the desktop app, nor anything in such a Group: `--read` refuses a
hidden Group, and `pairing list` doesn't name one. `--agent-group <path>` is needed only while
the Vault has no Agent group; it makes the Group at that path if it is missing, and is refused
for a path in the Recycle Bin. The desktop app does the same under Vault settings → Agents,
where a pairing's scope can be changed later. A refused `add`, for any reason, changes nothing:
no Agent group set, no Group made, no pairing. Revoking leaves the subgroup and its Entries
where they are. `pairing create`, `--reads` and `--can-create`, the names these had before,
still work.

Give the token to the Agent. For Claude Code:

```sh
claude mcp add --transport http keefast https://agents.example.com/mcp \
    --header "Authorization: Bearer kfa_…"
```

The Agent then sees, through `list_secrets`, the Entries in its scope: titles, usernames, URLs,
tags, field names and Secret references. Never values or any part of one, never notes, and
nothing outside its scope.

### Two copies that paired into one Group

The check that no live pairing holds a Group runs on the copy of the Vault that makes the
pairing. Two copies, such as this host and a desktop, can each pair into the same free Group,
or under the same name, before they Merge. Of the pairings made with one Group, the one made
first keeps it; of those with one name, the one made first keeps that. A pairing made before
keefast kept when pairings were made counts as made first. `pairing list` shows every pairing's
id and marks the others:

```text
laptop, an Agent pairing, and may create Entries
  id 7d3c…
  needs a new subgroup: claude (id 1a9e…), paired earlier, holds its own, so it reaches nothing there; …
```

A pairing that **needs a new subgroup** reaches nothing in that Group, through its scope or a
Standing approval either, until it has one; the rest of its scope works as before. One that
only **needs a new name** keeps all its access, and its subgroup keeps its name, so the Agent
group may hold two Groups by one name until you rename one. Rename the pairing, by its name or
its id:

```sh
keefast-agent pairing rename 7d3c… laptop-2   # and the subgroup Agents/laptop-2, if it needs one
```

A pairing that needs a new subgroup gets the subgroup of the new name, a free Group there by
that name or a new one, as `add` does, and loses its Standing approvals and remembered
decisions in the Group it leaves. Its token and scope stay. While two pairings share a name,
`pairing revoke` and `pairing rename` refuse it and ask for the id, so that revoking can't take
the Group from the pairing that keeps it. Vault settings → Agents in the desktop app shows the
same and does the same.

### Connecting a tool from another machine

On the machine where the AI tool runs, `keefast-agent connect` asks the host for an Agent
pairing and writes the tool's MCP config with its token, so nobody copies a token by hand. It
needs only the `keefast-agent` command there, no keefast desktop and no Vault:

```sh
keefast-agent connect claude-code --host https://agents.example.com
keefast-agent connect codex --host https://agents.example.com --ca /path/to/host-cert.pem --name "codex on the laptop"
```

The tools are `claude-code`, `codex`, `cursor`, `vscode` and `gemini-cli`. Claude Desktop starts
its servers without the variables a host elsewhere needs, so it can only be connected to a Vault
on its own computer. `--host` defaults to `KEEFAST_AGENT_URL` and `--ca` to `KEEFAST_AGENT_CA`;
the address must be HTTPS unless the host is on the same machine, since the token comes back
over it.

1. `connect` first checks the tool's config: that it can be read, and changed as Connect changes
   it. A config it couldn't write is refused before the host is asked anything.
2. It asks the host for a pairing and prints a code, `Code: ABCD-EFGH`, which only `connect` is
   told. The host offers the request to its [Approvers](#approvers), which show the tool, the
   name asked for and the address the request came from, but never the code: those are what the
   request says, and anyone who can reach the host can ask. To approve it, type the code
   `connect` printed into the Approver; the host compares it with the request's own. A wrong code
   grants nothing and the Approver says so, to try again; the fifth wrong code denies the request,
   and `connect` says it was denied. Whoever didn't start a request has no code to type, so a
   stranger's request can't be approved by habit. Denying takes no code.
3. The Approver answers Connect's three questions: the **Pairing scope** (by default no Groups
   beyond the pairing's own subgroup; or chosen Groups; or the Whole Vault; never a Group Hidden
   from Agents, which the Approver shows but can't tick, and the host refuses), **Unattended**
   (off by default; on, a Standing approval with no end date on the whole Pairing scope, as the
   desktop's Connect gives it: on the own subgroup and each chosen Group, keeping only the
   outermost and none Hidden from Agents), and, with Unattended, **also shells and
   interpreters** (unticked by default). It may rename the pairing. A pairing made this way
   can't create Entries.
4. Once approved, the host hands a new token to `connect`, once, and keeps only its hash.
   `connect` writes the tool's config as the desktop's Connect does, backing it up first, then
   confirms to the host that it holds the token. Only then does the host make the pairing, as
   the Approver chose. If the write fails, `connect` confirms nothing and no pairing is made.

The confirmation names the token the config held before, if any, only by its SHA-256, as a Vault
keeps a token: that token may be another host's, or a Vault's on the tool's machine, and never
leaves the machine. The host uses the hash to name its own pairing, if the token is one of its
own.

If the host refuses the confirmation (its Vault was locked meanwhile, a Group chosen is gone, or
the pairing couldn't be saved), it made no pairing. `connect` puts back the keefast server the
config held before, as it was, or takes its own back out if there was none, and says which. If
it can't, as when the config was changed meanwhile, it says so and names the backup of the
config as it was. Only keefast's own refusal counts as one. A proxy's error or a dropped
connection says nothing of whether the pairing was made, and a confirmation is safe to repeat,
so `connect` asks again. If keefast never answers, `connect` leaves the config as written and
says the pairing may or may not exist: `keefast-agent pairing list` on the host shows it if it
does, and `keefast-agent pairing revoke "<name>"` removes it.

**A pairing is in the Vault only once its requester has confirmed it holds the token.** Until
then the host keeps the request, and the Approver's answer, in memory alone: a requester killed
after approval, a connection dropped while waiting, a token nobody collects, or a host restarted
in between leaves no pairing behind, and nothing to revoke. An approval waits for its requester
to collect the token for the Approver timeout (60 seconds); a token collected waits five minutes
for its confirmation. A token handed over and never confirmed opens nothing.

A wait whose requester left goes on on the host for up to 20 seconds. If the approval lands
meanwhile, that wait takes the token with it: the approval is wasted, nothing is paired, and the
requester, asking again, is told to connect again.

If the Vault can't be saved when the requester confirms, the host revokes the new pairing in
memory at once and refuses the confirmation. The next save that succeeds still writes two
things of it: its subgroup in the Agent group, empty, and its record marked revoked, which no
token opens.

Denied, expired at the Approver timeout (60 seconds, as a prompt), refused because no Approver
is online, or the Vault locked: `connect` says which, exits non-zero, and writes nothing. If
the tool's config held another keefast server, `connect` says so: the Agent pairing of this
host whose token it held is still there, beside the new one, its token now only in the config's
backup, and `connect` says how to revoke it (`keefast-agent pairing revoke "<name>"`, or in the
Vault's settings).

The request is bound to a secret `connect` makes and never shows: only the SHA-256 of it is sent
with the request. The token is handed, once, only to whoever proves it has the secret; a second
ask gets nothing, and a newer wait for the same request replaces an older one. The confirmation
needs the secret and the token both. The tool, the name and the request's other fields can't
widen what the Approver grants. The name asked for is cut to 64 characters and stripped of
anything that isn't printable text before an Approver sees it or it names a pairing:
bidirectional and zero-width characters, the rest of Unicode's format characters and
default-ignorable code points, letters that show as blank (the Hangul fillers, the blank Braille
pattern), and controls. With nothing visible left, the pairing is named after the tool. A request
keefast can't read, or for a tool it doesn't connect, is refused (400) before anything of the
host is looked at, so it learns nothing of the host's state. The host never repeats what a
request sent in its answers.

The host keeps at most four requests waiting, and one per source address; it forgets each that
nobody answers at the Approver timeout. The source address is the peer's, or, when the peer is on
loopback (a proxy such as `tailscale serve` on the same machine), the one its `X-Forwarded-For`
names. Behind a proxy on another address, every requester shares that proxy's address, so only
one request waits at a time; over IPv6 a requester can use many addresses, so only the total of
four means anything.

**A stranger can keep every slot taken.** Anyone who can reach the host with four addresses,
or one IPv6 /64, can keep four requests waiting all the time. Real requests are then refused as
too many, and every Approver shows four requests, until you turn pairing requests off or put the
host out of the stranger's reach, as on a tailnet. None of them can be approved by mistake: their
codes are only the stranger's.

The request endpoints are `POST /connect/requests`, `/connect/requests/<id>/wait` and
`/connect/requests/<id>/confirm`, on the address Agents use. They need no token. They take only
`application/json` bodies of at most 4 KiB, and refuse any request with an `Origin` header, which
a browser sends with every POST: no web page can ask, wait or confirm, one on a name that
resolves to the host (DNS rebinding) included. They follow no redirects, nor does `connect`,
which also never goes from HTTPS to HTTP.

Pairing requests are on by default. `keefast-agent serve --no-pairing-requests` turns them off:
the endpoints answer as if they weren't there, and `connect` says the host doesn't take pairing
requests.

**An Approver's token is worth more with pairing requests on.** Whoever holds one can ask for a
pairing, approve it and collect it, so it can make an Agent pairing over the Whole Vault,
Unattended, with shells and interpreters, which outlives the Approver's revocation. Before,
an Approver could only answer prompts, and approve OAuth clients into subgroups of the Agent
group. Keep Approver tokens as you keep the Vault's Master key, revoke a lost one at once and
check the pairings it may have made, or turn pairing requests off.

`pairing add`, on the host, still makes a pairing without asking anyone.

### Pairing by OAuth

MCP clients that only sign in with OAuth, or that take just a URL (Executor, claude.ai
connectors, the MCP Inspector), pair through keefast's own OAuth 2.1 authorization server, as the
MCP authorization spec describes. Add the host by its URL, `https://agents.example.com/mcp`. The
client finds the server from the host's 401 answer, registers itself, and opens a consent page in
your browser. The page asks for no sign-in and no Master key: it shows an eight-letter code.
Approve that code either

- in keefast on a desktop paired as an [Approver](#approvers): a dialog names the client and
  where it returns to; type the code from the page, name the pairing, and tick the subgroups of
  the Agent group it also reads; or
- on the host:

  ```sh
  keefast-agent pairing approve ABCD-EFGH --name executor --read shared
  ```

  Without `--name`, the pairing is named as the client calls itself. Here `--read` names a
  subgroup of the Agent group, such as `shared`, and `--write` works as for `pairing add`. A
  subgroup Hidden from Agents is refused here as `--read` refuses it there, and the Approver's
  dialog doesn't offer it. To
  give an OAuth-paired Agent Groups elsewhere, or the whole Vault, change its scope afterwards in
  Vault settings → Agents.

Either way the Agent pairing is made in the Vault, with its subgroup, as `pairing add` makes
one, and the page sends your browser back to the client, which gets its tokens. Nobody approves
in ten minutes, and the page expires; Cancel on the page sends the client away. A client that is
paired already is let in again as the same pairing.

The client's tokens are kept, hashed, in `oauth.json` in the host's state directory: access
tokens last an hour, and refresh tokens rotate each time they are used. Revoke the pairing as any
other (`keefast-agent pairing revoke executor`, or in the desktop app), and its tokens stop
working as soon as the host has the change. Behind a proxy, the host builds the addresses it
publishes from the `X-Forwarded-Host` and `X-Forwarded-Proto` headers, or else from `Host`: let
your proxy set them (Caddy does by default; with nginx, `proxy_set_header`), or forward the public `Host`.

## Gateway pairings

A Gateway pairing is for another program's vault, such as agentes-chat's, which resolves values
for its own agents rather than using them through keefast: `keefast-agent pairing add --gateway
<name>`. Its token works only at `/gateway/v1/`, never at `/mcp`. Each Group of its scope, and its
own subgroup, carries a [Standing approval](#working-unattended) for as long as it is in the scope,
with no end date and no shells box, so it gets the values there without a prompt, except an Entry
marked [Always ask](#always-ask), whose resolve waits for an Approver. Nothing is stored for those
approvals: taking a Group out of its scope takes its approval with it.
[Connecting agentes-chat](agentes-chat.md) covers it.

## Self-signed certificates

With `--tls-cert` and a self-signed certificate, or one from your own CA, clients don't trust
the host by the public roots. Give each client that certificate (or the CA's) as a PEM file:

- the desktop: paste it under **Certificate** in **Settings → Agent hosts → Add host…**; it is
  kept with the host in `agent-hosts.json`;
- `keefast-agent run` and `store`: `export KEEFAST_AGENT_CA=/path/to/host-cert.pem`.

That certificate is then the only one trusted for that host: the public roots aren't. MCP
clients (Claude Code, Executor) use their own trust settings; a reverse proxy with ACME or
`tailscale serve` avoids all this.

## Using a secret in a command

An Agent with a shell uses a secret by running its program through `keefast-agent run`, on the
Agent's own machine, Linux or Windows:

```sh
export KEEFAST_AGENT_URL=https://agents.example.com/mcp   # the host, or its /mcp endpoint
export KEEFAST_AGENT_TOKEN=kfa_…                           # the Agent pairing's token
keefast-agent run --env GH_TOKEN=Dev/GitHub/token#password -- gh auth status
```

Each `--env NAME=<Secret reference>` names a value: an Entry's UUID or its path from the Vault's
root Group (`list_secrets` shows it), then `#` and a field (`password`, `username`, `url`, or a custom field's name). A path
that matches two Entries in the pairing's scope, a field the Entry hasn't got, or an Entry the
pairing can't read is an error that names the reference. `run` asks the host for the values (at `/agent/use-secrets`,
with the same token), starts the program with them in its environment, and passes its exit code
through; it exits with 125 when keefast refuses or can't be reached. The values are replaced by
`[redacted by keefast]` in the program's output, even when written in pieces. That is best
effort: a program that encodes a value, or writes it to a file, gets past it.

The host decides every use of each Entry by these rules, in order; the first that answers
decides:

1. **Always ask**, a mark on the Entry: every use asks, whatever comes after (see
   [Always ask](#always-ask)).
2. The **Agent access decision** remembered for that pairing, Entry and program (by its
   executable's name: `gh`, whether it is `/usr/bin/gh` or `gh.exe`). Approving `gh` doesn't
   approve `curl`, and a remembered deny wins over a Standing approval.
3. A **Standing approval** for the pairing on the nearest Group, at or above the Entry, that
   carries one (see [Working unattended](#working-unattended)).
4. The Vault's **Default agent policy**: ask, or always deny. It never allows anything by
   itself; set it in keefast on a desktop, under Vault settings → Agents.

Shells and interpreters can run anything, so no decision for them is ever remembered, and they ask
unless a Standing approval with "also shells and interpreters" ticked covers them. That covers
every program that allowing amounts to allowing any program, as part of its ordinary job: shells
(`sh`, `bash`, `pwsh`, `cmd`, …), interpreters and their package runners (`python…`, `node`,
`java`, `go`, `npx`, `pip`, …), programs that start another (`env`, `xargs`, `sudo`, `setsid`,
`nix-shell`, …), remote and container launchers (`ssh`, `docker`, `kubectl`, …), task runners
and build tools, which run what a project's files say (`make`, `npm`, `cargo`, `just`, `gradle`,
…), and editors and terminal multiplexers (`vim`, `tmux`, …). A version of one, such as
`ruby3.2` or `node-20`, is the same program. Programs with a narrow job that merely have an
option to run another, such as `sed`, `rsync`, `curl`, `psql` or `openssl`, can be remembered;
the prompt shows their whole command line. An allow remembered for a program before keefast
knew it as one of these is ignored, and the use goes on to a Standing approval and the Default
agent policy; a deny still denies.

When nothing allows or denies the use, the host asks its **Approvers** (below). With none
connected, the use is denied at once, and `run` says why: for a shell or an interpreter, that only
a Standing approval with its shells box ticked lets it run unasked. When a use names Entries that
are allowed without asking and one that is asked about, the others are decided again once the user
answers, and nothing is handed out unless each is still allowed: an approval that ended, or was
removed, while the prompt was open refuses the use, and a retry asks about that Entry too. A
program can also be allowed ahead of time in the desktop app: open the Entry, and under **Agents**
add the program for the pairing (**+ Program**, or **+ Host** for an `http_request`). The decision
is saved in the Vault, and the host picks it up when it Merges the Vault file.

### Always ask

A few secrets should be asked about every time, whatever was allowed before. In the desktop app,
open the Entry and turn on **Agents → Always ask**. Every use of it by any pairing then asks an
Approver: `run` and `http_request` each time, whatever Agent access decision is remembered for
the program or host, allow or deny, whatever a Standing approval on its Group allows, with or
without "also shells and interpreters", one migrated from always allow included, and whatever the
Default agent policy says, ask or always deny. The prompt offers to allow once or deny, never to remember, and the decisions already
remembered are kept for when you turn the mark off. With no Approver online, the use is denied at
once. A `run` that names several Entries asks about each one marked Always ask; the others are
decided as usual. The log records each such use as decided by Always ask. `reveal_secret` keeps
its own rule ([below](#revealing-a-secret)), which the mark doesn't loosen, and an Entry that is
also Hidden from Agents is unknown to every pairing, so nothing is asked about it.

A [Gateway pairing](#gateway-pairings)'s resolve of an Entry marked Always ask asks too, whatever
the Standing approval its Groups carry: the prompt names the gateway, the Entry and, marked as its
unverified claim, whom the gateway says it is for. The resolve waits for the answer without
holding the Vault, for 45 seconds rather than a minute, so the refusal reaches a gateway that
gives up after a minute before it does. An allow hands it the value once; anything else answers it
`not_approved`, a refusal of its own that the gateway tells apart from not found, not writable and
locked, with a `reason`: `denied` (`403`), `unanswered`, `no_approver` or `too_many_waiting`
(`429`). At most 4 of one Gateway pairing's resolves wait at once, as for any pairing
([Approvers](#approvers)); the next is refused at once, logged, and shown to nobody. A gateway
that hangs up withdraws its prompt from every Approver. See
[Connecting agentes-chat](agentes-chat.md#always-ask). The gateway still lists the Entry. A reverse
proxy in front of the host needs a read timeout longer than those 45 seconds: nginx's default
`proxy_read_timeout`, 60 seconds, is; Caddy's `reverse_proxy` has none by default. The mark is kept in the Vault and survives a Merge, like the Entry's other Agent
settings.

## Working unattended

An Agent that must work while nobody is at an Approver, such as a nightly job on another machine,
needs a **Standing approval**. In keefast on a desktop, open Vault settings → Agents, and under
the pairing choose **Standing approvals… → Add a Standing approval…**:

- **Group**: one the pairing reaches, from its own subgroup to the Whole Vault. The approval
  covers the Group's subgroups too.
- **Ends after a day I choose**: the last day it allows. It stops at the end of that day in the
  desktop's time zone, kept in the Vault as that instant, so a host in another time zone, or one
  that never restarts, stops at the same moment. Without one, it lasts until you remove it.
- **also shells and interpreters**: unticked by default, so a program keefast knows as a shell or
  an interpreter (`bash`, `python`…) still asks. A program it doesn't recognise as one is covered
  like any other.

Then `run` and `http_request` use that Group's Entries without a prompt, even with no Approver
online. A `run` naming secrets from several Groups goes ahead unasked only if each is allowed. A
Standing approval never covers `reveal_secret`, which always asks, and never widens what the
pairing reaches: it allows only Entries its scope already reaches. Narrowing the pairing's Pairing
scope removes its approvals on the Groups it no longer reaches, so widening it again doesn't bring
them back. An approval whose Group is moved out of reach, or to the Recycle Bin, is kept but allows
nothing until the Group is back.

Only the nearest Group carrying a Standing approval for the pairing counts. An approval on
`Dev/CI` without the shells box, beside one on `Dev` with it, makes `bash` ask for `Dev/CI`'s
Entries; an approval that ended on `Dev/CI` makes its Entries ask whatever `Dev`'s allows.
An approval written by a later keefast that this one can't read in full allows nothing and,
like an ended one, makes its Group's Entries ask; Vault settings shows it, to be removed.
Removing an approval holds from the next request, once the host has Merged the Vault file. A
removal is timed after the approval it removes, so it wins the Merge even when made on a machine
whose clock is behind the one that gave the approval (ADR 0005, update 2026-12-17); only two
changes made on copies that never saw each other's go by their clocks. An end date is checked
against each host's own clock: a host whose clock is behind, or set back, treats an ended approval as live
until its clock passes the end. Standing approvals live in the Vault, one per pairing and Group,
so a Merge keeps those given on different desktops.

A Vault an older keefast saved with a Default agent policy of always allow keeps working
unattended. When the host unlocks it, and after any Merge that brings always allow back, each
Agent pairing that isn't revoked gets a Standing approval with no end date and the shells box
unticked on the outermost Groups it reaches among its own subgroup and the Groups of its scope: a
Group inside another of them gets none, so a Whole Vault pairing gets one approval, on the top
Group, and neither does a Group Hidden from Agents, which then asks once the mark is cleared. The policy becomes ask, and the host saves the Vault file at once. It never touches a Group
the pairing already has an approval for, or had one removed from, and leaves Gateway pairings
alone: each Group a gateway is given carries a Standing approval already, without one stored. What it writes is dated from when always allow was stored, so a change you made since, on
any machine, wins over it in a Merge. Narrowing the pairing's scope later removes the approval on
a Group it no longer reaches, and its own subgroup then asks: add an approval there if it should
keep working unattended. Always allow never allows anything by itself.

If the Vault file can't be saved, the host still decides each use by the migrated settings, but it
can't lock until the Vault file is writable again: `keefast-agent lock` fails, and `status` says
the host is locking, until `keefast-agent unlock` calls the lock off (see
[Serving and unlocking](#serving-and-unlocking)).

## Using a secret in an HTTP request

An Agent with only MCP calls the `http_request` tool. It gives the method, the URL, headers, a
body and basic auth, with `{{secret:<Secret reference>}}` where a value goes:

```json
{
  "method": "GET",
  "url": "https://api.github.com/user",
  "headers": { "Authorization": "Bearer {{secret:Dev/GitHub/token#password}}" }
}
```

The host sends the request itself and returns the status, headers and body, with every value it
put in replaced by `[redacted by keefast]`. Placeholders may go in the URL's path and query,
header values, the body and basic auth, but not the URL's host.

A secret goes only to its Entry's **allowed hosts**, which start empty: in the desktop app, open
the Entry and add them under **Agents → Allowed hosts** (`api.github.com`, or `*.github.com` for
its subdomains). Every redirect is checked against them again before it is followed. Requests to
private, loopback and link-local addresses are refused, after DNS and on every redirect, unless
the Entry names that host exactly; plain `http` is allowed only to such a host. Requests are
checked against Agent access decisions by host (`api.github.com`), and asked about like a
program. Limits: 1 MiB request and response bodies (a longer response is cut off and says so),
five redirects, 30 seconds a hop. The host makes these requests from its own network, so a
firewall in front of it applies.

## Revealing a secret

Rarely, a value must itself reach the model, such as a secret it has to write into a config file.
The `reveal_secret` MCP tool returns one value, but only for an Entry you marked **Agents may
reveal** in the desktop app (open the Entry, then **Agents → Agents may reveal**). Any other
Entry is refused at once, without asking you. A reveal of a marked Entry asks an Approver every
time, whatever decisions or Default agent policy say, and the answer is never remembered; with no
Approver online it is refused, and a Default agent policy of deny refuses it too. The log records
it as `reveal`, with the Entry and field, never the value.

## Creating secrets

A pairing made with `--write` (or with **Creates Entries in its own subgroup** checked in
the desktop app's Vault settings → Agents) can save secrets in its own subgroup without seeing
them. With MCP, the `create_entry` tool makes an Entry there, with a title, username, URL, tags
and non-secret custom fields, and can have keefast generate its password, which is never
returned. With a shell, `keefast-agent store` saves a value it reads from its input:

```sh
mint-token | keefast-agent store Agents/ci/deploy-token#token
```

It sets that field (`password`, `username`, `url`, or a custom field, stored protected) on the
Entry `Agents/ci/deploy-token`, in the pairing's own subgroup, creating the Entry if it isn't there, and prints its Secret references,
never the value. The one line break ending the input is dropped. It reaches the host as `run`
does, through `KEEFAST_AGENT_URL` and `KEEFAST_AGENT_TOKEN`, at `/agent/store`.

Agents write only Entries directly in their own subgroup, never one they merely read, and never
delete. A changed Entry keeps its previous version in its history, so you can see and restore
what an Agent changed in the desktop app.

### Writing anywhere in its scope

**May write in its scope**, off by default, lets a pairing that creates Entries also create them
in any Group of its Pairing scope and change fields of any Entry it reaches. Turn it on in the
desktop app, in Vault settings → Agents → the pairing's **Access…**; it can't be turned on while
**Creates Entries in its own subgroup** is off. `pairing add` has no flag for it: the host picks
the switch up when it Merges the Vault file, as it picks up a new pairing.

`create_entry` takes a `group`: the Group's path from the root Group, such as `Infrastructure`
or `Infrastructure/DNS`, or its UUID, or `/` for the root Group of a Whole Vault pairing. Without one
it writes to the pairing's own subgroup, as before. A Group outside the scope, Hidden from
Agents or in the Recycle Bin answers exactly as one that doesn't exist; a path two Groups share
is refused, to be named by UUID; a title with a `/`, or a character that reads as one such as
the fullwidth `／`, is refused, to be given as `group`.
`create_entry` never replaces an Entry of the same title. `keefast-agent store` names an Entry
anywhere in the scope, such as `Infrastructure/Cloudflare#password`; it creates the Entry if
its Group is in scope and the Entry isn't there, and never creates a Group.

What the switch never reaches, whatever a Standing approval says:

- **Anything under the Agent group but its own subgroup.** Not the Agent group itself, not
  another pairing's own subgroup or a Group nested in one, not the subgroup a revoked pairing
  left behind, and not a Group someone made there by hand: only the pairing whose subgroup it is
  writes there, so a new pairing given a revoked one's name finds nothing planted in its
  subgroup. Where one pairing's own subgroup is moved into another's, the nearer one decides:
  `Agents/claude/codex` and all in it is codex's alone, not claude's. A pairing still reads all
  of these if its scope holds them.
- **Where an Entry is for.** Outside its own subgroup, a pairing never changes an Entry's `url`
  or the other URLs KeePassXC keeps in `KP2A_URL…` fields, which browser filling and Gateways
  read to decide where its password goes: you change those in keefast. It may set the password,
  the username, an OTP seed and other custom fields. A new Entry may have a URL.
- **History, silently.** A change outside its own subgroup that would push a version out of the
  Entry's history (more than the Vault's 10 versions, or 6 MiB) always asks. The prompt says how
  many of the oldest versions go, and when the version the change replaces can't be kept either,
  as when the Entry alone is bigger than the history holds or the Vault keeps no history, it says
  plainly that the change can't be undone from history. With no Approver online it is refused.
  In its own subgroup a change that drops versions goes ahead unasked, as it always did, but a
  prompt shown there for another reason, such as an Entry marked Always ask, says what goes
  just the same.

Anywhere, its own subgroup included, a title or the name of a new field must be one line,
without characters that show as nothing or reorder the text around them, and at most 512
characters: anything else is refused, never cleaned, so the prompt shows exactly what is
written. A value is at most 64 KiB, `create_entry` sets at most 32 custom fields and 32 tags,
and a generated passphrase's separator is at most 16 characters. A field the Entry already has
is always named by its exact name.

Outside its own subgroup, a title written by `store` must also have no spaces at either end
(`create_entry` trims them, as it always has), and a Gateway's login title may not have a `/`
or a character that reads as one, which `POST /logins` would otherwise turn into a path to
another Group; in its own subgroup a login's title may still have one, as before. A new title that reads as an Entry's in the same
Group is refused as the same title is, and so is a new field whose name reads like one of the
Entry's own fields or another field it has. Names are compared as Unicode reads them:
compatibility composition, then case folding, then spaces collapsed, so `GITHUB`, `GitHub`,
the mathematical bold `𝐆𝐢𝐭𝐇𝐮𝐛`, and `Café` written with one character or with `e` and a
combining accent all read alike. Letters of different scripts that merely look alike, such as a
Cyrillic `і` in `GіtHub`, are told apart: confusables across scripts are not caught.

Each such write is decided as follows, never by an answer remembered for a program or host:

1. An Entry marked **Always ask** asks every time, even in the pairing's own subgroup, and
   with the switch off too.
2. A write in the pairing's own subgroup goes ahead unasked, as without the switch.
3. A Standing approval in force on the nearest Group that has one lets it through unattended,
   unless it would drop a version from the Entry's history, which asks. The shells box doesn't
   matter: a write runs no program.
4. Otherwise the Default agent policy decides: ask, or deny unasked.

A write prompt names the pairing, the Entry or the Group and title of the new one, and the
fields' names, never a value, and never offers to remember the answer. With no Approver online
it is refused. If the switch is turned off, the pairing revoked or the host locked while the
prompt waits, nothing is written. For the Entry itself, when the answer comes:

- **Its title or its Group's path is no longer what the prompt showed**, renamed or moved,
  even to a title that reads like the old one, whether the pairing named it by path or by UUID:
  nothing is written, and the refusal says the
  Entry changed while asked (`changed` for a gateway). Another Entry taking its path is refused
  the same way, and so is a change that would by then push more out of its history than the
  prompt said, wherever the prompt was shown, its own subgroup included.
- **You edited something else of it** while the prompt waited: the allowed write goes ahead on
  top of your edit, which stays in the Entry's history.
- **It was hidden from Agents, put in the Recycle Bin or taken out of the scope**: nothing is
  written, answered as an Entry that doesn't exist (`not_found` for a gateway).

An Entry Hidden from Agents is never written: a `store` to its path makes a new Entry beside it,
as for an Entry that doesn't exist.

Every write, and every refused one, is in the Activity: the Entry, or the path the pairing named
when there is none, the field's name, why, and the rule that decided it, never a value. An allow
that came to nothing says why, such as "allowed once at a prompt, but keefast was locked before
it was written".

Without the switch, writes outside the own subgroup are refused as before, and the error says
how to allow them; a Group the pairing reads is not told apart from one it doesn't.

Write prompts reach Approvers as an event of their own, which a desktop keefast too old to know
writes ignores: there the write waits unanswered and writes nothing. Update the desktop to
answer them.

## Approvers

An Approver is a desktop keefast paired with the host, which shows its prompts: the pairing, the
Entry, and the whole command line. Allow or deny, once or remembered for that program; a
remembered answer is saved in the Vault as an Agent access decision, so it reaches every host
serving it, and the prompt doesn't come back. Shells and interpreters ask every time, and so does
an Entry marked [Always ask](#always-ask), whose prompt says so and offers no remembering; a
Gateway pairing's resolve of one shows as a Gateway request, with whom it says it is for. A prompt
nobody answers within 60 seconds is denied, a Gateway's resolve's within 45; the countdown shows
what is left. With several Approvers, the first answer wins and the others dismiss the prompt.
At most 4 of one pairing's prompts wait at once: an Agent pairing's `run`s, `http_request`s,
reveals and writes together, or a Gateway pairing's resolves and writes. Past that, a use that
would ask is refused at once, logged, and shown to nobody, and the Agent is told that too many of
its pairing's prompts already wait and to try again once you have answered (`keefast-agent run`
and `store` get `429` and `too_many_waiting`). A `run` that names several Entries asks about them
one at a time, so it holds one of the 4. Another pairing's prompts are unaffected, and so is a use
that needs no prompt, such as one a Standing approval allows.
"With no Approver online" means none connected when the prompt is asked: one asked while an
Approver was connected keeps waiting if it disconnects, since a desktop that reconnects, as one
waking from sleep does, is shown the prompts still waiting, and with none back it ends as
unanswered when its time runs out.

The first Approver is paired on the host, since there is no Approver yet to approve it. Pairing
works while the Vault is locked:

```sh
keefast-agent pairing approver laptop     # prints the Approver's token, once
keefast-agent pairing approvers           # lists them
keefast-agent pairing revoke-approver laptop
```

In keefast on that desktop, open **Settings → Agent hosts**, choose **Add host…**, and give the
address Agents use (`https://agents.example.com`, with or without `/mcp`) and the token. The
desktop keeps the address in `agent-hosts.json` in its config directory and the token in the OS
secret store, and holds a stream of server-sent events open to the host
(`GET /approver/events`, with the token as a bearer token) while keefast runs, in the Tray
too; it answers at `POST /approver/prompts/<id>`. The host keeps each Approver's token hash in
`approvers.json` in its state directory, not in the Vault: Approvers belong to the host, and they
connect while it is locked. The desktop checks the host's certificate against the usual public
roots, unless you paste the host's own certificate under **Certificate** when adding it (see
[Self-signed certificates](#self-signed-certificates)).

Approvers also see MCP clients asking to pair [by OAuth](#pairing-by-oauth), and approve them
by typing the code the client's consent page shows, and tools on other machines asking to pair
with [`keefast-agent connect`](#connecting-a-tool-from-another-machine), which they approve by
typing the code `connect` printed: the host never sends it to an Approver, and refuses an
approval without the right one. They answer at `POST /approver/pairing-requests/<id>`: `422`
`wrong_code` for a wrong code, `409` `denied` for the fifth, which denies the request. The
desktop marks a request it started itself (from **Connect…**, below) and shows it first:
approving it sends that desktop's own code, so there is nothing to type, and takes a click, not
Enter. Any other is marked as not started there and asks for the code; Enter in the code field
approves, as nothing is granted without the right code. It says to deny a request you don't
recognise, which needs no code, and, when more wait, that the code you have may be one of
theirs; a wrong code typed then says so too. An Approver older
than this ignores such a request, so `connect` waits until it expires: with only older Approvers
online, it always does.

A desktop that is an Approver for the host can also connect an AI tool on its own computer to
the host: in **Vault settings → Agents → AI tools → Connect…**, choose the host under
**Connect to**. It asks the host as `keefast-agent connect` does and shows the code, and the
request comes to that desktop's own Approver dialog with the others, marked as started there:
approving it there sends the code for you. On another Approver of the host, type the code the
Connect dialog shows. It says
before connecting what the tool's config holds, as Connect to a Vault does, and once connected
revokes the Agent pairing of an unlocked Vault on that desktop whose token the config held,
leaves a Gateway pairing's, and names a pairing of the host itself, which stays. The host's
certificate, when you gave one, is kept beside `agent-hosts.json` as `agent-host-<id>.pem`, for
the tool's config to point `KEEFAST_AGENT_CA` at, and removed with the host.

Revoking an Approver stops its token at once for answers and new streams; a stream it holds open
keeps showing prompts, which it can no longer answer, until it reconnects (within five minutes).

## The audit log

Every list, use, `http_request`, `create_entry`, `store` and `reveal_secret` is recorded, with
the time, the pairing, the Entry, the program (or an HTTP request's method and host, or the
field stored or revealed), whether it was allowed and what decided it (a prompt's answer, the
answer at an Always ask prompt, a remembered decision, a Standing approval, the Default agent
policy), never a value, in `audit.log` in the state
directory (`--state-dir`). A [Gateway pairing](#gateway-pairings)'s lists, resolves and login
writes are recorded too, with whom the gateway said they were for, marked unverified. So is
what became of each [pairing request](#connecting-a-tool-from-another-machine), never the token:
an Approver's answer (`pairing_request`, approved or denied, with the Approver, and the tool and
the address it came from, marked unverified; a request denied for too many wrong codes says so,
never the code nor what was typed), and the pairing made once its requester confirmed
(`pair`). Requests refused at once (no Approver online, the Vault locked, too many waiting) and
requests nobody answered aren't recorded one by one, as anyone who reaches the host could send
them. They are counted, and written as one record (`N pairing requests refused or left
unanswered`): the first at once, then what was counted since once the hour is up, which `serve`
checks every minute. Locking the Vault, or stopping `serve` (SIGTERM or Ctrl-C), writes what is
counted at once, so none is lost. A request keefast can't read isn't counted. The log is
append-only and readable only by the host's user. Read it over the admin socket:

```sh
keefast-agent log              # the last 50 records
keefast-agent log --lines 500
```

A use no one was asked about reads `allowed by Standing approval`.

or in keefast on an [Approver](#approvers), under **Settings → Agent hosts → Activity**, which
filters it by pairing, Entry and outcome.

The log is rotated by size: when it would grow past `--log-max-size` (4M by default; a number of
bytes, or with a K, M or G suffix) it becomes `audit.log.1`, the older ones move up, and only
`--log-keep` of them are kept (4 by default; 0 keeps none). The two together bound the log's
disk use and how far back it reaches:

```sh
keefast-agent serve --vault /srv/agents.kdbx --log-max-size 64M --log-keep 30
```

## Unattended unlock

By default a reboot leaves the host locked until someone unlocks it. To have it unlock by
itself at startup, opt in:

```sh
keefast-agent serve --vault /srv/agents.kdbx --unattended-key-file /etc/keefast/agents.keyx
keefast-agent serve --vault /srv/agents.kdbx --unattended-password
```

`--unattended-password` uses the password kept in the host user's OS secret store, which
`keefast-agent unlock --remember` puts there. **The Vault then loses its protection at rest:**
whoever can read that Key file or secret store can open it. The host warns about this each time
it starts. Serve a Vault kept only for Agents if you do this.

## Changes made elsewhere

Like the desktop app, the host Merges changes made to its Vault file elsewhere: a local Vault
file is watched, and a Dropbox one checked every 30 seconds. A Dropbox Vault file needs
`KEEFAST_DROPBOX_APP_KEY`, and a Dropbox account connected for the host's user. Connect one as
that user, over ssh if need be:

```sh
keefast-agent dropbox connect
```

It prints a Dropbox page to open in a browser on any machine; Dropbox shows a code there, which
you type back in. The tokens go to that user's OS secret store (the Secret Service on Linux), where
`serve` finds them, as the desktop app keeps its own. A system service without a Secret Service,
such as the NixOS module's, can't use Dropbox: keefast has no secret store of its own for servers
(see the spec's Out of Scope); serve a local Vault file there, kept in step by your own sync.

`--state-dir <dir>` is where the host keeps its own state, such as the cached copy of a Dropbox
Vault file and the audit log; it defaults to `$XDG_STATE_HOME/keefast-agent`.

## On NixOS

The flake has a NixOS module, `services.keefast-agent`. It runs `keefast-agent serve` as a
system service under a user of its own, `keefast-agent`, with its state in
`/var/lib/keefast-agent`, its admin socket at `/run/keefast-agent/admin.sock`, and systemd
hardening (`ProtectSystem=strict`, `NoNewPrivileges`, no capabilities, a system call filter).
It puts `keefast-agent` on the PATH with `KEEFAST_AGENT_ADMIN_SOCKET` set, so `keefast-agent
unlock` finds the host by itself.

```nix
{
  inputs.keefast.url = "github:arthur-er/keefast";

  outputs = { nixpkgs, keefast, ... }: {
    nixosConfigurations.server = nixpkgs.lib.nixosSystem {
      system = "x86_64-linux";
      modules = [
        keefast.nixosModules.default
        {
          services.keefast-agent = {
            enable = true;
            vault = "/var/lib/keefast-agent/agents.kdbx";
            adminGroup = "keefast-operators";
          };
          users.users.alice.extraGroups = [ "keefast-operators" ];
        }
      ];
    };
  };
}
```

| Option | Default | What it does |
|---|---|---|
| `enable` | `false` | Runs the Headless host. |
| `package` | the flake's `keefast-agent` | The `keefast-agent` package (also `packages.<system>.keefast-agent`, or `pkgs.keefast-agent` from the overlay). |
| `vault` | (required) | The Vault file: a path, or `dropbox:/path`. The `keefast-agent` user must read and write it; outside `/var/lib/keefast-agent` its directory is made writable to the service. |
| `listen` | `"127.0.0.1:7807"` | The address and port Agents reach the host on. Anything but loopback needs `tls`: the system refuses to build without it, as `serve` refuses to start. |
| `tls.certFile`, `tls.keyFile` | `null` | PEM certificate chain and private key for built-in TLS. Both or neither. |
| `adminGroup` | `null` | A group whose members may `unlock`, `lock`, `status` and `pairing` the host over its admin socket; made if missing. Without one, only root and `keefast-agent` can (`sudo keefast-agent unlock`). |
| `unattendedUnlock.keyFile` | `null` | Unlock at startup from this Key file, for a Vault whose Master key is the Key file alone. The Vault loses its protection at rest, and the host warns about it each time it starts. |
| `auditLog.maxSize` | `"4M"` | The size the [audit log](#the-audit-log) is rotated at (`--log-max-size`). |
| `auditLog.keep` | `4` | How many rotated audit log files are kept (`--log-keep`). |
| `pairingRequests` | `true` | Takes [pairing requests](#connecting-a-tool-from-another-machine); off, `--no-pairing-requests`. |
| `openFirewall` | `false` | Opens `listen`'s port. |
| `extraArgs` | `[ ]` | More arguments for `keefast-agent serve`. |

The TLS files and the unattended Key file reach the service as systemd credentials
(`LoadCredential`), so they can stay readable by root alone. Give them as strings, not Nix
paths, so they stay out of the Nix store. Unattended unlock from a password in the OS secret
store isn't offered: a system service has no secret store to keep it in.

A NixOS VM test (`nix build .#checks.x86_64-linux.headless-host`, part of `nix flake check`;
it needs KVM, so CI, whose runners have none, skips it and it is run locally) boots the service, unlocks it over the admin socket, and checks it is locked
again after a restart.
