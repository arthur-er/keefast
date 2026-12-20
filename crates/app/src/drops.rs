//! Files dragged from the desktop onto keefast's window.
//!
//! Tauri takes the OS's drops itself (its drag-and-drop handler is on, as on Windows the
//! webview's own would otherwise get none), so the web UI never sees what a dropped file holds.
//! It is told where the files are over the window and, once they are dropped, their names and
//! where they landed, with the drop's number. The part of the UI under that point decides what the
//! drop is for, such as an Entry's attachments or a TOTP QR code, and hands the number to the
//! command that reads the files. A drop on no such part is the window's, handed to
//! `open_dropped_files` to open a Vault file, Key file or Plugin package (`crate::dropped`): only
//! then does the UI get a path, as it does from a file picker. Each drop is taken once, by the
//! first command that asks for it, so files dropped on one place can't also be used by another,
//! such as being opened as a Vault file. Only the latest drop can be taken.

use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::{DragDropEvent, Manager, Window, WindowEvent};
use tauri_specta::Event;

use crate::error::{ApiError, ApiResult, ErrorKind};

/// This module's events, as `specta_builder()` registers them for the web UI through
/// `collect_all_events!`: a new event is listed here.
macro_rules! events {
    ($($chain:tt)*) => {
        crate::events::collect_all_events!(@listed [
            FilesDragged,
            FilesDropped,
        ] $($chain)*)
    };
}
pub(crate) use events;

/// Where files are over the window, in CSS pixels from its top left corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct DropPoint {
    pub x: i32,
    pub y: i32,
}

/// Files are being dragged over the window, at `at`; `None` once they leave it or are dropped.
#[derive(Debug, Clone, Serialize, Deserialize, Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct FilesDragged {
    pub at: Option<DropPoint>,
}

/// Files were dropped on the window at `at`. `names` are their file names, without the folders
/// they are in; `drop` is the number to read them by, once.
#[derive(Debug, Clone, Serialize, Deserialize, Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct FilesDropped {
    pub drop: u32,
    pub at: DropPoint,
    pub names: Vec<String>,
}

/// The latest drop, until a command takes it.
#[derive(Debug, Default)]
pub struct Drops {
    latest: Mutex<Latest>,
}

#[derive(Debug, Default)]
struct Latest {
    number: u32,
    paths: Option<Vec<PathBuf>>,
}

impl Drops {
    /// Remembers dropped files in place of any drop not taken, and returns their number.
    pub fn dropped(&self, paths: Vec<PathBuf>) -> u32 {
        let mut latest = self.latest.lock().unwrap_or_else(PoisonError::into_inner);
        latest.number = latest.number.wrapping_add(1);
        latest.paths = Some(paths);
        latest.number
    }

    /// The files of drop `number`, if it is the latest and nothing took it yet.
    pub fn take(&self, number: u32) -> ApiResult<Vec<PathBuf>> {
        let mut latest = self.latest.lock().unwrap_or_else(PoisonError::into_inner);
        if latest.number != number {
            return Err(gone());
        }
        latest.paths.take().ok_or_else(gone)
    }
}

fn gone() -> ApiError {
    ApiError::new(
        ErrorKind::NotFound,
        "Those files were dropped already: drop them again.",
    )
}

/// Passes the window's drag-and-drop events on to the web UI, keeping the dropped files' paths
/// here.
pub fn on_window_event(window: &Window, event: &WindowEvent) {
    let WindowEvent::DragDrop(event) = event else {
        return;
    };
    let Some(drops) = window.try_state::<Drops>() else {
        return;
    };
    let scale = window.scale_factor().unwrap_or(1.0);
    let point = |position: &tauri::PhysicalPosition<f64>| {
        let logical = position.to_logical::<f64>(scale);
        DropPoint {
            x: logical.x.round() as i32,
            y: logical.y.round() as i32,
        }
    };
    let _ = match event {
        DragDropEvent::Enter { position, .. } | DragDropEvent::Over { position } => FilesDragged {
            at: Some(point(position)),
        }
        .emit(window),
        DragDropEvent::Leave => FilesDragged { at: None }.emit(window),
        DragDropEvent::Drop { paths, position } => {
            let names = paths
                .iter()
                .map(|path| {
                    path.file_name()
                        .unwrap_or(path.as_os_str())
                        .to_string_lossy()
                        .into_owned()
                })
                .collect();
            let drop = drops.dropped(paths.clone());
            let _ = FilesDragged { at: None }.emit(window);
            FilesDropped {
                drop,
                at: point(position),
                names,
            }
            .emit(window)
        }
        _ => Ok(()),
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drop_is_taken_once() {
        let drops = Drops::default();
        let drop = drops.dropped(vec![PathBuf::from("/home/ada/qr.png")]);

        assert_eq!(
            drops.take(drop).unwrap(),
            [PathBuf::from("/home/ada/qr.png")]
        );
        assert_eq!(drops.take(drop).unwrap_err().kind, ErrorKind::NotFound);
    }

    #[test]
    fn only_the_latest_drop_can_be_taken() {
        let drops = Drops::default();
        let first = drops.dropped(vec![PathBuf::from("/home/ada/first.png")]);
        let second = drops.dropped(vec![PathBuf::from("/home/ada/second.png")]);

        assert_eq!(drops.take(first).unwrap_err().kind, ErrorKind::NotFound);
        assert_eq!(
            drops.take(second).unwrap(),
            [PathBuf::from("/home/ada/second.png")]
        );
    }
}
