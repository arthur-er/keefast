//! Where the `keefast-agent` command is for Agents to run, and keeping it there for an
//! AppImage (spec story 83).
//!
//! keefast-agent ships next to keefast in every package. An AppImage, though, is mounted
//! somewhere new each run, so an Agent's config naming the copy inside it would stop working:
//! the desktop app copies it out to keefast's data directory each time it starts, as it does
//! the browser's native host, and Agents are pointed at that copy.
//!
//! A Nix install runs from the Nix store, under a path that names its build: an update makes a
//! new one, and a garbage collection removes the old. A tool's config naming the store's
//! `keefast-agent` would run the old one after an update, then nothing. Copying it out doesn't
//! help, as it links against store paths that are collected too. A tool's config names instead
//! the first `keefast-agent` on `PATH` outside the store, such as the profile's
//! `/run/current-system/sw/bin/keefast-agent` or `~/.nix-profile/bin/keefast-agent`, which
//! follow updates ([`AgentCommand::for_tools`]).

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// The command's file name, without the platform's executable extension.
pub const AGENT_BINARY: &str = "keefast-agent";

/// Where Nix keeps what it builds, each under a path of its own build.
const NIX_STORE: &str = "/nix/store";

/// Why no `keefast-agent` can be named in a tool's config.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NoLastingCommand {
    /// keefast runs from the Nix store, and no `keefast-agent` outside it is on `PATH`.
    #[error(
        "keefast runs from the Nix store, whose keefast-agent is gone once keefast is updated, \
         and keefast found no keefast-agent outside the store on its PATH: install keefast in \
         your profile, such as environment.systemPackages or home.packages, and connect again"
    )]
    OnlyInNixStore,
    #[error("keefast's keefast-agent isn't at {}, where it should be", .0.display())]
    Missing(PathBuf),
}

/// The `keefast-agent` an Agent runs, and where it comes from when that place doesn't last.
#[derive(Debug, Clone)]
pub struct AgentCommand {
    path: PathBuf,
    source: Option<PathBuf>,
}

impl AgentCommand {
    /// The command at `path`, installed there by a package.
    pub fn new(path: PathBuf) -> Self {
        Self { path, source: None }
    }

    /// The command kept at `path` as a copy of `source`, refreshed by [`Self::install`].
    pub fn copied_from(source: PathBuf, path: PathBuf) -> Self {
        Self {
            path,
            source: Some(source),
        }
    }

    /// The one shipped next to the running app, or, in an AppImage, its copy in keefast's data
    /// directory (`~/.local/share/keefast/keefast-agent`).
    pub fn for_current_user() -> Option<Self> {
        let app = std::env::current_exe().ok()?;
        let shipped = app
            .with_file_name(AGENT_BINARY)
            .with_extension(std::env::consts::EXE_EXTENSION);
        if let Some(mount) = std::env::var_os("APPDIR")
            && app.starts_with(mount)
        {
            let copy = dirs::data_dir()?.join("keefast").join(AGENT_BINARY);
            return Some(Self::copied_from(shipped, copy));
        }
        Some(Self::new(shipped))
    }

    /// Where Agents find the command.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The command a tool's config names, so that it still runs after keefast is updated: this
    /// one, unless it is in the Nix store, where the first `keefast-agent` on `search` (a `PATH`)
    /// outside the store is named instead, as found, without following its links. Never a
    /// command that isn't there.
    pub fn for_tools(&self, search: Option<&OsStr>) -> Result<PathBuf, NoLastingCommand> {
        if !self.path.starts_with(NIX_STORE) {
            return if self.path.is_file() {
                Ok(self.path.clone())
            } else {
                Err(NoLastingCommand::Missing(self.path.clone()))
            };
        }
        let name = Path::new(AGENT_BINARY).with_extension(std::env::consts::EXE_EXTENSION);
        search
            .into_iter()
            .flat_map(std::env::split_paths)
            .filter(|dir| dir.is_absolute() && !dir.starts_with(NIX_STORE))
            .map(|dir| dir.join(&name))
            .find(|command| command.is_file())
            .ok_or(NoLastingCommand::OnlyInNixStore)
    }

    /// Puts the command where Agents find it, if it is shipped somewhere else: a copy, replaced
    /// whole, so an Agent running the old one meanwhile is undisturbed. Unchanged copies are
    /// left alone.
    pub fn install(&self) -> io::Result<()> {
        let Some(source) = &self.source else {
            return Ok(());
        };
        let contents = fs::read(source)?;
        if fs::read(&self.path).is_ok_and(|installed| installed == contents) {
            return Ok(());
        }
        let dir = self.path.parent().expect("the command is in a directory");
        fs::create_dir_all(dir)?;
        let staged = self.path.with_extension("new");
        fs::write(&staged, &contents)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&staged, fs::Permissions::from_mode(0o755))?;
        }
        fs::rename(&staged, &self.path)
    }
}
