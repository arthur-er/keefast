//! Where keefast's window was, and how big, as the user last left it, and where to put it again
//! on the monitors connected now. Kept in the app config, so keefast reopens where it was rather
//! than at its default size in the middle of the screen.
//!
//! [`place_window`] is a pure function of what was saved and the monitors, so the cases a
//! desktop throws at it (a monitor unplugged, a smaller one, monitors left of or above the
//! primary one, monitors of different scale factors) are unit-tested without a window.

/// The window as the user last left it, while it was neither minimized nor maximized, and
/// whether it was maximized. The position is the window's outer top-left corner in physical
/// desktop pixels, as the OS places windows; the size is its content's, in logical pixels, so it
/// looks the same on a monitor of another scale factor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowGeometry {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
}

/// A connected monitor: the part of it windows may cover (its work area, without panels and
/// taskbars where the OS says so), in physical desktop pixels, and its scale factor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MonitorArea {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale: f64,
}

/// Where to put the window: its outer top-left corner and its content's size, all in physical
/// pixels of the monitor it lands on, and whether to maximize it there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowPlacement {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
}

/// Where to put a window saved as `saved` on the monitors connected now, the primary one first,
/// keeping it whole on one of them, and no smaller than `min_size` (logical pixels) unless the
/// monitor is. The window goes back on the monitor it overlaps most at that monitor's scale; if
/// it overlaps none, as when its monitor was unplugged, it is centred on the first. `None`
/// without monitors: the window keeps its default place.
pub fn place_window(
    saved: &WindowGeometry,
    monitors: &[MonitorArea],
    min_size: (u32, u32),
) -> Option<WindowPlacement> {
    let overlap = |monitor: &MonitorArea| {
        let (width, height) = physical_size(saved, monitor, min_size);
        overlap_area(
            (i64::from(saved.x), i64::from(saved.y), width, height),
            monitor,
        )
    };
    let best = monitors
        .iter()
        .map(|monitor| (monitor, overlap(monitor)))
        .filter(|&(_, area)| area > 0)
        // The first of equals, so the primary monitor wins a tie.
        .fold(
            None::<(&MonitorArea, i64)>,
            |best, (monitor, area)| match best {
                Some((_, most)) if most >= area => best,
                _ => Some((monitor, area)),
            },
        );
    let (monitor, overlaps) = match best {
        Some((monitor, _)) => (monitor, true),
        None => (monitors.first()?, false),
    };
    let (width, height) = physical_size(saved, monitor, min_size);
    let (x, y) = if overlaps {
        (
            clamp_into(i64::from(saved.x), width, monitor.x, monitor.width),
            clamp_into(i64::from(saved.y), height, monitor.y, monitor.height),
        )
    } else {
        (
            centred(width, monitor.x, monitor.width),
            centred(height, monitor.y, monitor.height),
        )
    };
    Some(WindowPlacement {
        x,
        y,
        width: u32::try_from(width).unwrap_or(monitor.width),
        height: u32::try_from(height).unwrap_or(monitor.height),
        maximized: saved.maximized,
    })
}

/// The saved size in `monitor`'s physical pixels: at least `min_size`, at most the monitor.
fn physical_size(
    saved: &WindowGeometry,
    monitor: &MonitorArea,
    min_size: (u32, u32),
) -> (i64, i64) {
    let scale = if monitor.scale.is_finite() && monitor.scale > 0.0 {
        monitor.scale
    } else {
        1.0
    };
    let fit = |logical: u32, min: u32, room: u32| {
        let physical = (f64::from(logical.max(min)) * scale).round() as i64;
        physical.clamp(1, i64::from(room).max(1))
    };
    (
        fit(saved.width, min_size.0, monitor.width),
        fit(saved.height, min_size.1, monitor.height),
    )
}

fn overlap_area((x, y, width, height): (i64, i64, i64, i64), monitor: &MonitorArea) -> i64 {
    let (mx, my) = (i64::from(monitor.x), i64::from(monitor.y));
    let across = (x + width).min(mx + i64::from(monitor.width)) - x.max(mx);
    let down = (y + height).min(my + i64::from(monitor.height)) - y.max(my);
    across.max(0) * down.max(0)
}

/// `start` moved as little as it takes for `length` from it to fit in the monitor's span.
fn clamp_into(start: i64, length: i64, from: i32, span: u32) -> i32 {
    let from = i64::from(from);
    let last = from + i64::from(span) - length;
    let clamped = start.clamp(from, last.max(from));
    i32::try_from(clamped).unwrap_or(from as i32)
}

fn centred(length: i64, from: i32, span: u32) -> i32 {
    let start = i64::from(from) + (i64::from(span) - length).max(0) / 2;
    i32::try_from(start).unwrap_or(from)
}
