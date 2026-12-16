//! Files dropped on keefast's window, on no part of it that takes files (`crate::drops`): a Vault
//! file is offered to unlock as if keefast were launched with it, a Key file fills the Key file
//! field of the unlock form showing, and a Plugin package is offered to install. Nothing unlocks
//! without the user typing or confirming, and a Plugin installs only through the install
//! confirmation (ADR 0009).

use std::path::{Path, PathBuf};

use crate::core::{AppCore, Launch};
use crate::events::{AppEvent, FilesOffered};

/// What a drop holds for keefast: the first file of each kind.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Dropped {
    pub vault_file: Option<PathBuf>,
    pub key_file: Option<PathBuf>,
    pub plugin_package: Option<PathBuf>,
}

/// Sorts dropped files by extension: `.kdbx` is a Vault file and `.kfplugin` a Plugin package.
/// Any other file may be a Key file, as KeePass makes them of any file; folders are skipped.
pub fn sort(paths: &[PathBuf]) -> Dropped {
    let mut dropped = Dropped::default();
    for path in paths.iter().filter(|path| !path.is_dir()) {
        let slot = match extension(path).as_deref() {
            Some("kdbx") => &mut dropped.vault_file,
            Some("kfplugin") => &mut dropped.plugin_package,
            _ => &mut dropped.key_file,
        };
        if slot.is_none() {
            *slot = Some(path.clone());
        }
    }
    dropped
}

fn extension(path: &Path) -> Option<String> {
    Some(path.extension()?.to_str()?.to_ascii_lowercase())
}

/// Acts on files dropped on the window as a whole. A Vault file with a Key file dropped together
/// is offered with that Key file.
pub fn files_dropped(core: &AppCore, paths: &[PathBuf]) {
    let Dropped {
        vault_file,
        key_file,
        plugin_package,
    } = sort(paths);
    if let Some(vault_file) = vault_file {
        core.launched_again(Launch {
            vault_file: Some(vault_file),
            key_file,
        });
        return;
    }
    if key_file.is_none() && plugin_package.is_none() {
        return;
    }
    let text = |path: PathBuf| path.to_string_lossy().into_owned();
    core.notifier.emit(AppEvent::FilesOffered(FilesOffered {
        key_file: key_file.map(text),
        plugin_package: plugin_package.map(text),
    }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::tests::core;

    fn paths(names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn dropped_files_are_sorted_by_extension() {
        let dropped = sort(&paths(&[
            "/home/me/Personal.KDBX",
            "/media/usb/personal.keyx",
            "/home/me/card.kfplugin",
            "/home/me/Work.kdbx",
        ]));

        assert_eq!(
            dropped,
            Dropped {
                vault_file: Some(PathBuf::from("/home/me/Personal.KDBX")),
                key_file: Some(PathBuf::from("/media/usb/personal.keyx")),
                plugin_package: Some(PathBuf::from("/home/me/card.kfplugin")),
            }
        );
    }

    #[test]
    fn a_dropped_vault_file_is_offered_to_unlock_with_its_key_file_and_nothing_unlocks() {
        let (core, recorder) = core();

        files_dropped(&core, &paths(&["/vaults/work.kdbx", "/media/usb/work.key"]));

        let (launch, number) = core.launch();
        assert_eq!(number, 1);
        assert_eq!(launch.vault_file, Some(PathBuf::from("/vaults/work.kdbx")));
        assert_eq!(launch.key_file, Some(PathBuf::from("/media/usb/work.key")));
        assert!(matches!(
            recorder.events.lock().unwrap().as_slice(),
            [AppEvent::Launched(_)]
        ));
        assert_eq!(core.read(|workspace| workspace.vaults().count()), 0);
    }

    #[test]
    fn a_dropped_key_file_or_plugin_package_goes_to_the_window_to_confirm() {
        let (core, recorder) = core();
        let plugins = || core.read_plugins(|store, host| store.list(host).len());
        let before = plugins();

        files_dropped(
            &core,
            &paths(&["/media/usb/work.key", "/home/me/card.kfplugin"]),
        );

        let events = recorder.events.lock().unwrap();
        let [AppEvent::FilesOffered(dropped)] = events.as_slice() else {
            panic!("{events:?}");
        };
        assert_eq!(dropped.key_file.as_deref(), Some("/media/usb/work.key"));
        assert_eq!(
            dropped.plugin_package.as_deref(),
            Some("/home/me/card.kfplugin")
        );
        assert_eq!(plugins(), before);
    }
}
