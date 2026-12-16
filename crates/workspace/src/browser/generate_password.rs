//! `generate-password`: a new password for a sign-up form, made with the user's generator
//! settings. keefast's own `keefast-generate-password` (ADR 0003) makes one with the Companion
//! extension's palette overriding the length or the symbols of those settings for one password,
//! as a site's rules may ask; the settings themselves are left as they are.

use keefast_core::{CharacterRecipe, PasswordRecipe};
use secrecy::{ExposeSecret, SecretString};
use serde_json::{Map, Value, json};

use super::{BrowserReply, BrowserSession, ProtocolError, Request};
use crate::Workspace;

/// How many of the passwords last generated on a connection `keefast-copy-generated` may copy:
/// the popup and a palette or two may each show one.
const KEEP_GENERATED: usize = 8;

impl BrowserSession {
    /// Answers with a password made with the user's generator settings. KeePassXC shows its
    /// generator and waits for the user to apply a password; keefast answers at once, since
    /// the settings are the user's choice already. Settings that can't make a password turn
    /// the request down. The password is kept on the connection for a while, for the
    /// extension to have keefast copy it (`keefast-copy-generated`).
    pub(super) fn generate_password(
        &mut self,
        workspace: &Workspace,
        request: &Map<String, Value>,
    ) -> Result<BrowserReply, ProtocolError> {
        let (request, _) = self.decrypt(request)?;
        let password = workspace
            .generate_password()
            .map_err(|_| ProtocolError::ActionCancelledOrDenied)?;
        Ok(BrowserReply::Send(self.give_generated(&request, password)))
    }

    /// Answers with a password made with the user's generator settings, but for a `length` or
    /// whether it has `symbols`, when the request says: then it is a password of characters, of
    /// the kinds the settings choose, even when they make passphrases. A length out of the
    /// generator's range turns the request down, as settings that can't make a password do.
    pub(super) fn generate_password_with(
        &mut self,
        workspace: &Workspace,
        request: &Map<String, Value>,
    ) -> Result<BrowserReply, ProtocolError> {
        let (request, message) = self.decrypt(request)?;
        let length = match message.get("length") {
            None | Some(Value::Null) => None,
            Some(length) => Some(
                length
                    .as_u64()
                    .and_then(|length| u32::try_from(length).ok())
                    .ok_or(ProtocolError::ActionCancelledOrDenied)?,
            ),
        };
        let symbols = message.get("symbols").and_then(Value::as_bool);
        let settings = workspace.generator_settings();
        let recipe = if length.is_none() && symbols.is_none() {
            settings.recipe()
        } else {
            PasswordRecipe::Characters(CharacterRecipe {
                length: length.unwrap_or(settings.characters.length),
                symbols: symbols.unwrap_or(settings.characters.symbols),
                ..settings.characters.clone()
            })
        };
        let password = recipe
            .generate()
            .map_err(|_| ProtocolError::ActionCancelledOrDenied)?;
        Ok(BrowserReply::Send(self.give_generated(&request, password)))
    }

    /// The reply with a generated password, which is kept on the connection for the extension to
    /// have keefast copy it.
    fn give_generated(&mut self, request: &Request, password: SecretString) -> String {
        let reply = self.encrypted_reply(request, json!({ "password": password.expose_secret() }));
        if self.generated.len() == KEEP_GENERATED {
            self.generated.pop_front();
        }
        self.generated.push_back(password);
        reply
    }
}
