//! An Entry's attachments: adding files, picked or dropped on the editor, previewing, saving to
//! disk, removing; and staging files for a New Entry, attached once it is created.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use keefast_core::{Attachment, AttachmentPreview, ImageFormat};
use keefast_workspace::{AttachmentEdit, EntryEdit, read_attachment, write_attachment};
use serde::Serialize;
use specta::Type;
use tauri::{AppHandle, State};

use super::entries::{edit_entry, find};
use super::{Core, blocking, home, pick_files, pick_new_file};
use crate::core::AppCore;
use crate::drops::Drops;
use crate::dto::{EntryId, VaultId};
use crate::error::{ApiError, ApiResult, ErrorKind};

/// This module's commands, as `specta_builder()` registers them for the web UI through
/// `collect_all_commands!`: a new command is listed here.
macro_rules! commands {
    ($($chain:tt)*) => {
        crate::commands::collect_all_commands!(@listed [
            add_attachments,
            remove_attachment,
            preview_attachment,
            save_attachment,
            stage_attachments,
            stage_dropped_files,
            attach_staged,
            discard_staged,
        ] $($chain)*)
    };
}
pub(crate) use commands;

/// How much of a text attachment a preview shows.
const PREVIEW_TEXT_LIMIT: usize = 16 * 1024;

/// What adding files did: the names they were attached under (numbered if the Entry had one
/// already), and why the others couldn't be read.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AddedAttachments {
    pub added: Vec<String>,
    pub errors: Vec<String>,
}

/// An attachment's contents, as the app can show them.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum AttachmentContent {
    /// The start of a text attachment; `cut` when there is more.
    Text { text: String, cut: bool },
    /// An image, as a `data:` URL.
    Image { data_url: String },
    /// Neither text nor an image keefast can show.
    None,
}

/// Asks the user for files and attaches them to the Entry, a name another attachment has getting
/// a number. Keeps the version it replaces in the Entry's history.
#[tauri::command]
#[specta::specta]
pub async fn add_attachments(
    app: AppHandle,
    core: Core<'_>,
    vault: VaultId,
    entry: EntryId,
) -> ApiResult<AddedAttachments> {
    // Checked first, so the user doesn't pick files for an Entry that is gone.
    core.read(|workspace| find(workspace, vault, &entry).map(|_| ()))?;
    let paths = pick_files(&app, "Attach files").await?;
    let (read, errors) = read_files(paths).await?;
    let added = attach(&core, vault, &entry, read)?;
    Ok(AddedAttachments { added, errors })
}

/// Reads files to attach, with why the others couldn't be read.
async fn read_files(paths: Vec<PathBuf>) -> ApiResult<(Vec<Attachment>, Vec<String>)> {
    let read = blocking(move || {
        paths
            .into_iter()
            .map(|path| {
                read_attachment(&path).map_err(|error| {
                    let name = path.file_name().unwrap_or(path.as_os_str());
                    format!("{} could not be read: {error}", name.to_string_lossy())
                })
            })
            .collect::<Vec<_>>()
    })
    .await?;
    let mut errors = Vec::new();
    let mut attachments = Vec::new();
    for result in read {
        match result {
            Ok(attachment) => attachments.push(attachment),
            Err(error) => errors.push(error),
        }
    }
    Ok((attachments, errors))
}

/// Attaches `attachments` to the Entry, keeping the version it replaces in its history, and
/// returns the names they were attached under.
pub(crate) fn attach(
    core: &Arc<AppCore>,
    vault: VaultId,
    entry: &EntryId,
    attachments: Vec<Attachment>,
) -> ApiResult<Vec<String>> {
    if attachments.is_empty() {
        return Ok(Vec::new());
    }
    let count = attachments.len();
    let edit = EntryEdit {
        attachments: attachments.into_iter().map(AttachmentEdit::Add).collect(),
        ..EntryEdit::default()
    };
    let entry = entry.resolve()?;
    core.edit(|workspace| {
        let vault = vault.resolve_open(workspace)?;
        workspace.edit_entry(vault, entry, None, &edit)?;
        // The attachments added are the Entry's last, under the names they were given.
        let attachments = workspace
            .entry(vault, entry)
            .map(|entry| entry.attachments())
            .unwrap_or_default();
        let first = attachments.len().saturating_sub(count);
        let names = attachments[first..]
            .iter()
            .map(|a| a.name.clone())
            .collect();
        Ok::<_, ApiError>(names)
    })
}

