//! A Vault's Password Health: which of its Entries outside the Recycle Bin share a password, have
//! a weak one, have none though they sign in somewhere, or have expired or expire within
//! [`EXPIRING_SOON`]. It is worked out here, on this machine, from the Vault in memory: no
//! breach list or other service is asked anything (ADR 0004). What comes out names Entries only,
//! never a password or anything made from one, so the UI learns which Entries to look at and
//! nothing more.
//!
//! Reused passwords are found by comparing them in memory: a map keyed by each password as the
//! Vault holds it, borrowed rather than copied, under std's `RandomState`, whose keys are random
//! for each map. Nothing derived from a password outlives the call, so there is no hash to keep,
//! compare later or leak.
//!
//! A Card's expiry is not judged here: only the app runs Plugins, so the caller says which
//! Entries' dates are due (`keefast_plugins::PluginHost::date_due`), from the Entries listed
//! by [`Workspace::health_entries`].

use std::collections::HashMap;
use std::time::Duration;

use keefast_core::{Entry, EntryId, PasswordStrength, StrengthScore};
use secrecy::ExposeSecret;

use crate::{VaultId, Workspace, entries_outside_recycle_bin};

/// How soon an Entry expires to be among a Vault's expiring Entries.
pub const EXPIRING_SOON: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// What Password Health found in a Vault: Entries, by id, in Vault file order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VaultHealth {
    /// How many Entries outside the Recycle Bin were checked.
    pub checked: usize,
    /// Entries sharing a password, each set of two or more Entries with the same one, in the
    /// order of their first Entry. An empty password is never reused: those are [`Self::empty`].
    pub reused: Vec<Vec<EntryId>>,
    /// Entries whose password scores [`StrengthScore::Weak`].
    pub weak: Vec<EntryId>,
    /// Entries with a username or a URL and no password: a sign-in missing its password. An
    /// Entry with neither, such as a note or a Card, needs none.
    pub empty: Vec<EntryId>,
    /// Entries that have expired, or expire within [`EXPIRING_SOON`].
    pub expiring: Vec<EntryId>,
}

impl Workspace {
    /// The Vault's Password Health, or `None` when it is locked, locking or not open.
    pub fn vault_health(&self, vault: VaultId) -> Option<VaultHealth> {
        let open = self.readable_vault(vault)?;
        let expiring_by = self.now().unix_seconds() + EXPIRING_SOON.as_secs() as i64;
        let mut health = VaultHealth::default();
        // The Entries with each password, and whether it is weak, estimated once per password.
        let mut passwords: Vec<(Vec<EntryId>, bool)> = Vec::new();
        let mut index_of: HashMap<&str, usize> = HashMap::new();
        // The Entries with a password, in Vault file order, with their password's index.
        let mut with_password: Vec<(EntryId, usize)> = Vec::new();
        for entry in entries_outside_recycle_bin(&open.vault) {
            health.checked += 1;
            let password = entry.password().expose_secret();
            if !password.is_empty() {
                let index = *index_of.entry(password).or_insert_with(|| {
                    let weak = PasswordStrength::estimate(password).score() == StrengthScore::Weak;
                    passwords.push((Vec::new(), weak));
                    passwords.len() - 1
                });
                passwords[index].0.push(entry.id());
                with_password.push((entry.id(), index));
            } else if signs_in(entry) {
                health.empty.push(entry.id());
            }
            if entry
                .expires()
                .is_some_and(|expires| expires.unix_seconds() <= expiring_by)
            {
                health.expiring.push(entry.id());
            }
        }
        health.weak = with_password
            .into_iter()
            .filter(|&(_, index)| passwords[index].1)
            .map(|(entry, _)| entry)
            .collect();
        health.reused = passwords
            .into_iter()
            .map(|(entries, _)| entries)
            .filter(|entries| entries.len() > 1)
            .collect();
        Some(health)
    }

    /// The Vault's Entries outside the Recycle Bin, those Password Health checks, in Vault file
    /// order; none when it is locked, locking or not open. The app picks from them the Entries
    /// with a date its Plugins judge.
    pub fn health_entries(&self, vault: VaultId) -> Vec<&Entry> {
        self.readable_vault(vault)
            .into_iter()
            .flat_map(|open| entries_outside_recycle_bin(&open.vault))
            .collect()
    }
}

/// Whether the Entry is a sign-in, which should have a password.
fn signs_in(entry: &Entry) -> bool {
    !entry.username().trim().is_empty() || !entry.url().trim().is_empty()
}
