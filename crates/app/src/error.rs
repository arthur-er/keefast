//! What a command tells the web UI when it fails: a kind to branch on, and a sentence to show,
//! in the words the GPUI app used.
//!
//! The message and its detail hold keefast's own words, or what this machine said of a local
//! failure, such as the OS's text for a file it couldn't read or write. Nothing a server sent
//! shows: Dropbox's answers and the HTTP client's errors become keefast's words for the kind of
//! failure, and go to stderr as they came (ADR 0004 update 2026-12-20).

use keefast_core::{
    EditError, EncryptionError, GeneratorError, ImportError, KeyFileError, OpenError, TotpError,
};
use keefast_workspace::{
    BackupError, ChangeKeyError, CopyError, CreateVaultError, DropboxError, EditEntryError,
    EditVaultError, EntryEditError, ImportFileError, ImportIconError, MergeFileError, NewKeyError,
    OpenVaultError, SaveVaultError, StorageError, TotpQrError, VaultLocation,
};
use serde::Serialize;
use specta::Type;

use crate::dto::LocationView;

/// A failed command. `message` is a whole sentence for the user; `detail` is the technical
/// reason, when there is one worth showing under it. Neither holds what a server sent.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ApiError {
    pub kind: ErrorKind,
    pub message: String,
    pub detail: Option<String>,
}

/// What went wrong, for the UI to branch on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum ErrorKind {
    /// The Vault, Entry, Group, attachment or request is gone, or the Vault is locked.
    NotFound,
    /// The master password or Key file doesn't unlock the Vault file.
    WrongKey,
    /// What the user typed can't be used; `message` says why.
    Invalid,
    /// The code the user typed isn't the one asked for, such as a pairing request's: what was
    /// asked waits on, to type it again.
    WrongCode,
    /// A Vault from that Vault file is open already.
    AlreadyOpen,
    /// The field to copy is empty, so nothing was copied.
    Empty,
    /// A file couldn't be read or written.
    Io,
    /// Dropbox failed; `message` says how.
    Dropbox,
    /// The Vault file changed elsewhere in a way that can't be Merged, or is being saved.
    Conflict,
    /// The Entry changed since the editor read it: a Merge brought in a change made elsewhere.
    EntryChanged,
    /// Something keefast can't do in this build or on this machine.
    Unavailable,
    /// The user stopped it.
    Cancelled,
}

pub type ApiResult<T> = Result<T, ApiError>;

/// Writes to stderr what the UI isn't shown of a failure: what a server sent, as it came.
pub fn log_unshown(what: impl std::fmt::Display) {
    eprintln!("keefast: {what}");
}

impl ApiError {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            detail: None,
        }
    }

    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn not_found() -> Self {
        Self::new(ErrorKind::NotFound, ERROR_NOT_FOUND)
    }

    pub fn vault_not_found() -> Self {
        Self::new(ErrorKind::NotFound, "That Vault is no longer open.")
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Invalid, message)
    }

    /// The Entry changed since the editor read it, so the edit wasn't saved over it.
    pub fn entry_changed() -> Self {
        Self::new(
            ErrorKind::EntryChanged,
            "This Entry changed while you were editing it: changes made elsewhere were Merged \
             into it.",
        )
    }

    fn bad_expiry() -> Self {
        Self::invalid("Type the expiry date as YYYY-MM-DD, such as 2027-01-31.")
    }

    pub fn picker() -> Self {
        Self::new(
            ErrorKind::Unavailable,
            "The file picker could not be opened.",
        )
    }
}

