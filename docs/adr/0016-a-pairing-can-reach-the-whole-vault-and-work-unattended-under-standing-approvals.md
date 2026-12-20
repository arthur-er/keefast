# A pairing can reach the whole Vault, and works unattended only under Standing approvals

ADR 0012 made the Agent group the one part of a Vault an Agent could see, and gave the user one way to say yes ahead of time: an Agent access decision, remembered per pairing, Entry and program or host, or a Default agent policy of always allow. Two needs broke that. Some users want their agents to use the whole Vault, not a Group of copies kept for them; most still don't, so the narrow setup has to stay the default. And agents should do work on the user's behalf while nobody is there to answer, from another machine too, with some passwords still asked for every time. One decision per Entry and program can't be given ahead of time for a Vault of hundreds of Entries, and always allow gives everything, to every pairing, for ever.

So a **Pairing scope** is now any Groups of the Vault, up to the whole Vault, and unattended use comes only from a **Standing approval**.

## Decisions

- **Scope is Groups anywhere.** A pairing reaches the Groups it was given and their subgroups, the root Group included, never the Recycle Bin. The **Agent group** keeps one job: holding each pairing's own subgroup, where what it creates is written.
- **Hidden from Agents** is a mark on a Group or an Entry that keeps it out of every pairing's scope, whatever the scope says. Set once, it holds for every pairing made later.
- **Narrow by default.** Connect, in the app or with `keefast-agent connect <tool> --host …` on another machine, asks three things: the Vault, the scope (the Agent group by default, chosen Groups, or the whole Vault), and whether the pairing works unattended (off by default). On another machine the requester shows a short code that the user types into an Approver to approve it, as OAuth consent does, and the tool's config gets the token without anyone copying it.
- **A Standing approval** sits on one Group of a pairing's scope and covers its subgroups. It lasts until the user removes it or until a date they chose. It covers only uses and writes that keep the value from the model (`run`, `http_request`, `store`, `create_entry`, a gateway's resolve), never `reveal_secret`, which still asks every time. It covers shells and interpreters only if the user ticks that box when granting it, since `bash` can do anything with a secret and keefast otherwise never remembers a yes for one.
- **Always ask** is a mark on an Entry that makes every use by any pairing, a gateway included, ask the user. With no Approver online, the use is denied.
- **One order decides.** Always ask, then a remembered Agent access decision for the Entry and program or host (so a remembered deny beats a Standing approval), then a Standing approval on the Entry's Group, then the Default agent policy.
- **The Default agent policy never allows.** It is ask or always deny. Always allow is gone: it did what a Standing approval on every scope would, without the expiry, the shells box or a pairing to tie it to. A Vault set to always allow becomes, when it opens, a Standing approval on each pairing's scope, with no end date and the shells box unticked.
- **Gateways are pairings like any other.** A Gateway pairing takes the same scopes, and every Group it is given carries a Standing approval, which is what ADR 0015 meant by "its subgroups are the approval". Its resolve of an Always ask Entry now waits for an Approver.
- **Writes are narrow unless the user widens them.** A pairing writes to its own subgroup. With "may write in its scope", off by default, it may also create Entries in any Group it reaches and change fields of Entries it reaches, each change kept in the Entry's history.
- **Remote unattended work goes through a Headless host.** The desktop app still locks when idle and doesn't count Agent calls as activity, and its socket can't be reached from another machine. Unattended work from machine B reaches a Headless host on machine A. `http_request` keeps the value on A, `run` and a gateway's resolve send it over TLS to B, and an Always ask use prompts the user's Approver.
- **Secret references start at the root.** A path is from the Vault's root Group, such as `Dev/GitHub/token#password`. Paths relative to the Agent group are dropped without a fallback, since keefast is before 1.0.
- **Listings never show any part of a password.** `list_secrets` drops the last four characters it used to show, since a scope can now hold every personal login.

## Considered and rejected

