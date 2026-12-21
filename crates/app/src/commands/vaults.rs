//! Opening, creating, locking and saving Vaults, Merging another Vault file into one, importing
//! what another password manager or a browser exported into one, and the recent Vault files.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use keefast_core::{Argon2, Cipher, Encryption, Kdf};
use keefast_workspace::{
    EntryScope, ImportInto, NewVault, OpenVaultError, OpenedVaultFile, ReadImport, UnlockSecrets,
    UnsavedLock, VaultLocation, View, Workspace, read_import, write_new_key_file,
};
use secrecy::SecretString;
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::AppHandle;

use super::{Core, blocking, file_dialog, home, local_path, pick_file, pick_new_file};
use crate::background;
use crate::core::{AppCore, Failures, migrate_always_allow};
use crate::dto::{EntryId, GroupId, Location, Provider, VaultId, absolute};
use crate::error::{ApiError, ApiResult, ErrorKind};
use crate::merge_notice;

/// This module's commands, as `specta_builder()` registers them for the web UI through
/// `collect_all_commands!`: a new command is listed here.
macro_rules! commands {
    ($($chain:tt)*) => {
        crate::commands::collect_all_commands!(@listed [
            default_encryption,
            estimate_unlock_time,
            choose_vault_file,
            choose_key_file,
            choose_new_vault_file,
            create_key_file,
            unlock_vault,
            create_vault,
            forget_recent,
            lock_all,
            lock_vault,
            close_vault,
            answer_lock,
            save_all,
            save_vault,
            sync_now,
            check_vault_file,
            choose_vault_file_to_merge,
            merge_vault_file,
            choose_file_to_import,
            preview_import,
            import_credentials,
        ] $($chain)*)
    };
}
pub(crate) use commands;

/// The cipher a Vault file is encrypted with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum CipherChoice {
    Aes256,
    ChaCha20,
    Twofish,
}

/// How the master key is turned into the key that encrypts the Vault file. Argon2's memory is
/// in KiB, as KDBX keeps it; AES-KDF's rounds are counted up to 4294967295.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Type)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum KdfChoice {
    Argon2id {
        memory_kib: u32,
        iterations: u32,
        parallelism: u32,
    },
    Argon2d {
        memory_kib: u32,
        iterations: u32,
        parallelism: u32,
    },
    AesKdf {
        rounds: u32,
    },
}

/// The cipher and key derivation a Vault file is encrypted with.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct EncryptionSettings {
    pub cipher: CipherChoice,
    pub kdf: KdfChoice,
}

impl From<Encryption> for EncryptionSettings {
    fn from(encryption: Encryption) -> Self {
        let argon2 = |argon2: Argon2| {
            (
                u32::try_from(argon2.memory / 1024).unwrap_or(u32::MAX),
                u32::try_from(argon2.iterations).unwrap_or(u32::MAX),
                argon2.parallelism,
            )
        };
        Self {
            cipher: match encryption.cipher {
                Cipher::Aes256 => CipherChoice::Aes256,
                Cipher::ChaCha20 => CipherChoice::ChaCha20,
                Cipher::Twofish => CipherChoice::Twofish,
            },
            kdf: match encryption.kdf {
                Kdf::Argon2id(settings) => {
                    let (memory_kib, iterations, parallelism) = argon2(settings);
                    KdfChoice::Argon2id {
                        memory_kib,
                        iterations,
                        parallelism,
                    }
                }
                Kdf::Argon2d(settings) => {
                    let (memory_kib, iterations, parallelism) = argon2(settings);
                    KdfChoice::Argon2d {
                        memory_kib,
                        iterations,
                        parallelism,
                    }
                }
                Kdf::AesKdf { rounds } => KdfChoice::AesKdf {
                    rounds: u32::try_from(rounds).unwrap_or(u32::MAX),
                },
            },
        }
    }
}