impl From<keefast_agent::AgentSettingsError> for ApiError {
    fn from(error: keefast_agent::AgentSettingsError) -> Self {
        use keefast_agent::AgentSettingsError;
        match error {
            AgentSettingsError::Vault(error) => error.into(),
            AgentSettingsError::PairingNameEmpty => Self::invalid("Give this Agent a name."),
            AgentSettingsError::PairingNameHasSlash => {
                Self::invalid("An Agent's name can't have a / in it: it names its subgroup.")
            }
            AgentSettingsError::PairingNameTaken(_) => {
                Self::invalid("This Vault already has a pairing with this name.")
            }
            AgentSettingsError::SubgroupTaken { group, pairing } => Self::invalid(format!(
                "The Group “{group}” is the own subgroup of the pairing “{pairing}”: give this \
                 pairing another name, or rename that Group first."
            )),
            AgentSettingsError::PairingNotFound => Self::invalid("This Agent pairing was revoked."),
            AgentSettingsError::NotMergedTwice => {
                Self::invalid("This pairing has its own subgroup and name already.")
            }
            AgentSettingsError::NoAgentGroup => {
                Self::invalid("Choose the Agent group before pairing an Agent.")
            }
            AgentSettingsError::NoCreateRight => Self::invalid(
                "Let this pairing create Entries in its own subgroup first, then let it write in \
                 its scope.",
            ),
            AgentSettingsError::NotInPairingScope => Self::invalid(
                "A Standing approval goes on a Group this Agent reaches: give it the Group first.",
            ),
            AgentSettingsError::EndOutOfRange => {
                Self::invalid("Choose a last day between 1970 and 2106.")
            }
            AgentSettingsError::NotAHost(host) => Self::invalid(format!(
                "{host} isn't a host: write a host name such as api.github.com, *. and a domain \
                 for its subdomains, or an IP address, without a port."
            )),
            AgentSettingsError::NeverRemembered(program) => Self::invalid(format!(
                "{program} can run any program, as a shell or interpreter does, so keefast asks \
                 every time it is used and never remembers an answer."
            )),
        }
    }
}

const ERROR_NOT_FOUND: &str = "That Entry or Group no longer exists.";

impl From<EditEntryError> for ApiError {
    fn from(error: EditEntryError) -> Self {
        match error {
            EditEntryError::VaultNotOpen => Self::vault_not_found(),
            EditEntryError::EntryChanged => Self::entry_changed(),
            EditEntryError::NotFound
            | EditEntryError::NoSuchField
            | EditEntryError::NoSuchAttachment => Self::not_found(),
            EditEntryError::BadExpiry => Self::bad_expiry(),
            EditEntryError::Edit(error) => EditVaultError::Edit(error).into(),
        }
    }
}

impl From<EntryEditError> for ApiError {
    fn from(error: EntryEditError) -> Self {
        EditEntryError::from(error).into()
    }
}

impl From<EditVaultError> for ApiError {
    fn from(error: EditVaultError) -> Self {
        let message = match &error {
            EditVaultError::Edit(EditError::IntoItself) => {
                "A Group cannot be moved into itself or its subgroups."
            }
            EditVaultError::Edit(EditError::RootGroup) => {
                "The top Group of a Vault cannot be moved or deleted."
            }
            EditVaultError::Edit(EditError::EntryNotFound | EditError::GroupNotFound)
            | EditVaultError::VaultNotOpen => return Self::not_found(),
            EditVaultError::Edit(EditError::PairingNameEmpty) => "Give this browser a name.",
            EditVaultError::Edit(EditError::PairingNameTaken) => {
                "This Vault already has a browser with this name."
            }
            EditVaultError::Edit(EditError::PairingNotFound) => {
                "This browser is no longer paired with the Vault."
            }
            EditVaultError::NotPaired => "The browser is not paired with this Vault.",
            EditVaultError::Edit(EditError::InRecycleBin) => {
                "Entries from the browser can't be saved in the Recycle Bin."
            }
            EditVaultError::Edit(EditError::EntryInRecycleBin) => {
                "Restore the Entry from the Recycle Bin first."
            }
            EditVaultError::Edit(EditError::NotInRecycleBin) => {
                "The Entry is no longer in the Recycle Bin."
            }
            EditVaultError::Edit(EditError::FieldNameEmpty) => "Give every custom field a name.",
            EditVaultError::Edit(EditError::FieldNameTaken) => {
                "Each field needs a name of its own, other than Title, UserName, Password, URL or \
                 Notes."
            }
            EditVaultError::Edit(EditError::IconNotFound) => {
                "That icon is no longer in this Vault."
            }
            EditVaultError::Edit(EditError::IconNotPng) => "An icon must be a PNG image.",
            EditVaultError::Edit(EditError::IconTooLarge) => "That image is too large for an icon.",
            EditVaultError::Edit(EditError::VersionNotFound) => {
                "That version is no longer in the Entry's history."
            }
            EditVaultError::Edit(EditError::AttachmentNameEmpty) => "Give every attachment a name.",
            EditVaultError::Edit(EditError::AttachmentNameTaken) => {
                "Each attachment of an Entry needs a name of its own."
            }
        };
        Self::invalid(message)
    }
}

