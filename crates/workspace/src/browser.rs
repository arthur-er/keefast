//! The browser request handler: the KeePassXC-Browser protocol (ADR 0003) spoken with the
//! browser extensions, on top of the Workspace.
//!
//! Each connection from a native host gets a [`BrowserSession`], which holds that
//! connection's encryption keys. Requests are JSON text; replies are JSON text to send back.
//! Pairing needs the user's approval, so `associate` requests wait in a queue, one put to the
//! user at a time, until approved with a name or denied. Likewise a `get-logins` request for
//! Entries the user hasn't decided on for that site waits for an Access decision, and a
//! `set-login` request waits for the user to say where the login goes. keefast's own
//! `keefast-search-entries` and `keefast-pick-entry` serve the Companion extension's command
//! palette (ADR 0007), `keefast-fill-form` fills a form other than a login, such as a payment
//! form, from the Entry picked there (ADR 0010), and `keefast-copy-field` copies an Entry's field
//! to the clipboard on keefast's side for the extension's context menu and popup (ADR 0007), as
//! `keefast-copy-generated` copies a password keefast's generator made for the extension, which
//! `keefast-generate-password` makes with the length or symbols the palette asks for.
//! `lock-database` locks every Vault and `keefast-focus-app` brings keefast's window to the
//! front, both when the user clicks for it in the extension (ADR 0003).

mod copy_field;
mod copy_generated;
mod fill_form;
mod focus_app;
mod generate_password;
mod get_totp;
mod lock_database;
mod search_entries;

pub use copy_field::CopyRequest;
pub use copy_generated::CopyGeneratedRequest;
pub use fill_form::{FormFill, FormPick};
pub use search_entries::PickRequest;

use std::collections::{HashMap, VecDeque};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use crypto_box::aead::{Aead, OsRng};
use crypto_box::{PublicKey, SalsaBox, SecretKey};
use keefast_core::{
    AccessDecision, CapturedLogin, DefaultAccessPolicy, EntryId, GroupId, Pairing, Site, SiteEntry,
    Timestamp,
};
use secrecy::{ExposeSecret, SecretString};
use serde_json::{Map, Value, json};
use zeroize::Zeroize;

use crate::{Clipboard, EditVaultError, VaultId, Workspace};

/// The KeePassXC version keefast answers as. The extension enables protocol features by
/// KeePassXC version, and refuses versions it considers too old.
pub const KEEPASSXC_VERSION: &str = "2.7.10";

const NONCE_SIZE: usize = 24;
const KEY_SIZE: usize = 32;

/// keefast's own request to bring its window to the front, the one request answered while every
/// Vault is locked.
const FOCUS_APP: &str = "keefast-focus-app";

/// How long after bringing keefast to the front for an extension it ignores the next such
/// request, so no extension can keep taking the focus from what the user is doing.
const FOCUS_APP_EVERY_SECONDS: i64 = 2;

/// The protocol's error codes that keefast replies with, as KeePassXC numbers them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtocolError {
    /// No Vault is open: keefast is locked.
    DatabaseNotOpened = 1,
    DatabaseHashNotReceived = 2,
    ClientPublicKeyNotReceived = 3,
    CannotDecryptMessage = 4,
    /// keefast can't be reached: answered while browser integration is off.
    NotRunning = 5,
    ActionCancelledOrDenied = 6,
    AssociationFailed = 8,
    KeyChangeFailed = 9,
    IncorrectAction = 12,
    EmptyMessageReceived = 13,
    NoUrlProvided = 14,
    NoLoginsFound = 15,
    NoValidUuidProvided = 18,
}

impl ProtocolError {
    fn message(self) -> &'static str {
        match self {
            ProtocolError::DatabaseNotOpened => "keefast is locked: unlock a Vault in keefast",
            ProtocolError::DatabaseHashNotReceived => "Database hash not available",
            ProtocolError::ClientPublicKeyNotReceived => "Client public key not received",
            ProtocolError::CannotDecryptMessage => "Cannot decrypt message",
            ProtocolError::NotRunning => {
                "keefast is not running, or its browser integration is off"
            }
            ProtocolError::ActionCancelledOrDenied => "Action cancelled or denied",
            ProtocolError::AssociationFailed => "Association failed",
            ProtocolError::KeyChangeFailed => "Key change was not successful",
            ProtocolError::IncorrectAction => "Incorrect action",
            ProtocolError::EmptyMessageReceived => "Empty message received",
            ProtocolError::NoUrlProvided => "No URL provided",
            ProtocolError::NoLoginsFound => "No logins found",
            ProtocolError::NoValidUuidProvided => "No valid UUID provided",
        }
    }
}

/// What to do with a request.
#[derive(Debug)]
pub enum BrowserReply {
    /// Send this reply to the extension.
    Send(String),
    /// Ask the user whether to pair the extension with a Vault, then answer the request.
    AskPairing(PairingRequest),
    /// Ask the user whether the site may have Entries, then answer the request.
    AskAccess(AccessRequest),
    /// Ask the user where a captured login goes, then answer the request.
    AskLogin(LoginRequest),
    /// Give the site the Entry the user picked in the command palette.
    Pick(PickRequest),
    /// Fill a form from the Entry the user picked in the command palette.
    FillForm(FormPick),
    /// Copy a field of an Entry the site may have to the clipboard, in keefast.
    CopyField(CopyRequest),
    /// Copy a password keefast's generator made for the extension to the clipboard, in keefast.
    CopyGenerated(CopyGeneratedRequest),
    /// Send this reply, then lock every Vault (`lock-database`).
    LockVaults(String),
    /// Send this reply, then bring keefast's window to the front (`keefast-focus-app`).
    BringToFront(String),
}

/// What handling a browser request did, for the app to follow up on once it lets go of the
/// Workspace.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BrowserHandled {
    /// The reply to send now, if any.
    pub reply: Option<String>,
    /// Whether it edited a Vault, as a pick in the command palette does, so autosave should run.
    pub edited: bool,
    /// Whether it copied to the clipboard, so the clipboard should be cleared when it is due.
    pub copied: bool,
    /// Whether the extension asked to lock every Vault (`lock-database`), which the caller does
    /// after sending the reply, as the Tray's Lock all Vaults would, saving or asking first.
    pub lock_vaults: bool,
    /// Whether to bring keefast's window to the front (`keefast-focus-app`), from the Tray if it
    /// is hidden there.
    pub bring_to_front: bool,
}

/// An extension asking to be paired with a Vault, waiting for the user's answer.
#[derive(Debug, Clone)]
pub struct PairingRequest {
    vault: VaultId,
    /// The identification public key the extension will prove itself with from now on.
    id_key: String,
    request: Request,
}

impl PairingRequest {
    /// The Vault the extension would be paired with.
    pub fn vault(&self) -> VaultId {
        self.vault
    }
}

/// A site asking for Entries the user hasn't decided on for it yet, waiting for the user's
/// answer.
#[derive(Debug, Clone)]
pub struct AccessRequest {
    query: SiteQuery,
    /// The Entries to decide on.
    undecided: Vec<(VaultId, EntryId)>,
    /// When the site asked.
    asked: Timestamp,
    request: Request,
}

impl AccessRequest {
    /// The host of the site asking.
    pub fn site(&self) -> &str {
        &self.query.site_host
    }

    /// The host the site's form sends the Entries to, if it is another than the site's: the
    /// decision is for it too, so the user must be shown it.
    pub fn form_site(&self) -> Option<&str> {
        self.query.form_host.as_deref()
    }

    /// The Entries to decide on.
    pub fn entries(&self) -> &[(VaultId, EntryId)] {
        &self.undecided
    }
}

/// The user's answer to a site asking for Entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccessAnswer {
    pub decision: AccessDecision,
    /// Whether to remember the decision on the Entries, for this site.
    pub remember: bool,
}

/// A login the browser captured, waiting for the user to say where it goes.
#[derive(Debug, Clone)]
pub struct LoginRequest {
    login: CapturedLogin,
    /// The Pairings the extension proved, as name and key: the login may go to the open
    /// Vaults paired with one of them.
    pairings: Vec<(String, String)>,
    /// The Entry the extension picked to update, if it did.
    picked: Option<EntryId>,
    /// When the browser captured it.
    asked: Timestamp,
    request: Request,
}

