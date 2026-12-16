//! Where keefast's window goes back to: what the app config keeps of it, and how a saved window
//! is placed on the monitors connected now, whole on one of them.

mod support;

use std::sync::Arc;

use keefast_workspace::{
    AppConfig, ConfigStore, FileConfigStore, MonitorArea, WindowGeometry, WindowPlacement,
    Workspace, place_window,
};
use support::{FakeConfigStore, FakeStorage};

/// keefast's smallest window, as `tauri.conf.json` has it.
const MIN: (u32, u32) = (880, 680);

fn monitor(x: i32, y: i32, width: u32, height: u32, scale: f64) -> MonitorArea {
    MonitorArea {
        x,
        y,
        width,
        height,
        scale,
    }
}

fn saved(x: i32, y: i32, width: u32, height: u32) -> WindowGeometry {
    WindowGeometry {
        x,
        y,
        width,
        height,
        maximized: false,
    }
}

fn at(x: i32, y: i32, width: u32, height: u32) -> WindowPlacement {
    WindowPlacement {
        x,
        y,
        width,
        height,
        maximized: false,
    }
}

const PRIMARY: MonitorArea = MonitorArea {
    x: 0,
    y: 0,
    width: 1920,
    height: 1080,
    scale: 1.0,
};

#[test]
fn a_window_goes_back_where_it_was_when_its_monitor_is_still_there() {
    let placed = place_window(&saved(100, 80, 1000, 700), &[PRIMARY], MIN);

    assert_eq!(placed, Some(at(100, 80, 1000, 700)));
}

#[test]
fn a_window_whose_monitor_was_unplugged_is_centred_on_the_primary_monitor() {
    // It was on a second monitor right of the primary one, now gone.
    let placed = place_window(&saved(2100, 200, 1280, 800), &[PRIMARY], MIN);

    assert_eq!(placed, Some(at(320, 140, 1280, 800)));
}

#[test]
fn a_window_on_a_second_monitor_goes_back_to_it() {
    let right = monitor(1920, 0, 2560, 1440, 1.0);

    let placed = place_window(&saved(2100, 200, 1280, 800), &[PRIMARY, right], MIN);

    assert_eq!(placed, Some(at(2100, 200, 1280, 800)));
}

#[test]
fn a_window_larger_than_its_monitor_shrinks_to_fit_it() {
    let small = monitor(0, 0, 1366, 768, 1.0);

    let placed = place_window(&saved(40, 30, 1800, 1000), &[small], MIN);

    assert_eq!(placed, Some(at(0, 0, 1366, 768)));
}

#[test]
fn a_window_partly_off_its_monitor_is_moved_back_onto_it() {
    let placed = place_window(&saved(1500, 900, 1000, 700), &[PRIMARY], MIN);

    assert_eq!(placed, Some(at(920, 380, 1000, 700)));
}

#[test]
fn monitors_left_of_and_above_the_primary_one_have_negative_coordinates() {
    let left = monitor(-2560, -360, 2560, 1440, 1.0);

    let placed = place_window(&saved(-2000, -300, 1280, 800), &[PRIMARY, left], MIN);
    assert_eq!(placed, Some(at(-2000, -300, 1280, 800)));

    // Hanging off the left monitor's top-left corner, it is moved onto it.
    let placed = place_window(&saved(-2700, -500, 1280, 800), &[PRIMARY, left], MIN);
    assert_eq!(placed, Some(at(-2560, -360, 1280, 800)));
}

#[test]
fn the_size_is_kept_in_logical_pixels_across_monitors_of_different_scales() {
    let hidpi = monitor(1920, 0, 3840, 2160, 2.0);

    // On a 2x monitor, 1280 by 800 logical pixels are twice as many physical ones.
    let placed = place_window(&saved(2000, 100, 1280, 800), &[PRIMARY, hidpi], MIN);
    assert_eq!(placed, Some(at(2000, 100, 2560, 1600)));

    // The 2x monitor unplugged, the window keeps its logical size on the 1x one.
    let placed = place_window(&saved(2000, 100, 1280, 800), &[PRIMARY], MIN);
    assert_eq!(placed, Some(at(320, 140, 1280, 800)));
}

#[test]
fn a_window_goes_to_the_monitor_it_overlaps_most() {
    let right = monitor(1920, 0, 1920, 1080, 1.0);

    // Mostly on the right monitor, a little on the primary one.
    let placed = place_window(&saved(1800, 100, 1000, 700), &[PRIMARY, right], MIN);

    assert_eq!(placed, Some(at(1920, 100, 1000, 700)));
}

#[test]
fn a_window_is_never_smaller_than_keefasts_smallest() {
    let placed = place_window(&saved(10, 10, 300, 200), &[PRIMARY], MIN);

    assert_eq!(placed, Some(at(10, 10, 880, 680)));
}

#[test]
fn a_maximized_window_is_maximized_again() {
    let geometry = WindowGeometry {
        maximized: true,
        ..saved(100, 80, 1000, 700)
    };

    let placed = place_window(&geometry, &[PRIMARY], MIN).unwrap();

    assert!(placed.maximized);
    assert_eq!((placed.x, placed.y), (100, 80));
}

#[test]
fn without_monitors_the_window_keeps_its_default_place() {
    assert_eq!(place_window(&saved(100, 80, 1000, 700), &[], MIN), None);
}

fn load(text: &str) -> AppConfig {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, text).unwrap();
    FileConfigStore::new(path).load().unwrap()
}

#[test]
fn a_config_from_before_has_no_window_and_opens_it_at_its_default_place() {
    let config = load("autosave = true\nclose_to_tray = true\n");

    assert_eq!(config.window, None);
    assert!(config.autosave);
}

#[test]
fn the_window_is_kept_in_the_config_file() {
    let dir = tempfile::tempdir().unwrap();
    let store = FileConfigStore::new(dir.path().join("config.toml"));
    let geometry = WindowGeometry {
        maximized: true,
        ..saved(-1200, 40, 1400, 900)
    };
    let config = AppConfig {
        window: Some(geometry),
        ..AppConfig::default()
    };

    store.save(&config).unwrap();

    assert_eq!(store.load().unwrap().window, Some(geometry));
    let text = std::fs::read_to_string(store.path()).unwrap();
    assert!(text.contains("[window]"), "{text}");
}

#[test]
fn a_window_table_this_version_cant_read_does_not_fail_the_file() {
    let config = load("autosave = true\n[window]\nx = \"left\"\n");
    assert_eq!(config.window, None);
    assert!(config.autosave);

    assert_eq!(
        load("[window]\nx = 0\ny = 0\nwidth = 0\nheight = 0\n").window,
        None
    );
}

#[test]
fn the_workspace_remembers_the_window_once_it_moves() {
    let store = Arc::new(FakeConfigStore::default());
    let mut workspace = Workspace::new(Arc::new(FakeStorage::default())).with_config(store.clone());
    assert_eq!(workspace.window_geometry(), None);

    workspace.set_window_geometry(saved(10, 20, 1000, 700));

    assert_eq!(workspace.window_geometry(), Some(saved(10, 20, 1000, 700)));
    assert_eq!(
        store.saved().unwrap().window,
        Some(saved(10, 20, 1000, 700))
    );
}
