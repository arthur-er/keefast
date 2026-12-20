//! An Entry's earlier versions: comparing them, copying an old password or field (from this side,
//! as a saved one is copied), previewing and saving an old attachment, deleting versions for
//! good, and making one current again.

use std::sync::Arc;

use keefast_core::{Entry, EntryIcon};
use secrecy::ExposeSecret;
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::AppHandle;

use super::Core;
use super::attachments::{AttachmentContent, content_of, save_as};
use super::clipboard::{Copied, copy};
use super::entries::{CustomFieldView, custom_field_views, find};
use crate::core::AppCore;
use crate::dto::{Color, EntryId, IconView, VaultId, icon_view, seconds, title_of};
use crate::error::{ApiError, ApiResult, ErrorKind};

/// This module's commands, as `specta_builder()` registers them for the web UI through
/// `collect_all_commands!`: a new command is listed here.
macro_rules! commands {
    ($($chain:tt)*) => {
        crate::commands::collect_all_commands!(@listed [
            get_entry_history,
            reveal_version_password,
            reveal_version_custom_field,
            restore_entry_version,
            copy_version_field,
            preview_version_attachment,
            save_version_attachment,
            delete_entry_versions,
        ] $($chain)*)
    };
}
pub(crate) use commands;

/// Whether a version has TOTP set up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum TotpState {
    None,
    Set,
    /// Set up, but its settings can't be read.
    Unreadable,
}

/// A version of an Entry, without its password and protected custom fields.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct EntryVersion {
    /// Its index in the Entry's history, oldest first: what `restore_entry_version` takes.
    pub index: u32,
    /// When it was saved, in seconds since 1970, UTC.
    pub modified: Option<f64>,
    pub title: String,
    pub username: String,
    pub url: String,
    pub notes: String,
    pub has_password: bool,
    /// Whether its password is the Entry's current one: tells a version that changed the
    /// password without showing either.
    pub password_is_current: bool,
    /// Whether its password is the one of the version before it. False for the oldest version.
    pub password_is_previous: bool,
    pub custom_fields: Vec<CustomFieldView>,
    pub tags: Vec<String>,
    pub color: Option<Color>,
    pub icon: IconView,
    /// When it expired, in seconds since 1970, UTC; `None` if it never did.
    pub expires: Option<f64>,
    pub totp: TotpState,
    pub attachments: Vec<String>,
    /// The custom fields, by name, it has like the version before it, protected in either, whose
    /// values differ: what a comparison can't tell from the values it is shown. Empty for the
    /// oldest version.
    pub protected_changed_from_previous: Vec<String>,
    /// The same, against the Entry as it is now.
    pub protected_changed_from_current: Vec<String>,
}

fn version(
    index: usize,
    history: &[Entry],
    current: &Entry,
    icon: impl Fn(EntryIcon) -> IconView,
) -> EntryVersion {
    let version = &history[index];
    let previous = index.checked_sub(1).map(|before| &history[before]);
    EntryVersion {
        index: index as u32,
        modified: version.last_modified().map(seconds),
        title: title_of(version),
        username: version.username().to_owned(),
        url: version.url().to_owned(),
        notes: version.notes().to_owned(),
        has_password: !version.password().expose_secret().is_empty(),
        password_is_current: same_password(version, current),
        password_is_previous: previous.is_some_and(|previous| same_password(version, previous)),
        custom_fields: custom_field_views(version),
        tags: version.tags().to_vec(),
        color: version.color().map(Into::into),
        icon: icon(version.icon()),
        expires: version.expires().map(seconds),
        totp: match version.totp() {
            None => TotpState::None,
            Some(Ok(_)) => TotpState::Set,
            Some(Err(_)) => TotpState::Unreadable,
        },
        attachments: version
            .attachments()
            .iter()
            .map(|attachment| attachment.name.clone())
            .collect(),
        protected_changed_from_previous: previous
            .map(|previous| protected_changes(version, previous))
            .unwrap_or_default(),
        protected_changed_from_current: protected_changes(version, current),
    }
}

fn same_password(a: &Entry, b: &Entry) -> bool {
    a.password().expose_secret() == b.password().expose_secret()
}