/// Where the user saves a captured login.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginTarget {
    /// A new Entry in `group`, or in the Vault's Browser group, made if the Vault has none.
    NewEntry {
        vault: VaultId,
        group: Option<GroupId>,
    },
    /// The Entry, given the login's username and password; its old version goes to history.
    Update { vault: VaultId, entry: EntryId },
}

/// What the user changed of a captured login before saving it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LoginEdits {
    /// The new Entry's title, instead of the site's host. A blank one is the site's host. An
    /// Entry updated keeps its own.
    pub title: Option<String>,
    /// The username to save, instead of the one captured.
    pub username: Option<String>,
}

/// What a `get-logins` request asks for: the Entries for a site.
#[derive(Debug, Clone)]
struct SiteQuery {
    site: Site,
    /// The site's host, which Access decisions are made for.
    site_host: String,
    /// The host the site's form submits to, if that differs: it needs the decision too.
    form_host: Option<String>,
    /// The scheme, host and port the site's form submits to, when `form_host` is set.
    form_origin: Option<String>,
    /// The Pairings the extension holds keys for, as name and key.
    keys: Vec<(String, String)>,
    /// The `id` the extension sent, echoed back.
    id: String,
}

impl SiteQuery {
    /// The site a request's message names by its `url` and `submitUrl`, with the Pairings it
    /// holds keys for.
    fn from_message(message: &Map<String, Value>) -> Result<Self, ProtocolError> {
        let url = text(message, "url");
        if url.is_empty() {
            return Err(ProtocolError::NoUrlProvided);
        }
        let site = Site::parse(url).ok_or(ProtocolError::NoLoginsFound)?;
        let site_host = site.host();
        let form = Site::parse(text(message, "submitUrl")).filter(|form| form.host() != site_host);
        let form_host = form.as_ref().map(Site::host);
        let form_origin = form.as_ref().map(Site::origin);
        let keys = match message.get("keys") {
            Some(Value::Array(keys)) => keys
                .iter()
                .filter_map(Value::as_object)
                .map(|key| (text(key, "id").to_owned(), text(key, "key").to_owned()))
                .collect(),
            _ => Vec::new(),
        };
        Ok(SiteQuery {
            site,
            site_host,
            form_host,
            form_origin,
            keys,
            id: text(message, "id").to_owned(),
        })
    }

    /// The hosts an Access decision is for.
    fn hosts(&self) -> Vec<String> {
        std::iter::once(self.site_host.clone())
            .chain(self.form_host.clone())
            .collect()
    }
}

/// An Entry offered to a site, with its Access decision for the site.
struct Candidate<'a> {
    vault: VaultId,
    found: SiteEntry<'a>,
    decision: Option<AccessDecision>,
}

impl Candidate<'_> {
    fn id(&self) -> (VaultId, EntryId) {
        (self.vault, self.found.entry.id())
    }

    /// The Entry as the extension receives it, with its TOTP code at `now` if it has TOTP.
    fn to_protocol(&self, now: Timestamp) -> Value {
        let SiteEntry { entry, group } = self.found;
        let mut fields = json!({
            "login": entry.username(),
            "name": entry.title(),
            "password": entry.password().expose_secret(),
            "uuid": entry.id().to_hex(),
            "group": group.name(),
            "stringFields": [],
        });
        if let Some(Ok(totp)) = entry.totp() {
            fields["totp"] = totp.code(now).code().into();
        }
        fields
    }
}

/// What every reply to a request needs from it.
#[derive(Debug, Clone)]
struct Request {
    action: String,
    nonce: [u8; NONCE_SIZE],
    request_id: Option<Value>,
}

/// How an Entry was given to the extension on this connection, so `get-totp` and
/// `keefast-copy-field` can tell whether the site still may have it.
enum Allowed {
    /// Offered to the site by `get-logins`.
    Site(SiteQuery),
    /// Picked for the site in the command palette (`keefast-pick-entry`). Without `addUrl` the
    /// Entry isn't the site's by its URLs, so `get-logins` wouldn't offer it: the Access
    /// decision the pick remembered on it is what lets the site have it.
    Pick {
        /// The hosts the pick was remembered as allowed for.
        hosts: Vec<String>,
        /// The Pairings the extension picked with, as name and key.
        keys: Vec<(String, String)>,
    },
}

impl Allowed {
    /// The hosts the Entry was given for.
    fn hosts(&self) -> Vec<String> {
        match self {
            Allowed::Site(query) => query.hosts(),
            Allowed::Pick { hosts, .. } => hosts.clone(),
        }
    }
}

/// One extension's conversation with keefast, from its key exchange on.
#[derive(Default)]
pub struct BrowserSession {
    keys: Option<SessionKeys>,
    /// The Pairing names the extension last said it holds keys for.
    connected_ids: Vec<String>,
    /// The Pairings the extension proved it holds, as name and key.
    proven: Vec<(String, String)>,
    /// The Entries the extension was last given for a site, each with how it was given. A site
    /// turning an Entry down takes it back, and a one-time Allow ends when its Vault locks.
    allowed: HashMap<(VaultId, EntryId), Allowed>,
    /// The passwords keefast's generator last made on this connection, newest last, which
    /// `keefast-copy-generated` may copy: keefast never copies text an extension made up.
    generated: VecDeque<SecretString>,
}

struct SessionKeys {
    crypto: SalsaBox,
    /// The extension's public key for this session, Base64-encoded as it sent it.
    client_key: String,
}

impl BrowserSession {
    pub fn new() -> Self {
        Self::default()
    }

    /// Handles one request from the extension.
    pub fn handle(&mut self, workspace: &Workspace, request: &str) -> BrowserReply {
        let Ok(Value::Object(request)) = serde_json::from_str::<Value>(request) else {
            return BrowserReply::Send(error_reply("", None, ProtocolError::EmptyMessageReceived));
        };
        let action = text(&request, "action").to_owned();
        let request_id = request.get("requestID").cloned();
        let fail = |error| BrowserReply::Send(error_reply(&action, request_id.clone(), error));
        if action.is_empty() {
            return fail(ProtocolError::IncorrectAction);
        }
        // Bringing keefast to the front is how the user gets to unlock it.
        if action != "change-public-keys"
            && action != FOCUS_APP
            && workspace.readable_vaults().next().is_none()
        {
            return fail(match self.keys {
                None => ProtocolError::ClientPublicKeyNotReceived,
                Some(_) => ProtocolError::DatabaseNotOpened,
            });
        }
        let reply = match action.as_str() {
            "change-public-keys" => self.change_public_keys(&request),
            "get-databasehash" => self.get_database_hash(workspace, &request),
            "associate" => self.associate(workspace, &request),
            "test-associate" => self.test_associate(workspace, &request),
            "get-logins" => self.get_logins(workspace, &request),
            "set-login" => self.set_login(workspace, &request),
            "get-totp" => self.get_totp(workspace, &request),
            "generate-password" => self.generate_password(workspace, &request),
            "keefast-generate-password" => self.generate_password_with(workspace, &request),
            "keefast-search-entries" => self.search_entries(workspace, &request),
            "keefast-pick-entry" => self.pick_entry(workspace, &request),
            "keefast-fill-form" => self.fill_form(workspace, &request),
            "keefast-copy-field" => self.copy_field(workspace, &request),
            "keefast-copy-generated" => self.copy_generated(workspace, &request),
            "lock-database" => self.lock_database(workspace, &request),
            FOCUS_APP => self.focus_app(&request),
            _ => Err(ProtocolError::IncorrectAction),
        };
        reply.unwrap_or_else(fail)
    }

    /// Pairs the extension with the request's Vault under `name`, and returns the reply to
    /// send. A name the Vault can't take is refused, and the request can be answered again.
    pub fn approve_pairing(
        &self,
        workspace: &mut Workspace,
        pairing: &PairingRequest,
        name: &str,
    ) -> Result<String, EditVaultError> {
        let request = &pairing.request;
        match workspace.pair_browser(pairing.vault, name, &pairing.id_key) {
            Ok(()) => {}
            Err(EditVaultError::VaultNotOpen) => {
                return Ok(self.error(request, ProtocolError::DatabaseNotOpened));
            }
            Err(error) => return Err(error),
        }
        let hash = workspace
            .vault(pairing.vault)
            .expect("just paired")
            .vault()
            .browser_hash();
        Ok(self.encrypted_reply(request, json!({ "hash": hash, "id": name.trim() })))
    }

