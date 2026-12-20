//! An Entry's TOTP: its code now, setting it up (from a QR code's picture too), and showing or
//! copying it to move it to a phone (ADR 0004, update "TOTP QR codes").

use std::path::PathBuf;
use std::sync::Arc;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use keefast_core::{Totp, TotpAlgorithm, TotpCode};
use keefast_workspace::{QrModules, TotpQrError, Workspace, read_totp_qr, totp_qr};
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::{AppHandle, State};
use zeroize::Zeroizing;

use super::clipboard::{Copied, copy};
use super::entries::find;
use super::{Core, blocking, pick_file};
use crate::core::AppCore;
use crate::drops::Drops;
use crate::dto::{EntryId, VaultId};
use crate::error::{ApiError, ApiResult, ErrorKind};

/// This module's commands, as `specta_builder()` registers them for the web UI through
/// `collect_all_commands!`: a new command is listed here.
macro_rules! commands {
    ($($chain:tt)*) => {
        crate::commands::collect_all_commands!(@listed [
            get_totp_code,
            reveal_totp_setup,
            preview_totp,
            set_totp,
            remove_totp,
            show_totp_qr,
            copy_totp_secret,
            read_totp_qr_picture,
            read_dropped_totp_qr,
            pick_totp_qr_picture,
        ] $($chain)*)
    };
}
pub(crate) use commands;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum TotpAlgorithmChoice {
    Sha1,
    Sha256,
    Sha512,
}

impl From<TotpAlgorithm> for TotpAlgorithmChoice {
    fn from(algorithm: TotpAlgorithm) -> Self {
        match algorithm {
            TotpAlgorithm::Sha1 => Self::Sha1,
            TotpAlgorithm::Sha256 => Self::Sha256,
            TotpAlgorithm::Sha512 => Self::Sha512,
        }
    }
}

impl From<TotpAlgorithmChoice> for TotpAlgorithm {
    fn from(algorithm: TotpAlgorithmChoice) -> Self {
        match algorithm {
            TotpAlgorithmChoice::Sha1 => Self::Sha1,
            TotpAlgorithmChoice::Sha256 => Self::Sha256,
            TotpAlgorithmChoice::Sha512 => Self::Sha512,
        }
    }
}

/// A TOTP code, with how long it stays valid and the code after it.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TotpCodeView {
    pub code: String,
    /// The code that takes over when `remaining` runs out.
    pub next: String,
    /// Seconds until the next code, from 1 to the period.
    pub remaining: u32,
    pub period: u32,
}

impl From<TotpCode> for TotpCodeView {
    fn from(code: TotpCode) -> Self {
        Self {
            code: code.code().to_owned(),
            next: code.next().to_owned(),
            remaining: code.remaining(),
            period: code.period(),
        }
    }
}

/// TOTP settings as the setup form has them: an `otpauth://` URI, which brings its own settings,
/// or a Base32 secret with the settings given. Blank digits or period mean the usual 6 digits
/// and 30 seconds.
#[derive(Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TotpSetup {
    pub secret_or_uri: String,
    pub algorithm: TotpAlgorithmChoice,
    pub digits: String,
    pub period: String,
}

impl TotpSetup {
    fn to_core(&self) -> ApiResult<Totp> {
        Ok(Totp::from_setup(
            &self.secret_or_uri,
            self.algorithm.into(),
            &self.digits,
            &self.period,
        )?)
    }
}

/// The Entry's TOTP code now, or `None` when it has no TOTP or its settings can't be read (the
/// Entry's `totp` says why). Ask again when `remaining` runs out.
#[tauri::command]
#[specta::specta]
pub async fn get_totp_code(
    core: Core<'_>,
    vault: VaultId,
    entry: EntryId,
) -> ApiResult<Option<TotpCodeView>> {
    core.read(|workspace| {
        let (open, found) = find(workspace, vault, &entry)?;
        Ok(workspace
            .totp_code(open.id(), found.id())
            .and_then(Result::ok)
            .map(Into::into))
    })
}

