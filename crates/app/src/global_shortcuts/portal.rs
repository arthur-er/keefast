//! Global shortcuts on Wayland, through the desktop portal's `org.freedesktop.portal.GlobalShortcuts`
//! over the session bus (#212). keefast asks for its shortcuts in a session, suggesting keys;
//! the desktop decides which keys they get, often in a dialog, and says when one is pressed.
//!
//! Spoken over zbus, which keefast already uses (`tray.rs`, the Workspace's `os_lock`), rather
//! than through a portal library and the async runtime it brings: the portal is three calls and
//! two signals. Its calls answer through a Request object's `Response` signal, which is
//! listened for before the call, at the path the portal will use.
//!
//! The portal can't take back one shortcut of a session, so each change closes the session and
//! binds every Global shortcut that is on again in a new one. The desktop remembers the keys it
//! gave each one by its id, so binding again asks the user nothing new.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use keefast_plugins::Combo;
use keefast_workspace::GlobalShortcut;
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};

use super::{Registrar, Registration, by_id, id, portal_trigger, title};

const DESKTOP: &str = "org.freedesktop.portal.Desktop";
const DESKTOP_PATH: &str = "/org/freedesktop/portal/desktop";
const GLOBAL_SHORTCUTS: &str = "org.freedesktop.portal.GlobalShortcuts";
const REQUEST: &str = "org.freedesktop.portal.Request";
const SESSION: &str = "org.freedesktop.portal.Session";
/// Where an app that isn't sandboxed tells the portal who it is (xdg-desktop-portal 1.19 and
/// later), so the desktop keeps the keys it gave under keefast's name.
const REGISTRY: &str = "org.freedesktop.host.portal.Registry";
/// keefast's app id, as `tauri.conf.json` and its desktop file have it.
const APP_ID: &str = "io.github.arthur-er.keefast";

/// What the portal tells keefast.
pub enum PortalEvent {
    /// What the desktop made of each shortcut bound: the keys it gave, or why none.
    Bound(Vec<(GlobalShortcut, Registration)>),
    /// The user pressed the keys of a Global shortcut, in any app.
    Pressed(GlobalShortcut),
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
    binder: Sender<BTreeMap<GlobalShortcut, Combo>>,
}