    /// The reply to send when the user turns a Pairing down.
    pub fn deny_pairing(&self, pairing: &PairingRequest) -> String {
        self.error(&pairing.request, ProtocolError::ActionCancelledOrDenied)
    }

    /// Answers a site asking for Entries with the user's decision on them, remembered on the
    /// Entries if the user wants, and returns the reply to send.
    pub(crate) fn answer_access(
        &mut self,
        workspace: &mut Workspace,
        access: &AccessRequest,
        answer: AccessAnswer,
    ) -> String {
        if answer.remember {
            // The hosts the user was shown: the site's, and its form's if another.
            let hosts = access.query.hosts();
            // Only Entries the site may still be offered: not those of a Vault whose Pairing
            // was revoked meanwhile.
            let offered: Vec<(VaultId, EntryId)> = candidates(workspace, &access.query)
                .iter()
                .map(Candidate::id)
                .collect();
            for &(vault, entry) in access.undecided.iter().filter(|id| offered.contains(id)) {
                // An Entry gone meanwhile has nothing to remember a decision on.
                let _ = workspace.edit(vault, |vault, now| {
                    vault.remember_access(entry, &hosts, answer.decision, now)
                });
            }
        }
        let decided = |vault, entry| {
            (answer.decision == AccessDecision::Allow && access.undecided.contains(&(vault, entry)))
                .then_some(AccessDecision::Allow)
        };
        self.entries_reply(workspace, &access.request, &access.query, decided)
    }

    /// Starts the session's encryption: the extension sends its public key, keefast answers
    /// with a new key pair's public key.
    fn change_public_keys(
        &mut self,
        request: &Map<String, Value>,
    ) -> Result<BrowserReply, ProtocolError> {
        let client_key = text(request, "publicKey");
        let nonce = text(request, "nonce");
        if client_key.is_empty() || nonce.is_empty() {
            return Err(ProtocolError::ClientPublicKeyNotReceived);
        }
        let public_key = decode::<KEY_SIZE>(client_key).ok_or(ProtocolError::KeyChangeFailed)?;
        let nonce = decode::<NONCE_SIZE>(nonce).ok_or(ProtocolError::KeyChangeFailed)?;
        let secret = SecretKey::generate(&mut OsRng);
        let host_key = BASE64.encode(secret.public_key().as_bytes());
        self.keys = Some(SessionKeys {
            crypto: SalsaBox::new(&PublicKey::from(public_key), &secret),
            client_key: client_key.to_owned(),
        });
        // New keys start a new conversation: nothing given before carries over.
        self.allowed.clear();
        let mut reply = success(increment(nonce));
        reply.insert("action".into(), "change-public-keys".into());
        reply.insert("publicKey".into(), host_key.into());
        with_request_id(&mut reply, request.get("requestID").cloned());
        Ok(BrowserReply::Send(Value::Object(reply).to_string()))
    }

    fn get_database_hash(
        &mut self,
        workspace: &Workspace,
        request: &Map<String, Value>,
    ) -> Result<BrowserReply, ProtocolError> {
        let (request, message) = self.decrypt(request)?;
        if let Some(Value::Array(ids)) = message.get("connectedKeys") {
            self.connected_ids = ids
                .iter()
                .filter_map(|id| id.as_str().map(str::to_owned))
                .collect();
        }
        let vault = workspace
            .browser_vault(&self.connected_ids)
            .ok_or(ProtocolError::DatabaseNotOpened)?;
        Ok(BrowserReply::Send(self.encrypted_reply(
            &request,
            json!({ "hash": browser_hash(workspace, vault) }),
        )))
    }

    fn associate(
        &mut self,
        workspace: &Workspace,
        request: &Map<String, Value>,
    ) -> Result<BrowserReply, ProtocolError> {
        let (request, message) = self.decrypt(request)?;
        // The extension proves it holds this session's key, and sends the key it will
        // identify itself with from now on.
        let session_key = &self.keys.as_ref().expect("decrypted").client_key;
        let id_key = text(&message, "idKey");
        if text(&message, "key") != session_key || decode::<KEY_SIZE>(id_key).is_none() {
            return Err(ProtocolError::AssociationFailed);
        }
        let vault = workspace
            .browser_vault(&self.connected_ids)
            .ok_or(ProtocolError::DatabaseNotOpened)?;
        Ok(BrowserReply::AskPairing(PairingRequest {
            vault,
            id_key: id_key.to_owned(),
            request,
        }))
    }

    fn test_associate(
        &mut self,
        workspace: &Workspace,
        request: &Map<String, Value>,
    ) -> Result<BrowserReply, ProtocolError> {
        let (request, message) = self.decrypt(request)?;
        let (id, key) = (text(&message, "id"), text(&message, "key"));
        // KeePassXC answers a request without both as if no database were open.
        if id.is_empty() || key.is_empty() {
            return Err(ProtocolError::DatabaseNotOpened);
        }
        let vault = workspace
            .paired_vault(id, key, &self.connected_ids)
            .ok_or(ProtocolError::AssociationFailed)?;
        let pairing = (id.to_owned(), key.to_owned());
        if !self.proven.contains(&pairing) {
            self.proven.push(pairing);
        }
        Ok(BrowserReply::Send(self.encrypted_reply(
            &request,
            json!({ "hash": browser_hash(workspace, vault), "id": id }),
        )))
    }

    /// Finds the Entries for a site in the Vaults the extension is paired with, and answers
    /// with those the user has allowed the site, or asks the user about the others first.
    /// Without any Entry for the site that isn't denied it, there are no logins found.
    fn get_logins(
        &mut self,
        workspace: &Workspace,
        request: &Map<String, Value>,
    ) -> Result<BrowserReply, ProtocolError> {
        let (request, message) = self.decrypt(request)?;
        let query = SiteQuery::from_message(&message)?;
        let candidates = candidates(workspace, &query);
        if candidates.is_empty() {
            return Err(ProtocolError::NoLoginsFound);
        }
        let undecided: Vec<(VaultId, EntryId)> = candidates
            .iter()
            .filter(|candidate| candidate.decision.is_none())
            .map(Candidate::id)
            .collect();
        if undecided.is_empty() {
            return Ok(BrowserReply::Send(self.entries_reply(
                workspace,
                &request,
                &query,
                |_, _| None,
            )));
        }
        Ok(BrowserReply::AskAccess(AccessRequest {
            query,
            undecided,
            asked: workspace.now(),
            request,
        }))
    }

    /// Takes a login the user submitted, to ask the user where it goes. The extension must have
    /// proven a Pairing with an open Vault, as KeePassXC requires a successful
    /// `test-associate` first. The Group it asks for is ignored: the user decides.
    fn set_login(
        &mut self,
        workspace: &Workspace,
        request: &Map<String, Value>,
    ) -> Result<BrowserReply, ProtocolError> {
        let (request, mut message) = self.decrypt(request)?;
        let password = SecretString::from(text(&message, "password").to_owned());
        if let Some(Value::String(sent)) = message.get_mut("password") {
            sent.zeroize();
        }
        let url = text(&message, "url");
        if url.is_empty() {
            return Err(ProtocolError::NoUrlProvided);
        }
        let login = LoginRequest {
            login: CapturedLogin {
                url: url.to_owned(),
                username: text(&message, "login").to_owned(),
                password,
            },
            pairings: self.proven.clone(),
            picked: EntryId::from_hex(text(&message, "uuid")),
            asked: workspace.now(),
            request,
        };
        if workspace.login_vaults(&login).is_empty() {
            return Err(ProtocolError::AssociationFailed);
        }
        // A login keefast already has, as the extension now captures logins it was never given,
        // is answered saved without asking the user (ADR 0007).
        if let Some(vault) = workspace.vault_with_login(&login) {
            return Ok(BrowserReply::Send(
                self.login_saved_reply(workspace, &login, vault),
            ));
        }
        Ok(BrowserReply::AskLogin(login))
    }