impl EncryptionSettings {
    /// The encryption these settings describe, checked as key derivation would.
    pub fn to_core(self) -> ApiResult<Encryption> {
        let argon2 = |memory_kib: u32, iterations: u32, parallelism: u32| Argon2 {
            memory: u64::from(memory_kib) * 1024,
            iterations: u64::from(iterations),
            parallelism,
        };
        let kdf = match self.kdf {
            KdfChoice::Argon2id {
                memory_kib,
                iterations,
                parallelism,
            } => Kdf::Argon2id(argon2(memory_kib, iterations, parallelism)),
            KdfChoice::Argon2d {
                memory_kib,
                iterations,
                parallelism,
            } => Kdf::Argon2d(argon2(memory_kib, iterations, parallelism)),
            KdfChoice::AesKdf { rounds } => Kdf::AesKdf {
                rounds: u64::from(rounds),
            },
        };
        let encryption = Encryption {
            cipher: match self.cipher {
                CipherChoice::Aes256 => Cipher::Aes256,
                CipherChoice::ChaCha20 => Cipher::ChaCha20,
                CipherChoice::Twofish => Cipher::Twofish,
            },
            kdf,
        };
        encryption.check()?;
        Ok(encryption)
    }
}

/// A master key: a master password, a Key file, or both. The password is wrapped in a
/// `SecretString` as soon as it arrives.
#[derive(Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct KeyInput {
    pub password: String,
    pub key_file: Option<String>,
}

impl KeyInput {
    pub fn into_secrets(self) -> UnlockSecrets {
        let KeyInput { password, key_file } = self;
        UnlockSecrets::new(
            SecretString::from(password),
            key_file
                .filter(|path| !path.trim().is_empty())
                .map(|path| absolute(&path)),
        )
    }
}

/// What a new Vault is made with.
#[derive(Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct NewVaultInput {
    /// Whether the new Vault file goes on this machine or in the connected Dropbox.
    pub provider: Provider,
    /// Where the new Vault file goes: a path on this machine, where `~` is the home directory,
    /// or a path in Dropbox.
    pub path: String,
    /// The name of the Vault's top Group; the Vault file's name when empty.
    pub name: String,
    pub key: KeyInput,
    pub encryption: EncryptionSettings,
}

/// The user's answer when a Vault to lock has unsaved changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum LockAnswer {
    /// Save the changes, then lock.
    Save,
    /// Lock without saving: the changes are lost.
    Discard,
    /// Don't lock the Vault (only when the user asked for the lock).
    Cancel,
}

/// The encryption keefast gives new Vaults: AES-256 with Argon2id at its default cost.
#[tauri::command]
#[specta::specta]
pub async fn default_encryption() -> ApiResult<EncryptionSettings> {
    Ok(Encryption::default().into())
}

/// About how many seconds unlocking a Vault file encrypted with these settings takes on this
/// machine, from a short run of their key derivation. One runs at a time, so that two don't slow
/// each other down.
#[tauri::command]
#[specta::specta]
pub async fn estimate_unlock_time(encryption: EncryptionSettings) -> ApiResult<f64> {
    static RUNNING: Mutex<()> = Mutex::new(());
    let kdf = encryption.to_core()?.kdf;
    let time = blocking(move || {
        let _one_at_a_time = RUNNING.lock().unwrap_or_else(PoisonError::into_inner);
        kdf.unlock_time()
    })
    .await??;
    Ok(time.as_secs_f64())
}

/// Asks the user for a Vault file to open.
#[tauri::command]
#[specta::specta]
pub async fn choose_vault_file(app: AppHandle) -> ApiResult<Option<String>> {
    let path = pick_file(&app, "Open Vault file").await?;
    Ok(path.map(|path| path.to_string_lossy().into_owned()))
}

/// Asks the user for a Key file.
#[tauri::command]
#[specta::specta]
pub async fn choose_key_file(app: AppHandle) -> ApiResult<Option<String>> {
    let path = pick_file(&app, "Choose Key file").await?;
    Ok(path.map(|path| path.to_string_lossy().into_owned()))
}

