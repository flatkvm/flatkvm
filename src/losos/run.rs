//! `flatkvm run`: make the machine, start the app in it, stop the machine.

use std::{
    thread::sleep,
    time::{Duration, Instant},
};

use derisk_libvirt::{Connection, Domain, Start};

use crate::accel::Accel;

use super::{
    agent::{Agent, Ended},
    disks::Disks,
    error::{Error, Result},
    recipe::{PRIVATE_SERIAL, Recipe},
    template::Template,
};

/// How long a machine may take to boot far enough for its agent to answer
/// on KVM; emulation gets several times as long.
const BOOT_WAIT: Duration = Duration::from_mins(5);

/// How long a machine is given to power off before it is switched off.
const POWER_OFF_WAIT: Duration = Duration::from_secs(20);

/// How often the machine is asked how it is.
const LOOK: Duration = Duration::from_millis(500);

/// Where the guest template has what runs an app on the desktop.
const GUEST_RUN: &str = "/run/current-system/sw/bin/losos-guest-run";

/// One app, run.
pub struct Run {
    app: String,
}

impl Run {
    /// A run of this Flatpak app, whose ID is what Flatpak spells one as:
    /// letters, digits, dots, dashes and underscores. It ends up in a
    /// machine's name and a file's, so nothing else gets through.
    ///
    /// # Errors
    /// When `app` is not a Flatpak app ID.
    pub fn new(app: &str) -> Result<Run> {
        let fine = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_');
        if app.is_empty() || app.len() > 100 || !app.chars().all(fine) || app.starts_with('.') {
            return Err(Error::Usage(format!("{app:?} is not a Flatpak app ID")));
        }
        Ok(Run {
            app: app.to_owned(),
        })
    }

    /// Does it, and returns when the app has ended and its machine is gone.
    ///
    /// # Errors
    /// When libvirt, the template, the disks or the app's run fail.
    pub fn execute(self) -> Result<()> {
        let connection = Connection::open(false)?;
        let template = Template::find(&connection)?;
        let name = format!("flatkvm-{}-{}", self.app, std::process::id());
        let disks = Disks::prepare(&self.app, &template.disk)?;
        let accel = Accel::detect();
        let xml = Recipe {
            name: &name,
            root: &disks.root,
            private: &disks.private,
            accel,
        }
        .cook(&template.xml)?;
        // Closing the connection, or this process dying, destroys it.
        let domain = connection.domain_create_xml(&xml, Start::AUTODESTROY)?;
        let outcome = self.in_machine(&connection, &domain, accel);
        Run::power_off(&connection, &domain);
        drop(disks);
        outcome
    }

    /// Waits for the machine to be ready, runs the app and waits for it.
    fn in_machine(&self, connection: &Connection, domain: &Domain, accel: Accel) -> Result<()> {
        let agent = Agent { connection, domain };
        let started = Instant::now();
        while !agent.ready()? {
            if started.elapsed() > BOOT_WAIT * accel.patience() {
                return Err(Error::Agent("the machine's agent never answered".into()));
            }
            sleep(LOOK);
        }
        let private = format!("/dev/disk/by-id/virtio-{PRIVATE_SERIAL}");
        let pid = agent.start(GUEST_RUN, &["--wait", "--private", &private, &self.app])?;
        loop {
            match agent.ended(pid)? {
                Some(Ended::Code(0)) => return Ok(()),
                Some(Ended::Code(code)) => {
                    return Err(Error::Agent(format!("{} exited with {code}", self.app)));
                }
                Some(Ended::Signal(signal)) => {
                    return Err(Error::Agent(format!(
                        "{} was killed by signal {signal}",
                        self.app
                    )));
                }
                None => sleep(LOOK),
            }
        }
    }

    /// Presses the power button and, if nothing happens, pulls the plug.
    fn power_off(connection: &Connection, domain: &Domain) {
        if connection.domain_shutdown(domain).is_ok() {
            let asked = Instant::now();
            while asked.elapsed() < POWER_OFF_WAIT {
                if !connection.domain_is_active(domain).unwrap_or(false) {
                    return;
                }
                sleep(LOOK);
            }
        }
        connection.domain_destroy(domain).ok();
    }
}
