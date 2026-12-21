//! Global shortcuts on Wayland, through the desktop portal's `org.freedesktop.portal.GlobalShortcuts`
//! over the session bus (#212). keefast asks for its shortcuts in a session, suggesting keys;
//! the desktop decides which keys they get, often in a dialog, and says when one is pressed.
//!
//! Spoken over zbus, which keefast already uses (`tray.rs`, the Workspace's `os_lock`), rather
//! than through a portal library and the async runtime it brings: the portal is three calls and
//! a few signals. Its calls answer through a Request object's `Response` signal, which is
//! listened for before the call, at the path the portal will use.
//!
//! Nothing is asked of the portal while every Global shortcut is off: keefast connects, says who
//! it is and listens only once the user turns one on.
//!
//! The portal can't take back one shortcut of a session, so each change closes the session and
//! binds every Global shortcut that is on again in a new one. The desktop remembers the keys it
//! gave each one by its id, so binding again asks the user nothing new. When the desktop ends the
//! session, or its portal stops, the shortcuts say they need binding again.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;

use keefast_plugins::Combo;
use keefast_workspace::GlobalShortcut;
use zbus::blocking::fdo::DBusProxy;
use zbus::blocking::{Connection, MessageIterator, Proxy};
use zbus::message::Type;
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};
use zbus::{MatchRule, Message};

use super::{Registrar, Registration, by_id, id, portal_trigger, title};

const DESKTOP: &str = "org.freedesktop.portal.Desktop";
const DESKTOP_PATH: &str = "/org/freedesktop/portal/desktop";
const GLOBAL_SHORTCUTS: &str = "org.freedesktop.portal.GlobalShortcuts";
const REQUEST: &str = "org.freedesktop.portal.Request";
const SESSION: &str = "org.freedesktop.portal.Session";
const BUS: &str = "org.freedesktop.DBus";
/// Where an app that isn't sandboxed tells the portal who it is (xdg-desktop-portal 1.19 and
/// later), so the desktop keeps the keys it gave under keefast's name.
const REGISTRY: &str = "org.freedesktop.host.portal.Registry";
/// keefast's app id as the portal reads it: the name of its desktop file
/// (`packaging/linux/keefast.desktop`), which the portal looks up as `<id>.desktop`.
const APP_ID: &str = "keefast";

/// Why a shortcut has no keys after the desktop ended keefast's session.
const SESSION_CLOSED: &str = "Your desktop ended keefast's global shortcuts: turn this off and on \
     again to bind it again.";
/// Why a shortcut has no keys after the desktop's portal stopped, or was restarted.
const PORTAL_STOPPED: &str =
    "Your desktop's portal stopped: turn this off and on again to bind it again.";

/// What the portal tells keefast.
pub enum PortalEvent {
    /// What the desktop made of each shortcut bound: the keys it gave, or why none.
    Bound(Vec<(GlobalShortcut, Registration)>),
    /// The user pressed the keys of a Global shortcut, in any app. `activation` is the token
    /// that lets keefast's window come to the front on Wayland (xdg-activation), if the desktop
    /// gave one.
    Pressed {
        shortcut: GlobalShortcut,
        activation: Option<String>,
    },
}

type OnEvent = Arc<dyn Fn(PortalEvent) + Send + Sync>;

/// Whether the desktop portal serves GlobalShortcuts on the session bus.
pub fn available() -> bool {
    let version = || -> zbus::Result<u32> {
        let connection = Connection::session()?;
        Proxy::new(&connection, DESKTOP, DESKTOP_PATH, GLOBAL_SHORTCUTS)?.get_property("version")
    };
    version().is_ok_and(|version| version >= 1)
}

/// Registers Global shortcuts with the desktop portal: collects what is wanted, and binds it all
/// on a thread of its own when committed, as binding may wait on the user in a dialog.
pub struct PortalRegistrar {
    wanted: BTreeMap<GlobalShortcut, Combo>,
    on_event: OnEvent,
    /// Sends what is wanted to the thread that binds it: `None` until a Global shortcut is on.
    binder: Option<Sender<BTreeMap<GlobalShortcut, Combo>>>,
}

