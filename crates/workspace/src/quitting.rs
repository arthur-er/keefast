//! Quitting keefast without losing what the user hasn't saved (ADR 0013), as locking a Vault
//! with unsaved changes doesn't (ADR 0004).
//!
//! Every way out of keefast asks the Workspace first. With autosave on, Vaults with unsaved
//! changes are saved before keefast quits; otherwise, or if a save fails, the user is asked
//! whether to save or discard the changes, or not to quit after all. Either way keefast quits
//! only once no Vault is being saved, so a Vault file is never cut off mid-write. The app runs
//! the saves and exits; the Workspace only says when it may.
//!
//! The Entry editor's draft is unsaved too, though it isn't in a Vault yet: the UI says when it
//! has one ([`Workspace::set_editor_draft`]), and the same question asks about it, so quitting
//! asks once however many things are unsaved. Nothing saves a draft but the editor's Done, so
//! saving the Vaults gives it up as discarding does. Locking never waits for it (ADR 0004).

use crate::{PendingSave, VaultId, Workspace};

/// Where quitting stands.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Quit {
    /// keefast isn't quitting.
    #[default]
    Running,
    /// The user asked to quit: keefast quits once nothing unsaved is left, unless `discard`
    /// says to drop it, and no Vault is being saved. `draft_given_up` says the user answered
    /// knowing the Entry editor's draft is lost.
    Requested { discard: bool, draft_given_up: bool },
    /// keefast may exit now.
    Quitting,
}

/// What quitting asks the user about: empty when it asks nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QuitQuestion {
    /// The Vaults with unsaved changes not being saved.
    pub vaults: Vec<VaultId>,
    /// The Entry editor's draft, by the title of the Entry it edits: empty for a new Entry.
    pub draft: Option<String>,
}

impl QuitQuestion {
    pub fn is_empty(&self) -> bool {
        self.vaults.is_empty() && self.draft.is_none()
    }
}

/// The user's answer when quitting with unsaved changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnsavedQuit {
    /// Save the Vaults' changes, then quit. The Entry editor's draft is lost.
    Save,
    /// Quit without saving: the changes asked about are lost, the draft with them. Vaults being
    /// saved meanwhile weren't asked about: one whose save fails is asked about again.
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
            Quit::Running => {
                self.quit = Quit::Requested {
                    discard: false,
                    draft_given_up: false,
                }
            }
        }
        if !self.config.autosave {
            return Vec::new();
        }
        self.begin_quit_saves()
    }

    /// What keeps keefast from quitting until the user says what to do with it: the Vaults
    /// with unsaved changes not being saved, and the Entry editor's draft, while quitting waits
    /// for an answer. Empty when the user hasn't asked to quit, or has answered.
    pub fn pending_quit(&self) -> QuitQuestion {
        let Quit::Requested {
            discard: false,
            draft_given_up,
        } = self.quit
        else {
            return QuitQuestion::default();
        };
        QuitQuestion {
            vaults: self
                .vaults
                .iter()
                .filter(|open| open.has_unsaved_changes() && !open.is_saving())
                .map(|open| open.id)
                .collect(),
            draft: self.editor_draft.clone().filter(|_| !draft_given_up),
        }
    }

    /// The UI says whether the Entry editor holds changes not yet in a Vault, by the title of
    /// the Entry it edits (empty for a new Entry), or that it holds none. Quitting asks about
    /// them; nothing else waits for them.
    pub fn set_editor_draft(&mut self, draft: Option<String>) {
        self.editor_draft = draft;
    }

    /// The Entry editor's draft, by its Entry's title (empty for a new Entry), while it holds
    /// changes not yet in a Vault.
    pub fn editor_draft(&self) -> Option<&str> {
        self.editor_draft.as_deref()
    }

    /// Answers whether to save the unsaved changes before quitting. Saving returns the saves
    /// to run, after which keefast quits; if one fails, the user is asked again. Discarding
    /// quits once the saves already running are done. Cancelling keeps keefast running.
    pub fn answer_quit(&mut self, answer: UnsavedQuit) -> Vec<PendingSave> {
        let Quit::Requested { discard, .. } = self.quit else {
            return Vec::new();
        };
        // Answering is the user's input, so the idle lock doesn't lock under the answer.
        self.note_activity();
        match answer {
            UnsavedQuit::Save => {
                self.quit = Quit::Requested {
                    discard,
                    draft_given_up: true,
                };
                self.begin_quit_saves()
            }
            UnsavedQuit::Discard => {
                // Asked about the draft alone, while the Vaults are being saved, the answer
                // leaves them alone: one whose save fails is asked about.
                let vaults_asked = !self.pending_quit().vaults.is_empty();
                self.quit = Quit::Requested {
                    discard: discard || vaults_asked,
                    draft_given_up: true,
                };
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
    /// left, in a Vault or the Entry editor, or the user gave them up, and no Vault being
    /// saved), keefast is quitting from now on. True only the first time, so keefast exits once.
    pub fn begin_quit(&mut self) -> bool {
        let Quit::Requested {
            discard,
            draft_given_up,
        } = self.quit
        else {
            return false;
        };
        let waiting = (!draft_given_up && self.editor_draft.is_some())
            || self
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