/// Asks the user where to save a new Vault file, starting by `near` (a path typed so far), else
/// in the home directory.
#[tauri::command]
#[specta::specta]
pub async fn choose_new_vault_file(
    app: AppHandle,
    near: Option<String>,
) -> ApiResult<Option<String>> {
    let directory = directory_of(near.as_deref());
    let path = pick_new_file(&app, "New Vault file", directory, "Vault.kdbx").await?;
    Ok(path.map(|path| path.to_string_lossy().into_owned()))
}

/// Asks the user where to save a new Key file, starting by `near` (a Vault file's path), writes
/// a new random key there in KeePass's XML v2.0 format, and returns where. An existing file is
/// never replaced.
#[tauri::command]
#[specta::specta]
pub async fn create_key_file(app: AppHandle, near: Option<String>) -> ApiResult<Option<String>> {
    let directory = directory_of(near.as_deref());
    let Some(path) = pick_new_file(&app, "New Key file", directory, "Vault.keyx").await? else {
        return Ok(None);
    };
    let written = path.clone();
    blocking(move || write_new_key_file(&written))
        .await?
        .map_err(|error| match error.kind() {
            std::io::ErrorKind::AlreadyExists => ApiError::new(
                ErrorKind::Conflict,
                "A file is already there. keefast never replaces a file with a new Key file.",
            ),
            _ => ApiError::new(ErrorKind::Io, "The Key file could not be written there.")
                .with_detail(error.to_string()),
        })?;
    Ok(Some(path.to_string_lossy().into_owned()))
}

/// Where file dialogs start: by `near`, else in the home directory.
fn directory_of(near: Option<&str>) -> Option<PathBuf> {
    near.filter(|near| !near.trim().is_empty())
        .map(absolute)
        .and_then(|path| path.parent().map(Path::to_path_buf))
        .or_else(home)
}

/// Opens a Vault file, or unlocks its Vault if it is locked, deriving the key off the main
/// thread. A Vault file whose Vault is open already is just shown. `None` when the OS locked or
/// suspended while the key was derived: the Vault stays as it was, for the user to unlock
/// again.
#[tauri::command]
#[specta::specta]
pub async fn unlock_vault(
    core: Core<'_>,
    location: Location,
    key: KeyInput,
) -> ApiResult<Option<VaultId>> {
    let secrets = key.into_secrets();
    let location = location.to_workspace();
    let pending = core.read(|workspace| workspace.begin_open(location, secrets));
    let pending = match pending {
        Ok(pending) => pending,
        Err(OpenVaultError::AlreadyOpen(vault)) => {
            core.update(|workspace| workspace.show(View::from(EntryScope::Vault(vault))));
            return Ok(Some(vault.into()));
        }
        Err(error) => return Err(error.into()),
    };
    let unlocked = blocking(move || pending.unlock()).await??;
    Ok(core.add_unlocked(unlocked).map(Into::into))
}

/// Writes a new Vault file, never over an existing file, deriving the key off the main thread,
/// then opens and shows its Vault.
#[tauri::command]
#[specta::specta]
pub async fn create_vault(core: Core<'_>, input: NewVaultInput) -> ApiResult<VaultId> {
    create(&core, input).await
}

async fn create(core: &Arc<AppCore>, input: NewVaultInput) -> ApiResult<VaultId> {
    let NewVaultInput {
        provider,
        path,
        name,
        key,
        encryption,
    } = input;
    if path.trim().is_empty() {
        return Err(ApiError::invalid("Choose where to save the Vault file."));
    }
    let new = NewVault {
        name,
        secrets: key.into_secrets(),
        encryption: encryption.to_core()?,
    };
    let location = new_vault_location(provider, &path);
    let pending = core.read(|workspace| workspace.begin_create(location, new))?;
    let created = blocking(move || pending.create()).await??;
    Ok(core
        .add_unlocked(created)
        .expect("a Vault just created is always added")
        .into())
}