impl PortalRegistrar {
    /// Asks nothing of the portal yet: that waits until a Global shortcut is on.
    pub fn new(on_event: impl Fn(PortalEvent) + Send + Sync + 'static) -> Self {
        Self {
            wanted: BTreeMap::new(),
            on_event: Arc::new(on_event),
            binder: None,
        }
    }

    /// Connects to the portal, listens for the shortcuts being pressed and for the desktop
    /// changing them, and starts the thread that binds them.
    fn start(&self) -> zbus::Result<Sender<BTreeMap<GlobalShortcut, Combo>>> {
        let connection = Connection::session()?;
        let bus = DBusProxy::new(&connection)?;
        let session = Arc::new(Mutex::new(Session::default()));
        listen(
            &connection,
            &bus,
            Arc::clone(&session),
            Arc::clone(&self.on_event),
        )?;
        let (binder, wanted) = mpsc::channel();
        let portal = Portal {
            connection,
            bus,
            session,
            tokens: AtomicU32::new(0),
        };
        let on_event = Arc::clone(&self.on_event);
        thread::Builder::new()
            .name("global-shortcuts".into())
            .spawn(move || portal.bind_each(&wanted, &on_event))
            .map_err(|error| zbus::Error::Failure(error.to_string()))?;
        Ok(binder)
    }
}

impl Registrar for PortalRegistrar {
    fn register(
        &mut self,
        shortcut: GlobalShortcut,
        combo: &Combo,
    ) -> Result<Registration, String> {
        self.wanted.insert(shortcut, combo.clone());
        Ok(Registration::Pending)
    }

    fn unregister(&mut self, shortcut: GlobalShortcut, _: &Combo) {
        self.wanted.remove(&shortcut);
    }

    fn commit(&mut self) -> Result<(), String> {
        if self.binder.is_none() {
            if self.wanted.is_empty() {
                return Ok(());
            }
            let binder = self.start().map_err(|error| {
                format!("keefast couldn't reach your desktop's portal: {error}")
            })?;
            self.binder = Some(binder);
        }
        if let Some(binder) = &self.binder {
            let _ = binder.send(self.wanted.clone());
        }
        Ok(())
    }
}

/// keefast's session with the portal, while it has one, and the shortcuts bound in it.
#[derive(Default)]
struct Session {
    path: Option<OwnedObjectPath>,
    bound: Vec<GlobalShortcut>,
}

type SharedSession = Arc<Mutex<Session>>;

fn lock(session: &SharedSession) -> MutexGuard<'_, Session> {
    session.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The shortcuts of the session at `path`, if it is keefast's, which it no longer has: each
/// with why it has no keys now.
fn lost(session: &SharedSession, path: Option<&ObjectPath<'_>>, why: &str) -> Option<PortalEvent> {
    let mut session = lock(session);
    let ours = session.path.as_ref()?;
    if path.is_some_and(|path| *path != **ours) {
        return None;
    }
    session.path = None;
    let bound = std::mem::take(&mut session.bound);
    Some(PortalEvent::Bound(
        bound
            .into_iter()
            .map(|shortcut| (shortcut, Registration::Failed(why.to_owned())))
            .collect(),
    ))
}

/// keefast's connection to the portal, and its session while it has one.
struct Portal {
    connection: Connection,
    bus: DBusProxy<'static>,
    session: SharedSession,
    tokens: AtomicU32,
}

/// Why the portal didn't do what keefast asked.
enum Refused {
    /// The user cancelled the desktop's dialog.
    Cancelled,
    /// The portal stopped while keefast waited on it.
    Stopped,
    Failed(String),
}

impl From<zbus::Error> for Refused {
    fn from(error: zbus::Error) -> Self {
        Self::Failed(error.to_string())
    }
}

