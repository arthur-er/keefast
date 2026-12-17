//! The system clipboard, as the Workspace sees it. The Workspace decides what to copy and when
//! to clear it (ADR 0004); this reads and writes text, asks the OS to keep sensitive copies out
//! of clipboard history, and empties the clipboard when told to clear it.
//!
//! The clipboard is opened on first use and kept for as long as the app runs: on X11 what was
//! copied is served by the program that copied it, so it would vanish with a short-lived handle.

use std::cell::RefCell;

use keefast_workspace::Clipboard;

#[derive(Default)]
pub struct SystemClipboard {
    /// `None` until first used, and again after the clipboard couldn't be opened, to try again
    /// next time. In a cell because the Workspace reads it through `&self`.
    inner: RefCell<Option<arboard::Clipboard>>,
}

impl SystemClipboard {
    fn with<R>(&self, use_it: impl FnOnce(&mut arboard::Clipboard) -> R) -> Option<R> {
        let mut inner = self.inner.borrow_mut();
        if inner.is_none() {
            match arboard::Clipboard::new() {
                Ok(clipboard) => *inner = Some(clipboard),
                Err(error) => eprintln!("keefast: can't open the clipboard: {error}"),
            }
        }
        inner.as_mut().map(use_it)
    }
}

/// Asks the OS and clipboard managers to keep what is being copied out of clipboard history and
/// cloud sync (ADR 0004). Windows has a clipboard format for each. Excluding from monitoring
/// already covers the other two, but all three are set, for clipboard tools that check only one.
#[cfg(windows)]
fn keep_out_of_history(set: arboard::Set<'_>) -> arboard::Set<'_> {
    use arboard::SetExtWindows as _;
    set.exclude_from_monitoring()
        .exclude_from_history()
        .exclude_from_cloud()
}

/// Adds `x-kde-passwordManagerHint: secret`, which Klipper, CopyQ and others skip, on X11 and
/// on Wayland's data-control alike.
#[cfg(all(unix, not(target_os = "macos")))]
fn keep_out_of_history(set: arboard::Set<'_>) -> arboard::Set<'_> {
    use arboard::SetExtLinux as _;
    set.exclude_from_history()
}

/// Adds `org.nspasteboard.ConcealedType`, which macOS clipboard managers skip.
#[cfg(target_os = "macos")]
fn keep_out_of_history(set: arboard::Set<'_>) -> arboard::Set<'_> {
    use arboard::SetExtApple as _;
    set.exclude_from_history()
}

impl Clipboard for SystemClipboard {
    fn read_text(&self) -> Option<String> {
        self.with(|clipboard| clipboard.get_text().ok()).flatten()
    }

    fn write_text(&mut self, text: &str, sensitive: bool) {
        let written = self.with(|clipboard| {
            let set = clipboard.set();
            let set = if sensitive {
                keep_out_of_history(set)
            } else {
                set
            };
            set.text(text)
        });
        if let Some(Err(error)) = written {
            eprintln!("keefast: can't write to the clipboard: {error}");
        }
    }

    fn clear(&mut self) {
        let cleared = self.with(arboard::Clipboard::clear);
        if let Some(Err(error)) = cleared {
            eprintln!("keefast: can't clear the clipboard: {error}");
        }
    }
}
