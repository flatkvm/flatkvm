//! `flatkvm run --losos <app>`: the app in a machine made from `LosOS`'s
//! own Flatpak machine, beside the Debian template's mode.
//!
//! The machine is a copy of the machine Flatpak runs in: a disposable disk
//! on top of its disk, a private disk for the app, and a vsock address
//! libvirt picks. It is started as a machine nobody defined, so it ends
//! with the app, and its windows reach the desktop the way every machine's
//! do, through the guest's waypipe and derisk's vsock gate.

mod agent;
mod disks;
mod error;
mod recipe;
mod run;
mod template;
mod xml;

pub use error::{Error, Result};
pub use run::Run;

/// The one thing this mode does.
pub struct Losos;

impl Losos {
    /// Runs `app` in its machine and returns the process's exit code: 0
    /// when the app ended well.
    pub fn run(app: &str) -> i32 {
        match Run::new(app).and_then(Run::execute) {
            Ok(()) => 0,
            Err(error) => {
                eprintln!("flatkvm: {error}");
                1
            }
        }
    }
}