impl PortalRegistrar {
    /// Connects to the portal, and listens for its answers and for the shortcuts being pressed.
    pub fn start(on_event: impl Fn(PortalEvent) + Send + Sync + 'static) -> zbus::Result<Self> {
        let connection = Connection::session()?;
        // Before any other call to the portal, or it is ignored. Older portals don't have it.
        let _ = connection.call_method(
            Some(DESKTOP),
            DESKTOP_PATH,
            Some(REGISTRY),
            "Register",
            &(APP_ID, HashMap::<&str, Value>::new()),
        );
        let on_event: OnEvent = Arc::new(on_event);
        let session = Arc::new(Mutex::new(None::<OwnedObjectPath>));
        listen(&connection, Arc::clone(&session), Arc::clone(&on_event))?;
        let (binder, wanted) = mpsc::channel();
        let portal = Portal {
            connection,
            session,
            tokens: AtomicU32::new(0),
        };
        thread::Builder::new()
            .name("global-shortcuts".into())
            .spawn(move || portal.bind_each(wanted, &on_event))
            .map_err(|error| zbus::Error::Failure(error.to_string()))?;
        Ok(Self {
            wanted: BTreeMap::new(),
            binder,
        })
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

    fn commit(&mut self) {
        let _ = self.binder.send(self.wanted.clone());
    }
}

/// keefast's connection to the portal, and its session while it has one.
struct Portal {
    connection: Connection,
    session: Arc<Mutex<Option<OwnedObjectPath>>>,
    tokens: AtomicU32,
}

/// Why the portal didn't do what keefast asked.
enum Refused {
    /// The user cancelled the desktop's dialog.
    Cancelled,
    Failed(String),
}

impl From<zbus::Error> for Refused {
    fn from(error: zbus::Error) -> Self {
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
    fn bind_each(&self, wanted: Receiver<BTreeMap<GlobalShortcut, Combo>>, on_event: &OnEvent) {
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
        let session = self
            .session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(session) = session {
            let _ =
                self.connection
                    .call_method(Some(DESKTOP), &session, Some(SESSION), "Close", &());
        }
    }

    /// Binds `wanted` in a new session: what the desktop gave each one.
    fn bind(
        &self,
        wanted: &BTreeMap<GlobalShortcut, Combo>,
    ) -> Result<Vec<(GlobalShortcut, Registration)>, Refused> {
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
        let session = created
            .get("session_handle")
            .and_then(object_path)
            .ok_or_else(|| Refused::Failed("no session".to_owned()))?;
        *self.session.lock().unwrap_or_else(PoisonError::into_inner) = Some(session.clone());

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
                &(&session, &shortcuts, "", options),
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
    /// handle token to pass.
    fn request(
        &self,
        method: &str,
        call: impl FnOnce(&str) -> zbus::Result<zbus::Message>,
    ) -> Result<Results, Refused> {
        let token = self.token();
        let sender = self
            .connection
            .unique_name()
            .ok_or_else(|| Refused::Failed("not on the bus".to_owned()))?
            .trim_start_matches(':')
            .replace('.', "_");
        let path = format!("{DESKTOP_PATH}/request/{sender}/{token}");
        let request = Proxy::new(&self.connection, DESKTOP, path.as_str(), REQUEST)?;
        let mut responses = request.receive_signal("Response")?;
        call(&token)?;
        let response = responses
            .next()
            .ok_or_else(|| Refused::Failed(format!("{method} wasn't answered")))?;
        let (code, results): (u32, Results) = response.body().deserialize()?;
        match code {
            0 => Ok(results),
            1 => Err(Refused::Cancelled),
            _ => Err(Refused::Failed(format!("{method} failed"))),
        }
    }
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
            let trigger = properties
                .get("trigger_description")
                .and_then(|trigger| String::try_from(trigger.try_clone().ok()?).ok())
                .filter(|trigger| !trigger.is_empty());
            Some((by_id(&shortcut)?, trigger))
        })
        .collect()
}

/// Listens, on a thread of its own, for the user pressing keefast's shortcuts and for the desktop
/// changing their keys, in keefast's session only.
fn listen(
    connection: &Connection,
    session: Arc<Mutex<Option<OwnedObjectPath>>>,
    on_event: OnEvent,
) -> zbus::Result<()> {
    let portal = Proxy::new(connection, DESKTOP, DESKTOP_PATH, GLOBAL_SHORTCUTS)?;
    let pressed = portal.receive_signal("Activated")?;
    let changed = portal.receive_signal("ShortcutsChanged")?;
    let ours = move |path: &OwnedObjectPath| {
        session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            == Some(path)
    };
    let ours_too = ours.clone();
    let on_change = Arc::clone(&on_event);
    thread::Builder::new()
        .name("global-shortcut-presses".into())
        .spawn(move || {
            for message in pressed {
                let body = message.body();
                let Ok((path, shortcut, _, _)) =
                    body.deserialize::<(OwnedObjectPath, String, u64, Results)>()
                else {
                    continue;
                };
                if let (true, Some(shortcut)) = (ours(&path), by_id(&shortcut)) {
                    on_event(PortalEvent::Pressed(shortcut));
                }
            }
        })
        .map_err(|error| zbus::Error::Failure(error.to_string()))?;
    thread::Builder::new()
        .name("global-shortcut-changes".into())
        .spawn(move || {
            for message in changed {
                let body = message.body();
                let Ok((path, shortcuts)) = body.deserialize::<(OwnedObjectPath, Vec<Bound>)>()
                else {
                    continue;
                };
                if !ours_too(&path) {
                    continue;
                }
                let bound = triggers(shortcuts)
                    .into_iter()
                    .map(|(shortcut, trigger)| (shortcut, registration(trigger)))
                    .collect();
                on_change(PortalEvent::Bound(bound));
            }
        })
        .map_err(|error| zbus::Error::Failure(error.to_string()))?;
    Ok(())
}