impl From<OpenVaultError> for ApiError {
    /// Tells a wrong key, a damaged or unsupported Vault file and Key file problems apart.
    fn from(error: OpenVaultError) -> Self {
        use ErrorKind::*;
        let (kind, message, detail) = match error {
            OpenVaultError::AlreadyOpen(_) => (
                AlreadyOpen,
                "A Vault from this Vault file is already open.",
                None,
            ),
            OpenVaultError::Vault(OpenError::WrongKey) => {
                (WrongKey, "Wrong master password or Key file.", None)
            }
            OpenVaultError::Vault(OpenError::Corrupt(reason)) => (
                Invalid,
                "This Vault file is damaged or is not a Vault file.",
                Some(reason),
            ),
            OpenVaultError::Vault(OpenError::Unsupported(reason)) => (
                Invalid,
                "This Vault file format is not supported.",
                Some(reason),
            ),
            OpenVaultError::Vault(OpenError::KdfOverLimit(error)) => (
                Invalid,
                "This Vault file's key derivation settings are too high for keefast to unlock \
                 it.",
                Some(describe_encryption(error).to_owned()),
            ),
            OpenVaultError::Storage(StorageError::NotFound(_)) => {
                (NotFound, "The Vault file could not be found.", None)
            }
            OpenVaultError::Storage(StorageError::Io(error)) => (
                Io,
                "The Vault file could not be read.",
                Some(error.to_string()),
            ),
            OpenVaultError::Storage(StorageError::Conflict | StorageError::Exists(_)) => {
                (Io, "The Vault file could not be read.", None)
            }
            OpenVaultError::Storage(StorageError::Unavailable(_)) => (
                Unavailable,
                "This Vault file is in Dropbox, which this build of keefast can't reach.",
                None,
            ),
            OpenVaultError::Storage(StorageError::Offline(reason)) => {
                log_unshown(format_args!(
                    "can't reach the Vault file's Storage provider: {reason}"
                ));
                (
                    Dropbox,
                    "Dropbox can't be reached, and this Vault file has not been opened on this \
                     machine before.",
                    None,
                )
            }
            OpenVaultError::Storage(StorageError::Dropbox(error)) => return error.into(),
            OpenVaultError::KeyFileNotFound(_) => {
                (NotFound, "The Key file could not be found.", None)
            }
            OpenVaultError::KeyFileUnreadable(error) => (
                Io,
                "The Key file could not be read.",
                Some(error.to_string()),
            ),
            OpenVaultError::KeyFile(KeyFileError::Corrupt(reason)) => {
                (Invalid, "This Key file is damaged.", Some(reason))
            }
            OpenVaultError::KeyFile(KeyFileError::Unsupported(reason)) => (
                Invalid,
                "This Key file format is not supported.",
                Some(reason),
            ),
        };
        Self {
            kind,
            message: message.to_owned(),
            detail,
        }
    }
}

impl From<MergeFileError> for ApiError {
    /// A wrong key is refused as unlocking refuses one; the Vault's own file, and a file that
    /// isn't a Vault, in words about Merging. The file is always on this machine, so a detail is
    /// keefast's reading of the file or the OS's text for it, never a server's (ADR 0004 update
    /// 2026-12-20).
    fn from(error: MergeFileError) -> Self {
        match error {
            MergeFileError::VaultNotOpen => Self::vault_not_found(),
            MergeFileError::OwnVaultFile => Self::invalid(
                "This is the Vault's own Vault file. Choose another Vault file to Merge into it.",
            ),
            MergeFileError::Open(OpenVaultError::Vault(
                OpenError::Corrupt(reason) | OpenError::Unsupported(reason),
            )) => Self::invalid(
                "This file isn't a Vault file keefast can read, so there is nothing to Merge.",
            )
            .with_detail(reason),
            MergeFileError::Open(error) => error.into(),
        }
    }
}