impl From<zbus::fdo::Error> for Refused {
    fn from(error: zbus::fdo::Error) -> Self {
        Self::Failed(error.to_string())
    }
}

impl From<zbus::zvariant::Error> for Refused {
    fn from(error: zbus::zvariant::Error) -> Self {
        Self::Failed(error.to_string())
    }
}

type Results = HashMap<String, OwnedValue>;

impl Portal {
    /// Binds each set of shortcuts wanted, skipping to the latest when several wait.
    fn bind_each(&self, wanted: &Receiver<BTreeMap<GlobalShortcut, Combo>>, on_event: &OnEvent) {
        while let Ok(mut next) = wanted.recv() {
            while let Ok(later) = wanted.try_recv() {
                next = later;
            }
            self.close();
            if next.is_empty() {
                continue;
            }
            let bound = match self.bind(&next) {
                Ok(bound) => bound,
                Err(refused) => {
                    let why = match refused {
                        Refused::Cancelled => "You cancelled your desktop's dialog.".to_owned(),
                        Refused::Stopped => PORTAL_STOPPED.to_owned(),
                        Refused::Failed(error) => format!("Your desktop refused it: {error}"),
                    };
                    next.keys()
                        .map(|&shortcut| (shortcut, Registration::Failed(why.clone())))
                        .collect()
                }
            };
            on_event(PortalEvent::Bound(bound));
        }
    }

    /// Ends the session, which takes back its shortcuts.
    fn close(&self) {
        let path = std::mem::take(&mut *lock(&self.session)).path;
        if let Some(path) = path {
            let _ = self
                .connection
                .call_method(Some(DESKTOP), &path, Some(SESSION), "Close", &());
        }
    }

    /// Tells the portal who keefast is. Before any other call to the portal, or it is ignored:
    /// so again before each session, in case the portal was restarted. Older portals don't have
    /// it, and one that knows keefast already refuses it: either way, the call goes on.
    fn register(&self) {
        let _ = self.connection.call_method(
            Some(DESKTOP),
            DESKTOP_PATH,
            Some(REGISTRY),
            "Register",
            &(APP_ID, HashMap::<&str, Value>::new()),
        );
    }

    /// Binds `wanted` in a new session: what the desktop gave each one.
    fn bind(
        &self,
        wanted: &BTreeMap<GlobalShortcut, Combo>,
    ) -> Result<Vec<(GlobalShortcut, Registration)>, Refused> {
        self.register();
        let session_token = self.token();
        let created = self.request("CreateSession", |token| {
            let options = HashMap::from([
                ("handle_token", Value::from(token)),
                ("session_handle_token", Value::from(session_token.as_str())),
            ]);
            self.connection.call_method(
                Some(DESKTOP),
                DESKTOP_PATH,
                Some(GLOBAL_SHORTCUTS),
                "CreateSession",
                &(options,),
            )
        })?;
        let path = created
            .get("session_handle")
            .and_then(object_path)
            .ok_or_else(|| Refused::Failed("no session".to_owned()))?;
        *lock(&self.session) = Session {
            path: Some(path.clone()),
            bound: wanted.keys().copied().collect(),
        };

        let shortcuts: Vec<(&str, HashMap<&str, Value>)> = wanted
            .iter()
            .map(|(&shortcut, combo)| {
                let mut properties = HashMap::from([("description", Value::from(title(shortcut)))]);
                if let Some(trigger) = portal_trigger(combo) {
                    properties.insert("preferred_trigger", Value::from(trigger));
                }
                (id(shortcut), properties)
            })
            .collect();
        let bound = self.request("BindShortcuts", |token| {
            let options = HashMap::from([("handle_token", Value::from(token))]);
            self.connection.call_method(
                Some(DESKTOP),
                DESKTOP_PATH,
                Some(GLOBAL_SHORTCUTS),
                "BindShortcuts",
                &(&path, &shortcuts, "", options),
            )
        })?;
        let given = bound
            .get("shortcuts")
            .and_then(|shortcuts| shortcuts.try_clone().ok())
            .and_then(|shortcuts| Vec::try_from(shortcuts).ok())
            .map(triggers)
            .unwrap_or_default();
        Ok(wanted
            .keys()
            .map(|&shortcut| {
                let trigger = given.get(&shortcut).cloned().flatten();
                (shortcut, registration(trigger))
            })
            .collect())
    }

