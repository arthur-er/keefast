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

use keefast_workspace::{MonitorArea, WindowGeometry, Workspace, place_window};
use tauri::{
    AppHandle, Manager, PhysicalPosition, PhysicalSize, Runtime, WebviewWindow,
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
}

/// Follows the main window's moves and resizes.
pub fn on_window_event(window: &Window, event: &WindowEvent) {
    if window.label() == MAIN_WINDOW
        && matches!(event, WindowEvent::Moved(_) | WindowEvent::Resized(_))
    {
        follow(window);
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

#[cfg(test)]
mod tests {
    use super::*;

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