    /// The reply to a saved login, which KeePassXC sends without Entries.
    fn login_saved_reply(
        &self,
        workspace: &Workspace,
        login: &LoginRequest,
        vault: VaultId,
    ) -> String {
        self.encrypted_reply(
            &login.request,
            json!({
                "count": null,
                "entries": null,
                "error": "success",
                "hash": browser_hash(workspace, vault),
            }),
        )
    }

    /// The reply with the Entries the site is allowed, with `decided` standing in for those
    /// without a remembered decision. There may be none, once the user has turned the site
    /// down, which KeePassXC answers with an empty list too.
    fn entries_reply(
        &mut self,
        workspace: &Workspace,
        request: &Request,
        query: &SiteQuery,
        decided: impl Fn(VaultId, EntryId) -> Option<AccessDecision>,
    ) -> String {
        if workspace.readable_vaults().next().is_none() {
            return self.error(request, ProtocolError::DatabaseNotOpened);
        }
        let now = workspace.now();
        let (allowed, turned_down): (Vec<Candidate>, Vec<Candidate>) = candidates(workspace, query)
            .into_iter()
            .partition(|candidate| {
                let (vault, entry) = candidate.id();
                let decision = candidate.decision.or_else(|| decided(vault, entry));
                decision == Some(AccessDecision::Allow)
            });
        for candidate in &turned_down {
            self.allowed.remove(&candidate.id());
        }
        for candidate in &allowed {
            self.allowed
                .insert(candidate.id(), Allowed::Site(query.clone()));
        }
        let entries: Vec<Value> = allowed
            .iter()
            .map(|candidate| candidate.to_protocol(now))
            .collect();
        let vault = workspace
            .browser_vault(&self.connected_ids)
            .expect("a Vault is open");
        self.encrypted_reply(
            request,
            json!({
                "count": entries.len(),
                "entries": entries,
                "hash": browser_hash(workspace, vault),
                "id": query.id,
            }),
        )
    }

    /// The request's encrypted `message`, as JSON: every handler's first step after
    /// `change-public-keys`. The message must name the request's own action, or the request
    /// is refused and the message, which may hold a password, is wiped.
    fn decrypt(
        &self,
        request: &Map<String, Value>,
    ) -> Result<(Request, Map<String, Value>), ProtocolError> {
        let keys = self
            .keys
            .as_ref()
            .ok_or(ProtocolError::CannotDecryptMessage)?;
        let nonce = decode::<NONCE_SIZE>(text(request, "nonce"))
            .ok_or(ProtocolError::CannotDecryptMessage)?;
        let message = BASE64
            .decode(text(request, "message"))
            .ok()
            .and_then(|sealed| keys.crypto.decrypt(&nonce.into(), &sealed[..]).ok())
            .and_then(|plain| serde_json::from_slice::<Map<String, Value>>(&plain).ok())
            .ok_or(ProtocolError::CannotDecryptMessage)?;
        let action = text(request, "action");
        if text(&message, "action") != action {
            wipe(&mut Value::Object(message));
            // KeePassXC answers a hash request for something else as if it had no hash.
            return Err(match action {
                "get-databasehash" => ProtocolError::DatabaseHashNotReceived,
                _ => ProtocolError::IncorrectAction,
            });
        }
        let request = Request {
            action: action.to_owned(),
            nonce,
            request_id: request.get("requestID").cloned(),
        };
        Ok((request, message))
    }

    /// A successful reply, its `message` encrypted under the incremented nonce. The plain
    /// message, which may hold passwords, is wiped once encrypted.
    fn encrypted_reply(&self, request: &Request, fields: Value) -> String {
        let keys = self
            .keys
            .as_ref()
            .expect("only decrypted requests get encrypted replies");
        let nonce = increment(request.nonce);
        let mut message = success(nonce);
        message.insert("action".into(), request.action.clone().into());
        if let Value::Object(fields) = fields {
            message.extend(fields);
        }
        let mut message = Value::Object(message);
        let mut plain = message.to_string();
        let sealed = keys
            .crypto
            .encrypt(&nonce.into(), plain.as_bytes())
            .expect("encrypting in memory cannot fail");
        plain.zeroize();
        wipe(&mut message);
        let mut reply = Map::new();
        reply.insert("action".into(), request.action.clone().into());
        reply.insert("message".into(), BASE64.encode(sealed).into());
        reply.insert("nonce".into(), BASE64.encode(nonce).into());
        with_request_id(&mut reply, request.request_id.clone());
        Value::Object(reply).to_string()
    }

    /// The Entry `uuid` (hex, in either case) given to the extension on this connection, if
    /// the site it was given for may still have it.
    fn allowed_entry(&self, workspace: &Workspace, uuid: &str) -> Option<(VaultId, EntryId)> {
        self.allowed
            .iter()
            .filter(|((_, entry), _)| entry.to_hex().eq_ignore_ascii_case(uuid))
            .find(|(id, allowed)| still_offered(workspace, **id, allowed))
            .map(|(&id, _)| id)
    }

    fn error(&self, request: &Request, error: ProtocolError) -> String {
        error_reply(&request.action, request.request_id.clone(), error)
    }
}

/// Every Entry offered to the site in the open Vaults the extension is paired with, each with
/// its Access decision, remembered or else made by its Vault's Default access policy, unless
/// that is to deny the site.
fn candidates<'a>(workspace: &'a Workspace, query: &SiteQuery) -> Vec<Candidate<'a>> {
    let paired = |open: &&crate::OpenVault| {
        query
            .keys
            .iter()
            .any(|(name, key)| open.vault.is_paired_with(name, key))
    };
    let hosts = query.hosts();
    workspace
        .readable_vaults()
        .filter(paired)
        .flat_map(|open| {
            let hosts = &hosts;
            open.vault
                .entries_for_site(&query.site)
                .into_iter()
                .filter_map(move |found| {
                    let decision = open.vault.access_decision(found.entry, hosts);
                    (decision != Some(AccessDecision::Deny)).then_some(Candidate {
                        vault: open.id,
                        found,
                        decision,
                    })
                })
        })
        .collect()
}

/// Whether the site the Entry `id` was given for may still have it: `get-logins` still offers
/// it there, or, for a pick, its Vault may still be searched by the extension and the Entry is
/// still remembered as allowed for the site. Forgetting the decision, revoking the Pairing or
/// locking the Vault takes it back.
fn still_offered(workspace: &Workspace, id: (VaultId, EntryId), allowed: &Allowed) -> bool {
    match allowed {
        Allowed::Site(query) => candidates(workspace, query)
            .iter()
            .any(|candidate| candidate.id() == id),
        Allowed::Pick { hosts, keys } => {
            let (vault, entry) = id;
            search_entries::searchable(workspace, keys).any(|open| {
                open.id == vault
                    && open.vault.entries_for_browsers().iter().any(|found| {
                        found.entry.id() == entry
                            && found.entry.access_decision(hosts) == Some(AccessDecision::Allow)
                    })
            })
        }
    }
}

/// Wipes every string in a JSON value, best effort, before it is dropped.
fn wipe(value: &mut Value) {
    match value {
        Value::String(text) => text.zeroize(),
        Value::Array(items) => items.iter_mut().for_each(wipe),
        Value::Object(fields) => fields.values_mut().for_each(wipe),
        _ => {}
    }
}

/// A native host connected to keefast: one browser extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ConnectionId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PairingId(u64);

impl PairingId {
    /// The Pairing request's number, to tell it apart in a UI outside this process. Compare it with the
    /// pending one's: there is no way back from a number.
    pub fn as_u64(self) -> u64 {
        self.0
    }
}

/// A Pairing request waiting for the user's answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PendingPairing {
    pub id: PairingId,
    /// The Vault the extension would be paired with.
    pub vault: VaultId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccessId(u64);

impl AccessId {
    /// The Access request's number, to tell it apart in a UI outside this process. Compare it with the
    /// pending one's: there is no way back from a number.
    pub fn as_u64(self) -> u64 {
        self.0
    }
}

