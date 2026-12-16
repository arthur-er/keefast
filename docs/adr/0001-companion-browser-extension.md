# Browser extension is a secret-less companion to the desktop app

The browser extension never opens or decrypts Vault files itself. It asks the running, unlocked desktop app for credentials over native messaging. We rejected a standalone extension (Rust core compiled to WASM) so there is a single trust boundary and Vault contents never live in browser storage. The trade-off: autofill only works while the desktop app is running and unlocked. If the app is locked or not running, the extension fails and tells the user to unlock keefast. It does not launch the app or offer to unlock it.

## Update 2026-12-16: Open keefast

When keefast is locked, the popup and a Field icon's tooltip now offer Open keefast, which brings the running keefast's window to the front, from the Tray if it is hidden there, so the user unlocks it in keefast (`keefast-focus-app`, ADR 0003). The extension still never launches keefast, never offers to unlock it itself and never asks for a Master key: with keefast not running, it only says so and offers to try again.
