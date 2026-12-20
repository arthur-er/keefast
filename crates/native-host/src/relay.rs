//! Relaying between the browser and the app.

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Map, Value};

use crate::ipc::{read_frame, write_frame};

/// The KeePassXC-Browser error code for "timeout or cannot connect".
pub const NOT_RUNNING_CODE: &str = "5";
pub const NOT_RUNNING_MESSAGE: &str = "keefast is not running, or its browser integration is off";

/// What the relay waits on: the browser's next message, or the app going away.
enum Event {
    /// What reading the browser's next message gave: none once the browser closed its end.
    Browser(io::Result<Option<Vec<u8>>>),
    AppGone,
}

/// The browser's requests the app has yet to answer, by `requestID`, each with the "not
/// running" error it gets if the app goes away first.
type Unanswered = Arc<Mutex<HashMap<String, Vec<u8>>>>;

/// A connection to the app: what it says, and where to send what the browser says.
struct App<W> {
    to_app: W,
    open: Arc<AtomicBool>,
    unanswered: Unanswered,
}

impl<W: Write> App<W> {
    /// Sends the app the browser's `message`. False if the app has gone.
    fn send(&mut self, message: &[u8]) -> bool {
        if !self.open.load(Ordering::Acquire) {
            return false;
        }
        // Noted before it is sent, so the app's answer can't come before it is noted.
        let id = request_id(message);
        if let Some(id) = &id {
            let reply = not_running_reply(message);
            self.unanswered.lock().unwrap().insert(id.clone(), reply);
        }
        let sent = write_frame(&mut self.to_app, message).is_ok();
        if !sent && let Some(id) = id {
            self.unanswered.lock().unwrap().remove(&id);
        }
        sent
    }
}

/// Relays messages from the browser to the app, and the app's messages back, until the browser
/// closes `browser_in` or the app goes away. The app is connected to when the first message
/// arrives. If it can't be reached, has gone, or has said it isn't serving the browser, the
/// relay ends: the browser sees the host disconnect at once, and the extension starts a new host
/// to reconnect, with a new key exchange, rather than keep asking an app that isn't there. The
/// request that found the app gone, and each still waiting on it, is answered with the
/// protocol's "not running" error first.
///
/// Once connected, the browser is read on a thread of its own, which can't be woken from a
/// blocking read: when the relay ends because the app went, that thread is left reading until
/// the process exits.
pub fn run<R, W>(
    mut browser_in: impl Read + Send + 'static,
    browser_out: impl Write + Send + 'static,
    connect: impl FnOnce() -> io::Result<(R, W)>,
) -> io::Result<()>
where
    R: Read + Send + 'static,
    W: Write,
{
    let browser_out = Arc::new(Mutex::new(browser_out));
    let Some(mut message) = read_frame(&mut browser_in)? else {
        return Ok(());
    };
    let Ok((from_app, to_app)) = connect() else {
        return write_frame(
            &mut *browser_out.lock().unwrap(),
            &not_running_reply(&message),
        );
    };
    let (events, heard) = mpsc::channel();
    let unanswered = Unanswered::default();
    let mut app = App {
        to_app,
        open: relay_replies(
            from_app,
            Arc::clone(&browser_out),
            Arc::clone(&unanswered),
            events.clone(),
        ),
        unanswered,
    };
    read_browser(browser_in, events);
    // The browser's requests that found the app gone, to answer with "not running".
    let mut asked = Vec::new();
    loop {
        if !app.send(&message) {
            // The thread relaying the app's replies may still be writing the app's last one to
            // the browser, as when the app said "not running" just before. Nothing more is
            // written until it has finished, so no two frames interleave and the process doesn't
            // exit halfway through one.
            asked.push(message);
            asked.extend(asked_until_app_gone(&heard));
            break;
        }
        message = match heard.recv() {
            Ok(Event::Browser(read)) => match read? {
                Some(message) => message,
                None => return Ok(()),
            },
            Ok(Event::AppGone) | Err(_) => break,
        };
    }
    // The app has gone, and its replies have all been relayed. What the browser asked it and
    // still waits on, and what the browser has asked since, is answered before the host ends.
    let mut browser_out = browser_out.lock().unwrap();
    for reply in app.unanswered.lock().unwrap().values() {
        write_frame(&mut *browser_out, reply)?;
    }
    for message in asked.into_iter().chain(asked_since(&heard)) {
        write_frame(&mut *browser_out, &not_running_reply(&message))?;
    }
    Ok(())
}

