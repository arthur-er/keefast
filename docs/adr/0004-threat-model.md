# Threat model: protect at rest, against the web, and when unattended, but not against same-user malware

keefast defends against: theft of the Vault file or the disk, malicious websites and page scripts trying to obtain credentials through the Companion extension, clipboard leakage (auto-clear), and an unlocked machine left unattended (auto-lock on idle, OS lock and suspend). Malware running as the same OS user is explicitly out of scope. Keys and decrypted secrets are zeroized on a best-effort basis (`zeroize`/`secrecy`), but we deliberately do not contort the GPUI layer to eliminate every in-memory copy of displayed text.

## Update 2026-10-10: Plugins the user installs

A malicious Plugin the user installed is now in scope. ADR 0009 confines Plugins to a WASM sandbox with no network or filesystem access, and limits what they can do to the Plugin capabilities the user granted.

## Update 2026-10-28: Other users on the same machine

Another local user is in scope for the link between the native host and keefast. On Windows, anyone could create the named pipe first and so receive what the browser sends; on Linux, the socket could fall back to the shared temp directory. Now keefast creates its pipe with an access list that lets only the current user connect, and its socket only in the user's private runtime directory (`XDG_RUNTIME_DIR`), in a directory only the user can enter; without a runtime directory it doesn't serve the browser and says why. The native host relays only to a keefast running as its own user, checked with the OS before relaying anything (the pipe server's process token on Windows, the socket peer's credentials on Linux), and otherwise tells the browser keefast isn't running. An administrator or root can still get around this, as they can read the user's memory anyway.

## Update 2026-11-16: Agents

ADR 0012 lets AI Agents use secrets from the Agent group. A connected Agent that is prompt-injected or otherwise misbehaves is now in scope. It can use only what its Agent pairing reaches, gets values through `keefast-agent run` and `http_request` rather than seeing them where possible, and needs an Agent access decision for each Entry and program or host. Every use is logged. A Headless host adds anyone who can reach its address: it refuses to listen beyond loopback without TLS and has no unauthenticated mode. It runs as a user of its own, so Agents running as the operator on the same server are outside callers too. A Headless host unlocked unattended gives up protection at rest for its Vault, and says so when it is set up. Output redaction is not a defence against an Agent bent on leaking a value it was handed. The approval naming the program is.

## Update 2026-11-16: keefast running hidden

With Close to tray on, keefast keeps running, its Vaults unlocked, after the window closes; ADR 0013 says why the protections for an unattended machine still cover it.

## Update 2026-11-17: `keefast-agent`'s endpoint

`keefast-agent` reaches the desktop app at a socket or pipe of its own (`agent.sock`, `keefast-agent-<user>`), made and checked as the browser's above: only the user can connect, and `keefast-agent` relays only to an app of its own user. Keeping it apart from the browser's means no extension the native host relays for can send Agent requests. Any process of the user's can connect, as to the browser's; it still needs an Agent pairing's token (ADR 0012 update "In-app host").

## Update 2026-11-17: Updates

ADR 0014 lets keefast install new releases of itself. Whoever can publish a keefast release can now run code on users' machines, so a forged or tampered update is in scope. The updater installs only packages signed with keefast's update key, verified against the public key built into keefast, and fetched over HTTPS. The key is not the Plugin release key and is given only to CI's signing step. A release reaches users only once it is published by hand. A stolen update key with the power to publish a release is not defended against: that is a compromise of the project itself.

## Update 2026-11-17: Gateways

ADR 0015 lets a Gateway pairing, such as agentes-chat's, resolve the values in its Agent group subgroups on a Headless host without a prompt. A compromised gateway, or anyone holding its token, gets all of them. The defences are the subgroups the operator chooses to give it, the token kept only as a hash in the Vault, revocation that takes effect at once, and the audit log, which names every Entry a gateway resolved and whom the gateway said it was for. keefast can't verify that claim, and doesn't stop a gateway leaking a value to its own model: that is the gateway's promise.

## Update 2026-12-16: Whole-Vault scopes and Standing approvals

