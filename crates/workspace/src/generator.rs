//! The user's password generator settings, which the app and the browser both generate with,
//! and the passwords the app's generator recently gave the user, for this session only.

use keefast_core::{CharacterRecipe, PassphraseRecipe, PasswordRecipe, Timestamp};
use secrecy::SecretString;
use std::collections::VecDeque;

/// Which kind of password the generator makes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum GeneratorMode {
    #[default]
    Characters,
    Passphrase,
}

/// The generator's settings for both kinds of password, so switching mode and back keeps them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GeneratorSettings {
    pub mode: GeneratorMode,
    pub characters: CharacterRecipe,
    pub passphrase: PassphraseRecipe,
}

impl GeneratorSettings {
    /// The recipe for the chosen mode.
    pub fn recipe(&self) -> PasswordRecipe {
        match self.mode {
            GeneratorMode::Characters => PasswordRecipe::Characters(self.characters.clone()),
            GeneratorMode::Passphrase => PasswordRecipe::Passphrase(self.passphrase.clone()),
        }
    }
}

/// A password the generator gave the user: used in a field or copied.
#[derive(Debug, Clone)]
pub struct GeneratedPassword {
    pub password: SecretString,
    pub at: Timestamp,
}

/// The passwords the generator recently gave the user, newest first, so one used for a site that
/// then refused the form can be found again. Kept in memory only, never saved or logged, and
/// forgotten whenever a Vault locks.
#[derive(Debug, Default)]
pub(crate) struct GeneratedHistory {
    passwords: VecDeque<GeneratedPassword>,
}

impl GeneratedHistory {
    /// How many are kept.
    pub(crate) const MAX: usize = 10;

    pub(crate) fn remember(&mut self, password: GeneratedPassword) {
        use secrecy::ExposeSecret;
        // The same password used twice moves to the front rather than showing twice.
        self.passwords
            .retain(|kept| kept.password.expose_secret() != password.password.expose_secret());
        self.passwords.push_front(password);
        self.passwords.truncate(Self::MAX);
    }

    pub(crate) fn passwords(&self) -> impl Iterator<Item = &GeneratedPassword> {
        self.passwords.iter()
    }

    pub(crate) fn forget(&mut self) {
        self.passwords.clear();
    }
}
