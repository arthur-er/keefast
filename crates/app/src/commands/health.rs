//! Password Health for the UI: which of a Vault's Entries outside the Recycle Bin reuse a
//! password, have a weak or empty one, expire within 30 days, or have a Card its Plugin says has
//! expired or expires soon. It is worked out here, offline (ADR 0004): the Workspace compares and
//! estimates the passwords (`keefast_workspace::VaultHealth`) and the Plugins judge Cards'
//! expiries (`PluginHost::date_due`). What reaches the UI is Entry ids and how many were
//! checked: no password, no hash of one, no part of a Card.
//!
//! It is worked out each time the UI asks, which it does while the Vault's health shows and
//! again after each change, and never kept: a lock leaves nothing behind here.

use keefast_core::{Entry, Timestamp};
use keefast_plugins::{EntryField, PluginHost};
use serde::Serialize;
use specta::Type;

use super::Core;
use super::facets::month_of;
use crate::core::AppCore;
use crate::dto::{EntryId, VaultId};
use crate::error::ApiResult;

/// This module's commands, as `specta_builder()` registers them for the web UI through
/// `collect_all_commands!`: a new command is listed here.
macro_rules! commands {
    ($($chain:tt)*) => {
        crate::commands::collect_all_commands!(@listed [
            get_vault_health,
        ] $($chain)*)
    };
}
pub(crate) use commands;

/// What Password Health found in a Vault: Entries by id, in Vault file order, under what is
/// wrong with them. An Entry may be under several.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct VaultHealthView {
    /// How many Entries outside the Recycle Bin were checked.
    pub checked: u32,
    /// Entries sharing a password: each set has two or more Entries with the same one.
    pub reused: Vec<Vec<EntryId>>,
    /// Entries whose password is weak.
    pub weak: Vec<EntryId>,
    /// Entries with a username or URL and no password.
    pub empty: Vec<EntryId>,
    /// Entries that have expired, or expire within 30 days.
    pub expiring: Vec<EntryId>,
    /// Entries with a Card that has expired or expires soon, as its Plugin says.
    pub cards: Vec<EntryId>,
}

/// The Vault's Password Health; `None` while it is locked or locking.
#[tauri::command]
#[specta::specta]
pub async fn get_vault_health(
    core: Core<'_>,
    vault: VaultId,
) -> ApiResult<Option<VaultHealthView>> {
    vault_health(&core, vault)
}

fn vault_health(core: &AppCore, vault: VaultId) -> ApiResult<Option<VaultHealthView>> {
    let plugins = core.plugins();
    let found = core.read(|workspace| {
        let vault = vault.resolve(workspace)?;
        let Some(health) = workspace.vault_health(vault) else {
            return ApiResult::Ok(None);
        };
        let dated: Vec<_> = workspace
            .health_entries(vault)
            .into_iter()
            .filter_map(|entry| Some((entry.id(), DatedFields::of(&plugins, entry)?)))
            .collect();
        Ok(Some((health, dated, workspace.now())))
    })?;
    let Some((health, dated, now)) = found else {
        return Ok(None);
    };
    // The Plugins run once the Workspace is let go of, so a slow hook never holds it.
    let today = month_of(now);
    let cards = dated
        .into_iter()
        .filter(|(_, fields)| plugins.date_due(&fields.entry_fields(), today))
        .map(|(entry, _)| entry.into())
        .collect();
    let ids =
        |entries: Vec<keefast_core::EntryId>| entries.into_iter().map(EntryId::from).collect();
    Ok(Some(VaultHealthView {
        checked: u32::try_from(health.checked).unwrap_or(u32::MAX),
        reused: health.reused.into_iter().map(ids).collect(),
        weak: ids(health.weak),
        empty: ids(health.empty),
        expiring: ids(health.expiring),
        cards,
    }))
}

/// An Entry's custom fields as `date_due` needs them, copied out so the Workspace can be let go
/// of before the Plugins run: every name, but only the values of month-year fields, such as a
/// Card's expiry. A Card's number, CVV and PIN aren't copied.
struct DatedFields(Vec<(String, String, bool)>);

impl DatedFields {
    /// `None` when the Entry has no field that is a month-year Owned field of a Plugin.
    fn of(plugins: &PluginHost, entry: &Entry) -> Option<Self> {
        let fields = entry.custom_fields();
        if !fields.iter().any(|field| plugins.dates_by(&field.name)) {
            return None;
        }
        Some(Self(
            fields
                .iter()
                .map(|field| {
                    let value = match plugins.dates_by(&field.name) {
                        true => secrecy::ExposeSecret::expose_secret(&field.value).to_owned(),
                        false => String::new(),
                    };
                    (field.name.clone(), value, field.protected)
                })
                .collect(),
        ))
    }

