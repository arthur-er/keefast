use std::any::Any;
use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::Arc;

use notify::event::{AccessKind, AccessMode};
use notify::{EventKind, RecursiveMode, Watcher};
use sha2::{Digest, Sha256};

use crate::atomic_file;
use crate::dropbox::DropboxError;

/// Where a Vault file lives, in terms a Storage provider understands.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum VaultLocation {
    Local(PathBuf),
    /// A path in the connected Dropbox account, as Dropbox displays it: `/Vaults/Personal.kdbx`.
    Dropbox(String),
}

impl VaultLocation {
    /// A short, human-readable name for the Vault file: its file name without extension.
    pub fn display_name(&self) -> String {
        match self {
            VaultLocation::Local(path) => path
                .file_stem()
                .unwrap_or(path.as_os_str())
                .to_string_lossy()
                .into_owned(),
            VaultLocation::Dropbox(path) => {
                let name = path.rsplit('/').next().unwrap_or(path);
                match name.rsplit_once('.') {
                    Some((stem, _)) if !stem.is_empty() => stem.to_owned(),
                    _ => name.to_owned(),
                }
            }
        }
    }

    /// Whether the Vault file is with an online Storage provider, reached over the network:
    /// such Vault files are cached on this machine, and checked for changes now and then.
    pub fn is_online(&self) -> bool {
        matches!(self, VaultLocation::Dropbox(_))
    }

    /// Where the Vault file is, in full: its path, or its Storage provider reference.
    pub fn description(&self) -> String {
        match self {
            VaultLocation::Local(path) => path.display().to_string(),
            VaultLocation::Dropbox(path) => path.clone(),
        }
    }
}

/// One version of a Vault file, as its Storage provider tells versions apart: a content hash
/// for local files, a revision ID for Dropbox.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Revision(String);

