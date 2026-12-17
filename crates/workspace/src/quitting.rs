//! Quitting keefast without losing what the user hasn't saved (ADR 0013), as locking a Vault
//! with unsaved changes doesn't (ADR 0004).
//!
//! Every way out of keefast asks the Workspace first. With autosave on, Vaults with unsaved
//! changes are saved before keefast quits; otherwise, or if a save fails, the user is asked
//! whether to save or discard the changes, or not to quit after all. Either way keefast quits
//! only once no Vault is being saved, so a Vault file is never cut off mid-write. The app runs
//! the saves and exits; the Workspace only says when it may.

use crate::{PendingSave, VaultId, Workspace};

/// Where quitting stands.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Quit {
    /// keefast isn't quitting.
    #[default]
    Running,
    /// The user asked to quit: keefast quits once nothing unsaved is left, unless `discard`
    /// says to drop it, and no Vault is being saved.
    Requested { discard: bool },
    /// keefast may exit now.
    Quitting,
}

/// The user's answer when quitting with unsaved changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnsavedQuit {
    /// Save the changes, then quit.
    Save,
    /// Quit without saving: the changes are lost.
    Discard,
    /// Don't quit.
    Cancel,
}

impl Workspace {
    /// Asks to quit keefast. With autosave on, the Vaults with unsaved changes start saving:
    /// run the returned saves as any other. Then [`Self::pending_quit`] says which Vaults the
    /// user must answer for, and [`Self::begin_quit`] when keefast may exit.
    pub fn request_quit(&mut self) -> Vec<PendingSave> {
        match self.quit {
            Quit::Quitting => return Vec::new(),
            // Asking again doesn't take back a Discard.
            Quit::Requested { .. } => {}
            Quit::Running => self.quit = Quit::Requested { discard: false },
        }
        if !self.config.autosave {
            return Vec::new();
        }
        self.begin_quit_saves()
    }

    /// The Vaults whose unsaved changes keep keefast from quitting until the user says what to
    /// do with them: those not being saved, while quitting waits for an answer. Empty when the
    /// user hasn't asked to quit, or has answered.
    pub fn pending_quit(&self) -> Vec<VaultId> {
        if self.quit != (Quit::Requested { discard: false }) {
            return Vec::new();
        }
        self.vaults
            .iter()
            .filter(|open| open.has_unsaved_changes() && !open.is_saving())
            .map(|open| open.id)
            .collect()
    }

    /// Answers whether to save the unsaved changes before quitting. Saving returns the saves
    /// to run, after which keefast quits; if one fails, the user is asked again. Discarding
    /// quits once the saves already running are done. Cancelling keeps keefast running.
    pub fn answer_quit(&mut self, answer: UnsavedQuit) -> Vec<PendingSave> {
        if !matches!(self.quit, Quit::Requested { .. }) {
            return Vec::new();
        }
        // Answering is the user's input, so the idle lock doesn't lock under the answer.
        self.note_activity();
        match answer {
            UnsavedQuit::Save => self.begin_quit_saves(),
            UnsavedQuit::Discard => {
                self.quit = Quit::Requested { discard: true };
                Vec::new()
            }
            UnsavedQuit::Cancel => {
                self.quit = Quit::Running;
                Vec::new()
            }
        }
    }

    /// Whether the user asked to quit and keefast is waiting, for an answer or for saves.
    pub fn is_quit_requested(&self) -> bool {
        matches!(self.quit, Quit::Requested { .. })
    }

    /// Once the user asked to quit and nothing stands in the way any more (no unsaved changes
    /// left, or the user discarded them, and no Vault being saved), keefast is quitting from
    /// now on. True only the first time, so keefast exits once.
    pub fn begin_quit(&mut self) -> bool {
        let Quit::Requested { discard } = self.quit else {
            return false;
        };
        let waiting = self
            .vaults
            .iter()
            .any(|open| open.is_saving() || (!discard && open.has_unsaved_changes()));
        if waiting {
            return false;
        }
        self.quit = Quit::Quitting;
        true
    }

    /// Whether keefast is quitting: whatever exits it now may.
    pub fn is_quitting(&self) -> bool {
        self.quit == Quit::Quitting
    }

    /// Starts saving every Vault with unsaved changes. One being saved already is saved again
    /// once that save is done, which keefast waits for too.
    fn begin_quit_saves(&mut self) -> Vec<PendingSave> {
        let unsaved: Vec<VaultId> = self
            .vaults
            .iter()
            .filter(|open| open.has_unsaved_changes())
            .map(|open| open.id)
            .collect();
        unsaved
            .into_iter()
            .filter_map(|id| self.begin_save(id).ok())
            .collect()
    }
}