    fn token(&self) -> String {
        format!("keefast{}", self.tokens.fetch_add(1, Ordering::SeqCst))
    }

    /// Makes a call that answers through a Request, and waits for its answer: `call` gets the
    /// handle token to pass. The answer may wait on the user in a dialog, for as long as they
    /// take; waiting ends without one if the portal stops.
    fn request(
        &self,
        method: &str,
        call: impl FnOnce(&str) -> zbus::Result<Message>,
    ) -> Result<Results, Refused> {
        let token = self.token();
        let sender = self
            .connection
            .unique_name()
            .ok_or_else(|| Refused::Failed("not on the bus".to_owned()))?
            .trim_start_matches(':')
            .replace('.', "_");
        let path = format!("{DESKTOP_PATH}/request/{sender}/{token}");
        let response = signal(DESKTOP, REQUEST, "Response")?.path(path)?.build();
        // Every message to keefast from now, among them the portal stopping, which `listen`
        // asked the bus for.
        let messages = MessageIterator::from(&self.connection);
        self.bus.add_match_rule(response.clone())?;
        let answer = call(&token)
            .map_err(Refused::from)
            .and_then(|_| answer(messages, &response, method));
        let _ = self.bus.remove_match_rule(response);
        answer
    }
}

/// The answer to a Request: the first message `response` matches, or the portal stopping.
fn answer(
    messages: MessageIterator,
    response: &MatchRule<'_>,
    method: &str,
) -> Result<Results, Refused> {
    for message in messages.flatten() {
        if portal_stopped(&message) {
            return Err(Refused::Stopped);
        }
        if !response.matches(&message).unwrap_or(false) {
            continue;
        }
        let (code, results): (u32, Results) = message.body().deserialize()?;
        return match code {
            0 => Ok(results),
            1 => Err(Refused::Cancelled),
            _ => Err(Refused::Failed(format!("{method} failed"))),
        };
    }
    Err(Refused::Failed(format!("{method} wasn't answered")))
}

/// A rule for signal `member` of `interface` from `sender`.
fn signal(
    sender: &'static str,
    interface: &'static str,
    member: &'static str,
) -> zbus::Result<zbus::match_rule::Builder<'static>> {
    MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(sender)?
        .interface(interface)?
        .member(member)
}

/// Whether `message` says the desktop portal stopped, or was replaced: its sessions and
/// requests are gone with it.
fn portal_stopped(message: &Message) -> bool {
    let header = message.header();
    if header.interface().map(|name| name.as_str()) != Some(BUS)
        || header.member().map(|name| name.as_str()) != Some("NameOwnerChanged")
    {
        return false;
    }
    message
        .body()
        .deserialize::<(String, String, String)>()
        .is_ok_and(|(name, _, _)| name == DESKTOP)
}

/// A session handle, which portals give as a string or as an object path.
fn object_path(value: &OwnedValue) -> Option<OwnedObjectPath> {
    match &**value {
        Value::Str(path) => ObjectPath::try_from(path.as_str()).ok().map(Into::into),
        Value::ObjectPath(path) => Some(path.clone().into()),
        _ => None,
    }
}

/// A shortcut as a portal reports it: its id and its properties.
type Bound = (String, Results);

/// Where a shortcut stands with the keys the desktop gave it, as it describes them, if any.
fn registration(trigger: Option<String>) -> Registration {
    match trigger {
        Some(trigger) => Registration::ByDesktop(trigger),
        None => Registration::Failed(
            "Your desktop gave it no keys: set them in its keyboard settings.".to_owned(),
        ),
    }
}