impl Revision {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A Vault file's bytes, and which version of it they are.
pub struct StoredFile {
    pub bytes: Vec<u8>,
    pub revision: Revision,
}

/// Keeps a Storage provider watching a Vault file for as long as it is held.
pub struct Watch(#[allow(dead_code)] Box<dyn Any + Send>);

impl Watch {
    /// Keeps `watcher` alive; dropping the Watch drops it.
    pub fn new(watcher: impl Any + Send) -> Self {
        Self(Box::new(watcher))
    }
}

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("Vault file not found: {0:?}")]
    NotFound(VaultLocation),
    #[error("the Vault file was changed elsewhere meanwhile")]
    Conflict,
    /// Creating a Vault file where a file already is.
    #[error("a file is already at {0:?}")]
    Exists(VaultLocation),
    #[error("could not access the Vault file: {0}")]
    Io(#[from] io::Error),
    #[error("no Storage provider can reach {0:?}")]
    Unavailable(VaultLocation),
    /// The Storage provider can't be reached now, as without a network; trying again later
    /// may work.
    #[error("can't reach the Vault file's Storage provider: {0}")]
    Offline(String),
    #[error(transparent)]
    Dropbox(#[from] DropboxError),
}

impl StorageError {
    /// Whether the Storage provider can't be reached for now, but may be later: without a
    /// network, or with the Dropbox account disconnected, or no longer letting keefast in,
    /// until the user connects it again. Saves wait in the local cache meanwhile.
    pub fn is_out_of_reach(&self) -> bool {
        matches!(
            self,
            StorageError::Offline(_)
                | StorageError::Dropbox(DropboxError::NotConnected | DropboxError::AccessRevoked)
        )
    }
}

/// Reads and writes Vault files wherever they live. Injected into the Workspace.
pub trait StorageProvider: Send + Sync {
    fn read(&self, location: &VaultLocation) -> Result<StoredFile, StorageError>;

    /// The Vault file's current revision. Providers that can tell it without the Vault file's
    /// bytes do, so checking for changes made elsewhere stays cheap.
    fn revision(&self, location: &VaultLocation) -> Result<Revision, StorageError> {
        self.read(location).map(|stored| stored.revision)
    }

    /// The one location to know a Vault file by, so a Vault file reached two ways (a symlink,
    /// `..` in a path) is still recognised as the same Vault file.
    fn canonical(&self, location: &VaultLocation) -> VaultLocation {
        location.clone()
    }

    /// Replaces the Vault file with `bytes`, all or nothing: if writing fails, the Vault file
    /// is left as it was. With an `expected` revision, the Vault file is replaced only if it is
    /// still at that revision, or gone, and [`StorageError::Conflict`] returned otherwise, so a
    /// change made elsewhere is never overwritten unseen. Returns the revision written.
    fn write(
        &self,
        location: &VaultLocation,
        bytes: &[u8],
        expected: Option<&Revision>,
    ) -> Result<Revision, StorageError>;

    /// Writes a new Vault file with `bytes`, all or nothing, only if no file is there: one
    /// already there, even one that appeared a moment ago, is never replaced, and
    /// [`StorageError::Exists`] returned instead. Returns the revision written.
    fn create(&self, location: &VaultLocation, bytes: &[u8]) -> Result<Revision, StorageError>;

    /// Writes a file only its owner may read, all or nothing, replacing one already there: a
    /// copy of a Vault the user saves apart from it. A provider that can't keep a file private
    /// refuses, writing nothing.
    fn write_private(&self, location: &VaultLocation, _bytes: &[u8]) -> Result<(), StorageError> {
        Err(StorageError::Unavailable(location.clone()))
    }

    /// Calls `on_change` whenever the Vault file may have changed, until the returned Watch is
    /// dropped. Writes of the provider's own trigger it too. `None` when the provider doesn't
    /// watch Vault files; an error when it does but couldn't watch this one.
    fn watch(
        &self,
        _location: &VaultLocation,
        _on_change: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<Option<Watch>, WatchError> {
        Ok(None)
    }
}

/// The Storage provider for Vault files on the local filesystem.
pub struct LocalStorage;

impl StorageProvider for LocalStorage {
    fn read(&self, location: &VaultLocation) -> Result<StoredFile, StorageError> {
        let path = local_path(location)?;
        let bytes = fs::read(path).map_err(|error| match error.kind() {
            io::ErrorKind::NotFound => StorageError::NotFound(location.clone()),
            _ => StorageError::Io(error),
        })?;
        let revision = content_revision(&bytes);
        Ok(StoredFile { bytes, revision })
    }

    /// The absolute path with symlinks resolved, when the Vault file exists.
    fn canonical(&self, location: &VaultLocation) -> VaultLocation {
        let VaultLocation::Local(path) = location else {
            return location.clone();
        };
        fs::canonicalize(path).map_or_else(|_| location.clone(), VaultLocation::Local)
    }

    /// Saves through a temporary file and a rename, so a crash mid-save never leaves a
    /// half-written Vault file. A symlinked Vault file is saved where the link points.
    /// The check against `expected` runs just before the rename, but the filesystem can't
    /// make the two one step: a change landing in between is overwritten.
    fn write(
        &self,
        location: &VaultLocation,
        bytes: &[u8],
        expected: Option<&Revision>,
    ) -> Result<Revision, StorageError> {
        let path = local_path(location)?;
        let unchanged = |path: &std::path::Path| match (expected, fs::read(path)) {
            (None, _) => Ok(true),
            (Some(expected), Ok(current)) => Ok(content_revision(&current) == *expected),
            (Some(_), Err(error)) if error.kind() == io::ErrorKind::NotFound => Ok(true),
            (Some(_), Err(error)) => Err(error),
        };
        match atomic_file::replace_if(path, bytes, unchanged)? {
            true => Ok(content_revision(bytes)),
            false => Err(StorageError::Conflict),
        }
    }

    /// Written through a temporary file created with mode 0600 on Unix (see
    /// [`atomic_file::replace_private`]).
    fn write_private(&self, location: &VaultLocation, bytes: &[u8]) -> Result<(), StorageError> {
        atomic_file::replace_private(local_path(location)?, bytes)?;
        Ok(())
    }

    /// Links the new Vault file in from a temporary file, which the filesystem does only if
    /// nothing is there by then.
    fn create(&self, location: &VaultLocation, bytes: &[u8]) -> Result<Revision, StorageError> {
        let path = local_path(location)?;
        match atomic_file::create_new(path, bytes) {
            Ok(()) => Ok(content_revision(bytes)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                Err(StorageError::Exists(location.clone()))
            }
            Err(error) => Err(error.into()),
        }
    }

    /// Watches the Vault file's directory, so the Vault file being replaced by a rename, as
    /// sync tools and keefast itself save, is seen too.
    fn watch(
        &self,
        location: &VaultLocation,
        on_change: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<Option<Watch>, WatchError> {
        let path = local_path(location).map_err(|_| WatchError::Unsupported)?;
        let path = fs::canonicalize(path).map_err(|_| WatchError::Unsupported)?;
        let (Some(name), Some(folder)) = (path.file_name(), path.parent()) else {
            return Err(WatchError::Unsupported);
        };
        let name = name.to_owned();
        let mut watcher =
            notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                let relevant = match event {
                    Ok(event) => {
                        // Reading the Vault file, as checking it for changes does, isn't one.
                        let read = matches!(
                            event.kind,
                            EventKind::Access(
                                AccessKind::Read
                                    | AccessKind::Open(_)
                                    | AccessKind::Close(AccessMode::Read)
                            )
                        );
                        !read
                            && event
                                .paths
                                .iter()
                                .any(|changed| changed.file_name() == Some(&name))
                    }
                    // Events may have been missed.
                    Err(_) => true,
                };
                if relevant {
                    on_change();
                }
            })
            .map_err(|error| WatchError::from(&error))?;
        watcher
            .watch(folder, RecursiveMode::NonRecursive)
            .map_err(|error| WatchError::from(&error))?;
        Ok(Some(Watch::new(watcher)))
    }
}

/// Why a Vault file can't be watched for changes made elsewhere: changes then show only when the
/// user checks the Vault file, or keefast saves it. Says why in its own words, never the OS's,
/// which may hold the Vault file's path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum WatchError {
    /// The OS's limit on watched files is reached, as when other programs watch many.
    #[error("the OS's limit on watched files is reached")]
    Limit,
    /// The Vault file's folder can't be watched, as on some network or FUSE mounts.
    #[error("the OS can't watch the Vault file's folder")]
    Unsupported,
}

impl From<&notify::Error> for WatchError {
    fn from(error: &notify::Error) -> Self {
        match error.kind {
            notify::ErrorKind::MaxFilesWatch => WatchError::Limit,
            _ => WatchError::Unsupported,
        }
    }
}

fn local_path(location: &VaultLocation) -> Result<&PathBuf, StorageError> {
    match location {
        VaultLocation::Local(path) => Ok(path),
        _ => Err(StorageError::Unavailable(location.clone())),
    }
}

fn content_revision(bytes: &[u8]) -> Revision {
    let hash = Sha256::digest(bytes);
    Revision(hash.iter().map(|byte| format!("{byte:02x}")).collect())
}
