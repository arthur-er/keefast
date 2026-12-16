# Browser integration

keefast speaks the KeePassXC-Browser protocol (ADR 0003) with its Companion extension, and the
stock KeePassXC-Browser extension works with it too. Turn on browser integration in keefast's settings:
it registers `keefast-native-host`, installed next to the `keefast` binary, with each of Chrome,
Chromium, Brave, Edge, Vivaldi, Opera, Firefox, LibreWolf, Floorp and Zen that has run on this
machine. It registers under KeePassXC's host name, so it takes over from a KeePassXC registered
for the same browsers; turning it off removes only keefast's registrations. Then click "Connect"
in the extension and name the browser in keefast to pair it with the Vault you are looking at.

To try the Companion extension, build it with [WXT](https://wxt.dev). In a Chromium-family
browser, load `extension/.output/chrome-mv3` as an unpacked extension in `chrome://extensions`
(with "Developer mode" on). In Firefox 153 or later, load
`extension/.output/firefox-mv3/manifest.json` as a temporary add-on in
`about:debugging#/runtime/this-firefox`; Firefox removes it when it quits, as the build isn't
signed by Mozilla. Each pull request's CI run also has both as zips, and each release has them
beside its packages.

```sh
cd extension
pnpm install
pnpm test
pnpm build   # both bundles; or `pnpm dev` (`pnpm dev:firefox`) to reload it as you edit
```

Click its toolbar button, then "Connect", and name the browser in keefast. On a login page, the
popup lists the site's Entries: click one to fill it, or press Alt+Shift+K to fill the only one.
Each row's buttons have keefast copy its username, password or TOTP code; keefast clears what it
copied after its usual wait. Refresh asks keefast for the site's Entries again, and the arrow
keys move between them. The popup's search box searches every paired Vault on any tab, a new tab
page or a PDF too, to fill a found Entry or copy from it; and its generator makes a password on
any tab, to fill or have keefast copy. On a payment form it lists the Entries with a Card, to pick
one to fill. The extension never asks for a master password: when keefast is locked or not
running, it says so, and you unlock keefast itself.

In the popup's settings, "Copy the TOTP code after filling a login" has keefast copy an Entry's
code when it fills its login on a page that doesn't ask for the code yet, for the site's next
step. It is off until you turn it on.

Besides Alt+Shift+K, the extension has keyboard commands with no key of their own: open the
command palette, fill a TOTP code, fill a new password and fill a card. Give them keys at
`chrome://extensions/shortcuts`, or in Firefox at Manage Extension Shortcuts in `about:addons`.

Turn on "Show keefast in sign-in fields" in the popup to get keefast's icon in login, 2FA and
new password fields, as KeePassXC-Browser shows its own. The browser then asks to let the extension
read every site, since it has to look for their sign-in fields as they load (ADR 0007).
Clicking the icon fills the site's only Entry, or opens a command palette over the page: it
lists the site's Entries, and as you type, searches keefast for any other, which keefast then
remembers as allowed for the site (and, with "Add the site to Entries I fill from search", adds
the site to). In a new password field, the palette shows a password from keefast's generator to
fill, or copy, at a length and with or without symbols for that one password. Tabs at the top of
the palette switch between Entries, a new password and cards, and each Entry's buttons fill or
copy only its username, password or TOTP code. "Don't show keefast on this site" in the palette
hides the icon there; the popup's settings list every site it is hidden on, to show it again.
With the icons off, nothing is filled until you ask, and pages are read only when you do.

On a payment form, the icon sits in the card fields, and opens the palette listing the Entries
with a Card (the Card Plugin fills payment forms, a Plugin capability you can see in Settings →
Plugins). Picking one fills the card's number, cardholder, expiry and CVV, the CVV only into a
field the page marked as a security code. Payment fields in a payment provider's frame get the
icon too; the palette then names the frame's site, and fills only there and in the page itself
(ADR 0010). The shortcut opens the same palette on a payment form. A Card is never filled
without you picking it.

Once you've filled a page, the extension also notices the logins you submit there: a sign-in
it doesn't have, a sign-up, or a password change. keefast asks you whether to save it, and
where; a changed password updates its Entry. A sign-in with an Entry as filled sends nothing.

To try the protocol without a browser, run keefast with browser integration on and:

```sh
cargo run -p keefast-native-host --example fake_extension -- target/debug/keefast-native-host
```

## Where keefast registers

keefast writes a manifest that names the extensions allowed to start its host: by origin for
Chromium-family browsers, by ID (`allowed_extensions`) for Firefox-family ones. A browser is
registered once it has run: its directory or registry key below exists.

| Browser | Linux: found by | Linux: manifest in | Windows: found by | Windows: registered in |
| --- | --- | --- | --- | --- |
| Chrome | `~/.config/google-chrome` | its `NativeMessagingHosts/` | `Software\Google\Chrome` | `Software\Google\Chrome\NativeMessagingHosts` |
| Chromium, Ungoogled Chromium | `~/.config/chromium` | its `NativeMessagingHosts/` | `Software\Chromium` | `Software\Chromium\NativeMessagingHosts` |
| Brave | `~/.config/BraveSoftware/Brave-Browser` | its `NativeMessagingHosts/` | `Software\BraveSoftware\Brave-Browser` | its `NativeMessagingHosts`, and Chrome's |
| Edge | `~/.config/microsoft-edge` | its `NativeMessagingHosts/` | `Software\Microsoft\Edge` | `Software\Microsoft\Edge\NativeMessagingHosts` |
| Vivaldi | `~/.config/vivaldi` | its `NativeMessagingHosts/` | `Software\Vivaldi` | its `NativeMessagingHosts`, and Chrome's |
| Opera | `~/.config/opera` | Chrome's | `Software\Opera Software` | Chrome's |
| Firefox | `~/.mozilla/firefox`, `~/.config/mozilla/firefox`, `~/snap/firefox`, `~/.var/app/org.mozilla.firefox` | `~/.mozilla/native-messaging-hosts/` | `Software\Mozilla\Mozilla Firefox`, `Software\Mozilla\Firefox` | `Software\Mozilla\NativeMessagingHosts` |
| LibreWolf | `~/.librewolf`, `~/.config/librewolf`; `~/.var/app/io.gitlab.librewolf-community` | `~/.librewolf/native-messaging-hosts/`; Mozilla's for the Flatpak | `Software\Clients\StartMenuInternet\LibreWolf` | Mozilla's |
| Floorp | `~/.floorp`, `~/.var/app/one.ablaze.floorp` | Mozilla's | `Software\Mozilla\Ablaze Floorp` | Mozilla's |
| Zen | `~/.zen`, `~/.var/app/app.zen_browser.zen` | Mozilla's | `Software\Mozilla\Zen Browser` | Mozilla's |

On Windows the registry keys are under `HKEY_CURRENT_USER` (found in it or in
`HKEY_LOCAL_MACHINE`), and point to `org.keepassxc.keepassxc_browser.json` or, for
Firefox-family browsers, `org.keepassxc.keepassxc_browser_firefox.json`, in keefast's data
directory. A directory or key that holds nothing but native-messaging manifests doesn't count:
keefast may have made it for another browser, as Opera reads Chrome's.

## Snaps and Flatpaks on Linux

A browser in a sandbox can't start a program outside it, and `keefast-native-host` started inside
it couldn't reach keefast, whose socket is in the runtime directory the sandbox hides (ADR 0004).
So keefast registers only the sandboxed browsers that have a service outside the sandbox start
the host for them:

- **Firefox as a Snap**, Ubuntu's: Firefox asks the desktop portal, which starts the host from
  `~/.mozilla/native-messaging-hosts/`, and may first ask you to allow it.
- **Firefox, LibreWolf, Floorp and Zen as Flatpaks**: the browser asks
  [`xdg-native-messaging-proxy`](https://github.com/flatpak/xdg-native-messaging-proxy), which
  starts the host from `~/.mozilla/native-messaging-hosts/`. None of this is there by default:
  install the proxy on the host, allow the browser to talk to it
  (`flatpak override --user --talk-name=org.freedesktop.NativeMessagingProxy org.mozilla.firefox`),
  and set `widget.use-xdg-desktop-portal.native-messaging-proxy` to 1 in `about:config`, in a
  release new enough to have that setting. keefast can't tell whether you have, so it registers
  these browsers anyway.

Chromium-family browsers installed as Flatpaks or Snaps (Chrome, Chromium, Brave, Edge, Vivaldi,
Opera, Ungoogled Chromium) have no such service, and keefast leaves them alone: use a browser
installed from your distribution or the browser's own package instead.