/// The shortcuts a portal reports, `a(sa{sv})`: by Global shortcut, the keys the desktop gave it
/// as it describes them, if any.
fn triggers(shortcuts: Vec<Bound>) -> BTreeMap<GlobalShortcut, Option<String>> {
    shortcuts
        .into_iter()
        .filter_map(|(shortcut, properties)| {
            let trigger = string(&properties, "trigger_description");
            Some((by_id(&shortcut)?, trigger))
        })
        .collect()
}

/// The string `key` of a portal's options, unless missing or empty.
fn string(options: &Results, key: &str) -> Option<String> {
    let value = options.get(key)?.try_clone().ok()?;
    String::try_from(value)
        .ok()
        .filter(|value| !value.is_empty())
}

/// What the portal's `Activated(o session, s shortcut, t timestamp, a{sv} options)` says: the
/// Global shortcut pressed in session `session`, with the token that lets keefast's window come
/// to the front, if the desktop gave one (GlobalShortcuts version 2).
fn activated(
    (session, shortcut, _, options): (OwnedObjectPath, String, u64, Results),
) -> Option<(OwnedObjectPath, PortalEvent)> {
    let shortcut = by_id(&shortcut)?;
    let activation = string(&options, "activation_token");
    Some((
        session,
        PortalEvent::Pressed {
            shortcut,
            activation,
        },
    ))
}