/// Files read to be attached to an Entry that doesn't exist yet: a New Entry's, attached once it
/// is created. They are kept here, never sent to the web UI, until attached or discarded.
#[derive(Default)]
pub struct StagedAttachments {
    staged: Mutex<Staged>,
}

#[derive(Default)]
struct Staged {
    next: u32,
    files: BTreeMap<u32, Attachment>,
}

impl StagedAttachments {
    fn stage(&self, attachments: Vec<Attachment>) -> Vec<StagedAttachment> {
        let mut staged = self.staged.lock().unwrap_or_else(PoisonError::into_inner);
        attachments
            .into_iter()
            .map(|attachment| {
                staged.next = staged.next.wrapping_add(1);
                let id = staged.next;
                let view = StagedAttachment {
                    id,
                    name: attachment.name.clone(),
                    size: u32::try_from(attachment.data().len()).unwrap_or(u32::MAX),
                };
                staged.files.insert(id, attachment);
                view
            })
            .collect()
    }

    /// Forgets every staged file.
    pub fn clear(&self) {
        self.staged
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .files
            .clear();
    }

    /// Takes the staged files `ids`, in that order; those already taken or discarded are skipped.
    fn take(&self, ids: &[u32]) -> Vec<Attachment> {
        let mut staged = self.staged.lock().unwrap_or_else(PoisonError::into_inner);
        ids.iter()
            .filter_map(|id| staged.files.remove(id))
            .collect()
    }
}

/// A file staged to be attached, as the editor lists it.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct StagedAttachment {
    pub id: u32,
    pub name: String,
    /// In bytes.
    pub size: u32,
}

/// What staging files did: the files staged, and why the others couldn't be read.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct StagedFiles {
    pub staged: Vec<StagedAttachment>,
    pub errors: Vec<String>,
}

/// Asks the user for files to attach to a New Entry once it is created, and stages them.
#[tauri::command]
#[specta::specta]
pub async fn stage_attachments(
    app: AppHandle,
    staging: State<'_, StagedAttachments>,
) -> ApiResult<StagedFiles> {
    let paths = pick_files(&app, "Attach files").await?;
    let (read, errors) = read_files(paths).await?;
    Ok(StagedFiles {
        staged: staging.stage(read),
        errors,
    })
}

/// Stages the files of drop `drop`, dropped on an Entry's attachments: to attach to it with
/// `attach_staged`, at once for a saved Entry, once it is created for a New Entry.
#[tauri::command]
#[specta::specta]
pub async fn stage_dropped_files(
    drops: State<'_, Drops>,
    staging: State<'_, StagedAttachments>,
    drop: u32,
) -> ApiResult<StagedFiles> {
    let paths = drops.take(drop)?;
    let (read, errors) = read_files(paths).await?;
    Ok(StagedFiles {
        staged: staging.stage(read),
        errors,
    })
}

/// Attaches staged files to the Entry, a name another attachment has getting a number, keeping
/// the version it replaces in the Entry's history.
#[tauri::command]
#[specta::specta]
pub async fn attach_staged(
    core: Core<'_>,
    staging: State<'_, StagedAttachments>,
    vault: VaultId,
    entry: EntryId,
    ids: Vec<u32>,
) -> ApiResult<AddedAttachments> {
    let added = attach(&core, vault, &entry, staging.take(&ids))?;
    Ok(AddedAttachments {
        added,
        errors: Vec::new(),
    })
}

