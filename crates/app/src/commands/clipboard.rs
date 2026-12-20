//! Copying Entry fields, on this side of the IPC boundary: the secret goes from the Workspace to
//! the clipboard without passing through the web UI, kept out of clipboard history, and is
//! cleared after the configured wait, or when the user asks to clear the clipboard now.

use std::sync::Arc;

use keefast_workspace::{Clipboard, CopyField, Workspace};
use serde::{Deserialize, Serialize};
use specta::Type;
use zeroize::Zeroizing;

use super::Core;
use crate::core::AppCore;
use crate::dto::{EntryId, VaultId};
use crate::error::{ApiError, ApiResult};

/// This module's commands, as `specta_builder()` registers them for the web UI through
/// `collect_all_commands!`: a new command is listed here.
macro_rules! commands {
    ($($chain:tt)*) => {
        crate::commands::collect_all_commands!(@listed [
            copy_field,
            copy_text,
            clear_clipboard_now,
        ] $($chain)*)
    };
}
pub(crate) use commands;

/// The field of an Entry to copy.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Type)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum CopyTarget {
    Username,
    Password,
    Url,
    /// The Entry's TOTP code now.
    Totp,
    /// A custom field, by its name, so a Merge that adds or reorders fields can't copy another
    /// one.
    CustomField {
        name: String,
    },
    /// The notes, copied as sensitive.
    Notes,
    /// One of its other URLs, by its index in `EntryDetail::additional_urls`.
    AdditionalUrl {
        index: u32,
    },
    /// The TOTP code after the one now.
    NextTotp,
}

#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Copied {
    /// Whole seconds until the clipboard is cleared, if it will be. `ClipboardCleared` says when
    /// it was.
    pub clears_in_seconds: Option<u32>,
}

/// Copies a field of an Entry to the clipboard, to be cleared after the configured wait. An empty
/// field isn't copied (the error's kind is `empty`), so the clipboard keeps what it holds.
#[tauri::command]
#[specta::specta]
pub async fn copy_field(
    core: Core<'_>,
    vault: VaultId,
    entry: EntryId,
    field: CopyTarget,
) -> ApiResult<Copied> {
    copy_entry_field(&core, vault, &entry, field)
}

fn copy_entry_field(
    core: &Arc<AppCore>,
    vault: VaultId,
    entry: &EntryId,
    field: CopyTarget,
) -> ApiResult<Copied> {
    copy(core, |workspace, clipboard| {
        let vault = vault.resolve_open(workspace)?;
        let entry = entry.resolve()?;
        let field = match field {
            CopyTarget::Username => CopyField::Username,
            CopyTarget::Password => CopyField::Password,
            CopyTarget::Url => CopyField::Url,
            CopyTarget::Totp => CopyField::TotpCode,
            CopyTarget::Notes => CopyField::Notes,
            CopyTarget::AdditionalUrl { index } => CopyField::AdditionalUrl(index as usize),
            CopyTarget::NextTotp => CopyField::NextTotpCode,
            CopyTarget::CustomField { name } => workspace
                .entry(vault, entry)
                .and_then(|found| {
                    found
                        .custom_fields()
                        .iter()
                        .position(|field| field.name == name)
                })
                .map(CopyField::CustomField)
                .ok_or_else(ApiError::not_found)?,
        };
        Ok(workspace.copy_field(clipboard, vault, entry, field)?)
    })
}

/// Copies text the UI was given to show once and doesn't keep in a Vault, such as a new Agent
/// pairing's token, as `copy_field` copies a field: kept out of clipboard history when
/// `sensitive`, and cleared after the configured wait.
#[tauri::command]
#[specta::specta]
pub async fn copy_text(core: Core<'_>, text: String, sensitive: bool) -> ApiResult<Copied> {
    let text = Zeroizing::new(text);
    copy(&core, |workspace, clipboard| {
        Ok(workspace.copy_text(clipboard, &text, sensitive)?)
    })
}