/// The Entry's TOTP settings for the setup form, secret included; `None` without TOTP. Steam
/// TOTPs, which have no settings by hand, come as their URI.
#[tauri::command]
#[specta::specta]
pub async fn reveal_totp_setup(
    core: Core<'_>,
    vault: VaultId,
    entry: EntryId,
) -> ApiResult<Option<TotpSetup>> {
    core.read(|workspace| {
        let (_, found) = find(workspace, vault, &entry)?;
        let Some(Ok(totp)) = found.totp() else {
            return Ok(None);
        };
        let secret = match totp.is_steam() {
            true => totp.to_uri(found.title(), found.username()),
            false => totp.secret(),
        };
        Ok(Some(TotpSetup {
            secret_or_uri: secret.expose_secret().to_owned(),
            algorithm: totp.algorithm().into(),
            digits: totp.digits().to_string(),
            period: totp.period().to_string(),
        }))
    })
}

/// The code TOTP settings make now, to check them before saving; an error says what is wrong.
#[tauri::command]
#[specta::specta]
pub async fn preview_totp(core: Core<'_>, setup: TotpSetup) -> ApiResult<TotpCodeView> {
    let totp = setup.to_core()?;
    let now = core.read(|workspace| workspace.now());
    Ok(totp.code(now).into())
}

/// Sets up TOTP on an Entry, keeping the version it replaces in the Entry's history.
#[tauri::command]
#[specta::specta]
pub async fn set_totp(
    core: Core<'_>,
    vault: VaultId,
    entry: EntryId,
    setup: TotpSetup,
) -> ApiResult<()> {
    let totp = setup.to_core()?;
    let (vault, entry) = core
        .read(|workspace| Ok::<_, ApiError>((vault.resolve_open(workspace)?, entry.resolve()?)))?;
    core.edit(|workspace| workspace.set_totp(vault, entry, Some(&totp)))
}

/// Removes an Entry's TOTP, keeping the version it replaces in the Entry's history.
#[tauri::command]
#[specta::specta]
pub async fn remove_totp(core: Core<'_>, vault: VaultId, entry: EntryId) -> ApiResult<()> {
    let (vault, entry) = core
        .read(|workspace| Ok::<_, ApiError>((vault.resolve_open(workspace)?, entry.resolve()?)))?;
    core.edit(|workspace| workspace.set_totp(vault, entry, None))
}

/// The largest file read as a picture of a QR code.
const MAX_PICTURE_BYTES: u64 = 32 * 1024 * 1024;

/// An Entry's TOTP as a QR code, to scan onto a phone: its dark modules as an SVG path, a unit a
/// module, `size` units square, without the quiet zone the UI draws around it.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct TotpQrView {
    pub size: u32,
    pub path: String,
}

impl From<QrModules> for TotpQrView {
    fn from(modules: QrModules) -> Self {
        // A run of dark modules in a row is one rectangle, which keeps the path short.
        let mut path = String::new();
        for y in 0..modules.size {
            let mut x = 0;
            while x < modules.size {
                if !modules.is_dark(x, y) {
                    x += 1;
                    continue;
                }
                let start = x;
                while x < modules.size && modules.is_dark(x, y) {
                    x += 1;
                }
                let run = x - start;
                path.push_str(&format!("M{start} {y}h{run}v1h-{run}z"));
            }
        }
        Self {
            size: modules.size,
            path,
        }
    }
}

/// The `otpauth://` URI of an Entry's TOTP, as a phone's authenticator app reads it.
fn totp_uri(workspace: &Workspace, vault: VaultId, entry: &EntryId) -> ApiResult<SecretString> {
    let (_, found) = find(workspace, vault, entry)?;
    match found.totp() {
        Some(Ok(totp)) => Ok(totp.to_uri(found.title(), found.username())),
        Some(Err(error)) => Err(error.into()),
        None => Err(ApiError::new(
            ErrorKind::NotFound,
            "This Entry has no TOTP.",
        )),
    }
}

/// An Entry's TOTP as a QR code to scan onto a phone. It holds the TOTP secret, so the UI asks
/// for it only when the user clicks to show it, and hides it again when the window loses focus
/// or the Vault locks (ADR 0004, update "TOTP QR codes").
#[tauri::command]
#[specta::specta]
pub async fn show_totp_qr(core: Core<'_>, vault: VaultId, entry: EntryId) -> ApiResult<TotpQrView> {
    core.read(|workspace| {
        let uri = totp_uri(workspace, vault, &entry)?;
        Ok(totp_qr(uri.expose_secret())?.into())
    })
}

/// What of an Entry's TOTP settings to copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum TotpPart {
    /// The `otpauth://` URI, which another app imports settings and all.
    Uri,
    /// The secret key alone, in Base32; a Steam TOTP's is its URI, as it has no settings by hand.
    Secret,
}