impl From<BackupError> for ApiError {
    /// A copy is written on this machine, so a detail is the OS's text for the file it couldn't
    /// write, never a server's (ADR 0004 update 2026-12-20). Nothing secret is in it.
    fn from(error: BackupError) -> Self {
        match error {
            BackupError::VaultNotOpen => Self::new(
                ErrorKind::NotFound,
                "The Vault locked or closed before the copy was written, so nothing was written.",
            ),
            BackupError::OwnVaultFile => Self::invalid(
                "This is the Vault's own Vault file. Choose another file to save the copy to.",
            ),
            BackupError::OpenVaultFile => Self::invalid(
                "This is the Vault file of an open Vault. Choose another file to save the copy to.",
            ),
            BackupError::Group(EditError::InRecycleBin) => {
                Self::invalid("The Recycle Bin can't be copied on its own. Choose another Group.")
            }
            BackupError::Group(_) => Self::not_found(),
            BackupError::Encrypt(error) => {
                Self::new(ErrorKind::Io, "The copy could not be encrypted.")
                    .with_detail(error.to_string())
            }
            BackupError::Storage(error) => {
                Self::new(ErrorKind::Io, "The copy could not be written.")
                    .with_detail(storage_detail(&error))
            }
        }
    }
}

impl From<ImportFileError> for ApiError {
    /// The file is on this machine, so a detail is keefast's reading of it or the OS's text for
    /// it, never a server's, and never a value the file holds (ADR 0004).
    fn from(error: ImportFileError) -> Self {
        match error {
            ImportFileError::VaultNotOpen => Self::vault_not_found(),
            ImportFileError::Read(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Self::new(ErrorKind::NotFound, "The file could not be found.")
            }
            ImportFileError::Read(error) => Self::new(ErrorKind::Io, "The file could not be read.")
                .with_detail(error.to_string()),
            ImportFileError::Import(error) => error.into(),
            ImportFileError::Edit(error) => EditVaultError::Edit(error).into(),
        }
    }
}

impl From<ImportError> for ApiError {
    fn from(error: ImportError) -> Self {
        match error {
            ImportError::TooLarge => Self::invalid("This file is too large to import."),
            ImportError::TooManyEntries => Self::invalid(format!(
                "This file holds more than {} Entries. Import it in parts.",
                keefast_core::MAX_IMPORT_ENTRIES
            )),
            ImportError::TooDeep => Self::invalid("This file nests its Groups too deep to import."),
            ImportError::NotText => {
                Self::invalid("This file isn't an export in the format you chose: it isn't text.")
            }
            ImportError::Encrypted => Self::invalid(
                "This Bitwarden export is encrypted. Export your vault again as JSON without a \
                 password to import it.",
            ),
            ImportError::WrongFormat(reason) => {
                Self::invalid("This file isn't an export in the format you chose.")
                    .with_detail(reason)
            }
        }
    }
}

impl From<DropboxError> for ApiError {
    fn from(error: DropboxError) -> Self {
        let kind = match &error {
            DropboxError::NotConfigured => ErrorKind::Unavailable,
            DropboxError::Cancelled => ErrorKind::Cancelled,
            _ => ErrorKind::Dropbox,
        };
        // What failed on this machine may show; what Dropbox or the HTTP client said goes to
        // stderr.
        let detail = match &error {
            DropboxError::Callback(error) => Some(error.to_string()),
            DropboxError::SecretStore(error) => Some(error.to_string()),
            _ => {
                log_dropbox(&error);
                None
            }
        };
        Self {
            kind,
            message: describe_dropbox(&error).to_owned(),
            detail,
        }
    }
}