/// Reads the browser's messages on a thread of its own, until it closes its end.
fn read_browser(mut browser_in: impl Read + Send + 'static, events: Sender<Event>) {
    thread::spawn(move || {
        loop {
            let read = read_frame(&mut browser_in);
            let more = matches!(read, Ok(Some(_)));
            if events.send(Event::Browser(read)).is_err() || !more {
                break;
            }
        }
    });
}

/// How long the relay waits for the app's last reply to reach the browser once a request found
/// the app gone. The reply thread ends as soon as it has written it, or reads the app's end of
/// the connection closed: this only bounds an app that stops reading but keeps its end open.
const APP_GONE_WAIT: Duration = Duration::from_secs(5);

/// The browser's messages read until the thread relaying the app's replies has ended.
fn asked_until_app_gone(heard: &Receiver<Event>) -> Vec<Vec<u8>> {
    let deadline = Instant::now() + APP_GONE_WAIT;
    let mut asked = Vec::new();
    while let Ok(event) = heard.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        match event {
            Event::AppGone => break,
            Event::Browser(Ok(Some(message))) => asked.push(message),
            Event::Browser(_) => {}
        }
    }
    asked
}

/// The browser's messages already read but not yet relayed.
fn asked_since(heard: &Receiver<Event>) -> impl Iterator<Item = Vec<u8>> + '_ {
    heard.try_iter().filter_map(|event| match event {
        Event::Browser(Ok(message)) => message,
        Event::Browser(Err(_)) | Event::AppGone => None,
    })
}

/// Copies the app's messages to the browser on a thread of its own. The flag turns false, and
/// `events` hears, when the app goes away.
fn relay_replies(
    mut from_app: impl Read + Send + 'static,
    browser_out: Arc<Mutex<impl Write + Send + 'static>>,
    unanswered: Unanswered,
    events: Sender<Event>,
) -> Arc<AtomicBool> {
    let open = Arc::new(AtomicBool::new(true));
    let flag = Arc::clone(&open);
    thread::spawn(move || {
        while let Ok(Some(message)) = read_frame(&mut from_app) {
            // The app answers "not running" while its browser integration is off: treat it as
            // gone, so the host ends and the extension reconnects later. It is marked gone
            // before the browser hears, so no next request reaches it.
            let gone = is_not_running(&message);
            if gone {
                flag.store(false, Ordering::Release);
            }
            if let Some(id) = request_id(&message) {
                unanswered.lock().unwrap().remove(&id);
            }
            if write_frame(&mut *browser_out.lock().unwrap(), &message).is_err() || gone {
                break;
            }
        }
        flag.store(false, Ordering::Release);
        // The relay may have ended already.
        let _ = events.send(Event::AppGone);
    });
    open
}

fn is_not_running(reply: &[u8]) -> bool {
    serde_json::from_slice::<Map<String, Value>>(reply)
        .is_ok_and(|reply| reply.get("errorCode").and_then(Value::as_str) == Some(NOT_RUNNING_CODE))
}

/// The `requestID` a message carries, which a reply echoes, as its JSON text.
fn request_id(message: &[u8]) -> Option<String> {
    let message: Map<String, Value> = serde_json::from_slice(message).ok()?;
    message.get("requestID").map(Value::to_string)
}

/// The protocol's error reply to `request`, for when the app can't be reached.
pub fn not_running_reply(request: &[u8]) -> Vec<u8> {
    let request: Map<String, Value> = serde_json::from_slice(request).unwrap_or_default();
    let mut reply = Map::new();
    reply.insert(
        "action".into(),
        request.get("action").cloned().unwrap_or_default(),
    );
    reply.insert("errorCode".into(), NOT_RUNNING_CODE.into());
    reply.insert("error".into(), NOT_RUNNING_MESSAGE.into());
    if let Some(id) = request.get("requestID") {
        reply.insert("requestID".into(), id.clone());
    }
    serde_json::to_vec(&reply).expect("JSON values serialise")
}
