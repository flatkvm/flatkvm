//! flatkvm
//! Copyright (C) 2019  Sergio Lopez <slp@sinrega.org>
//!
//! This program is free software: you can redistribute it and/or modify
//! it under the terms of the GNU General Public License as published by
//! the Free Software Foundation, either version 3 of the License, or
//! (at your option) any later version.
//!
//! This program is distributed in the hope that it will be useful,
//! but WITHOUT ANY WARRANTY; without even the implied warranty of
//! MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
//! GNU General Public License for more details.
//!
//! You should have received a copy of the GNU General Public License
//! along with this program. If not, see <http://www.gnu.org/licenses/>.
//!
//! Launching and tearing down a per-app virtual machine through libvirt's
//! own protocol on the `LosOS` control plane (`qemu:///system`), spoken by
//! `derisk-libvirt`, the client derisk's Machines use. Nothing runs `virsh`,
//! nothing links `libvirt.so`, no QEMU child process is spawned and no QMP
//! socket is opened by this crate; libvirt owns the hypervisor process.
//!
//! The machine is never defined: libvirt knows it only while it runs, and
//! destroys it if this process dies.

use std::io;
use std::path::PathBuf;
use std::process::Command;

use derisk_libvirt::{Connection, Domain, Start};
use flatkvm_qemu::runner::QemuSharedDir;

mod xml;

pub use xml::domain_xml;

/// The flatkvm agent's virtio-serial port name, relayed by libvirt as a host
/// Unix socket. Unchanged from the QEMU `-device virtserialport` days so the
/// guest `flatkvm-agent` needs no change.
pub const AGENT_CHANNEL_NAME: &str = "org.flatkvm.port.0";

/// The `QEMU` guest-agent channel name `LosOS` and pm use.
pub const GUEST_AGENT_CHANNEL_NAME: &str = "org.qemu.guest_agent.0";

/// XML namespace pm uses in a machine's `<metadata>`; flatkvm shares the host.
pub const FLATKVM_XMLNS: &str = "https://losos-project.github.io/xmlns/flatkvm/1";

/// Which disk holds the app's data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DataDisk {
    /// The per-app disk that is kept between runs.
    Persistent,
    /// A disk made for this run and removed with the machine's work directory.
    Volatile,
}

impl From<bool> for DataDisk {
    fn from(volatile: bool) -> Self {
        if volatile {
            Self::Volatile
        } else {
            Self::Persistent
        }
    }
}

/// Everything needed to define one per-app machine.
pub struct MachineConfig {
    /// libvirt domain name; sanitized app-unique name.
    pub name: String,
    /// Original Flatpak app id.
    pub app: String,
    /// Read-only root filesystem template (qcow2/raw).
    pub template: PathBuf,
    /// Persistent per-app data disk (qcow2).
    pub app_disk: PathBuf,
    /// Transient working directory for the temporary root overlay and sockets.
    pub work_dir: PathBuf,
    pub vcpu_num: u32,
    pub ram_mb: u32,
    pub network: bool,
    pub audio: bool,
    pub virgl: bool,
    /// Whether the per-app data disk outlives the machine.
    pub data: DataDisk,
    /// Path the flatkvm agent channel Unix socket is bound to.
    pub agent_sock_path: PathBuf,
    /// Path the QEMU guest-agent channel Unix socket is bound to.
    pub guest_agent_sock_path: PathBuf,
    pub flatpak_uid: u32,
}

/// A machine created on libvirt; dropped state is torn down by the caller.
pub struct Machine {
    name: String,
    work_dir: PathBuf,
    /// The connection the machine was started on; closing it destroys the
    /// machine, so it lives as long as the machine does.
    connection: Connection,
    domain: Domain,
}

impl Machine {
    /// Start a transient per-app domain from generated XML and return it.
    ///
    /// # Errors
    ///
    /// Fails when the work directory or root overlay cannot be made, or when
    /// libvirt refuses the domain.
    pub fn start(config: &MachineConfig, shared_dirs: &[QemuSharedDir]) -> io::Result<Machine> {
        std::fs::create_dir_all(&config.work_dir)?;
        if let Some(parent) = config.agent_sock_path.parent() {
            std::fs::create_dir_all(parent)?;
        }

        let template = config.template.to_string_lossy().into_owned();
        let root_overlay = config.work_dir.join("root.qcow2");
        let _ = std::fs::remove_file(&root_overlay);
        run_checked(
            "qemu-img",
            &[
                "create",
                "-f",
                "qcow2",
                "-F",
                "qcow2",
                "-b",
                &template,
                &root_overlay.to_string_lossy(),
            ],
        )?;

        let xml = domain_xml(config, &root_overlay, shared_dirs);
        let connection = Connection::open(false).map_err(io::Error::other)?;
        let domain = connection
            .domain_create_xml(&xml, Start::AUTODESTROY)
            .map_err(io::Error::other)?;

        Ok(Machine {
            name: config.name.clone(),
            work_dir: config.work_dir.clone(),
            connection,
            domain,
        })
    }

    /// libvirt domain name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Ask libvirt to shut the guest down gracefully (ACPI), as QMP `system_powerdown` did.
    pub fn shutdown(&self) {
        let _ = self.connection.domain_shutdown(&self.domain);
    }

    /// Force-destroy the domain (QMP `quit` equivalent).
    pub fn destroy(&self) {
        let _ = self.connection.domain_destroy(&self.domain);
    }

    /// True once libvirt no longer has the domain running. A machine nobody
    /// defined is forgotten when it stops, so asking after it then fails,
    /// which is the same answer.
    pub fn has_exited(&self) -> bool {
        !self
            .connection
            .domain_is_active(&self.domain)
            .unwrap_or(false)
    }

    /// Remove transient artifacts for this machine's working directory.
    pub fn cleanup(&self) {
        let _ = std::fs::remove_dir_all(&self.work_dir);
    }
}

fn run_checked(program: &str, args: &[&str]) -> io::Result<()> {
    let status = Command::new(program).args(args).status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "{program} {args:?} exited with {status}"
        )))
    }
}

/// Flatpak app id with any branch/arch suffix (`app/branch`, `app//arch`)
/// stripped; app-id validation itself is done separately against Flatpak.
#[must_use]
pub fn sanitize_app_id(appname: &str) -> String {
    match appname.find('/') {
        Some(i) => appname[..i].to_string(),
        None => appname.to_string(),
    }
}

/// libvirt domain name for a per-app machine: `flatkvm-` + sanitized app id.
#[must_use]
pub fn domain_name(app: &str) -> String {
    let mut out = String::from("flatkvm-");
    for c in app.chars() {
        if c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-' {
            out.push(c);
        } else {
            out.push('-');
        }
    }
    out
}
