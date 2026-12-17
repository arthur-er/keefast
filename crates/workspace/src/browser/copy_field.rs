//! `keefast-copy-field`, keefast's own protocol extension (ADR 0003, ADR 0007): the Companion
//! extension's context menu asking keefast to copy an Entry's username, password or TOTP code
//! to the system clipboard. keefast copies it itself, so the copy sends the value to neither the
//! extension nor the page, and it is cleared after the configured wait like any copy in keefast
//! (ADR 0004). `get-logins` gives the extension the same Entries' passwords to fill them: this
//! keeps the clipboard keefast's, it doesn't keep a secret from the extension.
//!
//! The request names the site, as `get-logins` does, and keefast copies only from an Entry that
//! site may have: one offered to it and allowed, by a remembered Access decision or the Vault's
//! Default access policy; one the user allowed it once on this connection; or one the user
//! picked for it in the command palette, whose Allow is remembered on the Entry. It never asks
//! the user: an Entry still undecided for the site is refused, as are Entries of a Locked Vault
//! or of a Vault the extension isn't paired with. The reply says only whether it copied.
//!
//! A request naming no site, sent when the user copies from an Entry the popup found by
//! searching on a tab with no site to fill, such as a new tab page or a PDF, copies from any
//! Entry `keefast-search-entries` could have found: in an open Vault the extension is paired
//! with, unless the Vault's Default access policy is to deny, never hidden from browsers or in
//! the Recycle Bin. It never asks the user, and leaves nothing behind: no Access decision is
//! remembered and no URL added, since there is no site to remember them for. The value still
//! goes only to keefast's clipboard, never to the extension, which could have it anyway by
//! picking the Entry for a site (`keefast-pick-entry`).

use keefast_core::{AccessDecision, EntryId};
use serde_json::{Map, Value, json};

use super::search_entries::{keys, searchable};
use super::{
    BrowserReply, BrowserSession, ProtocolError, Request, SiteQuery, candidates, still_offered,
    text,
};
use crate::{Clipboard, CopyField, VaultId, Workspace};

/// The extension asking keefast to copy one field of an Entry the site may have.
#[derive(Debug, Clone)]
pub struct CopyRequest {
    vault: VaultId,
    entry: EntryId,
    field: CopyField,
    request: Request,
}

impl BrowserSession {
    /// Takes a request to copy a field of an Entry for the request's site, for the Workspace to
    /// copy: only an Entry the site may have, in an open Vault the extension is paired with.
    pub(super) fn copy_field(
        &mut self,
        workspace: &Workspace,
        request: &Map<String, Value>,
    ) -> Result<BrowserReply, ProtocolError> {
        let (request, message) = self.decrypt(request)?;
        let entry =
            EntryId::from_hex(text(&message, "uuid")).ok_or(ProtocolError::NoValidUuidProvided)?;
        let field = match text(&message, "field") {
            "username" => CopyField::Username,
            "password" => CopyField::Password,
            "totp" => CopyField::TotpCode,
            _ => return Err(ProtocolError::IncorrectAction),
        };
        let vault = if text(&message, "url").is_empty() {
            searchable_entry(workspace, &keys(&message), entry)
        } else {
            let query = SiteQuery::from_message(&message)?;
            self.allowed_for_site(workspace, &query, entry)
        }
        .ok_or(ProtocolError::NoLoginsFound)?;
        Ok(BrowserReply::CopyField(CopyRequest {
            vault,
            entry,
            field,
            request,
        }))
    }

    /// The Vault of `entry`, if the site `query` asks for may have it.
    fn allowed_for_site(
        &self,
        workspace: &Workspace,
        query: &SiteQuery,
        entry: EntryId,
    ) -> Option<VaultId> {
        let hosts = query.hosts();
        // Offered to the site as `get-logins` offers it, and allowed without asking.
        let offered = || {
            candidates(workspace, query)
                .into_iter()
                .find(|candidate| {
                    candidate.found.entry.id() == entry
                        && candidate.decision == Some(AccessDecision::Allow)
                })
                .map(|candidate| candidate.vault)
        };
        // Allowed once on this connection, for this site, and still offered there.
        let allowed_once = || {
            self.allowed
                .iter()
                .find(|(id, allowed)| {
                    id.1 == entry
                        && allowed.hosts() == hosts
                        && still_offered(workspace, **id, allowed)
                })
                .map(|(&(vault, _), _)| vault)
        };
        // Picked for the site in the command palette: the Allow is remembered on the Entry.
        let picked = || {
            searchable(workspace, &query.keys)
                .find(|open| {
                    open.vault.entries_for_browsers().iter().any(|found| {
                        found.entry.id() == entry
                            && found.entry.access_decision(&hosts) == Some(AccessDecision::Allow)
                    })
                })
                .map(|open| open.id)
        };
        offered().or_else(allowed_once).or_else(picked)
    }
}

/// The Vault of `entry`, if searching the Vaults paired by `keys` could find it, whatever its
/// site: for a copy that names no site.
fn searchable_entry(
    workspace: &Workspace,
    keys: &[(String, String)],
    entry: EntryId,
) -> Option<VaultId> {
    searchable(workspace, keys)
        .find(|open| {
            open.vault
                .entries_for_browsers()
                .iter()
                .any(|found| found.entry.id() == entry)
        })
        .map(|open| open.id)
}

impl Workspace {
    /// Copies the field the extension asked for to `clipboard`, to be cleared after the
    /// configured wait, and returns the reply, which holds no value, with whether it copied. An
    /// empty field isn't copied, so the clipboard keeps what it holds; nor is anything without a
    /// clipboard.
    pub(super) fn give_copied_field(
        &mut self,
        session: &BrowserSession,
        copy: &CopyRequest,
        clipboard: Option<&mut dyn Clipboard>,
    ) -> (String, bool) {
        let copied = clipboard.is_some_and(|clipboard| {
            self.copy_field(clipboard, copy.vault, copy.entry, copy.field)
                .is_ok()
        });
        (
            session.encrypted_reply(&copy.request, json!({ "copied": copied })),
            copied,
        )
    }
}
