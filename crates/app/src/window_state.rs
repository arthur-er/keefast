//! keefast's window between runs: put back where the user left it, on the monitors connected
//! now, rather than at 1280 by 800 in the middle of the screen. Where it is placed is
//! `keefast_workspace::place_window`, a pure function with its own tests; this module only reads
//! the window and the monitors, and moves the window.
//!
//! The window's place is followed from its move and resize events, so that a maximized window
//! still knows the size to go back to, and written to the app config when the window hides to
//! the Tray and when keefast exits. Writing it is a config change like any other: it never asks
//! to quit, nor holds quitting up (`quitting.rs`).

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use keefast_workspace::{MonitorArea, WindowGeometry, Workspace, place_window};
use tauri::{
    AppHandle, Manager, PhysicalPosition, PhysicalSize, Runtime, UserAttentionType, WebviewWindow,
    Window, WindowEvent,
};

use crate::app::MAIN_WINDOW;
use crate::core::AppCore;

/// keefast's smallest window, in logical pixels, as `tauri.conf.json` has it.
const MIN_SIZE: (u32, u32) = (880, 680);

/// What keefast knows of its window between events.
#[derive(Debug, Default)]
pub struct WindowTracker {
    state: Mutex<Tracked>,
}

#[derive(Debug, Default)]
struct Tracked {
    /// The window's place the last time it was neither minimized nor maximized.
    normal: Option<WindowGeometry>,
    maximized: bool,
    /// When the window last lost the focus: a click on the Tray icon takes it.
    lost_focus_at: Option<Instant>,
}

impl WindowTracker {
    fn state(&self) -> std::sync::MutexGuard<'_, Tracked> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The window's place to keep: the size it goes back to, and whether it is maximized.
    pub fn geometry(&self) -> Option<WindowGeometry> {
        let state = self.state();
        state.normal.map(|normal| WindowGeometry {
            maximized: state.maximized,
            ..normal
        })
    }

    /// When the window last lost the focus, if it did.
    pub fn lost_focus_at(&self) -> Option<Instant> {
        self.state().lost_focus_at
    }
}

/// Follows the main window's moves, resizes and focus.
pub fn on_window_event(window: &Window, event: &WindowEvent) {
    if window.label() != MAIN_WINDOW {
        return;
    }
    match event {
        WindowEvent::Moved(_) | WindowEvent::Resized(_) => follow(window),
        WindowEvent::Focused(false) => {
            if let Some(tracker) = window.try_state::<WindowTracker>() {
                tracker.state().lost_focus_at = Some(Instant::now());
            }
        }
        _ => {}
    }
}

/// Reads the window's place into the tracker, unless it is minimized or hidden, when what it
/// reports is not where the user left it.
fn follow<R: Runtime>(window: &Window<R>) {
    let Some(tracker) = window.try_state::<WindowTracker>() else {
        return;
    };
    let shown = window.is_visible().unwrap_or(false) && !window.is_minimized().unwrap_or(false);
    if !shown {
        return;
    }
    let maximized = window.is_maximized().unwrap_or(false);
    let mut state = tracker.state();
    state.maximized = maximized;
    if maximized {
        return;
    }
    let (Ok(position), Ok(size), Ok(scale)) = (
        window.outer_position(),
        window.inner_size(),
        window.scale_factor(),
    ) else {
        return;
    };
    let logical = size.to_logical::<f64>(scale);
    state.normal = Some(WindowGeometry {
        x: position.x,
        y: position.y,
        width: logical.width.round() as u32,
        height: logical.height.round() as u32,
        maximized: false,
    });
}

/// Writes the window's place to the app config, as it is now: when it hides to the Tray, and
/// when keefast exits.
pub fn save(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(MAIN_WINDOW) {
        follow(&window.as_ref().window());
    }
    let (Some(tracker), Some(core)) = (
        app.try_state::<WindowTracker>(),
        app.try_state::<Arc<AppCore>>(),
    ) else {
        return;
    };
    if let Some(geometry) = tracker.geometry() {
        core.update_quietly(|workspace| workspace.set_window_geometry(geometry));
    }
}

/// Puts the window, still hidden, where the user left it, if the app config says, clamped to
/// the monitors connected now. Without a saved place it keeps `tauri.conf.json`'s.
pub fn restore(window: &WebviewWindow, core: &AppCore) {
    let Some(saved) = core.read(Workspace::window_geometry) else {
        return;
    };
    let primary = window.primary_monitor().ok().flatten();
    let mut monitors: Vec<MonitorArea> = primary.iter().map(monitor_area).collect();
    for monitor in window.available_monitors().unwrap_or_default() {
        let area = monitor_area(&monitor);
        if !monitors.contains(&area) {
            monitors.push(area);
        }
    }
    let Some(placement) = place_window(&saved, &monitors, MIN_SIZE) else {
        return;
    };
    let _ = window.set_size(PhysicalSize::new(placement.width, placement.height));
    let _ = window.set_position(PhysicalPosition::new(placement.x, placement.y));
    if placement.maximized {
        let _ = window.maximize();
    }
    // The tracker starts from what was saved, so a window shown maximized and never restored
    // still keeps its size to go back to.
    if let Some(tracker) = window.try_state::<WindowTracker>() {
        let mut state = tracker.state();
        state.normal = Some(WindowGeometry {
            maximized: false,
            ..saved
        });
        state.maximized = saved.maximized;
    }
}