/// Where a new Vault file goes: a local path made absolute, or a path in Dropbox, which starts
/// at the top of the account whether the user typed the first `/` or not.
fn new_vault_location(provider: Provider, path: &str) -> VaultLocation {
    let path = path.trim();
    match provider {
        Provider::Local => VaultLocation::Local(absolute(path)),
        Provider::Dropbox => VaultLocation::Dropbox(format!("/{}", path.trim_start_matches('/'))),
    }
}

/// Forgets a recent Vault file.
#[tauri::command]
#[specta::specta]
pub async fn forget_recent(core: Core<'_>, location: Location) -> ApiResult<()> {
    let location = location.to_workspace();
    core.update(|workspace| workspace.forget_recent(&location));
    Ok(())
}

/// The global Lock: locks every Vault, and clears what keefast copied. Vaults with unsaved
/// changes are saved first with autosave on, and otherwise wait for the user's answer
/// (`pendingLock` in the snapshot).
#[tauri::command]
#[specta::specta]
pub async fn lock_all(core: Core<'_>) -> ApiResult<()> {
    core.lock_with(|workspace, clipboard| workspace.lock_all(clipboard));
    Ok(())
}

/// Locks one Vault, like `lock_all`.
#[tauri::command]
#[specta::specta]
pub async fn lock_vault(core: Core<'_>, vault: VaultId) -> ApiResult<()> {
    let vault = core.read(|workspace| vault.resolve_open(workspace))?;
    core.lock_with(|workspace, clipboard| workspace.lock_vault(vault, clipboard));
    Ok(())
}

/// Closes a Vault, unlocked or locked, without quitting keefast: it locks, then is forgotten
/// rather than kept locked, its Vault file still among the recent ones. Unsaved changes are
/// saved first with autosave on, and otherwise wait for the user's answer, as for a lock
/// (`pendingLock`, with `closing`).
#[tauri::command]
#[specta::specta]
pub async fn close_vault(core: Core<'_>, vault: VaultId) -> ApiResult<()> {
    let vault = core.read(|workspace| vault.resolve(workspace))?;
    core.lock_with(|workspace, clipboard| workspace.close_vault(vault, clipboard));
    Ok(())
}

/// Answers whether to save a Vault's unsaved changes before it locks. If saving fails, the user
/// is asked again.
#[tauri::command]
#[specta::specta]
pub async fn answer_lock(core: Core<'_>, vault: VaultId, answer: LockAnswer) -> ApiResult<()> {
    let vault = core.read(|workspace| vault.resolve_open(workspace))?;
    let answer = match answer {
        LockAnswer::Save => UnsavedLock::Save,
        LockAnswer::Discard => UnsavedLock::Discard,
        LockAnswer::Cancel => UnsavedLock::Cancel,
    };
    core.answer_lock(vault, answer);
    Ok(())
}

/// Saves every Vault with unsaved changes or a failed last save.
#[tauri::command]
#[specta::specta]
pub async fn save_all(core: Core<'_>) -> ApiResult<()> {
    let saves = core.update(Workspace::begin_saves);
    core.run_saves(saves, Failures::Announce);
    Ok(())
}

/// Saves one Vault now, unless it is being saved already (it is saved again once that is done).
#[tauri::command]
#[specta::specta]
pub async fn save_vault(core: Core<'_>, vault: VaultId) -> ApiResult<()> {
    let save = core.update(|workspace| {
        let vault = vault.resolve_open(workspace)?;
        Ok::<_, ApiError>(workspace.begin_save(vault).ok())
    })?;
    core.run_saves(save.into_iter().collect(), Failures::Announce);
    Ok(())
}

/// Checks every Dropbox Vault for changes made elsewhere now, and uploads saves made offline.
/// Returns how many it started syncing: none when each is syncing already. A failure is
/// announced with a `SaveFailed` event.
#[tauri::command]
#[specta::specta]
pub async fn sync_now(core: Core<'_>) -> ApiResult<u32> {
    Ok(background::sync_now(core.inner()))
}