/// A site asking for Entries, waiting for the user's Access decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingAccess {
    pub id: AccessId,
    /// The host of the site asking.
    pub site: String,
    /// The site's scheme, host and port, as in `https://example.com`.
    pub origin: String,
    /// The host the site's form sends the Entries to, if it is another than `site`. The
    /// decision, remembered or not, is for both, so show both.
    pub form_site: Option<String>,
    /// The scheme, host and port of `form_site`.
    pub form_origin: Option<String>,
    /// The Entries to decide on.
    pub entries: Vec<(VaultId, EntryId)>,
    /// The names of the Pairings the browser asked with, as the user named them, each once.
    pub pairings: Vec<String>,
    /// When the site asked.
    pub asked: Timestamp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoginId(u64);

impl LoginId {
    /// The captured login's number, to tell it apart in a UI outside this process. Compare it with the
    /// pending one's: there is no way back from a number.
    pub fn as_u64(self) -> u64 {
        self.0
    }
}

/// A captured login waiting for the user to say where it goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingLogin {
    pub id: LoginId,
    /// The host of the site the login was submitted on.
    pub site: String,
    pub username: String,
    /// The names of the Pairings the browser proved, as the user named them, each once.
    pub pairings: Vec<String>,
    /// When the browser captured the login.
    pub asked: Timestamp,
    /// The open Vaults the login may go to: those the extension is paired with.
    pub vaults: Vec<VaultId>,
    /// The Entries the login could update: the one the extension picked, and those for the
    /// site with the same username.
    pub entries: Vec<(VaultId, EntryId)>,
    /// Where to offer to save it: updating the first of `entries`, or else a new Entry in the
    /// Browser group of the Vault last saved to, or of the Vault the browser deals with.
    pub suggested: LoginTarget,
}

/// A reply for one extension.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outgoing {
    pub connection: ConnectionId,
    pub message: String,
}

/// Every extension's session, and the Pairing and Access requests waiting for the user, oldest
/// first.
#[derive(Default)]
pub(crate) struct BrowserConnections {
    sessions: HashMap<ConnectionId, BrowserSession>,
    pairings: VecDeque<(PairingId, ConnectionId, PairingRequest)>,
    next_pairing: u64,
    accesses: VecDeque<(AccessId, ConnectionId, AccessRequest)>,
    next_access: u64,
    logins: VecDeque<(LoginId, ConnectionId, LoginRequest)>,
    next_login: u64,
    /// Messages for extensions that no request of theirs is waiting on: news of Vaults locking
    /// and unlocking, and answers to requests that locking cut off.
    unsolicited: Vec<Outgoing>,
    /// What the extension may fill into forms other than logins, from the running Plugins.
    fills: Vec<FormFill>,
    /// When each Vault's Pairings were last used, by name, to the second. The Vaults record
    /// it only to the hour.
    used: HashMap<(VaultId, String), Timestamp>,
    /// When keefast last came to the front because an extension asked (`keefast-focus-app`).
    brought_to_front: Option<Timestamp>,
}

impl Workspace {
    /// Handles a request from the extension on `connection`, and returns the reply to send
    /// now, if any. While browser integration is off, every request is answered that keefast
    /// is not running.
    pub fn handle_browser_request(
        &mut self,
        connection: ConnectionId,
        request: &str,
    ) -> Option<String> {
        self.handle_browser_request_inner(connection, request, None)
            .reply
    }

    /// Handles a request from the extension on `connection`, as
    /// [`Self::handle_browser_request`] does, copying to `clipboard` when the extension asks
    /// keefast to (`keefast-copy-field`), and says what it did besides replying. Without a
    /// clipboard, [`Self::handle_browser_request`] answers that request that nothing was copied.
    pub fn handle_browser_request_with_clipboard(
        &mut self,
        connection: ConnectionId,
        request: &str,
        clipboard: &mut dyn Clipboard,
    ) -> BrowserHandled {
        self.handle_browser_request_inner(connection, request, Some(clipboard))
    }

    fn handle_browser_request_inner(
        &mut self,
        connection: ConnectionId,
        request: &str,
        clipboard: Option<&mut dyn Clipboard>,
    ) -> BrowserHandled {
        if !self.browser_integration() {
            return BrowserHandled {
                reply: Some(not_running_reply(request)),
                ..BrowserHandled::default()
            };
        }
        let mut session = self
            .browser
            .sessions
            .remove(&connection)
            .unwrap_or_default();
        let reply = session.handle(self, request);
        self.note_pairings_used(&session.proven);
        self.browser.sessions.insert(connection, session);
        match reply {
            BrowserReply::Send(reply) => BrowserHandled {
                reply: Some(reply),
                ..BrowserHandled::default()
            },
            BrowserReply::AskPairing(request) => {
                let id = PairingId(self.browser.next_pairing);
                self.browser.next_pairing += 1;
                self.browser.pairings.push_back((id, connection, request));
                BrowserHandled::default()
            }
            BrowserReply::AskAccess(request) => {
                let id = AccessId(self.browser.next_access);
                self.browser.next_access += 1;
                self.browser.accesses.push_back((id, connection, request));
                BrowserHandled::default()
            }
            BrowserReply::AskLogin(request) => {
                let id = LoginId(self.browser.next_login);
                self.browser.next_login += 1;
                self.browser.logins.push_back((id, connection, request));
                BrowserHandled::default()
            }
            BrowserReply::Pick(pick) => {
                let mut session = self
                    .browser
                    .sessions
                    .remove(&connection)
                    .unwrap_or_default();
                let (reply, edited) = self.give_picked_entry(&mut session, &pick);
                self.browser.sessions.insert(connection, session);
                BrowserHandled {
                    reply: Some(reply),
                    edited,
                    ..BrowserHandled::default()
                }
            }
            BrowserReply::FillForm(pick) => {
                let session = self
                    .browser
                    .sessions
                    .remove(&connection)
                    .unwrap_or_default();
                let (reply, edited) = self.give_form(&session, &pick);
                self.browser.sessions.insert(connection, session);
                BrowserHandled {
                    reply: Some(reply),
                    edited,
                    ..BrowserHandled::default()
                }
            }
            BrowserReply::CopyField(copy) => {
                let session = self
                    .browser
                    .sessions
                    .remove(&connection)
                    .unwrap_or_default();
                let (reply, copied) = self.give_copied_field(&session, &copy, clipboard);
                self.browser.sessions.insert(connection, session);
                BrowserHandled {
                    reply: Some(reply),
                    copied,
                    ..BrowserHandled::default()
                }
            }
            BrowserReply::CopyGenerated(copy) => {
                let session = self
                    .browser
                    .sessions
                    .remove(&connection)
                    .unwrap_or_default();
                let (reply, copied) = self.give_copied_generated(&session, copy, clipboard);
                self.browser.sessions.insert(connection, session);
                BrowserHandled {
                    reply: Some(reply),
                    copied,
                    ..BrowserHandled::default()
                }
            }
            BrowserReply::LockVaults(reply) => BrowserHandled {
                reply: Some(reply),
                lock_vaults: true,
                ..BrowserHandled::default()
            },
            BrowserReply::BringToFront(reply) => {
                let now = self.now();
                let recently = self.browser.brought_to_front.is_some_and(|last| {
                    (0..FOCUS_APP_EVERY_SECONDS)
                        .contains(&(now.unix_seconds() - last.unix_seconds()))
                });
                if !recently {
                    self.browser.brought_to_front = Some(now);
                }
                BrowserHandled {
                    reply: Some(reply),
                    bring_to_front: !recently,
                    ..BrowserHandled::default()
                }
            }
        }
    }

    /// Forgets an extension that has gone, and its Pairing, Access and login requests.
    pub fn disconnect_browser(&mut self, connection: ConnectionId) {
        self.browser.sessions.remove(&connection);
        self.browser
            .pairings
            .retain(|(_, from, _)| *from != connection);
        self.browser
            .accesses
            .retain(|(_, from, _)| *from != connection);
        self.browser
            .logins
            .retain(|(_, from, _)| *from != connection);
    }

    /// The site asking for Entries to put to the user now.
    pub fn pending_access(&self) -> Option<PendingAccess> {
        self.browser
            .accesses
            .front()
            .map(|(id, _, request)| PendingAccess {
                id: *id,
                site: request.site().to_owned(),
                origin: request.query.site.origin(),
                form_site: request.form_site().map(str::to_owned),
                form_origin: request.query.form_origin.clone(),
                entries: request.entries().to_vec(),
                pairings: self.pairing_names(&request.query.keys),
                asked: request.asked,
            })
    }