/// Dropbox's failure in keefast's words, by kind.
fn describe_dropbox(error: &DropboxError) -> &'static str {
    match error {
        DropboxError::NotConfigured => "This build of keefast has no Dropbox app key.",
        DropboxError::Cancelled => "Connecting Dropbox was stopped.",
        DropboxError::NotConnected | DropboxError::AccessRevoked => {
            "Dropbox no longer lets keefast in. Connect your account again."
        }
        DropboxError::Refused(_) => "Dropbox was not connected.",
        DropboxError::Callback(_) => {
            "keefast could not wait for Dropbox's answer. Is another keefast connecting Dropbox?"
        }
        DropboxError::Network(_) => OFFLINE,
        DropboxError::NotFound => "That is no longer in Dropbox.",
        DropboxError::Conflict => "The Vault file changed in Dropbox since keefast read it.",
        DropboxError::Api(_) => "Dropbox reported an error.",
        DropboxError::SecretStore(_) => {
            "The OS secret store isn't available, so keefast can't keep your Dropbox account \
             connected."
        }
    }
}

const OFFLINE: &str = "Dropbox can't be reached. Check your connection.";

/// Logs what Dropbox, or the HTTP client on the way to it, said.
fn log_dropbox(error: &DropboxError) {
    if let DropboxError::Refused(_) | DropboxError::Network(_) | DropboxError::Api(_) = error {
        log_unshown(error);
    }
}

/// What a command's error says under its message of a Storage provider's failure: the OS's text
/// for a file on this machine, keefast's words for the rest. A Vault file is named as the UI
/// names it.
fn storage_detail(error: &StorageError) -> String {
    let place = |location: &VaultLocation| LocationView::from(location).description;
    match error {
        StorageError::NotFound(location) => format!("No file is at “{}”.", place(location)),
        StorageError::Exists(location) => format!("A file is already at “{}”.", place(location)),
        StorageError::Unavailable(location) => {
            format!("No Storage provider can reach “{}”.", place(location))
        }
        StorageError::Io(error) => error.to_string(),
        StorageError::Conflict => "The Vault file was changed elsewhere meanwhile.".to_owned(),
        StorageError::Offline(reason) => {
            log_unshown(format_args!(
                "can't reach the Vault file's Storage provider: {reason}"
            ));
            OFFLINE.to_owned()
        }
        StorageError::Dropbox(error) => {
            log_dropbox(error);
            describe_dropbox(error).to_owned()
        }
    }
}

fn describe_encryption(error: EncryptionError) -> &'static str {
    match error {
        EncryptionError::Iterations => "Argon2 needs 1 to 4294967295 iterations.",
        EncryptionError::Parallelism => "Argon2's parallelism must be between 1 and 16777215.",
        EncryptionError::Memory => {
            "Argon2's memory must be at least 8 KiB per unit of parallelism, and at most 4 GiB."
        }
        EncryptionError::Cost => {
            "Argon2's memory times its iterations can't be more than 128 GiB. Lower one of them."
        }
        EncryptionError::Rounds => "AES-KDF needs 1 to 10000000000 rounds.",
    }
}

impl From<EncryptionError> for ApiError {
    fn from(error: EncryptionError) -> Self {
        Self::invalid(describe_encryption(error))
    }
}

impl From<NewKeyError> for ApiError {
    fn from(error: NewKeyError) -> Self {
        match error {
            NewKeyError::NoKey => Self::invalid("Set a master password, a Key file, or both."),
            NewKeyError::KeyFileNotFound(_) => {
                Self::new(ErrorKind::NotFound, "The Key file could not be found.")
            }
            NewKeyError::KeyFileUnreadable(error) => {
                Self::new(ErrorKind::Io, "The Key file could not be read.")
                    .with_detail(error.to_string())
            }
            NewKeyError::KeyFile(KeyFileError::Corrupt(reason)) => {
                Self::invalid("This Key file is damaged.").with_detail(reason)
            }
            NewKeyError::KeyFile(KeyFileError::Unsupported(reason)) => {
                Self::invalid("This Key file format is not supported.").with_detail(reason)
            }
        }
    }
}

