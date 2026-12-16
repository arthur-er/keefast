//! `keefast-copy-generated`, keefast's own protocol extension (ADR 0003, ADR 0007): the
//! Companion extension's popup and command palette asking keefast to copy a password its
//! generator made for them, so that keefast clears it from the clipboard after its wait and
//! keeps it out of clipboard history (ADR 0004), where a copy made in the browser would stay.
//!
//! keefast copies only a password it generated on the same connection (`generate-password`),
//! one of the last few, and only for an extension that proved a Pairing with an open Vault on
//! that connection: it never copies text an extension made up, so no extension, nor any other
//! process of the user's, can put words of its own on the clipboard through keefast. The reply
//! says only whether it copied.

use secrecy::{ExposeSecret, SecretString};
use serde_json::{Map, Value, json};

use super::{BrowserReply, BrowserSession, ProtocolError, Request, text, wipe};
use crate::{Clipboard, Workspace};

/// The extension asking keefast to copy a password keefast generated for it.
#[derive(Debug, Clone)]
pub struct CopyGeneratedRequest {
    password: SecretString,
    request: Request,
}

impl BrowserSession {
    /// Takes a request to copy a password keefast generated on this connection, for the
    /// Workspace to copy: only from an extension that proved a Pairing with an open Vault here.
    pub(super) fn copy_generated(
        &mut self,
        workspace: &Workspace,
        request: &Map<String, Value>,
    ) -> Result<BrowserReply, ProtocolError> {
        let (request, message) = self.decrypt(request)?;
        let password = SecretString::from(text(&message, "password").to_owned());
        wipe(&mut Value::Object(message));
        let paired = self.proven.iter().any(|(id, key)| {
            workspace
                .paired_vault(id, key, &self.connected_ids)
                .is_some()
        });
        if !paired {
            return Err(ProtocolError::AssociationFailed);
        }
        let generated = self
            .generated
            .iter()
            .any(|made| made.expose_secret() == password.expose_secret());
        if password.expose_secret().is_empty() || !generated {
            return Err(ProtocolError::NoLoginsFound);
        }
        Ok(BrowserReply::CopyGenerated(CopyGeneratedRequest {
            password,
            request,
        }))
    }
}

impl Workspace {
    /// Copies the generated password the extension asked for to `clipboard`, as sensitive and
    /// to be cleared after the configured wait, and returns the reply, which holds no value,
    /// with whether it copied. Nothing is copied without a clipboard.
    pub(super) fn give_copied_generated(
        &mut self,
        session: &BrowserSession,
        copy: CopyGeneratedRequest,
        clipboard: Option<&mut dyn Clipboard>,
    ) -> (String, bool) {
        let copied = clipboard.is_some_and(|clipboard| {
            self.copy_text(clipboard, copy.password.expose_secret(), true)
                .is_ok()
        });
        (
            session.encrypted_reply(&copy.request, json!({ "copied": copied })),
            copied,
        )
    }
}
