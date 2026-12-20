//! The password generator, whose settings keefast and the Companion extension share, and how
//! strong a password is. The app's generator may also make one password with settings of its own
//! (a per-use override, for one picky site), which changes neither the saved settings nor the
//! Companion extension's; and it lists the passwords it recently gave, in memory, until a Vault
//! locks.

use keefast_core::{
    CharacterRecipe, LOOKALIKES, PassphraseRecipe, PasswordStrength, SYMBOLS, StrengthScore,
};
use keefast_workspace::{GeneratorMode, GeneratorSettings, Workspace};
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use specta::Type;

use super::Core;
use crate::core::AppCore;
use crate::error::ApiResult;

/// This module's commands, as `specta_builder()` registers them for the web UI through
/// `collect_all_commands!`: a new command is listed here.
macro_rules! commands {
    ($($chain:tt)*) => {
        crate::commands::collect_all_commands!(@listed [
            generator_limits,
            set_generator_settings,
            generate_password,
            remember_generated,
            recent_passwords,
            forget_recent_passwords,
            estimate_strength,
        ] $($chain)*)
    };
}
pub(crate) use commands;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum GeneratorModeChoice {
    Characters,
    Passphrase,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CharacterSettings {
    pub length: u32,
    pub lowercase: bool,
    pub uppercase: bool,
    pub digits: bool,
    pub symbols: bool,
    pub exclude_lookalikes: bool,
    /// More characters to leave out, such as symbols a site refuses.
    pub exclude: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PassphraseSettings {
    pub words: u32,
    pub separator: String,
    /// Each word starts with a capital letter.
    pub capitalize: bool,
    /// One random digit after one of the words.
    pub digit: bool,
}

/// How passwords are generated: the mode, and the settings of both modes, so switching mode and
/// back keeps them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct GeneratorOptions {
    pub mode: GeneratorModeChoice,
    pub characters: CharacterSettings,
    pub passphrase: PassphraseSettings,
}

/// What the generator's controls may be set to.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct GeneratorLimits {
    pub max_length: u32,
    pub max_words: u32,
    /// The symbols a password may use.
    pub symbols: String,
    /// The characters left out with `excludeLookalikes`.
    pub lookalikes: String,
}

impl From<&GeneratorSettings> for GeneratorOptions {
    fn from(settings: &GeneratorSettings) -> Self {
        let c = &settings.characters;
        Self {
            mode: match settings.mode {
                GeneratorMode::Characters => GeneratorModeChoice::Characters,
                GeneratorMode::Passphrase => GeneratorModeChoice::Passphrase,
            },
            characters: CharacterSettings {
                length: c.length,
                lowercase: c.lowercase,
                uppercase: c.uppercase,
                digits: c.digits,
                symbols: c.symbols,
                exclude_lookalikes: c.exclude_lookalikes,
                exclude: c.exclude.clone(),
            },
            passphrase: PassphraseSettings {
                words: settings.passphrase.words,
                separator: settings.passphrase.separator.clone(),
                capitalize: settings.passphrase.capitalize,
                digit: settings.passphrase.digit,
            },
        }
    }
}

impl From<GeneratorOptions> for GeneratorSettings {
    fn from(options: GeneratorOptions) -> Self {
        let c = options.characters;
        Self {
            mode: match options.mode {
                GeneratorModeChoice::Characters => GeneratorMode::Characters,
                GeneratorModeChoice::Passphrase => GeneratorMode::Passphrase,
            },
            characters: CharacterRecipe {
                length: c.length,
                lowercase: c.lowercase,
                uppercase: c.uppercase,
                digits: c.digits,
                symbols: c.symbols,
                exclude_lookalikes: c.exclude_lookalikes,
                exclude: c.exclude,
            },
            passphrase: PassphraseRecipe {
                words: options.passphrase.words,
                separator: options.passphrase.separator,
                capitalize: options.passphrase.capitalize,
                digit: options.passphrase.digit,
            },
        }
    }
}

/// What the generator's controls may be set to.
#[tauri::command]
#[specta::specta]
pub async fn generator_limits() -> ApiResult<GeneratorLimits> {
    Ok(GeneratorLimits {
        max_length: CharacterRecipe::MAX_LENGTH,
        max_words: PassphraseRecipe::MAX_WORDS,
        symbols: SYMBOLS.to_owned(),
        lookalikes: LOOKALIKES.to_owned(),
    })
}

/// Changes how passwords are generated, and remembers it in the app config.
#[tauri::command]
#[specta::specta]
pub async fn set_generator_settings(core: Core<'_>, settings: GeneratorOptions) -> ApiResult<()> {
    core.update(|workspace| workspace.set_generator_settings(settings.into()));
    Ok(())
}

/// How strong a password is, as the strength meter shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct StrengthView {
    /// The estimated entropy, in bits.
    pub bits: u32,
    pub score: StrengthScoreChoice,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum StrengthScoreChoice {
    Weak,
    Fair,
    Good,
    Strong,
}

