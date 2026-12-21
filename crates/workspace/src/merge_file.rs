//! Merging another Vault file into an open Vault by hand, such as a backup or a copy another
//! KeePass client kept: the file is read and decrypted off the UI thread, as an unlock is, with
//! the open Vault's Master key or one the user gives, then Merged as a sync Merges another
//! version of the Vault's own file (ADR 0002). The other file is only read. The Merge is an
//! unsaved edit of the open Vault, saved as any other.

use std::path::PathBuf;
use std::sync::Arc;

use keefast_core::{MergeSummary, Vault};

use crate::{
    OpenVaultError, PendingOpen, StorageProvider, UnlockSecrets, VaultId, VaultLocation, Workspace,
};

#[derive(Debug, thiserror::Error)]
pub enum MergeFileError {
    #[error("the Vault is not open")]
    VaultNotOpen,
    #[error("that is the Vault's own Vault file")]
    OwnVaultFile,
    /// The file couldn't be read or decrypted: it is gone, isn't a Vault file, or the key is
    /// wrong, as when unlocking.
    #[error(transparent)]
    Open(#[from] OpenVaultError),
}

/// A Merge of another Vault file that has not read it yet. It owns everything it needs, so the
/// slow part (reading the file and Key file, and key derivation) can run off the UI thread.
pub struct PendingFileMerge {
    id: VaultId,
    unlocking: u64,
    key: MergeKey,
}

/// What decrypts the other Vault file.
enum MergeKey {
    /// The open Vault's Master key, or one it had before a change its Vault file doesn't have
    /// yet: a snapshot of the Vault, which holds them.
    Vaults {
        storage: Arc<dyn StorageProvider>,
        location: VaultLocation,
        vault: Box<Vault>,
    },
    /// The Master key the user gave, tried as an unlock tries it.
    Given(PendingOpen),
}

/// Another Vault file, decrypted, to hand to [`Workspace::finish_merge_vault_file`].
pub struct OpenedVaultFile {
    id: VaultId,
    unlocking: u64,
    vault: Vault,
}

impl OpenedVaultFile {
    /// The Vault it is to be Merged into.
    pub fn vault_id(&self) -> VaultId {
        self.id
    }
}

impl PendingFileMerge {
    /// Reads and decrypts the other Vault file.
    pub fn open(self) -> Result<OpenedVaultFile, MergeFileError> {
        let vault = match self.key {
            MergeKey::Vaults {
                storage,
                location,
                vault,
            } => {
                let stored = storage.read(&location).map_err(OpenVaultError::from)?;
                vault
                    .open_version(&stored.bytes)
                    .map_err(OpenVaultError::from)?
            }
            MergeKey::Given(open) => open.unlock()?.vault,
        };
        Ok(OpenedVaultFile {
            id: self.id,
            unlocking: self.unlocking,
            vault,
        })
    }
}

impl Workspace {
    /// Merges the Vault file at `path` into an open Vault in one blocking call.
    pub fn merge_vault_file(
        &mut self,
        id: VaultId,
        path: PathBuf,
        secrets: Option<UnlockSecrets>,
    ) -> Result<MergeSummary, MergeFileError> {
        let opened = self.begin_merge_vault_file(id, path, secrets)?.open()?;
        self.finish_merge_vault_file(opened)
    }

    /// Starts Merging the Vault file at `path`, on this machine, into an open Vault: decrypted
    /// with `secrets`, or without them with the Vault's own Master key. Run the returned Merge's
    /// [`PendingFileMerge::open`] off the UI thread, then hand what it opened to
    /// [`Self::finish_merge_vault_file`]. The Vault's own Vault file is refused here, before any
    /// key derivation.
    pub fn begin_merge_vault_file(
        &self,
        id: VaultId,
        path: PathBuf,
        secrets: Option<UnlockSecrets>,
    ) -> Result<PendingFileMerge, MergeFileError> {
        let open = self
            .readable_vault(id)
            .ok_or(MergeFileError::VaultNotOpen)?;
        let location = self.storage.canonical(&VaultLocation::Local(path));
        if location == open.location {
            return Err(MergeFileError::OwnVaultFile);
        }
        let key = match secrets {
            Some(secrets) => MergeKey::Given(self.begin_key_check(location, secrets)?),
            None => MergeKey::Vaults {
                storage: Arc::clone(&self.storage),
                location,
                vault: Box::new(open.vault.clone()),
            },
        };
        Ok(PendingFileMerge {
            id,
            unlocking: open.unlocking,
            key,
        })
    }

    /// Merges another Vault file, once read, into the Vault: an unsaved edit, if it changed
    /// anything. Refused if the Vault locked, or began to, since the Merge began.
    pub fn finish_merge_vault_file(
        &mut self,
        opened: OpenedVaultFile,
    ) -> Result<MergeSummary, MergeFileError> {
        // Read before the Merge, which may take the Group shown away.
        let shown_in = self.groups_shown_in(opened.id);
        let open = self
            .vaults
            .iter_mut()
            .filter(|open| !open.lock_requested)
            .find(|open| (open.id, open.unlocking) == (opened.id, opened.unlocking))
            .ok_or(MergeFileError::VaultNotOpen)?;
        let summary = open.vault.merge(&opened.vault);
        if summary.changed() {
            open.edits += 1;
            self.keep_view_to_what_exists(&shown_in);
        }
        Ok(summary)
    }
}