/// Checks the Vault's Vault file for changes made elsewhere now, Merging them in: for Vault
/// files the OS doesn't tell keefast about, as on network drives. Returns false when a save of
/// the Vault was already running, which checks it anyway. A failure is announced with a
/// `SaveFailed` event.
#[tauri::command]
#[specta::specta]
pub async fn check_vault_file(core: Core<'_>, vault: VaultId) -> ApiResult<bool> {
    let check = core.update(|workspace| {
        let vault = vault.resolve_open(workspace)?;
        Ok::<_, ApiError>(workspace.check_vault_file(vault)?)
    })?;
    let started = check.is_some();
    core.run_saves(check.into_iter().collect(), Failures::Announce);
    Ok(started)
}

/// What Merging another Vault file into a Vault changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct VaultFileMerged {
    /// One line per kind of change, such as "2 Entries added". Empty when the Vault had
    /// everything the file holds already.
    pub changes: Vec<String>,
}

/// Asks the user for a Vault file to Merge into an open Vault.
#[tauri::command]
#[specta::specta]
pub async fn choose_vault_file_to_merge(app: AppHandle) -> ApiResult<Option<String>> {
    let path = pick_file(&app, "Merge another Vault file").await?;
    Ok(path.map(|path| path.to_string_lossy().into_owned()))
}

/// Merges the Vault file at `path`, on this machine, into an open Vault, as a sync Merges
/// another version of its own Vault file (ADR 0002): decrypted with `key`, or without one with
/// the Vault's own Master key, deriving the key off the main thread. The file is only read; the
/// Merge is an unsaved change to the Vault, saved as any edit is. The Vault's own Vault file and
/// a file that isn't a Vault are refused, and a wrong key as unlocking refuses one.
#[tauri::command]
#[specta::specta]
pub async fn merge_vault_file(
    core: Core<'_>,
    vault: VaultId,
    path: String,
    key: Option<KeyInput>,
) -> ApiResult<VaultFileMerged> {
    if path.trim().is_empty() {
        return Err(ApiError::invalid("Choose a Vault file to Merge."));
    }
    let secrets = key.map(KeyInput::into_secrets);
    let pending = core.read(|workspace| {
        let vault = vault.resolve_open(workspace)?;
        Ok::<_, ApiError>(workspace.begin_merge_vault_file(vault, absolute(&path), secrets)?)
    })?;
    let opened = blocking(move || pending.open()).await??;
    finish_merge(core.inner(), opened)
}

/// Merges another Vault file, once read, into its Vault, then migrates a Default agent policy of
/// always allow the Merge brought in, as after every Merge, and autosaves.
pub(crate) fn finish_merge(
    core: &Arc<AppCore>,
    opened: OpenedVaultFile,
) -> ApiResult<VaultFileMerged> {
    let vault = opened.vault_id();
    let summary = core.update(|workspace| {
        let summary = workspace.finish_merge_vault_file(opened)?;
        if summary.changed() {
            migrate_always_allow(workspace, vault);
        }
        Ok::<_, ApiError>(summary)
    })?;
    core.autosave();
    Ok(VaultFileMerged {
        changes: match summary.changed() {
            true => merge_notice::changes(&summary),
            false => Vec::new(),
        },
    })
}

/// What made a file to import (`keefast_core::ImportFormat`): the user says, keefast doesn't
/// guess.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
pub enum ImportFormat {
    /// Chrome's, Edge's, Firefox's or Safari's passwords CSV.
    #[serde(rename = "browserCsv")]
    BrowserCsv,
    #[serde(rename = "bitwardenJson")]
    BitwardenJson,
    #[serde(rename = "bitwardenCsv")]
    BitwardenCsv,
    #[serde(rename = "onePasswordCsv")]
    OnePasswordCsv,
    /// 1Password's `.1pux`.
    #[serde(rename = "onePux")]
    OnePux,
    /// KeePass 2's or KeePassXC's XML export.
    #[serde(rename = "keepassXml")]
    KeepassXml,
}