ADR 0016 lets a pairing reach any Groups of the Vault, up to the whole Vault, and use or write its Entries without a prompt under a Standing approval. A stolen token of such a pairing, or the Agent or gateway behind it misbehaving, now gets every value in the Vault that isn't Hidden from Agents or marked Always ask, with nobody asked, and with "may write in its scope" can change Entries anywhere in it. The defences are the narrow defaults (the Agent group, not unattended, writes only to its own subgroup), Hidden from Agents for what no pairing should reach, Always ask for what must be asked for every time, a Standing approval's end date, the box that keeps shells and interpreters out of it unless ticked, Entry history for every change, revocation that takes effect at once, and the audit log naming every Entry used. A Standing approval never covers a reveal, so a value still reaches a model only when the user says so that time.

## Update 2026-12-16: Clipboard history

Clearing the clipboard after a wait didn't reach the clipboard history that Windows, KDE's Klipper, CopyQ and other clipboard managers keep, nor Windows' cloud clipboard: a copied password stayed there after keefast cleared it. keefast now copies secrets as sensitive, asking the OS and clipboard managers to leave them out: passwords, TOTP codes, protected custom fields (a Plugin's protected Owned fields among them, such as a Card's number, CVV and PIN) and the token of a pairing just made. On Windows that sets the clipboard formats excluding a copy from history, cloud sync and clipboard monitoring; on Linux, X11 and Wayland alike, it offers `x-kde-passwordManagerHint` as `secret`; on macOS, `org.nspasteboard.ConcealedType`. Usernames, URLs and unprotected fields are copied as before. It is a request that well-behaved clipboard managers honour, not a defence against a program reading the clipboard, which is same-user malware.

Clearing now empties the clipboard rather than copying an empty string over it, which left an empty item in those histories, and still only when the clipboard holds what keefast copied. The app shows how long until the clipboard is cleared, and the user can clear it at once. With clearing turned off, keefast leaves what it copied alone, as before.

## Update 2026-12-16: Locking and raising keefast from the browser

The Companion extension can now ask keefast to lock every Vault (`lock-database`) and to bring its window to the front (`keefast-focus-app`), when the user clicks for it (ADR 0003). Neither reveals anything. Locking is answered only for an extension that proved a Pairing with an open Vault, so the worst a paired extension acting on its own can do is lock the user out of filling until they unlock again; an unpaired one can't. Raising the window needs no Pairing, since every Vault may be locked, so any extension the native host relays for, or any process of the user's, which is out of scope anyway, can raise it: keefast then only shows its own window, ignores another request for 2 seconds, and shows nothing the extension sent, so a page can't use it to put words in front of the user, and pages can't send it at all.

## Update 2026-12-16: Remembered Key files

keefast now remembers which Key file last unlocked each Vault file and offers it the next time, as KeePassXC does. Only the path is kept, in the app config next to the recent Vault files (`key_file` in each `[[recent]]` entry), never the file's contents or a hash of them: someone who steals the config learns where the Key file is, which the recent list's neighbours on the same disk already suggest, and still needs the file itself. A Key file given as contents (a Plugin or an Agent never gives one) is not remembered. "Remember Key files", in General Settings under Locking, is on by default; turning it off forgets every remembered path at once. Forgetting a recent Vault file forgets its Key file. Unlocking without a Key file forgets the one remembered. A remembered path whose file is gone is not offered. Nothing unlocks without the user typing the master password or pressing Unlock.

## Update 2026-12-16: Copying from the popup

The Companion extension's popup has keefast copy an Entry's fields, an Entry found by search on a tab with no site, a password keefast generated for it, and, when the user turns it on, an Entry's TOTP code right after its login is filled (ADR 0007). keefast copies each itself, so it is cleared after the wait and, passwords and TOTP codes, copied as sensitive. The extension never writes the browser's clipboard. keefast copies text only from a Vault or from its own generator on that connection, never text an extension sends, so the clipboard can't be used to put a page's or another program's words in front of the user through keefast.

## Update 2026-12-16: TOTP QR codes, generated passwords and sync errors

