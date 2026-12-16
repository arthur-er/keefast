//! `lock-database`: KeePassXC-Browser's request to lock, sent when the user clicks Lock Vaults
//! in the Companion extension's popup (ADR 0003). keefast locks every Vault, as the Tray's Lock
//! all Vaults does.

use serde_json::{Map, Value, json};

use super::{BrowserReply, BrowserSession, ProtocolError};
use crate::Workspace;

impl BrowserSession {
    /// Answers that keefast locks, for the caller to lock every Vault once it has sent the
    /// reply. Only an extension that proved, on this connection, a Pairing with a Vault still
    /// open may ask, as KeePassXC asks for an association: a process that isn't paired can't lock
    /// the user's Vaults.
    pub(super) fn lock_database(
        &mut self,
        workspace: &Workspace,
        request: &Map<String, Value>,
    ) -> Result<BrowserReply, ProtocolError> {
        let (request, _) = self.decrypt(request)?;
        let paired = self.proven.iter().any(|(id, key)| {
            workspace
                .paired_vault(id, key, &self.connected_ids)
                .is_some()
        });
        if !paired {
            return Err(ProtocolError::AssociationFailed);
        }
        Ok(BrowserReply::LockVaults(
            self.encrypted_reply(&request, json!({})),
        ))
    }
}
