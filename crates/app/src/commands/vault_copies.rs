//! Copies of a Vault saved apart from it, to a file the user picks on this machine: an
//! encrypted copy of the Vault or of one Group, and, behind a warning the UI shows first, an
//! unencrypted CSV or emergency sheet (ADR 0004). Rust writes each file itself, so no password
//! crosses to the web UI (ADR 0008); the UI gets only the path the user picked.

use std::path::{Path, PathBuf};

use keefast_workspace::{ExportFormat, VaultLocation};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::AppHandle;

use super::{Core, blocking, home, pick_new_file};
use crate::dto::{GroupId, VaultId, absolute};
use crate::error::{ApiError, ApiResult};

/// This module's commands, as `specta_builder()` registers them for the web UI through
/// `collect_all_commands!`: a new command is listed here.
macro_rules! commands {
    ($($chain:tt)*) => {
        crate::commands::collect_all_commands!(@listed [
            choose_vault_copy_file,
            save_vault_copy,
            export_vault,
        ] $($chain)*)
    };
}
pub(crate) use commands;

/// What a copy of a Vault is written as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum CopyFormat {
    /// An encrypted Vault file, with the Vault's Master key.
    Kdbx,
    /// Unencrypted, in Bitwarden's CSV layout.
    Csv,
    /// Unencrypted, a printable HTML page.
    EmergencySheet,
}

/// The unencrypted copies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum UnencryptedFormat {
    Csv,
    EmergencySheet,
}

/// Asks the user where to save a copy of an open Vault, or of its Group `group`, starting next
/// to its Vault file with a name made from the Vault's (and the Group's).
#[tauri::command]
#[specta::specta]
pub async fn choose_vault_copy_file(
    app: AppHandle,
    core: Core<'_>,
    vault: VaultId,
    format: CopyFormat,
    group: Option<GroupId>,
) -> ApiResult<Option<String>> {
    let group = group.as_ref().map(GroupId::resolve).transpose()?;
    let (directory, name) = core.read(|workspace| {
        let id = vault.resolve_open(workspace)?;
        let open = workspace.vault(id).ok_or_else(ApiError::vault_not_found)?;
        let directory = match open.location() {
            VaultLocation::Local(path) => path.parent().map(Path::to_path_buf),
            _ => None,
        };
        let mut name = open.vault().name();
        if let Some(group) = group.and_then(|group| open.vault().group(group))
            && group.id() != open.vault().root().id()
        {
            name = format!("{name} - {}", group.name());
        }
        Ok::<_, ApiError>((directory.or_else(home), name))
    })?;
    let (title, file) = match format {
        CopyFormat::Kdbx => ("Save an encrypted copy", format!("{name} copy.kdbx")),
        CopyFormat::Csv => ("Export to CSV", format!("{name}.csv")),
        CopyFormat::EmergencySheet => (
            "Save an emergency sheet",
            format!("{name} emergency sheet.html"),
        ),
    };
    let path = pick_new_file(&app, title, directory, &file_name(&file)).await?;
    Ok(path.map(|path| path.to_string_lossy().into_owned()))
}

/// Writes an encrypted copy of an open Vault, or with `group` of that Group alone, to `path`
/// on this machine: the Vault as it is in memory, unsaved changes included, encrypted with its
/// Master key and encryption settings, deriving the key off the main thread. The open Vault
/// keeps its own Vault file and unsaved changes. An open Vault's file is refused as `path`, and
/// a Vault that locks before the copy is written writes nothing.
#[tauri::command]
#[specta::specta]
pub async fn save_vault_copy(
    core: Core<'_>,
    vault: VaultId,
    path: String,
    group: Option<GroupId>,
) -> ApiResult<()> {
    let path = chosen(&path)?;
    let group = group.as_ref().map(GroupId::resolve).transpose()?;
    let pending = core.read(|workspace| {
        let vault = vault.resolve_open(workspace)?;
        Ok::<_, ApiError>(workspace.begin_backup_vault(vault, path, group)?)
    })?;
    let encrypted = blocking(move || pending.encrypt()).await??;
    // Written while the Workspace is held, so the Vault can't lock between the check and the
    // write.
    core.read(|workspace| workspace.finish_backup_vault(encrypted))?;
    Ok(())
}

/// Writes an open Vault's Entries outside the Recycle Bin, unencrypted, to `path` on this
/// machine: as a CSV in Bitwarden's layout, or as a printable emergency sheet. The UI asks the
/// user first. An open Vault's file is refused as `path`.
#[tauri::command]
#[specta::specta]
pub async fn export_vault(
    core: Core<'_>,
    vault: VaultId,
    path: String,
    format: UnencryptedFormat,
) -> ApiResult<()> {
    let path = chosen(&path)?;
    let format = match format {
        UnencryptedFormat::Csv => ExportFormat::BitwardenCsv,
        UnencryptedFormat::EmergencySheet => ExportFormat::EmergencySheet,
    };
    core.read(|workspace| {
        let vault = vault.resolve_open(workspace)?;
        Ok::<_, ApiError>(workspace.export_vault(vault, path, format)?)
    })
}

/// The path the user chose, made absolute.
fn chosen(path: &str) -> ApiResult<PathBuf> {
    if path.trim().is_empty() {
        return Err(ApiError::invalid("Choose where to save it."));
    }
    Ok(absolute(path))
}

/// `name` without the characters file systems refuse in a file's name.
fn file_name(name: &str) -> String {
    name.chars()
        .map(|ch| match ch {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            ch if ch.is_control() => '-',
            ch => ch,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ErrorKind;
    use keefast_core::EditError;
    use keefast_workspace::BackupError;

    #[test]
    fn a_suggested_name_holds_no_character_a_file_system_refuses() {
        assert_eq!(file_name("Work: a/b?.kdbx"), "Work- a-b-.kdbx");
    }

    #[test]
    fn a_copy_is_refused_in_keefasts_own_words() {
        let own = ApiError::from(BackupError::OwnVaultFile);
        assert_eq!(own.kind, ErrorKind::Invalid);
        assert!(
            own.message
                .starts_with("This is the Vault's own Vault file.")
        );
        let other = ApiError::from(BackupError::OpenVaultFile);
        assert!(
            other
                .message
                .starts_with("This is the Vault file of an open Vault.")
        );
        let locked = ApiError::from(BackupError::VaultNotOpen);
        assert_eq!(locked.kind, ErrorKind::NotFound);
        assert!(locked.message.contains("nothing was written"));
        let bin = ApiError::from(BackupError::Group(EditError::InRecycleBin));
        assert_eq!(bin.kind, ErrorKind::Invalid);
    }
}