impl From<ImportFormat> for keefast_core::ImportFormat {
    fn from(format: ImportFormat) -> Self {
        match format {
            ImportFormat::BrowserCsv => Self::BrowserCsv,
            ImportFormat::BitwardenJson => Self::BitwardenJson,
            ImportFormat::BitwardenCsv => Self::BitwardenCsv,
            ImportFormat::OnePasswordCsv => Self::OnePasswordCsv,
            ImportFormat::OnePux => Self::OnePux,
            ImportFormat::KeepassXml => Self::KeePassXml,
        }
    }
}

/// Where imported Entries go: a Group of the Vault, or a new Group made in one.
#[derive(Debug, Clone, Deserialize, Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ImportTarget {
    Group {
        group: GroupId,
    },
    #[serde(rename_all = "camelCase")]
    NewGroup {
        parent: GroupId,
        name: String,
    },
}

/// What importing a file would add, before anything is written: counts and names, never a
/// password, a TOTP secret or a note (ADR 0004).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ImportPreview {
    /// How many Entries it would add.
    pub entries: u32,
    /// Rows or items of the file that can't be read, so won't be imported.
    pub skipped: u32,
    /// The first Entries' titles, at most [`PREVIEW_TITLES`].
    pub titles: Vec<String>,
    /// The Groups the Entries go in below the Group chosen, as paths such as "Work / Email",
    /// at most [`PREVIEW_GROUPS`]. Groups the Vault has already, by name, are used rather than
    /// made again.
    pub groups: Vec<String>,
    /// How many Groups there are beyond those listed.
    pub more_groups: u32,
}

/// How many titles and Groups a preview lists.
pub const PREVIEW_TITLES: usize = 8;
pub const PREVIEW_GROUPS: usize = 8;

/// What an import added. Deleting its Entries, then the Groups it made that hold no Entry, undoes
/// it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CredentialsImported {
    /// The Entries added, in the file's order.
    pub entries: Vec<EntryId>,
    /// The Groups it made in Groups the Vault had, or the one new Group imported into.
    pub groups: Vec<GroupId>,
    /// Rows or items of the file that couldn't be read.
    pub skipped: u32,
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// What a file read for importing would add.
fn preview(import: &keefast_core::Import) -> ImportPreview {
    let groups = import.groups();
    ImportPreview {
        entries: count(import.entries.len()),
        skipped: import.skipped,
        titles: import
            .entries
            .iter()
            .take(PREVIEW_TITLES)
            .map(|entry| entry.fields.title.clone())
            .collect(),
        groups: groups
            .iter()
            .take(PREVIEW_GROUPS)
            .map(|path| path.join(" / "))
            .collect(),
        more_groups: count(groups.len().saturating_sub(PREVIEW_GROUPS)),
    }
}