/// The custom fields both Entries have, protected in either, whose values differ.
fn protected_changes(a: &Entry, b: &Entry) -> Vec<String> {
    a.custom_fields()
        .iter()
        .filter_map(|field| {
            let other = b
                .custom_fields()
                .iter()
                .find(|other| other.name == field.name)?;
            let protected = field.protected || other.protected;
            let differs = field.value.expose_secret() != other.value.expose_secret();
            (protected && differs).then(|| field.name.clone())
        })
        .collect()
}

/// The Entry's earlier versions, oldest first. Each edit keeps the version it replaces here.
#[tauri::command]
#[specta::specta]
pub async fn get_entry_history(
    core: Core<'_>,
    vault: VaultId,
    entry: EntryId,
) -> ApiResult<Vec<EntryVersion>> {
    core.read(|workspace| {
        let (open, found) = find(workspace, vault, &entry)?;
        let history = found.history();
        let icon = |icon| icon_view(open.id(), icon, open.vault());
        Ok((0..history.len())
            .map(|index| version(index, history, found, icon))
            .collect())
    })
}

/// A version of the Entry, by its index in the history.
fn old_version(found: &Entry, version: u32) -> ApiResult<&Entry> {
    found
        .history()
        .get(version as usize)
        .ok_or_else(|| ApiError::invalid("That version is no longer in the Entry's history."))
}

/// The password of a version of the Entry, for the user to see.
#[tauri::command]
#[specta::specta]
pub async fn reveal_version_password(
    core: Core<'_>,
    vault: VaultId,
    entry: EntryId,
    version: u32,
) -> ApiResult<String> {
    core.read(|workspace| {
        let (_, found) = find(workspace, vault, &entry)?;
        let old = found
            .history()
            .get(version as usize)
            .ok_or_else(ApiError::not_found)?;
        Ok(old.password().expose_secret().to_owned())
    })
}

/// A custom field's value in a version of the Entry, for the user to see.
#[tauri::command]
#[specta::specta]
pub async fn reveal_version_custom_field(
    core: Core<'_>,
    vault: VaultId,
    entry: EntryId,
    version: u32,
    index: u32,
) -> ApiResult<String> {
    core.read(|workspace| {
        let (_, found) = find(workspace, vault, &entry)?;
        found
            .history()
            .get(version as usize)
            .and_then(|old| old.custom_fields().get(index as usize))
            .map(|field| field.value.expose_secret().to_owned())
            .ok_or_else(ApiError::not_found)
    })
}

/// A field of a version of the Entry, to copy.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Type)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum VersionField {
    Username,
    Password,
    Url,
    Notes,
    /// A custom field, by its index in that version.
    CustomField {
        index: u32,
    },
}

/// Copies a field of an earlier version of the Entry, without restoring it, as a saved field is
/// copied: kept out of clipboard history when it is secret, and cleared after the wait.
#[tauri::command]
#[specta::specta]
pub async fn copy_version_field(
    core: Core<'_>,
    vault: VaultId,
    entry: EntryId,
    version: u32,
    field: VersionField,
) -> ApiResult<Copied> {
    copy_old_field(&core, vault, &entry, version, field)
}

fn copy_old_field(
    core: &Arc<AppCore>,
    vault: VaultId,
    entry: &EntryId,
    version: u32,
    field: VersionField,
) -> ApiResult<Copied> {
    copy(core, |workspace, clipboard| {
        let (_, found) = find(workspace, vault, entry)?;
        let old = old_version(found, version)?;
        let (text, sensitive) = match field {
            VersionField::Username => (old.username().to_owned(), false),
            VersionField::Password => (old.password().expose_secret().to_owned(), true),
            VersionField::Url => (old.url().to_owned(), false),
            VersionField::Notes => (old.notes().to_owned(), false),
            VersionField::CustomField { index } => {
                let field = old
                    .custom_fields()
                    .get(index as usize)
                    .ok_or_else(ApiError::not_found)?;
                (field.value.expose_secret().to_owned(), field.protected)
            }
        };
        let text = zeroize::Zeroizing::new(text);
        Ok(workspace.copy_text(clipboard, &text, sensitive)?)
    })
}

/// An attachment of an earlier version of the Entry, to preview: the start of a text, or an
/// image.
#[tauri::command]
#[specta::specta]
pub async fn preview_version_attachment(
    core: Core<'_>,
    vault: VaultId,
    entry: EntryId,
    version: u32,
    index: u32,
) -> ApiResult<AttachmentContent> {
    core.read(|workspace| {
        let (_, found) = find(workspace, vault, &entry)?;
        let attachment = old_version(found, version)?
            .attachments()
            .get(index as usize)
            .ok_or_else(ApiError::not_found)?;
        Ok(content_of(attachment))
    })
}