/// Copies with `copy`, then has the clipboard timer clear it once its wait is over.
pub(crate) fn copy(
    core: &Arc<AppCore>,
    copy: impl FnOnce(&mut Workspace, &mut dyn Clipboard) -> ApiResult<()>,
) -> ApiResult<Copied> {
    let clears_in = core.update_with_clipboard(|workspace, clipboard| {
        copy(workspace, clipboard)?;
        ApiResult::Ok(workspace.clipboard_clears_in())
    })?;
    if clears_in.is_some() {
        core.clear_clipboard_when_due();
    }
    Ok(Copied {
        // Rounded up: a moment has passed since copying.
        clears_in_seconds: clears_in.map(|wait| wait.as_secs_f64().ceil() as u32),
    })
}

/// Clears what keefast copied from the clipboard at once, unless something else was copied
/// since, which is the user's. `ClipboardCleared` follows when there was a copy to clear.
#[tauri::command]
#[specta::specta]
pub async fn clear_clipboard_now(core: Core<'_>) -> ApiResult<()> {
    core.clear_clipboard_now();
    Ok(())
}

#[cfg(test)]
mod tests {
    use keefast_core::{CustomField, EntryFields};
    use keefast_workspace::{UnlockSecrets, VaultLocation};
    use secrecy::SecretString;

    use super::*;
    use crate::core::tests::{Copying, copying};

    /// A Vault with an Entry holding a Card, from the fixture copied to a temporary directory.
    fn card_entry(core: &AppCore, dir: &tempfile::TempDir) -> (VaultId, EntryId) {
        let path = dir.path().join("vault.kdbx");
        std::fs::write(
            &path,
            include_bytes!("../../../../fixtures/keepassxc-kdbx4.kdbx"),
        )
        .unwrap();
        core.update(|workspace| {
            let vault = workspace
                .open_vault(
                    &VaultLocation::Local(path),
                    &UnlockSecrets::password("fixture-password"),
                )
                .unwrap();
            let root = workspace.vault(vault).unwrap().vault().root().id();
            let field = |name: &str, value: &str, protected| CustomField {
                name: name.to_owned(),
                value: SecretString::from(value),
                protected,
            };
            let fields = EntryFields {
                title: "Bank".to_owned(),
                username: "ada".to_owned(),
                password: SecretString::from("correct horse"),
                custom_fields: vec![
                    field("Card number", "4111 1111 1111 1111", true),
                    field("Cardholder", "ADA LOVELACE", false),
                    field("CVV", "737", true),
                    field("PIN", "8271", true),
                ],
                ..EntryFields::default()
            };
            let entry = workspace.create_entry(vault, root, &fields).unwrap();
            (VaultId::from(vault), EntryId::from(entry))
        })
    }

    #[test]
    fn secrets_and_protected_card_fields_are_copied_to_be_kept_out_of_clipboard_history() {
        let Copying {
            core, clipboard, ..
        } = copying();
        let dir = tempfile::tempdir().unwrap();
        let (vault, entry) = card_entry(&core, &dir);
        let custom = |name: &str| CopyTarget::CustomField {
            name: name.to_owned(),
        };

        for (target, sensitive) in [
            (CopyTarget::Password, true),
            (custom("Card number"), true),
            (custom("CVV"), true),
            (custom("PIN"), true),
            (custom("Cardholder"), false),
            (CopyTarget::Username, false),
        ] {
            let copied = copy_entry_field(&core, vault, &entry, target.clone()).unwrap();
            assert_eq!(copied.clears_in_seconds, Some(30), "{target:?}");
            assert_eq!(clipboard.last_sensitive(), Some(sensitive), "{target:?}");
        }
    }

    #[test]
    fn clearing_now_leaves_what_the_user_copied_since_alone() {
        let Copying {
            core, clipboard, ..
        } = copying();
        let dir = tempfile::tempdir().unwrap();
        let (vault, entry) = card_entry(&core, &dir);
        copy_entry_field(&core, vault, &entry, CopyTarget::Password).unwrap();
        clipboard.copy_elsewhere("a shopping list");

        core.clear_clipboard_now();

        assert_eq!(clipboard.text().as_deref(), Some("a shopping list"));
        assert_eq!(clipboard.clears(), 0);
    }
}