impl ImportFormat {
    /// What the file dialog shows the files of this format as, and their extensions.
    fn files(self) -> (&'static str, &'static [&'static str]) {
        match self {
            Self::BrowserCsv | Self::BitwardenCsv | Self::OnePasswordCsv => {
                ("CSV export", &["csv"])
            }
            Self::BitwardenJson => ("Bitwarden JSON export", &["json"]),
            Self::OnePux => ("1Password export", &["1pux"]),
            Self::KeepassXml => ("KeePass XML export", &["xml"]),
        }
    }
}

/// Asks the user for a file another password manager or a browser exported, showing the files
/// of `format` first.
#[tauri::command]
#[specta::specta]
pub async fn choose_file_to_import(
    app: AppHandle,
    format: ImportFormat,
) -> ApiResult<Option<String>> {
    let (name, extensions) = format.files();
    let picked = blocking(move || {
        file_dialog(&app, "Import credentials")
            .add_filter(name, extensions)
            .add_filter("All files", &["*"])
            .blocking_pick_file()
    })
    .await?;
    Ok(local_path(picked)?.map(|path| path.to_string_lossy().into_owned()))
}

/// Reads the exported file at `path`, on this machine, as `format`, and says what importing it
/// would add, writing nothing. The file is read here, off the main thread; the UI gets counts
/// and names only.
#[tauri::command]
#[specta::specta]
pub async fn preview_import(path: String, format: ImportFormat) -> ApiResult<ImportPreview> {
    if path.trim().is_empty() {
        return Err(ApiError::invalid("Choose a file to import."));
    }
    let path = absolute(&path);
    let import = blocking(move || read_import(&path, format.into())).await??;
    Ok(preview(&import))
}

/// Imports the exported file at `path`, on this machine, read as `format`, into a Group of an
/// open Vault, or a new Group made in one: one unsaved change to the Vault, saved as any edit
/// is. Nothing is added if the Vault locks, or begins to, while the file is read.
#[tauri::command]
#[specta::specta]
pub async fn import_credentials(
    core: Core<'_>,
    vault: VaultId,
    path: String,
    format: ImportFormat,
    into: ImportTarget,
) -> ApiResult<CredentialsImported> {
    if path.trim().is_empty() {
        return Err(ApiError::invalid("Choose a file to import."));
    }
    let into = match into {
        ImportTarget::Group { group } => ImportInto::Group(group.resolve()?),
        ImportTarget::NewGroup { parent, name } => {
            let name = name.trim();
            if name.is_empty() {
                return Err(ApiError::invalid("Name the new Group."));
            }
            ImportInto::NewGroup {
                parent: parent.resolve()?,
                name: name.to_owned(),
            }
        }
    };
    let pending = core.read(|workspace| {
        let vault = vault.resolve_open(workspace)?;
        Ok::<_, ApiError>(workspace.begin_import(vault, absolute(&path), format.into())?)
    })?;
    let read = blocking(move || pending.read()).await??;
    finish_import(core.inner(), read, &into)
}

/// Adds an exported file, once read, to its Vault, and autosaves.
pub(crate) fn finish_import(
    core: &Arc<AppCore>,
    read: ReadImport,
    into: &ImportInto,
) -> ApiResult<CredentialsImported> {
    let done = core.update(|workspace| workspace.finish_import(read, into))?;
    core.autosave();
    Ok(CredentialsImported {
        entries: done.imported.entries.into_iter().map(Into::into).collect(),
        groups: done.imported.groups.into_iter().map(Into::into).collect(),
        skipped: done.skipped,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_vault_file_that_cant_be_watched_is_logged_when_its_vault_is_created() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new.kdbx");
        let (core, recorder) = crate::core::tests::unwatchable_core();
        let input = NewVaultInput {
            provider: Provider::Local,
            path: path.to_string_lossy().into_owned(),
            name: "New".into(),
            key: KeyInput {
                password: "new-password".into(),
                key_file: None,
            },
            // Cheap to derive, so the test stays fast in debug.
            encryption: EncryptionSettings {
                cipher: CipherChoice::ChaCha20,
                kdf: KdfChoice::Argon2id {
                    memory_kib: 1024,
                    iterations: 2,
                    parallelism: 2,
                },
            },
        };

        tauri::async_runtime::block_on(create(&core, input)).unwrap();

        let logs = recorder.logs.lock().unwrap();
        assert_eq!(*logs, [crate::core::tests::UNWATCHED_LOG]);
        assert!(!logs[0].contains(&*dir.path().to_string_lossy()));
    }

    #[test]
    fn encryption_settings_go_both_ways_and_are_checked() {
        let settings = EncryptionSettings::from(Encryption::default());
        assert_eq!(settings.to_core().unwrap(), Encryption::default());

        let no_iterations = EncryptionSettings {
            kdf: KdfChoice::Argon2d {
                memory_kib: 65536,
                iterations: 0,
                parallelism: 2,
            },
            ..settings
        };
        assert_eq!(
            no_iterations.to_core().unwrap_err().message,
            "Argon2 needs 1 to 4294967295 iterations."
        );

        let no_rounds = EncryptionSettings {
            kdf: KdfChoice::AesKdf { rounds: 0 },
            ..settings
        };
        assert_eq!(no_rounds.to_core().unwrap_err().kind, ErrorKind::Invalid);
    }

    #[test]
    fn an_import_preview_holds_counts_titles_and_groups_never_a_secret() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/import/bitwarden.json"
        );
        let import = read_import(Path::new(path), ImportFormat::BitwardenJson.into()).unwrap();

        let shown = preview(&import);

        assert_eq!(
            shown,
            ImportPreview {
                entries: 3,
                skipped: 1,
                titles: vec![
                    "Work mail".into(),
                    "Wi-Fi at home".into(),
                    "Company card".into()
                ],
                groups: vec!["Work".into(), "Work / Email".into()],
                more_groups: 0,
            }
        );
        let json = serde_json::to_string(&shown).unwrap();
        for secret in [
            "s3cret",
            "JBSWY3DPEHPK3PXP",
            "hunter2",
            "4111111111111111",
            "rc-9f8e7d",
        ] {
            assert!(!json.contains(secret), "{secret} in {json}");
        }
    }