/// Asks the user where to save an attachment of an earlier version of the Entry, and saves it
/// there. Returns where, unless the user cancelled.
#[tauri::command]
#[specta::specta]
pub async fn save_version_attachment(
    app: AppHandle,
    core: Core<'_>,
    vault: VaultId,
    entry: EntryId,
    version: u32,
    index: u32,
) -> ApiResult<Option<String>> {
    let attachment = core.read(|workspace| {
        let (_, found) = find(workspace, vault, &entry)?;
        old_version(found, version)?
            .attachments()
            .get(index as usize)
            .cloned()
            .ok_or_else(ApiError::not_found)
    })?;
    save_as(&app, attachment).await
}

/// A version of an Entry's history as the user saw it when they chose it: its index, oldest
/// first, and when it was saved.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct VersionRef {
    pub index: u32,
    /// In seconds since 1970, UTC, as `EntryVersion::modified` gave it.
    pub modified: Option<f64>,
}

/// Deletes versions from the Entry's history for good. The Entry itself stays as it is;
/// attachments only they had go from the Vault file. Refused, deleting nothing, when the history
/// no longer has those versions at those indexes.
#[tauri::command]
#[specta::specta]
pub async fn delete_entry_versions(
    core: Core<'_>,
    vault: VaultId,
    entry: EntryId,
    versions: Vec<VersionRef>,
) -> ApiResult<()> {
    delete_versions(&core, vault, &entry, &versions)
}

fn delete_versions(
    core: &Arc<AppCore>,
    vault: VaultId,
    entry: &EntryId,
    versions: &[VersionRef],
) -> ApiResult<()> {
    core.edit(|workspace| {
        // The history can move while the user is asked to confirm: a Merge adds the versions
        // another copy of the Vault file has, each where its time puts it. Deleting is for good,
        // so only the versions the user was shown are deleted.
        let (open, found) = find(workspace, vault, entry)?;
        let history = found.history();
        let as_shown = versions.iter().all(|version| {
            history
                .get(version.index as usize)
                .is_some_and(|saved| saved.last_modified().map(seconds) == version.modified)
        });
        if !as_shown {
            return Err(ApiError::new(
                ErrorKind::Conflict,
                "The Entry's history changed since you chose. Look at it again.",
            ));
        }
        let (vault, entry) = (open.id(), entry.resolve()?);
        let indexes: Vec<usize> = versions.iter().map(|v| v.index as usize).collect();
        workspace
            .delete_entry_versions(vault, entry, &indexes)
            .map_err(ApiError::from)
    })
}

/// Makes an earlier version of the Entry current again. The version it replaces goes to the
/// history.
#[tauri::command]
#[specta::specta]
pub async fn restore_entry_version(
    core: Core<'_>,
    vault: VaultId,
    entry: EntryId,
    version: u32,
) -> ApiResult<()> {
    let (vault, entry) = core
        .read(|workspace| Ok::<_, ApiError>((vault.resolve_open(workspace)?, entry.resolve()?)))?;
    core.edit(|workspace| workspace.restore_entry_version(vault, entry, version as usize))
}

#[cfg(test)]
mod tests {
    use keefast_core::{CompositeKey, CustomField, EntryFields, Timestamp, Vault};
    use keefast_workspace::{UnlockSecrets, VaultLocation};
    use secrecy::SecretString;

    use super::*;
    use crate::core::tests::{Copying, copying};
    use crate::error::ErrorKind;

    const KEEPASSXC_KDBX4: &[u8] = include_bytes!("../../../../fixtures/keepassxc-kdbx4.kdbx");

    fn fields(password: &str, pin: &str, note: &str) -> EntryFields {
        let field = |name: &str, value: &str, protected| CustomField {
            name: name.into(),
            value: SecretString::from(value),
            protected,
        };
        EntryFields {
            title: "Bank".into(),
            password: SecretString::from(password),
            custom_fields: vec![field("PIN", pin, true), field("Note", note, false)],
            ..EntryFields::default()
        }
    }