- **Pointing the Agent group at the root Group.** One setting, but each pairing's own subgroup would land among the user's Groups, and "Agent group" would stop meaning anything.
- **No boundary at all, every pairing seeing the whole Vault.** Simplest, but forces on every user what only some want.
- **"Whole Vault except these Groups" on each pairing.** Repeated at every Connect, and no single place answers "can any agent see my bank?".
- **keypaste's rules by field type** (Ask, Allow or Block per type, per agent). A third axis that cuts across Groups, making "why was this allowed?" hard to answer.
- **"Always allow until the Vault locks"**, as keypaste offers. On a Headless host that stays unlocked it means until the server restarts, which is not a duration anyone chooses.
- **Hiding Always ask Entries from gateways.** It would make those passwords unusable from agentes-chat, where asking each time is the point.

## Consequences

- **ADR 0012's boundary moves.** "Agents see only the Agent group" becomes "a pairing sees its scope, never what is Hidden from Agents". Its promise that the model rarely sees a value holds: a Standing approval never covers a reveal.
- **ADR 0015's "no prompt"** holds except for Always ask Entries, whose resolve now waits up to the Approver's timeout and is denied with no Approver online.
- **ADR 0004 gains wider damage from a stolen token**: see its update of 2026-12-16.
- **Values the Vault doesn't hold**, typed by the user into a prompt, reach a `run` as a one-use **Handle** and are never stored. That follows from this ADR but is specified with it, later.

## Update 2026-12-18: a gateway's Standing approvals follow from its scope

"Every Group it is given carries a Standing approval" is a rule, not an item stored for each Group as an Agent pairing's Standing approvals are. Each Group of a Gateway pairing's scope, and its own subgroup, carries one for as long as it is in the scope, with no end date and no shells box, and nothing is stored for it. The decision reads it as the Standing approval step of "One order decides", and the audit log names it so, as `standing_approval`; a gateway's resolve is never left to the Default agent policy, as #213 says only Always ask and Standing approvals apply to it.

- **Stored approvals were rejected.** One removed or ended would leave its Group's Entries to the Default agent policy, which asks, so a gateway's 3am resolve would wait for nobody, the failure ADR 0015 made its Groups the approval to avoid. They would also need a migration for every Gateway pairing made before them, dated so that every copy of the Vault writes the same items, and emptying whenever a Group leaves the scope or the pairing is revoked, so that a Merge with an older copy can't bring one back. With nothing stored, a gateway made before keeps resolving on every copy, and taking a Group out of its scope or revoking it leaves nothing to Merge.
- **No end date.** To have a gateway stop using a Group, take the Group out of its scope; to stop it using one Entry, mark the Entry Hidden from Agents, or Always ask to be asked each time.
- **Always ask** asks the Approvers about each resolve, and waits for the answer without holding the Vault, for 45 seconds, less than the minute a gateway such as agentes-chat waits for keefast. Denied, unanswered, with no Approver online, or past 4 of the pairing's resolves waiting at once, the resolve is refused as `not_approved`, which a gateway tells apart from `not_found`, `not_writable` and `locked`, with a `reason`: `denied` is `403`, the others `429`, as each may work later and a client that doesn't know the code then hears "try again later" rather than that its token was refused. The answer is never remembered. A gateway that hangs up withdraws its prompt.
- **The decision can't do otherwise.** A gateway's resolve is decided by Always ask and its Groups' Standing approval alone, given the Entry its scope reached, so it can't be denied, or asked about under the Default agent policy, by a rule that doesn't apply to it; Standing approval items stored for a Gateway pairing are never read.

## Update 2026-12-19: an Agent pairing's prompts wait 4 at a time, as a gateway's do

A pairing's token could have its host ask the user about as many uses at once as it liked, each holding a thread for up to the Approver's minute, burying the user in prompts and stalling the host's other pairings (#262). A Gateway pairing's resolves and writes were already held to 4 waiting at once; an Agent pairing's `run`, `http_request`, `reveal_secret` and writes now are too, with the same limit, counted by the Approver hub per pairing, on a Headless host and in the desktop app. Past it, a use that would ask is refused at once, saying why, logged, and shown to nobody, and the Agent hears "try again later" rather than "denied". A `run` naming several Entries asks about them in turn, so it holds one prompt at a time, and 4 leaves room for a few Agents' work in parallel under one pairing. Uses a Standing approval or a remembered answer allows ask nothing and are untouched. Pairing requests and OAuth consents keep their own limits.