/// Copies an Entry's TOTP URI or secret key, as a password is copied: from this side, kept out of
/// clipboard history, and cleared after the configured wait.
#[tauri::command]
#[specta::specta]
pub async fn copy_totp_secret(
    core: Core<'_>,
    vault: VaultId,
    entry: EntryId,
    part: TotpPart,
) -> ApiResult<Copied> {
    copy_totp_part(&core, vault, &entry, part)
}

fn copy_totp_part(
    core: &Arc<AppCore>,
    vault: VaultId,
    entry: &EntryId,
    part: TotpPart,
) -> ApiResult<Copied> {
    copy(core, |workspace, clipboard| {
        let text = match part {
            TotpPart::Uri => totp_uri(workspace, vault, entry)?,
            TotpPart::Secret => {
                let (_, found) = find(workspace, vault, entry)?;
                match found.totp() {
                    Some(Ok(totp)) if totp.is_steam() => {
                        totp.to_uri(found.title(), found.username())
                    }
                    Some(Ok(totp)) => totp.secret(),
                    _ => {
                        return Err(ApiError::new(
                            ErrorKind::NotFound,
                            "This Entry has no TOTP.",
                        ));
                    }
                }
            }
        };
        Ok(workspace.copy_text(clipboard, text.expose_secret(), true)?)
    })
}

/// The `otpauth://` URI in a picture of a TOTP QR code, such as a screenshot pasted into TOTP
/// setup, for the form to check as if it were pasted. `picture` is the picture's bytes in Base64.
/// It is read here, in memory, and dropped once read; an error says why no TOTP was found.
#[tauri::command]
#[specta::specta]
pub async fn read_totp_qr_picture(picture: String) -> ApiResult<String> {
    let picture = Zeroizing::new(picture);
    let bytes = Zeroizing::new(
        BASE64
            .decode(picture.as_bytes())
            .map_err(|_| ApiError::from(TotpQrError::NotAPicture))?,
    );
    let uri = blocking(move || read_totp_qr(&bytes)).await??;
    Ok(uri.expose_secret().to_owned())
}

/// The `otpauth://` URI in a picture of a TOTP QR code dropped on TOTP setup: the first file of
/// drop `drop`, read here and dropped once read.
#[tauri::command]
#[specta::specta]
pub async fn read_dropped_totp_qr(drops: State<'_, Drops>, drop: u32) -> ApiResult<String> {
    let paths = drops.take(drop)?;
    let Some(path) = paths.into_iter().next() else {
        return Err(TotpQrError::NotAPicture.into());
    };
    read_picture_file(path).await
}

/// Asks the user for a picture of a TOTP QR code, such as a saved screenshot, and returns the
/// `otpauth://` URI in it; `None` if they cancelled.
#[tauri::command]
#[specta::specta]
pub async fn pick_totp_qr_picture(app: AppHandle) -> ApiResult<Option<String>> {
    match pick_file(&app, "Choose a picture of the QR code").await? {
        Some(path) => read_picture_file(path).await.map(Some),
        None => Ok(None),
    }
}

/// Reads the TOTP QR code in the picture at `path`, which is read into memory and dropped once
/// read.
async fn read_picture_file(path: PathBuf) -> ApiResult<String> {
    let unreadable = |error: std::io::Error| {
        ApiError::new(
            ErrorKind::Io,
            format!("That file could not be read: {error}"),
        )
    };
    let uri = blocking(move || {
        if std::fs::metadata(&path).map_err(unreadable)?.len() > MAX_PICTURE_BYTES {
            return Err(TotpQrError::TooLarge.into());
        }
        let bytes = Zeroizing::new(std::fs::read(&path).map_err(unreadable)?);
        ApiResult::Ok(read_totp_qr(&bytes)?)
    })
    .await??;
    Ok(uri.expose_secret().to_owned())
}

#[cfg(test)]
mod tests {
    use keefast_core::EntryFields;
    use keefast_workspace::{UnlockSecrets, VaultLocation};

    use tauri::async_runtime::block_on;

    use super::*;
    use crate::core::tests::{Copying, copying};

    const SECRET: &str = "JBSWY3DPEHPK3PXP";

