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
//! own protocol on the LosOS control plane (`qemu:///system`), spoken by
//! `derisk-libvirt`, the client derisk's Machines use. Nothing runs `virsh`,
//! nothing links `libvirt.so`, no QEMU child process is spawned and no QMP
//! socket is opened by this crate; libvirt owns the hypervisor process.
//!
//! The machine is never defined: libvirt knows it only while it runs, and
//! destroys it if this process dies.

use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

use derisk_libvirt::{Connection, Domain, Start};
use flatkvm_qemu::runner::QemuSharedDir;

use crate::accel::Accel;

/// The flatkvm agent's virtio-serial port name, relayed by libvirt as a host
/// Unix socket. Unchanged from the QEMU `-device virtserialport` days so the
/// guest `flatkvm-agent` needs no change.
pub const AGENT_CHANNEL_NAME: &str = "org.flatkvm.port.0";

/// The QEMU guest-agent channel name LosOS and pm use.
pub const GUEST_AGENT_CHANNEL_NAME: &str = "org.qemu.guest_agent.0";

/// XML namespace pm uses in a machine's `<metadata>`; flatkvm shares the host.
pub const FLATKVM_XMLNS: &str = "https://losos-project.github.io/xmlns/flatkvm/1";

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
    /// Transient per-app data disk instead of the persistent one.
    pub volatile: bool,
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
            "{program} {:?} exited with {status}",
            args
        )))
    }
}

/// Flatpak app id with any branch/arch suffix (`app/branch`, `app//arch`)
/// stripped; app-id validation itself is done separately against Flatpak.
pub fn sanitize_app_id(appname: &str) -> String {
    match appname.find('/') {
        Some(i) => appname[..i].to_string(),
        None => appname.to_string(),
    }
}

/// libvirt domain name for a per-app machine: `flatkvm-` + sanitized app id.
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

/// Generate libvirt domain XML for a per-app machine.
///
/// Mirrors the pm `libvirt` machine-plugin shape (UEFI q35, virtio disk, vsock,
/// guest-agent channel, no screen; windows stream over waypipe on vsock
/// port 7350 and adds flatkvm's Flatpak specifics: virtio-9p
/// shares, a `org.flatkvm.port.0` virtio-serial channel relayed to a host Unix
/// socket, and the app uid passed on the kernel command line.
pub fn domain_xml(
    config: &MachineConfig,
    root_overlay: &Path,
    shared_dirs: &[QemuSharedDir],
) -> String {
    let accel = Accel::detect();
    let mut devices = String::new();

    devices.push_str(&format!(
        "<disk type='file' device='disk'>\
         <driver name='qemu' type='qcow2'/>\
         <source file='{}'/>\
         <target dev='vda' bus='virtio'/>\
         </disk>",
        escape_xml(&root_overlay.to_string_lossy())
    ));

    let app_disk = if config.volatile {
        config
            .work_dir
            .join("app-data.qcow2")
            .to_string_lossy()
            .into_owned()
    } else {
        config.app_disk.to_string_lossy().into_owned()
    };
    devices.push_str(&format!(
        "<disk type='file' device='disk'>\
         <driver name='qemu' type='qcow2'/>\
         <source file='{}'/>\
         <target dev='vdb' bus='virtio'/>\
         </disk>",
        escape_xml(&app_disk)
    ));

    if config.network {
        devices.push_str(
            "<interface type='network'><source network='default'/><model type='virtio'/></interface>",
        );
    }

    for dir in shared_dirs {
        let readonly = if dir.readonly { "<readonly/>" } else { "" };
        devices.push_str(&format!(
            "<filesystem type='mount' accessmode='passthrough'>\
             <source dir='{}'/><target dir='{}'/>{readonly}\
             </filesystem>",
            escape_xml(&dir.source),
            escape_xml(&dir.tag)
        ));
    }

    devices.push_str(&format!(
        "<channel type='unix'>\
         <source mode='bind' path='{}'/>\
         <target type='virtio' name='{AGENT_CHANNEL_NAME}'/>\
         </channel>",
        escape_xml(&config.agent_sock_path.to_string_lossy())
    ));

    devices.push_str(&format!(
        "<channel type='unix'>\
         <source mode='bind' path='{}'/>\
         <target type='virtio' name='{GUEST_AGENT_CHANNEL_NAME}'/>\
         </channel>",
        escape_xml(&config.guest_agent_sock_path.to_string_lossy())
    ));

    devices.push_str("<vsock model='virtio'><cid auto='yes'/></vsock>");

    if config.audio {
        devices.push_str("<sound model='ac97'/>");
    }
    if config.virgl {
        devices.push_str(
            "<graphics type='egl-headless'><gl rendernode='/dev/dri/renderD128'/></graphics>\
             <video><model type='virtio' heads='1' primary='yes'>\
             <acceleration accel3d='yes'/></model></video>",
        );
    } else {
        devices.push_str("<video><model type='none'/></video>");
    }

    let cmdline = format!(
        "root=/dev/vda quiet net.ifnames=0 flatkvm_uid={} flatkvm_app={}",
        config.flatpak_uid,
        escape_xml(&config.app)
    );

    format!(
        "<domain type='{kind}'>\
         <name>{name}</name>\
         <title>flatkvm {app}</title>\
         <metadata xmlns:flatkvm='{FLATKVM_XMLNS}'>\
         <flatkvm:app>{app}</flatkvm:app></metadata>\
         <memory unit='MiB'>{memory}</memory>\
         <vcpu>{cpus}</vcpu>\
         <os firmware='efi'><type arch='x86_64' machine='q35'>hvm</type>\
         <cmdline>{cmdline}</cmdline></os>\
         <features><acpi/><apic/></features>\
         {cpu}\
         <clock offset='utc'/>\
         <on_poweroff>destroy</on_poweroff><on_reboot>destroy</on_reboot>\
         <on_crash>destroy</on_crash>\
         <devices>{devices}\
         <controller type='usb' model='none'/>\
         <serial type='pty'><target port='0'/></serial>\
         <console type='pty'/><memballoon model='virtio'/>\
         </devices></domain>",
        kind = accel.domain_type(),
        cpu = accel.cpu(),
        name = escape_xml(&config.name),
        app = escape_xml(&config.app),
        memory = config.ram_mb,
        cpus = config.vcpu_num,
        cmdline = escape_xml(&cmdline),
    )
}

/// XML-escape text for element content and single-quoted attributes.
fn escape_xml(text: &str) -> String {
    text.chars()
        .fold(String::with_capacity(text.len()), |mut out, c| {
            match c {
                '&' => out.push_str("&amp;"),
                '<' => out.push_str("&lt;"),
                '>' => out.push_str("&gt;"),
                '\'' => out.push_str("&apos;"),
                '"' => out.push_str("&quot;"),
                c => out.push(c),
            }
            out
        })
}
