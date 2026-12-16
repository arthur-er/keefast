//! Quitting keefast, which closing its window doesn't do with Close to tray on (ADR 0013), and
//! the answer to quitting with unsaved changes (`crate::quitting`).

use keefast_workspace::UnsavedQuit;
use serde::Deserialize;
use specta::Type;

use super::Core;
use crate::error::ApiResult;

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
    /// Save the changes, then quit. If a save fails, keefast doesn't quit and asks again.
    Save,
    /// Quit without saving: the changes are lost.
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
