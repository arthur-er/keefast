//! `keefast-focus-app`: keefast's own request to bring its window to the front, sent when the
//! user clicks Open keefast in the Companion extension, so they can unlock a Vault there
//! (ADR 0003). The extension still never launches keefast nor asks for a Master key (ADR 0001).

use serde_json::{Map, Value, json};

use super::{BrowserReply, BrowserSession, ProtocolError};

impl BrowserSession {
    /// Answers that keefast comes to the front, for the caller to raise the window. Asked while
    /// every Vault is locked, when no Pairing can be proven, so it needs only this session's
    /// encryption, and does as little: it changes nothing, shows nothing the extension sent, and
    /// says nothing back.
    pub(super) fn focus_app(
        &mut self,
        request: &Map<String, Value>,
    ) -> Result<BrowserReply, ProtocolError> {
        let (request, _) = self.decrypt(request)?;
        Ok(BrowserReply::BringToFront(
            self.encrypted_reply(&request, json!({})),
        ))
    }
}