impl From<PasswordStrength> for StrengthView {
    fn from(strength: PasswordStrength) -> Self {
        Self {
            bits: strength.bits(),
            score: match strength.score() {
                StrengthScore::Weak => StrengthScoreChoice::Weak,
                StrengthScore::Fair => StrengthScoreChoice::Fair,
                StrengthScore::Good => StrengthScoreChoice::Good,
                StrengthScore::Strong => StrengthScoreChoice::Strong,
            },
        }
    }
}

/// A password the generator made, with how strong its recipe makes every password: the same
/// whichever comes out, so regenerating doesn't move the meter.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct GeneratedPassword {
    pub password: String,
    pub strength: StrengthView,
}

/// A new password or passphrase made with `settings`, or the saved settings when none are given.
/// An error says which setting is out of range.
#[tauri::command]
#[specta::specta]
pub async fn generate_password(
    core: Core<'_>,
    settings: Option<GeneratorOptions>,
) -> ApiResult<GeneratedPassword> {
    generate_with(&core, settings)
}

fn generate_with(
    core: &AppCore,
    settings: Option<GeneratorOptions>,
) -> ApiResult<GeneratedPassword> {
    let recipe = match settings {
        Some(settings) => GeneratorSettings::from(settings).recipe(),
        None => core.read(|workspace| workspace.generator_settings().recipe()),
    };
    let password = recipe.generate()?;
    Ok(GeneratedPassword {
        password: password.expose_secret().to_owned(),
        strength: recipe
            .strength()
            .expect("a recipe that generates has a strength")
            .into(),
    })
}

/// A password the generator recently gave the user, as its list shows it.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RecentPassword {
    pub password: String,
    /// Whole seconds since it was given.
    pub seconds_ago: u32,
}

/// Remembers a password the generator gave the user, used in a field or copied, to list it until
/// a Vault locks. It is kept in memory only, never saved or logged.
#[tauri::command]
#[specta::specta]
pub async fn remember_generated(core: Core<'_>, password: String) -> ApiResult<()> {
    if !password.is_empty() {
        core.update_quietly(|workspace| workspace.remember_generated(SecretString::from(password)));
    }
    Ok(())
}

/// The passwords the generator recently gave the user, newest first; none once a Vault locked.
#[tauri::command]
#[specta::specta]
pub async fn recent_passwords(core: Core<'_>) -> ApiResult<Vec<RecentPassword>> {
    Ok(core.read(|workspace| {
        let now = workspace.now();
        workspace
            .generated_passwords()
            .map(|generated| RecentPassword {
                password: generated.password.expose_secret().to_owned(),
                seconds_ago: u32::try_from(
                    (now.unix_seconds() - generated.at.unix_seconds()).max(0),
                )
                .unwrap_or(u32::MAX),
            })
            .collect()
    }))
}

/// Forgets the passwords the generator recently gave, when the user clears its list.
#[tauri::command]
#[specta::specta]
pub async fn forget_recent_passwords(core: Core<'_>) -> ApiResult<()> {
    core.update_quietly(Workspace::forget_generated);
    Ok(())
}

/// How strong a password the user is typing is. A saved Entry's password needn't come here:
/// its detail has its strength.
#[tauri::command]
#[specta::specta]
pub async fn estimate_strength(password: String) -> ApiResult<StrengthView> {
    Ok(PasswordStrength::estimate(&password).into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::tests::{Copying, copying};

    fn options(core: &AppCore) -> GeneratorOptions {
        core.read(|workspace| GeneratorOptions::from(workspace.generator_settings()))
    }

    #[test]
    fn a_per_use_override_changes_neither_the_saved_settings_nor_the_browsers_generator() {
        let Copying { core, .. } = copying();
        let saved = options(&core);
        let mut picky = saved.clone();
        picky.characters.length = 8;
        picky.characters.symbols = false;
        picky.characters.exclude = "aeiou".to_owned();

        let generated = generate_with(&core, Some(picky)).unwrap();

        assert_eq!(generated.password.chars().count(), 8);
        assert!(generated.password.chars().all(char::is_alphanumeric));
        // The saved settings, which the Companion extension generates with, are as they were.
        assert_eq!(options(&core), saved);
        let browser = core
            .read(|workspace| workspace.generate_password())
            .unwrap();
        assert_eq!(
            browser.expose_secret().chars().count(),
            saved.characters.length as usize
        );
    }

    #[test]
    fn the_saved_settings_carry_excluded_characters_and_passphrase_options_to_the_browser() {
        let Copying { core, .. } = copying();
        let mut chosen = options(&core);
        chosen.mode = GeneratorModeChoice::Passphrase;
        chosen.passphrase.capitalize = true;
        chosen.passphrase.digit = true;
        chosen.characters.exclude = "%".to_owned();

        core.update(|workspace| workspace.set_generator_settings(chosen.clone().into()));

        assert_eq!(options(&core), chosen);
        let browser = core
            .read(|workspace| workspace.generate_password())
            .unwrap();
        let words: Vec<&str> = browser.expose_secret().split('-').collect();
        assert!(
            words
                .iter()
                .all(|word| word.starts_with(|c: char| c.is_ascii_uppercase()))
        );
        assert_eq!(
            browser
                .expose_secret()
                .chars()
                .filter(char::is_ascii_digit)
                .count(),
            1
        );
    }
}