/// Forgets staged files: removed from a New Entry, or the New Entry discarded.
#[tauri::command]
#[specta::specta]
pub async fn discard_staged(staging: State<'_, StagedAttachments>, ids: Vec<u32>) -> ApiResult<()> {
    staging.take(&ids);
    Ok(())
}

/// Removes an attachment from the Entry, keeping the version it replaces in its history.
#[tauri::command]
#[specta::specta]
pub async fn remove_attachment(
    core: Core<'_>,
    vault: VaultId,
    entry: EntryId,
    index: u32,
) -> ApiResult<()> {
    remove_attachment_from(&core, vault, &entry, index)
}

pub(crate) fn remove_attachment_from(
    core: &Arc<AppCore>,
    vault: VaultId,
    entry: &EntryId,
    index: u32,
) -> ApiResult<()> {
    let edit = EntryEdit {
        attachments: vec![AttachmentEdit::Remove(index as usize)],
        ..EntryEdit::default()
    };
    edit_entry(core, vault, entry, None, &edit).map(|_| ())
}

/// An attachment's contents to preview: the start of a text, or an image.
#[tauri::command]
#[specta::specta]
pub async fn preview_attachment(
    core: Core<'_>,
    vault: VaultId,
    entry: EntryId,
    index: u32,
) -> ApiResult<AttachmentContent> {
    core.read(|workspace| {
        let (_, found) = find(workspace, vault, &entry)?;
        let attachment = found
            .attachments()
            .get(index as usize)
            .ok_or_else(ApiError::not_found)?;
        Ok(content_of(attachment))
    })
}

/// An attachment's contents as the app shows them: the start of a text, or an image.
pub(crate) fn content_of(attachment: &Attachment) -> AttachmentContent {
    match attachment.preview() {
        AttachmentPreview::Text(text) => {
            let cut = text.len() > PREVIEW_TEXT_LIMIT;
            let shown = &text[..text.floor_char_boundary(PREVIEW_TEXT_LIMIT)];
            AttachmentContent::Text {
                text: shown.to_owned(),
                cut,
            }
        }
        AttachmentPreview::Image(format) => AttachmentContent::Image {
            data_url: format!(
                "data:{};base64,{}",
                mime(format),
                BASE64.encode(attachment.data())
            ),
        },
        AttachmentPreview::None => AttachmentContent::None,
    }
}

fn mime(format: ImageFormat) -> &'static str {
    match format {
        ImageFormat::Png => "image/png",
        ImageFormat::Jpeg => "image/jpeg",
        ImageFormat::Gif => "image/gif",
        ImageFormat::Webp => "image/webp",
        ImageFormat::Bmp => "image/bmp",
        ImageFormat::Svg => "image/svg+xml",
    }
}

/// Asks the user where to save an attachment, and saves it there, replacing what is there all or
/// nothing. Returns where, unless the user cancelled.
#[tauri::command]
#[specta::specta]
pub async fn save_attachment(
    app: AppHandle,
    core: Core<'_>,
    vault: VaultId,
    entry: EntryId,
    index: u32,
) -> ApiResult<Option<String>> {
    let attachment = core.read(|workspace| {
        let (_, found) = find(workspace, vault, &entry)?;
        found
            .attachments()
            .get(index as usize)
            .cloned()
            .ok_or_else(ApiError::not_found)
    })?;
    save_as(&app, attachment).await
}

/// Asks the user where to save `attachment`, and saves it there. Returns where, unless the user
/// cancelled.
pub(crate) async fn save_as(app: &AppHandle, attachment: Attachment) -> ApiResult<Option<String>> {
    let Some(path) = pick_new_file(app, "Save attachment", home(), &attachment.name).await? else {
        return Ok(None);
    };
    let written: PathBuf = path.clone();
    let name = attachment.name.clone();
    blocking(move || write_attachment(&attachment, &written))
        .await?
        .map_err(|error| {
            ApiError::new(ErrorKind::Io, format!("{name} could not be saved."))
                .with_detail(error.to_string())
        })?;
    Ok(Some(path.to_string_lossy().into_owned()))
}