Setting up TOTP can read a QR code from a picture the user pastes, drops or picks. keefast decodes it in Rust with `rqrr`, on this machine only: no network, no temporary file, the picture dropped once read, and a picture larger than 8192 pixels a side refused before it is decoded. Only an `otpauth://` code is taken. An authenticator's export of several accounts (`otpauth-migration://`) is refused, saying why. A saved TOTP can be moved to a phone: its QR code (drawn in Rust with `qrcodegen`, sent to the webview as vector shapes, never as a file) and its URI or secret show only after the user clicks, hide when the window loses focus and on lock, and are never written or logged. The URI and secret copy as sensitive. No Vault setting stops this, as a TOTP secret is always protected and the setup form can already show it.

Files dragged from the desktop are taken by keefast's own window, not by the web UI: the UI is told the files' names and where they landed, with a number for the drop, and the part of the window under that point hands the number to the command that reads the files, once. So a file dropped on an Entry's attachments or on TOTP setup is never also opened, and the UI never holds what a dropped file contains. Only files dropped on no such part are the window's to open: a Vault file is offered to unlock, and the path of a Key file or a Plugin package goes to the UI as one picked in a file dialog does.

The password generator keeps the last 10 passwords the user used or copied, so a password generated for a form that then failed isn't lost. They stay in the app's memory only, never saved or logged, and are forgotten when any Vault locks. Changing the generator's options for one password changes neither the saved defaults nor the Companion extension's generator. Only Save as default does that.

When a save or a sync fails, the Vault says why, in keefast's own words for the kind of failure: the reason it shows, and the `saveFailed` event, hold no address, no token, and nothing a server sent back. The error a save or sync the user ran themselves returns is as any command's error is: its detail may name the Vault file's path or repeat a provider's summary of what went wrong, and the UI shows a save's message without it. When reconnecting Dropbox would fix it, the UI offers that. A Vault file keefast can't watch says so, and is logged without its path; the user can check it by hand.

## Update 2026-12-16: Searching, Large Type, links in an Entry, and the command palette's memory

Searching the Entry list now takes Search operators and also looks in an Entry's other URLs, its Group's name and, on the desktop only, its attachments' names. Protected values stay out of it all: a protected custom field, a protected other URL and a password are never matched, marked or named, with operators or without, and the cue on a row found by a word it doesn't show names the place ("Notes", "Tag dev", a custom field's name), never what the place holds. The Companion extension's search stays plain words: no operators, no Group or attachment names. It shares the matching, so it too ignores accents now and weighs an unprotected other URL as a URL, and no longer matches the name of the field an other URL is kept in. Nothing protected became searchable, so a page can't probe an Entry by more than it could before. "Search across all Vaults" searches the unlocked Vaults only, never a Recycle Bin.

Large Type shows a password across the window, so it shows only when the user asks for it in the Entry detail, and closes on Escape, when the window loses focus and when the Vault locks, as a revealed password does. The password lives in the dialog's state while it shows; nothing writes it anywhere. The shortcut that shows the password follows the same rules as the eye button.

The other URLs of an Entry and the web addresses written in its notes open through keefast's opener, like the Entry's URL: only `http` and `https` addresses, and for notes only an address the notes really hold, so a page or a crafted note can't make keefast open a `file:` path or another scheme. Notes are drawn as text, never as HTML.

Copying the notes, the next TOTP code, a generated password from the standalone Password Generator and an attachment's text copies them as sensitive (the Clipboard history update above); an other URL is copied as a URL is. The Password Generator's password is dropped when its dialog closes or a Vault locks.

What the command palette ran lately, listed first while nothing is typed, is kept in the app's memory for the session only: never written to the app config or anywhere else. Of an Entry it keeps only which one, forgotten as its Vault locks and not brought back when it unlocks; what the palette shows of it is read from the Vault each time, so an Entry since moved to the Recycle Bin isn't listed. An other URL kept in a protected field is copied as that field is, out of clipboard history. An address holding a control character, or one of Unicode's characters that reorder the text shown, opens from nowhere and is no link in the notes. The Entry list's sort is kept in the app config with the other machine-local preferences; it names no Entry.