fn monitor_area(monitor: &tauri::Monitor) -> MonitorArea {
    let area = monitor.work_area();
    MonitorArea {
        x: area.position.x,
        y: area.position.y,
        width: area.size.width,
        height: area.size.height,
        scale: monitor.scale_factor(),
    }
}

/// What raising the window takes, so [`raise`] is tested without a window.
pub trait Raise {
    fn is_focused(&self) -> bool;
    fn unminimize(&self);
    fn show(&self);
    fn set_focus(&self);
    fn request_attention(&self);
}

impl<R: Runtime> Raise for WebviewWindow<R> {
    fn is_focused(&self) -> bool {
        WebviewWindow::is_focused(self).unwrap_or(false)
    }

    fn unminimize(&self) {
        let _ = WebviewWindow::unminimize(self);
    }

    fn show(&self) {
        let _ = WebviewWindow::show(self);
    }

    fn set_focus(&self) {
        let _ = WebviewWindow::set_focus(self);
    }

    fn request_attention(&self) {
        let _ = self.request_user_attention(Some(UserAttentionType::Informational));
    }
}

/// Whether the window is raised for the user or for a prompt they didn't ask for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Raised {
    /// The user asked for the window: the Tray, a second launch.
    ByUser,
    /// Something waits for the user's answer, asked while they were elsewhere: a browser's
    /// request, an Agent's prompt, unsaved changes when quitting.
    ForPrompt,
}

/// Shows the window, out of the Tray or the taskbar, and focuses it. For a prompt, it also asks
/// the OS for the user's attention (a flashing taskbar button, an urgent window), as focus
/// stealing prevention (Wayland, Windows) may keep it from coming to the front, which would leave
/// the prompt waiting where nobody sees it. The request carries nothing but keefast's window.
pub fn raise(window: &impl Raise, raised: Raised) {
    let had_focus = window.is_focused();
    window.unminimize();
    window.show();
    window.set_focus();
    if raised == Raised::ForPrompt && !had_focus {
        window.request_attention();
    }
}

/// What a left click on the Tray icon does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayClick {
    Show,
    Hide,
}

/// How long after losing the focus the window still counts as the one the user was in: clicking
/// the Tray icon takes the focus from it on its way.
const FOCUS_GRACE: Duration = Duration::from_millis(400);

/// A left click on the Tray icon hides a window the user is in, and shows it otherwise: hidden,
/// minimized, or behind other windows.
pub fn tray_click(
    visible: bool,
    minimized: bool,
    focused: bool,
    lost_focus: Option<Duration>,
) -> TrayClick {
    let in_it = focused || lost_focus.is_some_and(|ago| ago <= FOCUS_GRACE);
    if visible && !minimized && in_it {
        TrayClick::Hide
    } else {
        TrayClick::Show
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    #[derive(Default)]
    struct FakeWindow {
        focused: bool,
        calls: RefCell<Vec<&'static str>>,
    }

    impl Raise for FakeWindow {
        fn is_focused(&self) -> bool {
            self.focused
        }
        fn unminimize(&self) {
            self.calls.borrow_mut().push("unminimize");
        }
        fn show(&self) {
            self.calls.borrow_mut().push("show");
        }
        fn set_focus(&self) {
            self.calls.borrow_mut().push("focus");
        }
        fn request_attention(&self) {
            self.calls.borrow_mut().push("attention");
        }
    }

    #[test]
    fn a_prompt_asks_the_os_for_the_users_attention_as_well_as_the_focus() {
        let window = FakeWindow::default();

        raise(&window, Raised::ForPrompt);

        assert_eq!(
            *window.calls.borrow(),
            ["unminimize", "show", "focus", "attention"]
        );
    }

    #[test]
    fn showing_the_window_the_user_asked_for_asks_for_no_attention() {
        let window = FakeWindow::default();

        raise(&window, Raised::ByUser);

        assert_eq!(*window.calls.borrow(), ["unminimize", "show", "focus"]);
    }

    #[test]
    fn a_prompt_in_the_window_the_user_is_in_asks_for_no_attention() {
        let window = FakeWindow {
            focused: true,
            ..FakeWindow::default()
        };

        raise(&window, Raised::ForPrompt);

        assert!(!window.calls.borrow().contains(&"attention"));
    }

    #[test]
    fn a_tray_click_hides_the_window_the_user_is_in() {
        assert_eq!(tray_click(true, false, true, None), TrayClick::Hide);
        // The click itself took the focus a moment ago.
        let moment = Some(Duration::from_millis(50));
        assert_eq!(tray_click(true, false, false, moment), TrayClick::Hide);
    }

    #[test]
    fn a_tray_click_shows_a_hidden_minimized_or_buried_window() {
        assert_eq!(tray_click(false, false, false, None), TrayClick::Show);
        assert_eq!(tray_click(true, true, false, None), TrayClick::Show);
        let long_ago = Some(Duration::from_secs(30));
        assert_eq!(tray_click(true, false, false, long_ago), TrayClick::Show);
    }

    #[test]
    fn the_tracker_keeps_the_size_to_go_back_to_while_maximized() {
        let tracker = WindowTracker::default();
        {
            let mut state = tracker.state();
            state.normal = Some(WindowGeometry {
                x: 10,
                y: 20,
                width: 1000,
                height: 700,
                maximized: false,
            });
            state.maximized = true;
        }

        let kept = tracker.geometry().unwrap();

        assert!(kept.maximized);
        assert_eq!((kept.width, kept.height), (1000, 700));
    }
}
