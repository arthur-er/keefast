//! What the backend tells the web UI unasked. The UI refetches what it shows on
//! `WorkspaceChanged`; the others carry news it shows once, such as a Merge notice.

use serde::{Deserialize, Serialize};
use specta::Type;
use tauri_specta::Event;

use crate::dto::VaultId;

/// Every event the web UI can listen to, as one `collect_events!` for `specta_builder()`, given
/// the names of the modules that own them. Each such module lists its own in its `events!`, so
/// adding an event touches only its module.
///
/// tauri-specta's `Builder::events` replaces the events it was given before, and its `Events`
/// can't be merged, so the lists are joined as tokens, as `collect_all_commands!` joins the
/// commands'.
macro_rules! collect_all_events {
    // Every module has answered: tauri-specta gets the whole list.
    (@join [$($listed:tt)*]) => {
        ::tauri_specta::collect_events![$($listed)*]
    };
    // A module's answer: its events are added with its path, and the next module is asked.
    (@listed [$($event:ident),* $(,)?] $module:ident [$($listed:tt)*] $($modules:ident)*) => {
        crate::events::collect_all_events!(
            @join [$($listed)* $(crate::$module::$event,)*] $($modules)*
        )
    };
    // Asks the next module for its list.
    (@join [$($listed:tt)*] $module:ident $($modules:ident)*) => {
        crate::$module::events!($module [$($listed)*] $($modules)*)
    };
    ($($modules:ident)*) => {
        crate::events::collect_all_events!(@join [] $($modules)*)
    };
}
pub(crate) use collect_all_events;

/// This module's events, as `specta_builder()` registers them for the web UI through
/// `collect_all_events!`: a new event is listed here.
macro_rules! events {
    ($($chain:tt)*) => {
        crate::events::collect_all_events!(@listed [
            WorkspaceChanged,
            MergeNotice,
            BrowserRequest,
            ClipboardCleared,
            SaveFailed,
            Launched,
            FilesOffered,
        ] $($chain)*)
    };
}
pub(crate) use events;

/// The Workspace changed: an edit, a save or sync finishing, a Merge, a lock, a browser request.
/// `revision` goes up by one each time, so the UI can tell a stale answer from a fresh one.
#[derive(Debug, Clone, Serialize, Deserialize, Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceChanged {
    pub revision: u32,
}

/// Changes made to a Vault file elsewhere were Merged into its Vault.
#[derive(Debug, Clone, Serialize, Deserialize, Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct MergeNotice {
    pub vault: VaultId,
    pub vault_name: String,
    /// One line saying what changed, such as "Merged changes made elsewhere into Personal:
    /// 1 Entry updated".
    pub message: String,
}

/// A browser asks for something the user must answer: a Pairing, an Access decision, or where
/// a captured login goes. The request itself is in the workspace snapshot; keefast came to the
/// front.
#[derive(Debug, Clone, Serialize, Deserialize, Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct BrowserRequest {
    pub kind: BrowserRequestKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum BrowserRequestKind {
    Pairing,
    Access,
    Login,
}

/// What keefast last copied was cleared from the clipboard: its time ran out, or a Vault
/// locked. A notice about the copy is out of date.
#[derive(Debug, Clone, Serialize, Deserialize, Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardCleared {}

/// A save or sync of a Vault failed; the Vault stays unsaved, and its status says so. The
/// message is keefast's own: what the storage or a server said of the failure stays here.
#[derive(Debug, Clone, Serialize, Deserialize, Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct SaveFailed {
    pub vault: VaultId,
    pub vault_name: String,
    pub message: String,
}

/// keefast was launched again with a Vault file to open, which `get_launch` now answers with.
/// keefast came to the front.
#[derive(Debug, Clone, Serialize, Deserialize, Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct Launched {}

/// Files dropped on the window, on no part of it that takes files, that keefast doesn't act on by
/// itself: a Key file, to fill the Key file field of the unlock form showing, and a Plugin
/// package, to offer to install with the usual confirmation (ADR 0009). Nothing unlocks or
/// installs on a drop. A dropped Vault file is offered to unlock as a launch's is, with
/// `Launched`.
#[derive(Debug, Clone, Serialize, Deserialize, Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct FilesOffered {
    pub key_file: Option<String>,
    pub plugin_package: Option<String>,
}

/// Every event, for the notifier.
#[derive(Debug, Clone)]
pub enum AppEvent {
    WorkspaceChanged(WorkspaceChanged),
    MergeNotice(MergeNotice),
    BrowserRequest(BrowserRequest),
    ClipboardCleared(ClipboardCleared),
    SaveFailed(SaveFailed),
    Launched(Launched),
    FilesOffered(FilesOffered),
}

/// Where events go: the webview in the app, a recorder in tests.
pub trait Notifier: Send + Sync {
    fn emit(&self, event: AppEvent);

    /// Brings keefast's window to the front, as when a browser asks something: the user is in
    /// the browser at the time.
    fn bring_to_front(&self);

    /// Exits keefast, once quitting has nothing left to wait for (`AppCore::request_quit`).
    fn quit(&self);

    /// Says `line` on stderr, for whoever runs keefast from a terminal.
    fn log(&self, line: &str) {
        eprintln!("keefast: {line}");
    }
}