#[cfg(test)]
mod tests {
    use keefast_core::EntryFields;
    use keefast_workspace::{UnlockSecrets, VaultLocation};

    use super::*;
    use crate::core::tests::{Copying, copying};

    /// A Vault with an empty Entry, from the fixture copied to a temporary directory.
    fn entry(core: &AppCore, dir: &tempfile::TempDir) -> (VaultId, EntryId) {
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
                title: "Server".to_owned(),
                ..EntryFields::default()
            };
            let entry = workspace.create_entry(vault, root, &fields).unwrap();
            (VaultId::from(vault), EntryId::from(entry))
        })
    }

    fn names(core: &AppCore, vault: VaultId, entry: &EntryId) -> Vec<String> {
        core.read(|workspace| {
            let (_, found) = find(workspace, vault, entry).unwrap();
            found.attachments().iter().map(|a| a.name.clone()).collect()
        })
    }

    #[test]
    fn files_staged_for_a_new_entry_are_attached_once_it_is_created() {
        let Copying { core, .. } = copying();
        let dir = tempfile::tempdir().unwrap();
        let staging = StagedAttachments::default();
        let staged = staging.stage(vec![
            Attachment::new("recovery-codes.txt".to_owned(), b"1234 5678".to_vec()),
            Attachment::new("id_ed25519.pub".to_owned(), b"ssh-ed25519 AAAA".to_vec()),
        ]);
        assert_eq!(staged[0].name, "recovery-codes.txt");
        assert_eq!(staged[0].size, 9);

        let (vault, entry) = entry(&core, &dir);
        let ids: Vec<u32> = staged.iter().map(|file| file.id).collect();
        let added = attach(&core, vault, &entry, staging.take(&ids)).unwrap();

        assert_eq!(added, ["recovery-codes.txt", "id_ed25519.pub"]);
        assert_eq!(names(&core, vault, &entry), added);
        // Taken once: attaching them again attaches nothing.
        assert!(staging.take(&ids).is_empty());
    }

    #[test]
    fn a_staged_file_removed_before_the_entry_is_created_is_not_attached() {
        let Copying { core, .. } = copying();
        let dir = tempfile::tempdir().unwrap();
        let staging = StagedAttachments::default();
        let staged = staging.stage(vec![
            Attachment::new("keep.txt".to_owned(), b"keep".to_vec()),
            Attachment::new("drop.txt".to_owned(), b"drop".to_vec()),
        ]);
        staging.take(&[staged[1].id]);

        let (vault, entry) = entry(&core, &dir);
        attach(
            &core,
            vault,
            &entry,
            staging.take(&[staged[0].id, staged[1].id]),
        )
        .unwrap();

        assert_eq!(names(&core, vault, &entry), ["keep.txt"]);
    }

    #[test]
    fn staged_files_forgotten_are_no_longer_there_to_attach() {
        let staging = StagedAttachments::default();
        let staged = staging.stage(vec![Attachment::new(
            "recovery-codes.txt".to_owned(),
            b"codes".to_vec(),
        )]);

        staging.clear();

        assert!(staging.take(&[staged[0].id]).is_empty());
    }

    #[test]
    fn dropped_files_are_read_and_staged_with_why_the_others_could_not_be() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("backup-codes.txt");
        std::fs::write(&file, "9876 5432").unwrap();
        let missing = dir.path().join("gone.txt");

        let (read, errors) =
            tauri::async_runtime::block_on(read_files(vec![file, missing])).unwrap();

        assert_eq!(read.len(), 1);
        assert_eq!(read[0].name, "backup-codes.txt");
        assert_eq!(errors.len(), 1);
        assert!(
            errors[0].starts_with("gone.txt could not be read"),
            "{errors:?}"
        );
    }
}
