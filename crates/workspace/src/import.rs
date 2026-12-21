//! Importing credentials another password manager or a browser exported into a Group of an open
//! Vault. The file is on this machine, read here and parsed by `keefast-core` off the UI thread,
//! never handed to the UI (ADR 0004). The import is one unsaved edit of the Vault, saved as any
//! other, and dropped if the Vault locked, or began to, while the file was read, as a Merge of
//! another Vault file is.

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use keefast_core::{
    EditError, GroupId, Import, ImportError, ImportFormat, Imported, MAX_IMPORT_BYTES, parse_import,
};
use zeroize::Zeroizing;

use crate::{VaultId, Workspace};

#[derive(Debug, thiserror::Error)]
pub enum ImportFileError {
    #[error("the Vault is not open")]
    VaultNotOpen,
    /// The file is gone or can't be read.
    #[error("the file can't be read: {0}")]
    Read(#[from] std::io::Error),
    /// The file isn't an export in the chosen format, or is too large to import.
    #[error(transparent)]
    Import(#[from] ImportError),
    #[error(transparent)]
    Edit(#[from] EditError),
}

/// Where imported Entries go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportInto {
    /// A Group the Vault has.
    Group(GroupId),
    /// A new Group, made in `parent`.
    NewGroup { parent: GroupId, name: String },
}

/// What an import added, and what it couldn't read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedCredentials {
    pub imported: Imported,
    /// Rows or items of the file that couldn't be read.
    pub skipped: u32,
}

/// Reads an exported file on this machine, refusing one larger than an import reads before
/// reading more of it than that. Blocking: run it off the UI thread.
pub fn read_import(path: &Path, format: ImportFormat) -> Result<Import, ImportFileError> {
    let mut bytes = Zeroizing::new(Vec::new());
    File::open(path)?
        .take(MAX_IMPORT_BYTES + 1)
        .read_to_end(&mut bytes)?;
    Ok(parse_import(&bytes, format)?)
}

/// An import that has not read its file yet. It owns everything it needs, so reading and
/// parsing can run off the UI thread.
pub struct PendingImport {
    id: VaultId,
    unlocking: u64,
    path: PathBuf,
    format: ImportFormat,
}

/// An exported file, read, to hand to [`Workspace::finish_import`].
pub struct ReadImport {
    id: VaultId,
    unlocking: u64,
    import: Import,
}

impl PendingImport {
    /// Reads and parses the file.
    pub fn read(self) -> Result<ReadImport, ImportFileError> {
        Ok(ReadImport {
            id: self.id,
            unlocking: self.unlocking,
            import: read_import(&self.path, self.format)?,
        })
    }
}

impl ReadImport {
    /// The Vault it is to be imported into.
    pub fn vault_id(&self) -> VaultId {
        self.id
    }
}

impl Workspace {
    /// Imports the exported file at `path` into an open Vault in one blocking call.
    pub fn import_credentials(
        &mut self,
        id: VaultId,
        path: PathBuf,
        format: ImportFormat,
        into: &ImportInto,
    ) -> Result<ImportedCredentials, ImportFileError> {
        let read = self.begin_import(id, path, format)?.read()?;
        self.finish_import(read, into)
    }

    /// Starts importing the exported file at `path` into an open Vault. Run the returned
    /// import's [`PendingImport::read`] off the UI thread, then hand what it read to
    /// [`Self::finish_import`].
    pub fn begin_import(
        &self,
        id: VaultId,
        path: PathBuf,
        format: ImportFormat,
    ) -> Result<PendingImport, ImportFileError> {
        let open = self
            .readable_vault(id)
            .ok_or(ImportFileError::VaultNotOpen)?;
        Ok(PendingImport {
            id,
            unlocking: open.unlocking,
            path,
            format,
        })
    }

    /// Adds what was read to the Vault: one unsaved edit. Refused, adding nothing, if the Vault
    /// locked, or began to, since the import began, or the Group is gone or in the Recycle Bin.
    pub fn finish_import(
        &mut self,
        read: ReadImport,
        into: &ImportInto,
    ) -> Result<ImportedCredentials, ImportFileError> {
        let now = self.now();
        let open = self
            .vaults
            .iter_mut()
            .filter(|open| !open.lock_requested)
            .find(|open| (open.id, open.unlocking) == (read.id, read.unlocking))
            .ok_or(ImportFileError::VaultNotOpen)?;
        let (group, new_group) = match into {
            ImportInto::Group(group) => (*group, None),
            ImportInto::NewGroup { parent, name } => (*parent, Some(name.as_str())),
        };
        let imported = open.vault.add_import(group, new_group, &read.import, now)?;
        if !imported.entries.is_empty() || !imported.groups.is_empty() {
            open.edits += 1;
        }
        Ok(ImportedCredentials {
            imported,
            skipped: read.import.skipped,
        })
    }
}