impl From<CreateVaultError> for ApiError {
    fn from(error: CreateVaultError) -> Self {
        match error {
            CreateVaultError::AlreadyOpen(_) => Self::new(
                ErrorKind::AlreadyOpen,
                "A Vault from this Vault file is open. Choose another file, or lock and reopen \
                 that Vault.",
            ),
            CreateVaultError::FileExists => Self::new(
                ErrorKind::Conflict,
                "A file is already there. keefast never replaces a file with a new Vault.",
            ),
            CreateVaultError::Key(error) => error.into(),
            CreateVaultError::Encryption(error) => error.into(),
            CreateVaultError::Save(error) => {
                Self::invalid("The Vault could not be encrypted with these settings.")
                    .with_detail(error.to_string())
            }
            CreateVaultError::Storage(StorageError::Unavailable(_)) => Self::new(
                ErrorKind::Unavailable,
                "This Vault file is in Dropbox, which this build of keefast can't reach.",
            ),
            CreateVaultError::Storage(error) => {
                Self::new(ErrorKind::Io, "The Vault file could not be written there.")
                    .with_detail(storage_detail(&error))
            }
        }
    }
}

impl From<ChangeKeyError> for ApiError {
    fn from(error: ChangeKeyError) -> Self {
        match error {
            ChangeKeyError::VaultNotOpen => Self::vault_not_found(),
            ChangeKeyError::Key(error) => error.into(),
            ChangeKeyError::Encryption(error) => error.into(),
        }
    }
}

impl From<SaveVaultError> for ApiError {
    fn from(error: SaveVaultError) -> Self {
        let detail = match &error {
            SaveVaultError::Storage(error) => storage_detail(error),
            // keefast's own account of the Vault file it read, or of its settings.
            _ => error.to_string(),
        };
        let (kind, message) = match &error {
            SaveVaultError::VaultNotOpen => return Self::vault_not_found(),
            SaveVaultError::InProgress => (
                ErrorKind::Conflict,
                "The Vault is being saved; it is saved again once that is done.",
            ),
            SaveVaultError::Merge(_) => (
                ErrorKind::Conflict,
                "The Vault file was changed elsewhere with another master key, so its changes \
                 can't be Merged. Nothing was overwritten.",
            ),
            SaveVaultError::Storage(StorageError::Offline(_)) => (ErrorKind::Dropbox, OFFLINE),
            SaveVaultError::Storage(StorageError::Conflict) => (
                ErrorKind::Conflict,
                "The Vault file kept changing while keefast saved it. Try again.",
            ),
            SaveVaultError::Vault(_) | SaveVaultError::Storage(_) => {
                (ErrorKind::Io, "The Vault could not be saved.")
            }
        };
        Self::new(kind, message).with_detail(detail)
    }
}

impl From<CopyError> for ApiError {
    fn from(error: CopyError) -> Self {
        match error {
            CopyError::NotFound => Self::not_found(),
            CopyError::Empty => Self::new(
                ErrorKind::Empty,
                "That field is empty, so nothing was copied.",
            ),
        }
    }
}

impl From<ImportIconError> for ApiError {
    fn from(error: ImportIconError) -> Self {
        match error {
            ImportIconError::Unreadable(error) => {
                Self::new(ErrorKind::Io, "The image could not be read.")
                    .with_detail(error.to_string())
            }
            ImportIconError::Edit(error) => error.into(),
        }
    }
}

impl From<GeneratorError> for ApiError {
    fn from(error: GeneratorError) -> Self {
        Self::invalid(match error {
            GeneratorError::NoCharacterClasses => "Choose at least one kind of character.".into(),
            GeneratorError::LengthOutOfRange { min, max } => {
                format!("The length must be between {min} and {max}.")
            }
            GeneratorError::WordCountOutOfRange { min, max } => {
                format!("The number of words must be between {min} and {max}.")
            }
            GeneratorError::SeparatorTooLong { max } => {
                format!("The separator must be at most {max} characters.")
            }
        })
    }
}

/// Why TOTP settings can't be read, for the setup form and for an Entry whose settings are
/// broken.
pub fn describe_totp(error: TotpError) -> &'static str {
    match error {
        TotpError::MissingSecret => "Enter the secret key or otpauth:// URI.",
        TotpError::InvalidSecret => {
            "The secret key isn't valid: use the letters A–Z and digits 2–7."
        }
        TotpError::InvalidDigits => "A code has 1 to 10 digits.",
        TotpError::InvalidPeriod => "The period is 1 to 86400 seconds.",
        TotpError::NotTotp => "This isn't an otpauth://totp/ URI.",
    }
}