/// Listens, on a thread of its own, for the user pressing keefast's shortcuts, for the desktop
/// changing their keys or ending keefast's session, and for the portal stopping.
fn listen(
    connection: &Connection,
    bus: &DBusProxy<'_>,
    session: SharedSession,
    on_event: OnEvent,
) -> zbus::Result<()> {
    let rules = [
        signal(DESKTOP, GLOBAL_SHORTCUTS, "Activated")?
            .path(DESKTOP_PATH)?
            .build(),
        signal(DESKTOP, GLOBAL_SHORTCUTS, "ShortcutsChanged")?
            .path(DESKTOP_PATH)?
            .build(),
        signal(DESKTOP, SESSION, "Closed")?.build(),
        signal(BUS, BUS, "NameOwnerChanged")?
            .arg(0, DESKTOP)?
            .build(),
    ];
    let messages = MessageIterator::from(connection);
    for rule in &rules {
        bus.add_match_rule(rule.clone())?;
    }
    let ours = {
        let session = Arc::clone(&session);
        move |path: &OwnedObjectPath| lock(&session).path.as_ref() == Some(path)
    };
    thread::Builder::new()
        .name("global-shortcut-signals".into())
        .spawn(move || {
            for message in messages.flatten() {
                if portal_stopped(&message) {
                    if let Some(lost) = lost(&session, None, PORTAL_STOPPED) {
                        on_event(lost);
                    }
                    continue;
                }
                let header = message.header();
                let signal = (
                    header.interface().map(|name| name.as_str()),
                    header.member().map(|name| name.as_str()),
                );
                let body = message.body();
                match signal {
                    (Some(GLOBAL_SHORTCUTS), Some("Activated")) => {
                        if let Some((path, pressed)) = body.deserialize().ok().and_then(activated)
                            && ours(&path)
                        {
                            on_event(pressed);
                        }
                    }
                    (Some(GLOBAL_SHORTCUTS), Some("ShortcutsChanged")) => {
                        let Ok((path, shortcuts)) =
                            body.deserialize::<(OwnedObjectPath, Vec<Bound>)>()
                        else {
                            continue;
                        };
                        if !ours(&path) {
                            continue;
                        }
                        let bound = triggers(shortcuts)
                            .into_iter()
                            .map(|(shortcut, trigger)| (shortcut, registration(trigger)))
                            .collect();
                        on_event(PortalEvent::Bound(bound));
                    }
                    (Some(SESSION), Some("Closed")) => {
                        if let Some(lost) = lost(&session, header.path(), SESSION_CLOSED) {
                            on_event(lost);
                        }
                    }
                    _ => {}
                }
            }
        })
        .map_err(|error| zbus::Error::Failure(error.to_string()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(path: &str) -> OwnedObjectPath {
        ObjectPath::try_from(path).unwrap().into()
    }

    fn options(entries: &[(&str, &str)]) -> Results {
        entries
            .iter()
            .map(|&(key, value)| ((*key).to_owned(), Value::from(value).try_into().unwrap()))
            .collect()
    }

    #[test]
    fn nothing_is_asked_of_the_portal_while_every_global_shortcut_is_off() {
        let mut portal = PortalRegistrar::new(|_| unreachable!("nothing is bound"));

        assert_eq!(portal.commit(), Ok(()));

        assert!(portal.binder.is_none(), "connected to the portal");
    }

    #[test]
    fn a_press_brings_the_desktops_activation_token() {
        let session = path("/org/freedesktop/portal/desktop/session/1_42/keefast0");
        let pressed = activated((
            session.clone(),
            "showHide".to_owned(),
            1,
            options(&[("activation_token", "token-from-the-compositor")]),
        ));
        let Some((
            from,
            PortalEvent::Pressed {
                shortcut,
                activation,
            },
        )) = pressed
        else {
            panic!("not a press of a Global shortcut");
        };
        assert_eq!(from, session);
        assert_eq!(shortcut, GlobalShortcut::ShowHide);
        assert_eq!(activation.as_deref(), Some("token-from-the-compositor"));

        // GlobalShortcuts version 1 gives none.
        let Some((_, PortalEvent::Pressed { activation, .. })) =
            activated((session.clone(), "lockAll".to_owned(), 1, Results::new()))
        else {
            panic!("not a press of a Global shortcut");
        };
        assert_eq!(activation, None);

        // Not one of keefast's.
        assert!(activated((session, "other".to_owned(), 1, Results::new())).is_none());
    }

    #[test]
    fn the_keys_the_desktop_gave_are_read_by_shortcut() {
        let given = triggers(vec![
            (
                "showHide".to_owned(),
                options(&[("trigger_description", "Ctrl+Alt+K")]),
            ),
            (
                "lockAll".to_owned(),
                options(&[("trigger_description", "")]),
            ),
            (
                "other".to_owned(),
                options(&[("trigger_description", "F1")]),
            ),
        ]);
        assert_eq!(
            given,
            BTreeMap::from([
                (GlobalShortcut::ShowHide, Some("Ctrl+Alt+K".to_owned())),
                (GlobalShortcut::LockAll, None),
            ])
        );
        assert_eq!(
            registration(None),
            Registration::Failed(
                "Your desktop gave it no keys: set them in its keyboard settings.".to_owned()
            )
        );
    }

    #[test]
    fn a_session_the_desktop_ends_says_its_shortcuts_need_binding_again() {
        let ours = path("/org/freedesktop/portal/desktop/session/1_42/keefast0");
        let session: SharedSession = Arc::new(Mutex::new(Session {
            path: Some(ours.clone()),
            bound: vec![GlobalShortcut::ShowHide, GlobalShortcut::LockAll],
        }));

        // Another session's end is none of keefast's business.
        let other = ObjectPath::try_from("/org/freedesktop/portal/desktop/session/1_7/s").unwrap();
        assert!(lost(&session, Some(&other), SESSION_CLOSED).is_none());

        let Some(PortalEvent::Bound(bound)) = lost(&session, Some(&ours), SESSION_CLOSED) else {
            panic!("keefast's session ended unnoticed");
        };
        let failed = Registration::Failed(SESSION_CLOSED.to_owned());
        assert_eq!(
            bound,
            [
                (GlobalShortcut::ShowHide, failed.clone()),
                (GlobalShortcut::LockAll, failed)
            ]
        );
        // Said once: keefast has no session any more.
        assert!(lost(&session, None, PORTAL_STOPPED).is_none());
    }
}