    fn entry_fields(&self) -> Vec<EntryField<'_>> {
        self.0
            .iter()
            .map(|(name, value, protected)| EntryField {
                name,
                value,
                protected: *protected,
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use keefast_core::{CustomField, EntryFields};
    use keefast_workspace::{UnlockSecrets, VaultLocation};
    use secrecy::SecretString;

    use super::*;

    const DAY: i64 = 24 * 60 * 60;

    fn card(title: &str, expiry: &str) -> EntryFields {
        let field = |name: &str, value: &str, protected| CustomField {
            name: name.into(),
            value: SecretString::from(value),
            protected,
        };
        EntryFields {
            title: title.into(),
            custom_fields: vec![
                field("Card number", "4111 1111 1111 1111", true),
                field("Cardholder", "OCTO CAT", false),
                field("Expiry", expiry, false),
                field("CVV", "737", true),
                field("PIN", "8271", true),
            ],
            ..Default::default()
        }
    }

    fn login(title: &str, password: &str) -> EntryFields {
        EntryFields {
            title: title.into(),
            username: "octocat".into(),
            password: SecretString::from(password),
            ..Default::default()
        }
    }

    /// A core with a copy of the KeePassXC fixture open, and these Entries made in it; the
    /// Entries titled "Deleted …" are then moved to the Recycle Bin. The temporary directory
    /// must live as long as the Vault.
    fn with_entries(
        entries: &[EntryFields],
    ) -> (
        std::sync::Arc<AppCore>,
        VaultId,
        Vec<EntryId>,
        tempfile::TempDir,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.kdbx");
        std::fs::copy(
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../fixtures/keepassxc-kdbx4.kdbx"
            ),
            &path,
        )
        .unwrap();
        let (core, _) = crate::core::tests::core();
        let (vault, ids) = core.update(|workspace| {
            let vault = workspace
                .open_vault(
                    &VaultLocation::Local(path.clone()),
                    &UnlockSecrets::password("fixture-password"),
                )
                .unwrap();
            let root = workspace.vault(vault).unwrap().vault().root().id();
            let ids: Vec<_> = entries
                .iter()
                .map(|fields| {
                    let id = workspace.create_entry(vault, root, fields).unwrap();
                    if fields.title.starts_with("Deleted") {
                        workspace.delete_entry(vault, id).unwrap();
                    }
                    id
                })
                .collect();
            (vault, ids)
        });
        (
            core,
            vault.into(),
            ids.into_iter().map(Into::into).collect(),
            dir,
        )
    }

    #[test]
    fn cards_the_card_plugin_says_have_expired_or_expire_soon_are_listed() {
        let (core, vault, ids, _dir) = with_entries(&[
            card("Old card", "01/20"),
            card("New card", "12/99"),
            card("Mistyped card", "13/99"),
            card("Deleted card", "01/20"),
        ]);
        let health = vault_health(&core, vault).unwrap().unwrap();
        assert_eq!(health.cards, [ids[0].clone()]);
    }

    #[test]
    fn what_reaches_the_ui_is_entry_ids_and_never_a_secret() {
        let now = Timestamp::from_system_time(std::time::SystemTime::now()).unix_seconds();
        let (core, vault, ids, _dir) = with_entries(&[
            login("GitHub", "hunter2-correct-horse"),
            login("GitLab", "hunter2-correct-horse"),
            login("Forum", "letmein"),
            login("Mail", ""),
            EntryFields {
                expires: Some(Timestamp::from_unix_seconds(now - DAY)),
                ..login("Router", "Tz9vN~xP4!rLk7Q;w%")
            },
            card("Old card", "01/20"),
        ]);
        let health = vault_health(&core, vault).unwrap().unwrap();
        assert_eq!(health.reused, [vec![ids[0].clone(), ids[1].clone()]]);
        assert!(health.weak.contains(&ids[2]));
        assert_eq!(health.empty, [ids[3].clone()]);
        assert!(health.expiring.contains(&ids[4]));
        assert_eq!(health.cards, [ids[5].clone()]);

        // Every string the UI gets is the id of an Entry in the Vault, and no secret shows,
        // whole or in part.
        let json = serde_json::to_value(&health).unwrap();
        let mut strings = Vec::new();
        collect_strings(&json, &mut strings);
        let entries: Vec<String> = core.read(|workspace| {
            let vault = vault.resolve(workspace).unwrap();
            workspace
                .vault(vault)
                .unwrap()
                .vault()
                .root()
                .all_entries()
                .map(|entry| entry.id().to_hex())
                .collect()
        });
        assert!(!strings.is_empty());
        for string in &strings {
            assert!(entries.contains(string), "{string:?} is not an Entry id");
        }
        let text = json.to_string();
        // The digits of the Card, its CVV and PIN could be in an id's hex: the check above
        // covers them.
        for secret in ["hunter2", "letmein", "Tz9vN", "4111 1111", "01/20", "OCTO"] {
            assert!(!text.contains(secret), "{secret:?} reached the UI");
        }
    }

    fn collect_strings(value: &serde_json::Value, out: &mut Vec<String>) {
        match value {
            serde_json::Value::String(text) => out.push(text.clone()),
            serde_json::Value::Array(items) => {
                items.iter().for_each(|item| collect_strings(item, out))
            }
            serde_json::Value::Object(fields) => {
                fields.values().for_each(|item| collect_strings(item, out))
            }
            _ => {}
        }
    }

    #[test]
    fn a_locked_vault_has_no_health() {
        let (core, vault, _, _dir) = with_entries(&[login("Forum", "letmein")]);
        assert!(vault_health(&core, vault).unwrap().is_some());
        let id = core.read(|workspace| vault.resolve(workspace).unwrap());
        // Locking hides the Vault at once, while its unsaved changes are saved or asked about.
        core.lock_with(|workspace, clipboard| workspace.lock_vault(id, clipboard));
        assert!(vault_health(&core, vault).unwrap().is_none());
    }
}