    /// The names of the Pairings among `keys` that an open Vault has, each once: the browser, by
    /// the name the user knows it by.
    fn pairing_names(&self, keys: &[(String, String)]) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        for (name, key) in keys {
            // The name the user renamed it to, where they did: the first open Vault's.
            let shown = self.readable_vaults().find_map(|open| {
                open.vault
                    .pairings()
                    .into_iter()
                    .find(|pairing| &pairing.name == name && &pairing.key == key)
                    .map(|pairing| pairing.shown_name().to_owned())
            });
            if let Some(shown) = shown
                && !names.contains(&shown)
            {
                names.push(shown);
            }
        }
        names
    }

    /// Answers the pending Access request `id` with the user's decision, and returns the
    /// replies to send: its own, and those of other waiting requests the decision settled.
    pub fn answer_access(&mut self, id: AccessId, answer: AccessAnswer) -> Vec<Outgoing> {
        let Some((pending, ..)) = self.browser.accesses.front() else {
            return Vec::new();
        };
        if *pending != id {
            return Vec::new();
        }
        let (_, connection, request) = self.browser.accesses.pop_front().expect("pending");
        let mut replies = Vec::new();
        if let Some(mut session) = self.browser.sessions.remove(&connection) {
            let message = session.answer_access(self, &request, answer);
            self.browser.sessions.insert(connection, session);
            replies.push(Outgoing {
                connection,
                message,
            });
        }
        replies.extend(self.answer_settled_accesses());
        replies
    }

    /// Answers the waiting Access requests none of whose Entries need a decision any more,
    /// now that one was remembered, and returns their replies.
    fn answer_settled_accesses(&mut self) -> Vec<Outgoing> {
        let mut replies = Vec::new();
        let mut index = 0;
        while let Some((_, connection, request)) = self.browser.accesses.get(index) {
            let still_undecided = candidates(self, &request.query).iter().any(|candidate| {
                candidate.decision.is_none() && request.undecided.contains(&candidate.id())
            });
            if still_undecided {
                index += 1;
                continue;
            }
            if let Some(mut session) = self.browser.sessions.remove(connection) {
                let message =
                    session.entries_reply(self, &request.request, &request.query, |_, _| None);
                self.browser.sessions.insert(*connection, session);
                replies.push(Outgoing {
                    connection: *connection,
                    message,
                });
            }
            self.browser.accesses.remove(index);
        }
        replies
    }

    /// The captured login to put to the user now.
    pub fn pending_login(&self) -> Option<PendingLogin> {
        let (id, _, request) = self.browser.logins.front()?;
        let vaults = self.login_vaults(request);
        let entries = self.login_entries(request, &vaults);
        let suggested = match entries.first() {
            Some(&(vault, entry)) => LoginTarget::Update { vault, entry },
            None => {
                let last = self
                    .config
                    .last_login_vault
                    .as_ref()
                    .and_then(|location| self.open_vault_at(location));
                let browser = self.browser_vault(&[]);
                let vault = [last, browser]
                    .into_iter()
                    .flatten()
                    .find(|vault| vaults.contains(vault))
                    .or_else(|| vaults.first().copied())?;
                LoginTarget::NewEntry {
                    vault,
                    group: self.browser_group(vault),
                }
            }
        };
        Some(PendingLogin {
            id: *id,
            site: request.login.site_name(),
            username: request.login.username.clone(),
            pairings: self.pairing_names(&request.pairings),
            asked: request.asked,
            vaults,
            entries,
            suggested,
        })
    }

    /// Saves the pending login `id` where the user chose, remembers the Vault for next time,
    /// and returns the reply for its extension. A target the login can't go to is refused,
    /// and the login stays pending.
    pub fn save_login(
        &mut self,
        id: LoginId,
        target: LoginTarget,
    ) -> Result<Option<Outgoing>, EditVaultError> {
        self.save_login_edited(id, target, LoginEdits::default())
    }

    /// Saves the pending login `id` as [`Self::save_login`] does, with the title and username
    /// the user gave it instead of those captured.
    pub fn save_login_edited(
        &mut self,
        id: LoginId,
        target: LoginTarget,
        edits: LoginEdits,
    ) -> Result<Option<Outgoing>, EditVaultError> {
        let Some((pending, connection, request)) = self.browser.logins.front() else {
            return Ok(None);
        };
        if *pending != id {
            return Ok(None);
        }
        let (connection, request) = (*connection, request.clone());
        let vault = match target {
            LoginTarget::NewEntry { vault, .. } | LoginTarget::Update { vault, .. } => vault,
        };
        if !self.login_vaults(&request).contains(&vault) {
            return Err(EditVaultError::NotPaired);
        }
        let mut login = request.login.clone();
        if let Some(username) = edits.username {
            login.username = username;
        }
        let login = &login;
        let title = edits.title.as_deref();
        match target {
            LoginTarget::NewEntry { group, .. } => {
                self.edit(vault, |open, now| {
                    open.add_login_titled(group, login, title, now)
                })?;
            }
            LoginTarget::Update { entry, .. } => {
                self.edit(vault, |open, now| open.update_login(entry, login, now))?;
            }
        }
        self.browser.logins.pop_front();
        self.config.last_login_vault = self.vault(vault).map(|open| open.location.clone());
        self.save_config();
        let message = self
            .browser
            .sessions
            .get(&connection)
            .map(|session| session.login_saved_reply(self, &request, vault));
        Ok(message.map(|message| Outgoing {
            connection,
            message,
        }))
    }

    /// Turns the pending login `id` down, and returns the reply for its extension.
    pub fn cancel_login(&mut self, id: LoginId) -> Option<Outgoing> {
        let (pending, ..) = self.browser.logins.front()?;
        if *pending != id {
            return None;
        }
        let (_, connection, request) = self.browser.logins.pop_front()?;
        let session = self.browser.sessions.get(&connection)?;
        Some(Outgoing {
            connection,
            message: session.error(&request.request, ProtocolError::ActionCancelledOrDenied),
        })
    }

    /// The open Vaults a captured login may go to: those paired with a Pairing the extension
    /// proved.
    fn login_vaults(&self, request: &LoginRequest) -> Vec<VaultId> {
        Self::vaults_paired_for_login(self.readable_vaults(), request)
    }

    /// The open, paired Vault that already has a captured login: an Entry offered to its site
    /// with the same username and password. An Entry denied the site, by its Access decision
    /// or its Vault's Default access policy, doesn't count: answering for it would tell the
    /// extension a login it may not have.
    fn vault_with_login(&self, request: &LoginRequest) -> Option<VaultId> {
        let site = Site::parse(&request.login.url)?;
        let hosts = [site.host()];
        let password = request.login.password.expose_secret();
        self.login_vaults(request).into_iter().find(|&vault| {
            self.readable_vault(vault).is_some_and(|open| {
                open.vault.entries_for_site(&site).iter().any(|found| {
                    found.entry.username() == request.login.username
                        && found.entry.password().expose_secret() == password
                        && open.vault.access_decision(found.entry, &hosts)
                            != Some(AccessDecision::Deny)
                })
            })
        })
    }

    /// Which of `vaults` a captured login's Pairings are paired with.
    fn vaults_paired_for_login<'a>(
        vaults: impl Iterator<Item = &'a crate::OpenVault>,
        request: &LoginRequest,
    ) -> Vec<VaultId> {
        vaults
            .filter(|open| {
                request
                    .pairings
                    .iter()
                    .any(|(name, key)| open.vault.is_paired_with(name, key))
            })
            .map(|open| open.id)
            .collect()
    }

    /// The Entries in `vaults` a captured login could update, among those offered to its site:
    /// the one the extension picked, then those with the login's username.
    fn login_entries(&self, request: &LoginRequest, vaults: &[VaultId]) -> Vec<(VaultId, EntryId)> {
        let Some(site) = Site::parse(&request.login.url) else {
            return Vec::new();
        };
        let offered: Vec<(VaultId, &keefast_core::Entry)> = vaults
            .iter()
            .filter_map(|&vault| self.readable_vault(vault))
            .flat_map(|open| {
                let found = open.vault.entries_for_site(&site);
                found.into_iter().map(move |found| (open.id, found.entry))
            })
            .collect();
        let picked = offered
            .iter()
            .filter(|(_, entry)| Some(entry.id()) == request.picked);
        let same_username = offered
            .iter()
            .filter(|(_, entry)| entry.username() == request.login.username);
        let mut entries = Vec::new();
        for &(vault, entry) in picked.chain(same_username) {
            if !entries.contains(&(vault, entry.id())) {
                entries.push((vault, entry.id()));
            }
        }
        entries
    }

    /// The Group captured logins are saved to in the Vault, if it has one yet.
    pub fn browser_group(&self, vault: VaultId) -> Option<GroupId> {
        self.vault(vault)?.vault.browser_group()
    }

    /// Makes `group` the Vault's Browser group.
    pub fn set_browser_group(
        &mut self,
        vault: VaultId,
        group: GroupId,
    ) -> Result<(), EditVaultError> {
        self.edit(vault, |open, now| open.set_browser_group(group, now))
    }

    /// What the Vault answers a site asking for an Entry without an Access decision for it.
    pub fn default_access_policy(&self, vault: VaultId) -> Option<DefaultAccessPolicy> {
        Some(self.vault(vault)?.vault.default_access_policy())
    }

    /// Sets the Vault's Default access policy, and returns the replies to the waiting Access
    /// requests it settles.
    pub fn set_default_access_policy(
        &mut self,
        vault: VaultId,
        policy: DefaultAccessPolicy,
    ) -> Result<Vec<Outgoing>, EditVaultError> {
        self.edit(vault, |vault, now| {
            vault.set_default_access_policy(policy, now);
            Ok(())
        })?;
        // What the old policy allowed is decided anew.
        self.take_back_given(|given, _| given == vault);
        Ok(self.answer_settled_accesses())
    }

    /// Forgets the Access decision remembered on the Entry for `host`, or for every host when
    /// none is given.
    pub fn forget_access(
        &mut self,
        vault: VaultId,
        entry: EntryId,
        host: Option<&str>,
    ) -> Result<(), EditVaultError> {
        self.edit(vault, |vault, now| vault.forget_access(entry, host, now))?;
        self.take_back_given(|given, given_entry| (given, given_entry) == (vault, entry));
        Ok(())
    }

    /// Gives the Vault's Pairing made as `name` the name `to`, as the user knows it. Its
    /// extension keeps working, and its key and last use stay.
    pub fn rename_pairing(
        &mut self,
        vault: VaultId,
        name: &str,
        to: &str,
    ) -> Result<(), EditVaultError> {
        self.edit(vault, |vault, now| vault.rename_pairing(name, to, now))
    }

    /// Hides the Entry from browsers, or offers it to them again. A login given to a page from
    /// it is taken back once it is hidden.
    pub fn set_hidden_from_browser(
        &mut self,
        vault: VaultId,
        entry: EntryId,
        hidden: bool,
    ) -> Result<(), EditVaultError> {
        self.edit(vault, |vault, now| {
            vault.set_hidden_from_browser(entry, hidden, now)
        })?;
        if hidden {
            self.take_back_given(|given, given_entry| (given, given_entry) == (vault, entry));
        }
        Ok(())
    }

    /// Removes the Vault's Pairing named `name`: the extension holding its key gets nothing
    /// from the Vault any more. Returns the replies to the waiting Access requests that leaves
    /// nothing to decide on.
    pub fn revoke_pairing(
        &mut self,
        vault: VaultId,
        name: &str,
    ) -> Result<Vec<Outgoing>, EditVaultError> {
        self.edit(vault, |vault, now| vault.revoke_pairing(name, now))?;
        Ok(self.answer_settled_accesses())
    }

    /// Forgets that the extensions were given the Entries `given` picks, so they get no TOTP
    /// codes for them until they are given them again.
    fn take_back_given(&mut self, given: impl Fn(VaultId, EntryId) -> bool) {
        for session in self.browser.sessions.values_mut() {
            session
                .allowed
                .retain(|&(vault, entry), _| !given(vault, entry));
        }
    }

    /// The Pairing request to put to the user now.
    pub fn pending_pairing(&self) -> Option<PendingPairing> {
        self.browser
            .pairings
            .front()
            .map(|(id, _, request)| PendingPairing {
                id: *id,
                vault: request.vault(),
            })
    }

    /// Pairs the extension behind the pending request `id` with its Vault, as `name`, and
    /// returns the reply for it. A name the Vault can't take is refused, and the request stays
    /// pending.
    pub fn approve_pairing(
        &mut self,
        id: PairingId,
        name: &str,
    ) -> Result<Option<Outgoing>, EditVaultError> {
        let Some((connection, request)) = self.pending(id) else {
            return Ok(None);
        };
        let session = self
            .browser
            .sessions
            .remove(&connection)
            .unwrap_or_default();
        let reply = session.approve_pairing(self, &request, name);
        self.browser.sessions.insert(connection, session);
        let message = reply?;
        self.browser.pairings.pop_front();
        Ok(Some(Outgoing {
            connection,
            message,
        }))
    }

    /// Turns the pending request `id` down, and returns the reply for its extension.
    pub fn deny_pairing(&mut self, id: PairingId) -> Option<Outgoing> {
        let (connection, request) = self.pending(id)?;
        self.browser.pairings.pop_front();
        let message = self
            .browser
            .sessions
            .get(&connection)
            .map(|session| session.deny_pairing(&request))?;
        Some(Outgoing {
            connection,
            message,
        })
    }

    /// The pending request `id`, if it is the one put to the user now.
    fn pending(&self, id: PairingId) -> Option<(ConnectionId, PairingRequest)> {
        let (pending, connection, request) = self.browser.pairings.front()?;
        (*pending == id).then(|| (*connection, request.clone()))
    }

    /// Messages for extensions that came about without a request to answer, such as when a
    /// Vault locks. Send them on whenever the Workspace changes.
    pub fn take_browser_messages(&mut self) -> Vec<Outgoing> {
        std::mem::take(&mut self.browser.unsolicited)
    }

    /// Answers the pending Pairing, Access and login requests that involve a Vault about to
    /// lock, as KeePassXC closes its dialogs on locking: the Vault is locked. The one-time
    /// Allows given for its Entries end too.
    pub(crate) fn cut_off_browser_requests(&mut self, vault: VaultId) {
        self.end_one_time_allows(vault);
        let browser = &mut self.browser;
        let pairings = take_where(&mut browser.pairings, |request| request.vault == vault);
        let accesses = take_where(&mut browser.accesses, |request| {
            request.undecided.iter().any(|&(of, _)| of == vault)
        });
        let mut logins = std::mem::take(&mut browser.logins);
        // Matched against every open Vault, not just the readable ones: the Vault being cut off
        // is marked as waiting to lock before this runs, and its logins must still be found.
        let logins_cut_off = take_where(&mut logins, |request| {
            Self::vaults_paired_for_login(self.vaults.iter(), request).contains(&vault)
        });
        self.browser.logins = logins;
        let cut_off = pairings
            .into_iter()
            .map(|(connection, request)| (connection, request.request))
            .chain(
                accesses
                    .into_iter()
                    .map(|(c, request)| (c, request.request)),
            )
            .chain(
                logins_cut_off
                    .into_iter()
                    .map(|(c, request)| (c, request.request)),
            );
        for (connection, request) in cut_off {
            if let Some(session) = self.browser.sessions.get(&connection) {
                let message = session.error(&request, ProtocolError::DatabaseNotOpened);
                self.browser.unsolicited.push(Outgoing {
                    connection,
                    message,
                });
            }
        }
    }

    /// Takes back from every extension the Entries of `vault` it was given by a one-time Allow,
    /// which lasts only until the Vault locks. Those allowed by a remembered decision or the
    /// Vault's Default access policy are kept: the Vault keeps those decisions.
    fn end_one_time_allows(&mut self, vault: VaultId) {
        // Found among every open Vault: the Vault is marked as waiting to lock before this runs.
        let open = self.vaults.iter().find(|open| open.id == vault);
        let still_allowed = |entry: EntryId, allowed: &Allowed| {
            open.and_then(|open| {
                let entry = open.vault.entry(entry)?;
                open.vault.access_decision(entry, &allowed.hosts())
            }) == Some(AccessDecision::Allow)
        };
        for session in self.browser.sessions.values_mut() {
            session
                .allowed
                .retain(|&(of, entry), allowed| of != vault || still_allowed(entry, allowed));
        }
    }

    /// Tells every extension a Vault locked, as KeePassXC does, so it forgets the Entries it
    /// was given. Vaults still unlocked are announced again, so it reconnects to them.
    pub(crate) fn announce_locked(&mut self) {
        self.broadcast("database-locked");
        if self.readable_vaults().next().is_some() {
            self.broadcast("database-unlocked");
        }
    }

    /// Tells every extension a Vault unlocked, as KeePassXC does.
    pub(crate) fn announce_unlocked(&mut self) {
        self.broadcast("database-unlocked");
    }

    fn broadcast(&mut self, action: &str) {
        let message = json!({ "action": action }).to_string();
        let browser = &mut self.browser;
        let mut connections: Vec<ConnectionId> = browser.sessions.keys().copied().collect();
        connections.sort_by_key(|connection| connection.0);
        browser
            .unsolicited
            .extend(connections.into_iter().map(|connection| Outgoing {
                connection,
                message: message.clone(),
            }));
    }

    /// Ends every session and turns every pending Pairing, Access and login request down, for
    /// browser integration turned off.
    pub(crate) fn end_browser_sessions(&mut self) -> Vec<Outgoing> {
        let browser = std::mem::take(&mut self.browser);
        let pairings = browser
            .pairings
            .into_iter()
            .map(|(_, connection, request)| (connection, request.request));
        let accesses = browser
            .accesses
            .into_iter()
            .map(|(_, connection, request)| (connection, request.request));
        let logins = browser
            .logins
            .into_iter()
            .map(|(_, connection, request)| (connection, request.request));
        pairings
            .chain(accesses)
            .chain(logins)
            .filter_map(|(connection, request)| {
                let session = browser.sessions.get(&connection)?;
                Some(Outgoing {
                    connection,
                    message: session.error(&request, ProtocolError::ActionCancelledOrDenied),
                })
            })
            .collect()
    }

    /// The Vault the browser deals with, as KeePassXC's active database: the focused Vault, or
    /// else the first open Vault paired with one of `connected_ids`, or else the first open.
    fn browser_vault(&self, connected_ids: &[String]) -> Option<VaultId> {
        let focused = self
            .view
            .vault()
            .filter(|&id| self.readable_vault(id).is_some());
        let paired = || {
            self.readable_vaults().find(|open| {
                open.vault
                    .pairings()
                    .iter()
                    .any(|pairing| connected_ids.contains(&pairing.name))
            })
        };
        focused
            .or_else(|| paired().map(|open| open.id))
            .or_else(|| self.readable_vaults().next().map(|open| open.id))
    }

    /// An open Vault paired with the extension known as `id` by `key`, preferring the Vault
    /// the browser deals with.
    fn paired_vault(&self, id: &str, key: &str, connected_ids: &[String]) -> Option<VaultId> {
        let paired = |vault: VaultId| {
            self.readable_vault(vault)
                .is_some_and(|open| open.vault.is_paired_with(id, key))
        };
        self.browser_vault(connected_ids)
            .filter(|&vault| paired(vault))
            .or_else(|| {
                self.readable_vaults()
                    .map(|open| open.id)
                    .find(|&vault| paired(vault))
            })
    }

    /// The Vault's Pairings, each last used when its browser last asked this Workspace for
    /// anything, or else as the Vault recorded it.
    pub fn pairings(&self, vault: VaultId) -> Option<Vec<Pairing>> {
        let open = self.readable_vault(vault)?;
        let mut pairings = open.vault.pairings();
        for pairing in &mut pairings {
            let used = self
                .browser
                .used
                .get(&(vault, pairing.name.clone()))
                .copied();
            pairing.last_used = pairing.last_used.max(used);
        }
        Some(pairings)
    }

    /// Records that the extension holding the Pairings `proven` asked for something, in the
    /// open Vaults that have them. It is no edit of the Vaults: their Vault files get it with
    /// the next save.
    fn note_pairings_used(&mut self, proven: &[(String, String)]) {
        let now = self.now();
        for open in self.vaults.iter_mut().filter(|open| !open.lock_requested) {
            for (name, key) in proven {
                if open.vault.is_paired_with(name, key) {
                    open.vault.note_pairing_used(name, now);
                    self.browser.used.insert((open.id, name.clone()), now);
                }
            }
        }
    }

    /// Stores a Pairing in a Vault: the extension known as `name` by `key` may ask it for
    /// credentials from now on.
    pub fn pair_browser(
        &mut self,
        vault: VaultId,
        name: &str,
        key: &str,
    ) -> Result<(), EditVaultError> {
        self.edit(vault, |vault, now| vault.add_pairing(name, key, now))
    }
}