impl From<TotpQrError> for ApiError {
    fn from(error: TotpQrError) -> Self {
        Self::invalid(error.to_string())
    }
}

impl From<TotpError> for ApiError {
    fn from(error: TotpError) -> Self {
        Self::invalid(describe_totp(error))
    }
}

impl From<tauri::Error> for ApiError {
    fn from(error: tauri::Error) -> Self {
        Self::new(ErrorKind::Unavailable, "keefast could not do that.")
            .with_detail(error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::path::PathBuf;

    use super::*;

    /// What a server might answer: Dropbox's error summary, or the HTTP client's account of a
    /// failed request.
    const FROM_SERVER: &str = "path/not_found/.. (request id 7f3a, https://api.dropboxapi.com)";

    fn shows(error: &ApiError, text: &str) -> bool {
        error.message.contains(text) || error.detail.as_deref().is_some_and(|d| d.contains(text))
    }

    fn server_failures() -> [DropboxError; 3] {
        [
            DropboxError::Api(FROM_SERVER.into()),
            DropboxError::Network(FROM_SERVER.into()),
            DropboxError::Refused(FROM_SERVER.into()),
        ]
    }

    #[test]
    fn a_dropbox_error_shows_nothing_dropbox_or_the_http_client_said() {
        for failure in server_failures() {
            let error = ApiError::from(failure);
            assert_eq!(error.kind, ErrorKind::Dropbox);
            assert!(!shows(&error, FROM_SERVER), "{error:?}");
        }
    }

    #[test]
    fn a_failed_save_shows_nothing_a_server_said() {
        let failures = server_failures()
            .map(|failure| SaveVaultError::Storage(StorageError::Dropbox(failure)))
            .into_iter()
            .chain([SaveVaultError::Storage(StorageError::Offline(
                FROM_SERVER.into(),
            ))]);
        for failure in failures {
            let error = ApiError::from(failure);
            assert!(!shows(&error, FROM_SERVER), "{error:?}");
            assert!(error.detail.is_some(), "{error:?}");
        }
    }

    #[test]
    fn opening_or_creating_a_vault_file_shows_nothing_a_server_said() {
        let opened = ApiError::from(OpenVaultError::Storage(StorageError::Offline(
            FROM_SERVER.into(),
        )));
        assert!(!shows(&opened, FROM_SERVER), "{opened:?}");
        for failure in server_failures() {
            let created = ApiError::from(CreateVaultError::Storage(StorageError::Dropbox(failure)));
            assert!(!shows(&created, FROM_SERVER), "{created:?}");
        }
    }

    #[test]
    fn a_vault_file_missing_or_in_the_way_is_named_as_the_ui_names_it() {
        let dropbox = VaultLocation::Dropbox("/Apps/Work.kdbx".into());
        let saved = ApiError::from(SaveVaultError::Storage(StorageError::NotFound(dropbox)));
        let detail = saved.detail.unwrap();
        assert!(detail.contains("“Dropbox: /Apps/Work.kdbx”"), "{detail}");
        assert!(!detail.contains("Dropbox(\""), "{detail}");

        let path = PathBuf::from("/home/me/Vault.kdbx");
        let local = VaultLocation::Local(path.clone());
        let created = ApiError::from(CreateVaultError::Storage(StorageError::Exists(local)));
        let detail = created.detail.unwrap();
        assert!(
            detail.contains(&format!("“{}”", path.display())),
            "{detail}"
        );
        assert!(!detail.contains("Local("), "{detail}");
    }

    #[test]
    fn a_local_file_error_shows_what_the_os_said() {
        let os = io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Permission denied (os error 13)",
        );
        let saved = ApiError::from(SaveVaultError::Storage(StorageError::Io(os)));
        assert_eq!(saved.kind, ErrorKind::Io);
        assert_eq!(
            saved.detail.as_deref(),
            Some("Permission denied (os error 13)")
        );
    }
}