    #[test]
    fn an_import_is_refused_in_keefasts_own_words() {
        use keefast_core::ImportError;
        use keefast_workspace::ImportFileError;

        let wrong = ApiError::from(ImportFileError::Import(ImportError::WrongFormat(
            "it has no items".into(),
        )));
        assert_eq!(wrong.kind, ErrorKind::Invalid);
        assert_eq!(
            wrong.message,
            "This file isn't an export in the format you chose."
        );
        assert_eq!(wrong.detail.as_deref(), Some("it has no items"));

        let gone = ApiError::from(ImportFileError::Read(std::io::Error::from(
            std::io::ErrorKind::NotFound,
        )));
        assert_eq!(gone.kind, ErrorKind::NotFound);

        let encrypted = ApiError::from(ImportFileError::Import(ImportError::Encrypted));
        assert!(
            encrypted
                .message
                .starts_with("This Bitwarden export is encrypted.")
        );
    }

    #[test]
    fn a_merge_is_refused_in_keefasts_own_words_and_a_wrong_key_as_unlocking_refuses_it() {
        use keefast_core::OpenError;
        use keefast_workspace::MergeFileError;

        let own = ApiError::from(MergeFileError::OwnVaultFile);
        assert_eq!(own.kind, ErrorKind::Invalid);
        assert!(
            own.message
                .starts_with("This is the Vault's own Vault file.")
        );

        let not_a_vault = ApiError::from(MergeFileError::Open(OpenVaultError::Vault(
            OpenError::Corrupt("bad signature".into()),
        )));
        assert_eq!(not_a_vault.kind, ErrorKind::Invalid);
        assert!(
            not_a_vault
                .message
                .starts_with("This file isn't a Vault file")
        );

        let wrong = ApiError::from(MergeFileError::Open(OpenVaultError::Vault(
            OpenError::WrongKey,
        )));
        let unlocking = ApiError::from(OpenVaultError::Vault(OpenError::WrongKey));
        assert_eq!(
            (wrong.kind, wrong.message),
            (unlocking.kind, unlocking.message)
        );
    }

    #[test]
    fn a_new_vault_goes_on_this_machine_or_at_the_top_of_dropbox() {
        assert_eq!(
            new_vault_location(Provider::Dropbox, " Vaults/Work.kdbx "),
            VaultLocation::Dropbox("/Vaults/Work.kdbx".into())
        );
        assert_eq!(
            new_vault_location(Provider::Dropbox, "/Vaults/Work.kdbx"),
            VaultLocation::Dropbox("/Vaults/Work.kdbx".into())
        );
        // A local path is made absolute as the platform does it: Windows puts a drive before it.
        assert_eq!(
            new_vault_location(Provider::Local, " /tmp/Work.kdbx "),
            VaultLocation::Local(absolute("/tmp/Work.kdbx"))
        );
    }
}