/// Takes the requests `involved` picks out of a queue of requests waiting for the user, in
/// order, with the connections they came from.
fn take_where<Id, R>(
    queue: &mut VecDeque<(Id, ConnectionId, R)>,
    mut involved: impl FnMut(&R) -> bool,
) -> Vec<(ConnectionId, R)> {
    let (taken, kept): (VecDeque<_>, VecDeque<_>) = std::mem::take(queue)
        .into_iter()
        .partition(|(_, _, request)| involved(request));
    *queue = kept;
    taken
        .into_iter()
        .map(|(_, connection, request)| (connection, request))
        .collect()
}

fn browser_hash(workspace: &Workspace, vault: VaultId) -> String {
    workspace
        .vault(vault)
        .expect("chosen among open Vaults")
        .vault()
        .browser_hash()
}

fn success(nonce: [u8; NONCE_SIZE]) -> Map<String, Value> {
    let mut reply = Map::new();
    reply.insert("version".into(), KEEPASSXC_VERSION.into());
    reply.insert("success".into(), "true".into());
    reply.insert("nonce".into(), BASE64.encode(nonce).into());
    reply
}

fn error_reply(action: &str, request_id: Option<Value>, error: ProtocolError) -> String {
    let mut reply = Map::new();
    reply.insert("action".into(), action.into());
    reply.insert("errorCode".into(), (error as u8).to_string().into());
    reply.insert("error".into(), error.message().into());
    with_request_id(&mut reply, request_id);
    Value::Object(reply).to_string()
}

