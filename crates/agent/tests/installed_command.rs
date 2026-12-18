//! Where Agents find `keefast-agent`: next to keefast, or for an AppImage, mounted somewhere new
//! each run, a copy the desktop app keeps in its data directory (spec story 83).

use std::fs;

use keefast_agent::installed::{AgentCommand, NoLastingCommand};

#[test]
fn a_command_shipped_somewhere_transient_is_copied_where_agents_find_it_and_kept_current() {
    let mount = tempfile::tempdir().unwrap();
    let shipped = mount.path().join("keefast-agent");
    fs::write(&shipped, "keefast-agent 1").unwrap();
    let data = tempfile::tempdir().unwrap();
    let copy = data.path().join("keefast").join("keefast-agent");
    let command = AgentCommand::copied_from(shipped.clone(), copy.clone());

    command.install().unwrap();
    assert_eq!(command.path(), copy);
    assert_eq!(fs::read_to_string(&copy).unwrap(), "keefast-agent 1");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&copy).unwrap().permissions().mode();
        assert_eq!(mode & 0o111, 0o111, "the copy is executable");
    }

    // A newer AppImage replaces the copy when keefast starts again.
    fs::write(&shipped, "keefast-agent 2").unwrap();
    command.install().unwrap();
    assert_eq!(fs::read_to_string(&copy).unwrap(), "keefast-agent 2");
}

#[test]
fn a_command_installed_by_a_package_is_left_where_it_is() {
    let bin = tempfile::tempdir().unwrap();
    let installed = bin.path().join("keefast-agent");
    fs::write(&installed, "keefast-agent").unwrap();
    let command = AgentCommand::new(installed.clone());

    command.install().unwrap();

    assert_eq!(command.path(), installed);
    assert_eq!(fs::read_dir(bin.path()).unwrap().count(), 1);
}

/// A `keefast-agent` file in `dir`, as a package or a profile puts it there.
fn agent_in(dir: &std::path::Path) -> std::path::PathBuf {
    fs::create_dir_all(dir).unwrap();
    let command = dir
        .join("keefast-agent")
        .with_extension(std::env::consts::EXE_EXTENSION);
    fs::write(&command, "keefast-agent").unwrap();
    command
}

#[test]
fn a_tools_config_names_the_command_installed_by_a_package() {
    let bin = tempfile::tempdir().unwrap();
    let installed = agent_in(bin.path());

    let named = AgentCommand::new(installed.clone()).for_tools(None);

    assert_eq!(named, Ok(installed));
}

#[test]
fn a_command_that_isnt_there_is_never_named_in_a_tools_config() {
    let bin = tempfile::tempdir().unwrap();
    let missing = bin.path().join("keefast-agent");

    let named = AgentCommand::new(missing.clone()).for_tools(None);

    assert_eq!(named, Err(NoLastingCommand::Missing(missing)));
}

#[cfg(unix)]
#[test]
fn from_the_nix_store_a_tools_config_names_the_first_keefast_agent_on_path_outside_it() {
    // The store path is gone after an update and a garbage collection; a profile's lasts.
    let shipped = std::path::PathBuf::from("/nix/store/0000000-keefast-0.1.0/bin/keefast-agent");
    let dirs = tempfile::tempdir().unwrap();
    let empty = dirs.path().join("empty/bin");
    fs::create_dir_all(&empty).unwrap();
    let profile = dirs.path().join("profile/bin");
    let in_profile = agent_in(&profile);
    agent_in(&dirs.path().join("later/bin"));
    let search = std::env::join_paths([
        std::path::Path::new("/nix/store/1111111-keefast-agent-0.1.0/bin"),
        empty.as_path(),
        profile.as_path(),
        dirs.path().join("later/bin").as_path(),
    ])
    .unwrap();

    let named = AgentCommand::new(shipped.clone()).for_tools(Some(&search));

    assert_eq!(named, Ok(in_profile));
}

#[cfg(unix)]
#[test]
fn from_the_nix_store_with_no_keefast_agent_on_path_outside_it_no_config_is_written() {
    let shipped = std::path::PathBuf::from("/nix/store/0000000-keefast-0.1.0/bin/keefast-agent");
    let dirs = tempfile::tempdir().unwrap();
    let search = std::env::join_paths([dirs.path()]).unwrap();

    assert_eq!(
        AgentCommand::new(shipped.clone()).for_tools(Some(&search)),
        Err(NoLastingCommand::OnlyInNixStore)
    );
    assert_eq!(
        AgentCommand::new(shipped).for_tools(None),
        Err(NoLastingCommand::OnlyInNixStore)
    );
}