    #[test]
    fn versions_tell_which_secrets_changed_without_showing_them() {
        let mut vault = Vault::open(KEEPASSXC_KDBX4, &CompositeKey::password("fixture-password"))
            .expect("Vault file opens");
        let at = |minute: i64| Timestamp::from_unix_seconds(1_900_000_000 + minute * 60);
        let root = vault.root().id();
        let id = vault
            .create_entry(root, &fields("pw-1", "1111", "a"), at(0))
            .unwrap();
        // The PIN changes, then the password and the unprotected note, then the note alone.
        vault
            .update_entry(id, &fields("pw-1", "2222", "a"), at(1))
            .unwrap();
        vault
            .update_entry(id, &fields("pw-2", "2222", "b"), at(2))
            .unwrap();
        vault
            .update_entry(id, &fields("pw-2", "2222", "c"), at(3))
            .unwrap();
        let entry = vault.entry(id).unwrap();
        let history = entry.history();
        let versions: Vec<_> = (0..history.len())
            .map(|index| version(index, history, entry, |_| IconView::Standard { number: 0 }))
            .collect();
        assert_eq!(versions.len(), 3);

        assert!(!versions[0].password_is_previous);
        assert!(versions[0].protected_changed_from_previous.is_empty());
        assert!(!versions[0].password_is_current);
        assert_eq!(versions[0].protected_changed_from_current, ["PIN"]);

        assert!(versions[1].password_is_previous);
        assert_eq!(versions[1].protected_changed_from_previous, ["PIN"]);
        assert!(versions[1].protected_changed_from_current.is_empty());

        assert!(!versions[2].password_is_previous);
        assert!(versions[2].password_is_current);
        // The note isn't protected: its values show what changed.
        assert!(versions[2].protected_changed_from_previous.is_empty());
    }

    /// A Vault with an Entry edited twice, so it has two earlier versions, from the fixture copied
    /// to a temporary directory.
    fn edited_entry(core: &AppCore, dir: &tempfile::TempDir) -> (VaultId, EntryId) {
        let path = dir.path().join("vault.kdbx");
        std::fs::write(&path, KEEPASSXC_KDBX4).unwrap();
        core.update(|workspace| {
            let vault = workspace
                .open_vault(
                    &VaultLocation::Local(path),
                    &UnlockSecrets::password("fixture-password"),
                )
                .unwrap();
            let root = workspace.vault(vault).unwrap().vault().root().id();
            let entry = workspace
                .create_entry(vault, root, &fields("pw-1", "1111", "a"))
                .unwrap();
            for (password, pin) in [("pw-2", "2222"), ("pw-3", "3333")] {
                workspace
                    .update_entry(vault, entry, &fields(password, pin, "a"))
                    .unwrap();
            }
            (VaultId::from(vault), EntryId::from(entry))
        })
    }

    fn history_passwords(core: &AppCore, vault: VaultId, entry: &EntryId) -> Vec<String> {
        core.read(|workspace| {
            let (_, found) = find(workspace, vault, entry).unwrap();
            found
                .history()
                .iter()
                .map(|old| old.password().expose_secret().to_owned())
                .collect()
        })
    }

    #[test]
    fn an_old_password_is_copied_as_a_secret_without_restoring_the_version() {
        let Copying {
            core, clipboard, ..
        } = copying();
        let dir = tempfile::tempdir().unwrap();
        let (vault, entry) = edited_entry(&core, &dir);

        let copied = copy_old_field(&core, vault, &entry, 0, VersionField::Password).unwrap();

        assert_eq!(copied.clears_in_seconds, Some(30));
        assert_eq!(clipboard.text().as_deref(), Some("pw-1"));
        assert_eq!(clipboard.last_sensitive(), Some(true));
        // The Entry is as it was.
        let current = core.read(|workspace| {
            let (_, found) = find(workspace, vault, &entry).unwrap();
            found.password().expose_secret().to_owned()
        });
        assert_eq!(current, "pw-3");
    }

    #[test]
    fn an_old_fields_copy_is_a_secret_only_when_the_field_was_protected() {
        let Copying {
            core, clipboard, ..
        } = copying();
        let dir = tempfile::tempdir().unwrap();
        let (vault, entry) = edited_entry(&core, &dir);

        copy_old_field(
            &core,
            vault,
            &entry,
            1,
            VersionField::CustomField { index: 0 },
        )
        .unwrap();
        assert_eq!(clipboard.text().as_deref(), Some("2222"));
        assert_eq!(clipboard.last_sensitive(), Some(true));

        copy_old_field(
            &core,
            vault,
            &entry,
            1,
            VersionField::CustomField { index: 1 },
        )
        .unwrap();
        assert_eq!(clipboard.text().as_deref(), Some("a"));
        assert_eq!(clipboard.last_sensitive(), Some(false));
    }