/// Echoes the request's `requestID`, which the extension matches replies by, if it sent one.
fn with_request_id(reply: &mut Map<String, Value>, request_id: Option<Value>) {
    if let Some(id) = request_id {
        reply.insert("requestID".into(), id);
    }
}

/// The reply to a request keefast won't answer because browser integration is off.
pub(crate) fn not_running_reply(request: &str) -> String {
    let request: Map<String, Value> = serde_json::from_str(request).unwrap_or_default();
    error_reply(
        text(&request, "action"),
        request.get("requestID").cloned(),
        ProtocolError::NotRunning,
    )
}

fn text<'a>(object: &'a Map<String, Value>, key: &str) -> &'a str {
    object.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn decode<const N: usize>(text: &str) -> Option<[u8; N]> {
    BASE64.decode(text).ok()?.try_into().ok()
}

/// The nonce plus one, little-endian, as libsodium's `sodium_increment`: replies use the
/// request's nonce incremented.
fn increment(mut nonce: [u8; NONCE_SIZE]) -> [u8; NONCE_SIZE] {
    for byte in &mut nonce {
        let (next, carry) = byte.overflowing_add(1);
        *byte = next;
        if !carry {
            break;
        }
    }
    nonce
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nonces_increment_little_endian_with_carry() {
        let mut nonce = [0; NONCE_SIZE];
        nonce[0] = 0xff;
        nonce[1] = 0x01;
        let next = increment(nonce);
        assert_eq!(next[..3], [0x00, 0x02, 0x00]);

        let all = increment([0xff; NONCE_SIZE]);
        assert_eq!(all, [0; NONCE_SIZE]);
    }
}
