//! The password generator as the app and the browser reach it: generating with the user's
//! settings, which the app config remembers between runs.

mod support;

use std::sync::Arc;

use keefast_core::{CharacterRecipe, GeneratorError, PassphraseRecipe, PasswordRecipe};
use keefast_workspace::{
    AppConfig, ConfigStore, FileConfigStore, GeneratorMode, GeneratorSettings, Workspace,
};
use secrecy::{ExposeSecret, SecretString};
use support::{FakeConfigStore, FakeStorage};

fn workspace_with(config: Arc<dyn ConfigStore>) -> Workspace {
    Workspace::new(Arc::new(FakeStorage::default())).with_config(config)
}

fn passphrase_settings() -> GeneratorSettings {
    GeneratorSettings {
        mode: GeneratorMode::Passphrase,
        passphrase: PassphraseRecipe {
            words: 4,
            separator: " ".to_owned(),
            ..PassphraseRecipe::default()
        },
        ..GeneratorSettings::default()
    }
}

#[test]
fn a_fresh_workspace_generates_strong_passwords() {
    let workspace = workspace_with(Arc::new(FakeConfigStore::default()));

    let password = workspace.generate_password().unwrap();

    assert_eq!(
        workspace.generator_settings().recipe(),
        PasswordRecipe::default()
    );
    assert_eq!(password.expose_secret().chars().count(), 20);
}

#[test]
fn the_generator_follows_the_chosen_mode() {
    let mut workspace = workspace_with(Arc::new(FakeConfigStore::default()));

    workspace.set_generator_settings(passphrase_settings());

    let passphrase = workspace.generate_password().unwrap();
    assert_eq!(passphrase.expose_secret().split(' ').count(), 4);
}

#[test]
fn switching_mode_keeps_the_other_modes_settings() {
    let mut workspace = workspace_with(Arc::new(FakeConfigStore::default()));
    let mut settings = passphrase_settings();
    settings.characters.length = 32;
    workspace.set_generator_settings(settings.clone());

    settings.mode = GeneratorMode::Characters;
    workspace.set_generator_settings(settings);

    assert_eq!(
        workspace.generate_password().unwrap().expose_secret().len(),
        32
    );
    assert_eq!(workspace.generator_settings().passphrase.words, 4);
}

#[test]
fn settings_that_cannot_make_a_password_say_why() {
    let mut workspace = workspace_with(Arc::new(FakeConfigStore::default()));

    workspace.set_generator_settings(GeneratorSettings {
        characters: CharacterRecipe {
            lowercase: false,
            uppercase: false,
            digits: false,
            symbols: false,
            ..CharacterRecipe::default()
        },
        ..GeneratorSettings::default()
    });

    assert_eq!(
        workspace.generate_password().err(),
        Some(GeneratorError::NoCharacterClasses)
    );
}

#[test]
fn the_app_config_remembers_the_generator_settings() {
    let config = Arc::new(FakeConfigStore::default());
    let mut workspace = workspace_with(config.clone());

    workspace.set_generator_settings(passphrase_settings());

    assert_eq!(config.saved().unwrap().generator, passphrase_settings());
}

#[test]
fn generator_settings_survive_a_restart_through_the_config_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let store = || Arc::new(FileConfigStore::new(path.clone()));
    let settings = GeneratorSettings {
        mode: GeneratorMode::Passphrase,
        characters: CharacterRecipe {
            length: 31,
            symbols: false,
            exclude_lookalikes: true,
            exclude: "%&".to_owned(),
            ..CharacterRecipe::default()
        },
        passphrase: PassphraseRecipe {
            words: 8,
            separator: ".".to_owned(),
            capitalize: true,
            digit: true,
        },
    };

    let mut first_run = workspace_with(store());
    first_run.set_generator_settings(settings.clone());
    first_run.set_autosave(true);
    drop(first_run);

    let second_run = workspace_with(store());
    assert!(second_run.config_error().is_none());
    assert_eq!(second_run.generator_settings(), &settings);
    assert!(second_run.autosave());
}

#[test]
fn generator_settings_this_version_does_not_understand_fall_back_to_the_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(
        &path,
        r#"
autosave = true

[generator]
mode = "diceware-v2"
length = "long"
"#,
    )
    .unwrap();

    let config = FileConfigStore::new(path).load().unwrap();

    assert!(config.autosave);
    assert_eq!(config.generator, GeneratorSettings::default());
}

#[test]
fn generator_settings_missing_from_the_config_file_are_the_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(
        &path,
        r#"
[generator]
mode = "passphrase"
words = 5
"#,
    )
    .unwrap();

    let config = FileConfigStore::new(path).load().unwrap();

    assert_eq!(
        config.generator,
        GeneratorSettings {
            mode: GeneratorMode::Passphrase,
            passphrase: PassphraseRecipe {
                words: 5,
                ..PassphraseRecipe::default()
            },
            ..GeneratorSettings::default()
        }
    );
    assert_eq!(
        AppConfig::default().generator.recipe(),
        PasswordRecipe::default()
    );
}

#[test]
fn the_passwords_the_generator_gave_are_listed_newest_first_and_only_the_last_few() {
    let mut workspace = workspace_with(Arc::new(FakeConfigStore::default()));

    for n in 0..Workspace::MAX_GENERATED + 2 {
        workspace.remember_generated(SecretString::from(format!("password-{n}")));
    }
    // Used again, it moves to the front rather than showing twice.
    workspace.remember_generated(SecretString::from("password-5"));

    let listed: Vec<String> = workspace
        .generated_passwords()
        .map(|generated| generated.password.expose_secret().to_owned())
        .collect();
    assert_eq!(listed.len(), Workspace::MAX_GENERATED);
    assert_eq!(listed[0], "password-5");
    assert_eq!(
        listed[1],
        format!("password-{}", Workspace::MAX_GENERATED + 1)
    );
    assert_eq!(listed.iter().filter(|p| *p == "password-5").count(), 1);
    assert!(!listed.contains(&"password-0".to_owned()));
}

#[test]
fn the_passwords_the_generator_gave_are_never_saved_with_the_settings() {
    let store = Arc::new(FakeConfigStore::default());
    let mut workspace = workspace_with(store.clone());
    workspace.set_generator_settings(passphrase_settings());

    workspace.remember_generated(SecretString::from("correct-horse-battery"));

    let saved = format!("{:?}", store.load().unwrap());
    assert!(!saved.contains("correct-horse-battery"), "{saved}");
    let again = workspace_with(store);
    assert_eq!(again.generated_passwords().count(), 0);
}

#[test]
fn locking_a_vault_forgets_the_passwords_the_generator_gave() {
    let storage = Arc::new(
        FakeStorage::default().with_file(&support::personal_vault(), support::KEEPASSXC_KDBX4),
    );
    let mut workspace = Workspace::new(storage);
    let vault = workspace
        .open_vault(
            &support::personal_vault(),
            &keefast_workspace::UnlockSecrets::password(support::PASSWORD),
        )
        .unwrap();
    workspace.remember_generated(SecretString::from("hunter2-but-longer"));

    workspace.lock_vault(vault, &mut support::FakeClipboard::default());

    assert_eq!(workspace.generated_passwords().count(), 0);
}
