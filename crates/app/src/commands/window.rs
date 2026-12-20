//! Quitting keefast, which closing its window doesn't do with Close to tray on (ADR 0013), the
//! answer to quitting with unsaved changes and the Entry editor's draft that quitting asks about
//! (`crate::quitting`), and files dropped on the window as a whole (`crate::dropped`).

use keefast_workspace::UnsavedQuit;
use serde::Deserialize;
use specta::Type;

use super::Core;
use crate::dropped;
use crate::drops::Drops;
use crate::error::ApiResult;

/// This module's commands, as `specta_builder()` registers them for the web UI through
/// `collect_all_commands!`: a new command is listed here.
macro_rules! commands {
    ($($chain:tt)*) => {
        crate::commands::collect_all_commands!(@listed [
            quit,
            open_dropped_files,
            answer_quit,
            set_editor_draft,
        ] $($chain)*)
    };
}
pub(crate) use commands;

/// Quits keefast, as the Tray's Quit does: with unsaved changes it asks first
/// (`pendingQuit` in the snapshot), and it waits for saves running. What it copied is cleared on
/// the way out.
#[tauri::command]
#[specta::specta]
pub async fn quit(core: Core<'_>) -> ApiResult<()> {
    core.request_quit();
    Ok(())
}

/// The user's answer when quitting with unsaved changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum QuitAnswer {
    /// Save the Vaults' changes, then quit. If a save fails, keefast doesn't quit and asks
    /// again. The Entry editor's draft is lost: only its Done saves it.
    Save,
    /// Quit without saving: the changes asked about are lost, the editor's draft with them.
    Discard,
    /// Don't quit.
    Cancel,
}

/// Answers whether to save the unsaved changes before quitting.
#[tauri::command]
#[specta::specta]
pub async fn answer_quit(core: Core<'_>, answer: QuitAnswer) -> ApiResult<()> {
    core.answer_quit(match answer {
        QuitAnswer::Save => UnsavedQuit::Save,
        QuitAnswer::Discard => UnsavedQuit::Discard,
        QuitAnswer::Cancel => UnsavedQuit::Cancel,
    });
    Ok(())
}

/// Says whether the Entry editor holds changes not yet in a Vault: the title of the Entry it
/// edits (empty for a new Entry), or `None` once it holds none. Every way of quitting asks about
/// them, in the one question about unsaved changes (`pendingQuit`); locking doesn't wait for
/// them (ADR 0004).
#[tauri::command]
#[specta::specta]
pub async fn set_editor_draft(core: Core<'_>, draft: Option<String>) -> ApiResult<()> {
    core.set_editor_draft(draft);
    Ok(())
}

/// Acts on the files of drop `drop`, dropped on no part of the window that takes files: a Vault
/// file is offered to unlock, a Key file fills the unlock form showing, and a Plugin package is
/// offered to install (`crate::dropped`). Nothing unlocks or installs by it. The drop is taken,
/// as by any command that reads one.
#[tauri::command]
#[specta::specta]
pub async fn open_dropped_files(
    core: Core<'_>,
    drops: tauri::State<'_, Drops>,
    drop: u32,
) -> ApiResult<()> {
    dropped::files_dropped(&core, &drops.take(drop)?);
    Ok(())
}