    #[test]
    fn a_version_gone_from_the_history_is_not_copied() {
        let Copying { core, .. } = copying();
        let dir = tempfile::tempdir().unwrap();
        let (vault, entry) = edited_entry(&core, &dir);

        let error = copy_old_field(&core, vault, &entry, 9, VersionField::Password).unwrap_err();

        assert_eq!(error.kind, ErrorKind::Invalid);
    }

    #[test]
    fn deleting_versions_prunes_the_history_and_keeps_the_entry() {
        let Copying { core, .. } = copying();
        let dir = tempfile::tempdir().unwrap();
        let (vault, entry) = edited_entry(&core, &dir);
        assert_eq!(history_passwords(&core, vault, &entry), ["pw-1", "pw-2"]);

        let (v, e) = core.read(|workspace| {
            (
                vault.resolve_open(workspace).unwrap(),
                entry.resolve().unwrap(),
            )
        });
        core.edit(|workspace| workspace.delete_entry_versions(v, e, &[0]))
            .unwrap();

        assert_eq!(history_passwords(&core, vault, &entry), ["pw-2"]);
        let unsaved = core.read(|workspace| workspace.vault(v).unwrap().has_unsaved_changes());
        assert!(unsaved);
    }

    /// The versions of the Entry's history, as the UI is given them to choose from.
    fn shown_versions(core: &Arc<AppCore>, vault: VaultId, entry: &EntryId) -> Vec<VersionRef> {
        core.read(|workspace| {
            let (_, found) = find(workspace, vault, entry).unwrap();
            (0u32..)
                .zip(found.history())
                .map(|(index, saved)| VersionRef {
                    index,
                    modified: saved.last_modified().map(seconds),
                })
                .collect()
        })
    }

    #[test]
    fn the_versions_the_user_chose_are_deleted() {
        let Copying { core, .. } = copying();
        let dir = tempfile::tempdir().unwrap();
        let (vault, entry) = edited_entry(&core, &dir);
        let shown = shown_versions(&core, vault, &entry);

        delete_versions(&core, vault, &entry, &shown[..1]).unwrap();

        assert_eq!(history_passwords(&core, vault, &entry), ["pw-2"]);
    }

    #[test]
    fn a_history_that_moved_since_the_user_chose_loses_no_version() {
        let Copying { core, .. } = copying();
        let dir = tempfile::tempdir().unwrap();
        let (vault, entry) = edited_entry(&core, &dir);
        // The version at this index is no longer the one the user was shown.
        let moved = VersionRef {
            index: 0,
            modified: Some(1.0),
        };

        let error = delete_versions(&core, vault, &entry, &[moved]).unwrap_err();

        assert_eq!(error.kind, ErrorKind::Conflict);
        assert_eq!(history_passwords(&core, vault, &entry), ["pw-1", "pw-2"]);
    }

    #[test]
    fn a_versions_expiry_and_icon_are_in_its_comparison() {
        let mut vault = Vault::open(KEEPASSXC_KDBX4, &CompositeKey::password("fixture-password"))
            .expect("Vault file opens");
        let at = |minute: i64| Timestamp::from_unix_seconds(1_900_000_000 + minute * 60);
        let root = vault.root().id();
        let expiring = EntryFields {
            expires: Some(at(100)),
            icon: EntryIcon::Standard(12),
            ..fields("pw", "1", "a")
        };
        let id = vault.create_entry(root, &expiring, at(0)).unwrap();
        vault
            .update_entry(id, &fields("pw", "1", "a"), at(1))
            .unwrap();
        let entry = vault.entry(id).unwrap();

        let old = version(0, entry.history(), entry, |icon| match icon {
            EntryIcon::Standard(number) => IconView::Standard { number },
            EntryIcon::Custom(_) => IconView::Standard { number: 0 },
        });

        assert_eq!(old.expires, Some(at(100).unix_seconds() as f64));
        assert!(matches!(old.icon, IconView::Standard { number: 12 }));
    }
}