    /// `modules` as a PNG, 4 pixels a module on a white margin, as a screenshot of one would be.
    fn png(modules: &QrModules) -> Vec<u8> {
        let side = (modules.size + 8) * 4;
        let image = image::GrayImage::from_fn(side, side, |x, y| {
            let (x, y) = ((x / 4).wrapping_sub(4), (y / 4).wrapping_sub(4));
            let dark = x < modules.size && y < modules.size && modules.is_dark(x, y);
            image::Luma([if dark { 0 } else { 255 }])
        });
        let mut bytes = std::io::Cursor::new(Vec::new());
        image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        bytes.into_inner()
    }

    /// A Vault with an Entry that has TOTP, from the fixture copied to a temporary directory.
    fn totp_entry(core: &AppCore, dir: &tempfile::TempDir) -> (VaultId, EntryId) {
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
            let fields = EntryFields {
                title: "Example".to_owned(),
                username: "ada".to_owned(),
                password: SecretString::from("correct horse"),
                ..EntryFields::default()
            };
            let entry = workspace.create_entry(vault, root, &fields).unwrap();
            let totp = Totp::new(SECRET, TotpAlgorithm::Sha1, 6, 30).unwrap();
            workspace.set_totp(vault, entry, Some(&totp)).unwrap();
            (VaultId::from(vault), EntryId::from(entry))
        })
    }

    #[test]
    fn the_qr_code_shown_for_an_entry_is_its_totp_uri() {
        let Copying { core, .. } = copying();
        let dir = tempfile::tempdir().unwrap();
        let (vault, entry) = totp_entry(&core, &dir);

        let qr: TotpQrView = core
            .read(|workspace| {
                let uri = totp_uri(workspace, vault, &entry)?;
                ApiResult::Ok(totp_qr(uri.expose_secret())?.into())
            })
            .unwrap();

        // Every module of the path is inside the code, and the corner finder pattern is drawn.
        assert!(qr.path.starts_with("M0 0h7v1h-7z"), "{}", qr.path);
        assert!(qr.size >= 21);
        let uri = core
            .read(|workspace| totp_uri(workspace, vault, &entry))
            .unwrap();
        assert!(
            uri.expose_secret().starts_with("otpauth://totp/")
                && uri.expose_secret().contains(SECRET),
            "{}",
            uri.expose_secret()
        );
        // Drawn and read back, it is the same URI.
        let modules = totp_qr(uri.expose_secret()).unwrap();
        let png = png(&modules);
        assert_eq!(
            read_totp_qr(&png).unwrap().expose_secret(),
            uri.expose_secret()
        );
    }

    #[test]
    fn the_totp_uri_and_secret_are_copied_as_secrets_to_be_kept_out_of_clipboard_history() {
        let Copying {
            core, clipboard, ..
        } = copying();
        let dir = tempfile::tempdir().unwrap();
        let (vault, entry) = totp_entry(&core, &dir);

        let copied = copy_totp_part(&core, vault, &entry, TotpPart::Secret).unwrap();
        assert_eq!(copied.clears_in_seconds, Some(30));
        assert_eq!(clipboard.text().as_deref(), Some(SECRET));
        assert_eq!(clipboard.last_sensitive(), Some(true));

        copy_totp_part(&core, vault, &entry, TotpPart::Uri).unwrap();
        assert!(clipboard.text().unwrap().starts_with("otpauth://totp/"));
        assert_eq!(clipboard.last_sensitive(), Some(true));
    }

    #[test]
    fn an_entry_without_totp_has_no_qr_code_to_show_or_copy() {
        let Copying { core, .. } = copying();
        let dir = tempfile::tempdir().unwrap();
        let (vault, entry) = totp_entry(&core, &dir);
        core.update(|workspace| {
            let vault = vault.resolve_open(workspace).unwrap();
            workspace
                .set_totp(vault, entry.resolve().unwrap(), None)
                .unwrap();
        });

        let error = copy_totp_part(&core, vault, &entry, TotpPart::Uri).unwrap_err();

        assert_eq!(error.kind, ErrorKind::NotFound);
    }

    #[test]
    fn a_pasted_picture_of_a_qr_code_gives_the_uri_in_it() {
        let uri = "otpauth://totp/Example:ada?secret=JBSWY3DPEHPK3PXP&issuer=Example";
        let png = png(&totp_qr(uri).unwrap());

        let read = block_on(read_totp_qr_picture(BASE64.encode(&png))).unwrap();

        assert_eq!(read, uri);
        let error = block_on(read_totp_qr_picture(BASE64.encode(b"not a picture"))).unwrap_err();
        assert_eq!(error.kind, ErrorKind::Invalid);
    }
}
