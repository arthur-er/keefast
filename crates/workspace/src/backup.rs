//! Copies of an open Vault written to a file the user picks on this machine: an encrypted copy
//! of the Vault, or of one Group, and the unencrypted CSV and emergency sheet (ADR 0004).
//!
//! Each is the Vault as it is in memory, unsaved changes included. The open Vault keeps its own
//! Vault file, location, unsaved changes and sync as they were: a copy is only written, never
//! opened. The Vault's own Vault file and another open Vault's are refused as a target.
//!
//! An encrypted copy runs key derivation, so it is encrypted off the UI thread and written only
//! if the Vault is still the one it was copied from, unlocked and not waiting to lock: a Vault
//! that locks meanwhile writes nothing. An unencrypted copy runs no key derivation and is made
//! and written in one call, so the Vault can't lock in the middle of it.

use std::path::PathBuf;
use std::sync::Arc;

use keefast_core::{EditError, GroupId, SaveError, Vault};

use crate::{StorageError, StorageProvider, VaultId, VaultLocation, Workspace};

#[derive(Debug, thiserror::Error)]
pub enum BackupError {
    #[error("the Vault is not open")]
    VaultNotOpen,
    #[error("that is the Vault's own Vault file")]
    OwnVaultFile,
    #[error("that is the Vault file of another open Vault")]
    OpenVaultFile,
    /// The Group isn't in the Vault, or is in its Recycle Bin.
    #[error(transparent)]
    Group(#[from] EditError),
    #[error(transparent)]
    Encrypt(#[from] SaveError),
    #[error(transparent)]
    Storage(#[from] StorageError),
}

/// The unencrypted copies of a Vault.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    /// Bitwarden's CSV layout, which Bitwarden and keefast's import read.
    BitwardenCsv,
    /// A printable HTML page.
    EmergencySheet,
}

/// An encrypted copy that is not encrypted yet. It owns everything it needs, so
/// [`Self::encrypt`], which runs key derivation, can run off the UI thread.
pub struct PendingBackup {
    id: VaultId,
    unlocking: u64,
    copy: Box<Vault>,
    target: VaultLocation,
    storage: Arc<dyn StorageProvider>,
}

/// An encrypted copy, to hand to [`Workspace::finish_backup_vault`] to write.
pub struct EncryptedBackup {
    id: VaultId,
    unlocking: u64,
    bytes: Vec<u8>,
    target: VaultLocation,
    storage: Arc<dyn StorageProvider>,
}

impl PendingBackup {
    /// Encrypts the copy with the Vault's Master key and encryption settings, and fresh seeds.
    pub fn encrypt(self) -> Result<EncryptedBackup, BackupError> {
        let bytes = self.copy.save()?;
        Ok(EncryptedBackup {
            id: self.id,
            unlocking: self.unlocking,
            bytes,
            target: self.target,
            storage: self.storage,
        })
    }
}

impl Workspace {
    /// Writes an encrypted copy of an open Vault, or with `group` of that Group alone, to
    /// `path` on this machine in one blocking call.
    pub fn backup_vault(
        &self,
        id: VaultId,
        path: PathBuf,
        group: Option<GroupId>,
    ) -> Result<(), BackupError> {
        let encrypted = self.begin_backup_vault(id, path, group)?.encrypt()?;
        self.finish_backup_vault(encrypted)
    }

    /// Starts an encrypted copy of an open Vault, or with `group` of that Group alone
    /// ([`Vault::group_copy`]), to write at `path` on this machine. Run the returned copy's
    /// [`PendingBackup::encrypt`] off the UI thread, then hand it to
    /// [`Self::finish_backup_vault`]. A target that is an open Vault's file is refused here,
    /// before any key derivation.
    pub fn begin_backup_vault(
        &self,
        id: VaultId,
        path: PathBuf,
        group: Option<GroupId>,
    ) -> Result<PendingBackup, BackupError> {
        let target = self.backup_target(id, path)?;
        let open = self.readable_vault(id).ok_or(BackupError::VaultNotOpen)?;
        let copy = match group {
            Some(group) => open.vault.group_copy(group)?,
            None => open.vault.clone(),
        };
        Ok(PendingBackup {
            id,
            unlocking: open.unlocking,
            copy: Box::new(copy),
            target,
            storage: Arc::clone(&self.storage),
        })
    }

    /// Writes an encrypted copy, all or nothing. Refused, writing nothing, if the Vault locked,
    /// or began to, since the copy began.
    pub fn finish_backup_vault(&self, encrypted: EncryptedBackup) -> Result<(), BackupError> {
        self.readable_vault(encrypted.id)
            .filter(|open| open.unlocking == encrypted.unlocking)
            .ok_or(BackupError::VaultNotOpen)?;
        encrypted
            .storage
            .write(&encrypted.target, &encrypted.bytes, None)?;
        Ok(())
    }

    /// Writes an open Vault's Entries outside the Recycle Bin, unencrypted, to `path` on this
    /// machine, all or nothing: as a CSV in Bitwarden's layout or as a printable emergency sheet.
    pub fn export_vault(
        &self,
        id: VaultId,
        path: PathBuf,
        format: ExportFormat,
    ) -> Result<(), BackupError> {
        let target = self.backup_target(id, path)?;
        let open = self.readable_vault(id).ok_or(BackupError::VaultNotOpen)?;
        let text = match format {
            ExportFormat::BitwardenCsv => open.vault.bitwarden_csv(),
            ExportFormat::EmergencySheet => open.vault.emergency_sheet(self.now()),
        };
        self.storage.write(&target, text.as_bytes(), None)?;
        Ok(())
    }

    /// Where a copy of Vault `id` goes: `path`, unless an open Vault's file is there.
    fn backup_target(&self, id: VaultId, path: PathBuf) -> Result<VaultLocation, BackupError> {
        let own = self.vault(id).ok_or(BackupError::VaultNotOpen)?;
        let target = self.storage.canonical(&VaultLocation::Local(path));
        let canonical = |open: &crate::OpenVault| self.storage.canonical(&open.location);
        if canonical(own) == target {
            return Err(BackupError::OwnVaultFile);
        }
        if self.vaults.iter().any(|open| canonical(open) == target) {
            return Err(BackupError::OpenVaultFile);
        }
        Ok(target)
    }
}
