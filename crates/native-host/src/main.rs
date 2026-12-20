//! `keefast-native-host`: the browser starts it for the Companion extension, with the
//! extension's origin (Chromium) or ID (Firefox) among its arguments, and talks to it over stdio.

use std::io;
use std::process::ExitCode;

use interprocess::local_socket::traits::Stream as _;
use keefast_native_host::{ipc, relay};

fn main() -> ExitCode {
    // Once keefast goes away, the relay returns while its thread reading stdin is still blocked
    // there, and returning from `main` exits the process, which ends that thread on every
    // platform: the browser then sees the host disconnect at once. Nothing closes or cancels
    // the read, which Windows would block on and no platform offers portably.
    let result = relay::run(io::stdin(), io::stdout(), || {
        // The browser hears only that keefast isn't running. Where it isn't simply that, the
        // browser's log says why.
        let path = ipc::socket_path().inspect_err(report)?;
        let stream = ipc::connect(&path).inspect_err(|error| {
            if error.kind() == io::ErrorKind::PermissionDenied {
                report(error);
            }
        })?;
        Ok(stream.split())
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            report(&error);
            ExitCode::FAILURE
        }
    }
}

fn report(error: &io::Error) {
    eprintln!("keefast-native-host: {error}");
}
