//! The one thread that clears what keefast copied once its wait is over (ADR 0004). It sleeps
//! until the Workspace says the clipboard is due, and is woken to look again whenever that may
//! have changed: a newer copy, Clear now, a lock. The Workspace's Clock decides whether a copy is
//! due, so waking early is harmless, and tests wake the thread rather than wait for it.
//!
//! It replaces a sleeping thread per copy, which outlived newer copies and the app's own shutdown.

use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::thread::{self, JoinHandle};

use crate::core::AppCore;

#[derive(Default)]
pub struct ClipboardTimer {
    shared: Arc<Shared>,
    /// `None` until the first copy, and again once stopped.
    thread: Mutex<Option<JoinHandle<()>>>,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    /// Counts wakes, so the thread can tell whether it was woken while it looked.
    wakes: u64,
    /// The wakes the thread had seen when it last went to sleep.
    seen: u64,
    /// Set on shutdown: the thread ends, and nothing starts it again.
    stopped: bool,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wake(&self) {
        self.state().wakes += 1;
        self.changed.notify_all();
    }
}

impl ClipboardTimer {
    /// Makes the thread look again at when to clear, starting it on the first copy.
    pub fn start_or_wake(&self, core: &Arc<AppCore>) {
        let mut thread = self.thread.lock().unwrap_or_else(PoisonError::into_inner);
        if thread.is_none() && !self.shared.state().stopped {
            let core = Arc::downgrade(core);
            let shared = Arc::clone(&self.shared);
            let spawned = thread::Builder::new()
                .name("clipboard timer".to_owned())
                .spawn(move || run(&core, &shared));
            match spawned {
                Ok(handle) => *thread = Some(handle),
                Err(error) => eprintln!("keefast: can't start the clipboard timer: {error}"),
            }
        }
        self.shared.wake();
    }

    /// Makes the thread look again at when to clear, if it runs.
    pub fn wake(&self) {
        self.shared.wake();
    }

    /// Ends the thread, waiting for it, so it clears nothing after keefast shut down.
    pub fn stop(&self) {
        let thread = self
            .thread
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        self.shared.state().stopped = true;
        self.shared.changed.notify_all();
        // The thread itself may hold the app's last reference for a moment, and so be the one
        // dropping it: it can't wait for itself.
        if let Some(thread) = thread
            && thread.thread().id() != thread::current().id()
        {
            let _ = thread.join();
        }
    }

    /// Wakes the thread and waits until it has looked and gone back to sleep.
    #[cfg(test)]
    pub fn wake_and_settle(&self) {
        self.shared.wake();
        let state = self.shared.state();
        let (_state, waited) = self
            .shared
            .changed
            .wait_timeout_while(state, std::time::Duration::from_secs(5), |state| {
                !state.stopped && state.seen != state.wakes
            })
            .unwrap_or_else(PoisonError::into_inner);
        assert!(!waited.timed_out(), "the clipboard timer didn't settle");
    }

    #[cfg(test)]
    pub fn thread_id(&self) -> Option<thread::ThreadId> {
        let thread = self.thread.lock().unwrap_or_else(PoisonError::into_inner);
        thread.as_ref().map(|thread| thread.thread().id())
    }
}

impl Drop for ClipboardTimer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn run(core: &Weak<AppCore>, shared: &Shared) {
    loop {
        let wakes = shared.state().wakes;
        // Held only while looking, so the app can go away while this sleeps.
        let Some(wait) = core.upgrade().map(|core| core.clear_clipboard_if_due()) else {
            return;
        };
        let mut state = shared.state();
        if state.wakes == wakes {
            state.seen = wakes;
            shared.changed.notify_all();
            let asleep = |state: &mut State| !state.stopped && state.wakes == wakes;
            state = match wait {
                Some(wait) => {
                    shared
                        .changed
                        .wait_timeout_while(state, wait, asleep)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0
                }
                None => shared
                    .changed
                    .wait_while(state, asleep)
                    .unwrap_or_else(PoisonError::into_inner),
            };
        }
        if state.stopped {
            return;
        }
    }
}
