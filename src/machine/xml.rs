//! The libvirt domain XML for a per-app machine.

use std::fmt::Write;
use std::path::{Path, PathBuf};

use flatkvm_qemu::runner::QemuSharedDir;

use super::{AGENT_CHANNEL_NAME, DataDisk, FLATKVM_XMLNS, GUEST_AGENT_CHANNEL_NAME, MachineConfig};
use crate::accel::Accel;

/// The content of a domain's `<devices>`, added to one device at a time.
struct Devices<'a> {
    config: &'a MachineConfig,
    out: String,
}

impl<'a> Devices<'a> {
    fn new(config: &'a MachineConfig) -> Self {
        Self {
            config,
            out: String::new(),
        }
    }

    fn disk(&mut self, path: &Path, target: &str) {
        let source = escape_xml(&path.to_string_lossy());
        let _ = write!(
            self.out,
            "<disk type='file' device='disk'>\
             <driver name='qemu' type='qcow2'/>\
             <source file='{source}'/>\
             <target dev='{target}' bus='virtio'/>\
             </disk>"
        );
    }

    fn data_disk(&mut self) {
        let path = match self.config.data {
            DataDisk::Volatile => self.config.work_dir.join("app-data.qcow2"),
            DataDisk::Persistent => self.config.app_disk.clone(),
        };
        self.disk(&path, "vdb");
    }

    fn network(&mut self) {
        if self.config.network {
            self.out.push_str(
                "<interface type='network'><source network='default'/>\
                 <model type='virtio'/></interface>",
            );
        }
    }

    fn shares(&mut self, dirs: &[QemuSharedDir]) {
        for dir in dirs {
            let readonly = if dir.readonly { "<readonly/>" } else { "" };
            let source = escape_xml(&dir.source);
            let tag = escape_xml(&dir.tag);
            let _ = write!(
                self.out,
                "<filesystem type='mount' accessmode='passthrough'>\
                 <source dir='{source}'/><target dir='{tag}'/>{readonly}\
                 </filesystem>"
            );
        }
    }

    fn channel(&mut self, socket: &Path, name: &str) {
        let socket = escape_xml(&socket.to_string_lossy());
        let _ = write!(
            self.out,
            "<channel type='unix'><source mode='bind' path='{socket}'/>\
             <target type='virtio' name='{name}'/></channel>"
        );
    }

    fn sound_and_video(&mut self) {
        if self.config.audio {
            self.out.push_str("<sound model='ac97'/>");
        }
        self.out.push_str(if self.config.virgl {
            "<graphics type='egl-headless'><gl rendernode='/dev/dri/renderD128'/></graphics>\
             <video><model type='virtio' heads='1' primary='yes'>\
             <acceleration accel3d='yes'/></model></video>"
        } else {
            "<video><model type='none'/></video>"
        });
    }

    fn build(mut self, root_overlay: &Path, shared_dirs: &[QemuSharedDir]) -> String {
        self.disk(root_overlay, "vda");
        self.data_disk();
        self.network();
        self.shares(shared_dirs);
        self.channel(&self.config.agent_sock_path.clone(), AGENT_CHANNEL_NAME);
        self.channel(
            &self.config.guest_agent_sock_path.clone(),
            GUEST_AGENT_CHANNEL_NAME,
        );
        self.out
            .push_str("<vsock model='virtio'><cid auto='yes'/></vsock>");
        self.sound_and_video();
        self.out
    }
}

/// The kernel and initramfs kept beside a template as `NAME.vmlinuz` and
/// `NAME.initrd`, when both are there.
fn kernel_beside(template: &Path) -> Option<(PathBuf, PathBuf)> {
    let kernel = template.with_extension("vmlinuz");
    let initrd = template.with_extension("initrd");
    (kernel.is_file() && initrd.is_file()).then_some((kernel, initrd))
}

/// The `<os>` element. The app and uid reach the guest on the kernel command
/// line, and libvirt only takes a command line together with a kernel, so
/// a template with its kernel beside it is booted directly and any other is
/// booted from its own UEFI loader with no command line.
fn boot_xml(config: &MachineConfig) -> String {
    let Some((kernel, initrd)) = kernel_beside(&config.template) else {
        return "<os firmware='efi'><type arch='x86_64' machine='q35'>hvm</type></os>".into();
    };
    let cmdline = format!(
        "root=/dev/vda quiet net.ifnames=0 flatkvm_uid={} flatkvm_app={}",
        config.flatpak_uid, config.app
    );
    let (kernel, initrd) = (
        escape_xml(&kernel.to_string_lossy()),
        escape_xml(&initrd.to_string_lossy()),
    );
    let cmdline = escape_xml(&cmdline);
    format!(
        "<os><type arch='x86_64' machine='q35'>hvm</type>\
         <kernel>{kernel}</kernel><initrd>{initrd}</initrd>\
         <cmdline>{cmdline}</cmdline></os>"
    )
}

/// Generate libvirt domain XML for a per-app machine.
///
/// Mirrors the pm `libvirt` machine-plugin shape (UEFI q35, virtio disk, vsock,
/// guest-agent channel, no screen; windows stream over waypipe on vsock
/// port 7350) and adds flatkvm's Flatpak specifics: virtio-9p shares, a
/// `org.flatkvm.port.0` virtio-serial channel relayed to a host Unix socket,
/// and the app uid passed on the kernel command line.
#[must_use]
pub fn domain_xml(
    config: &MachineConfig,
    root_overlay: &Path,
    shared_dirs: &[QemuSharedDir],
) -> String {
    let accel = Accel::detect();
    let devices = Devices::new(config).build(root_overlay, shared_dirs);
    let os = boot_xml(config);
    let name = escape_xml(&config.name);
    let app = escape_xml(&config.app);
    let (kind, cpu) = (accel.domain_type(), accel.cpu());
    let (memory, cpus) = (config.ram_mb, config.vcpu_num);

    format!(
        "<domain type='{kind}'>\
         <name>{name}</name>\
         <title>flatkvm {app}</title>\
         <metadata xmlns:flatkvm='{FLATKVM_XMLNS}'>\
         <flatkvm:app>{app}</flatkvm:app></metadata>\
         <memory unit='MiB'>{memory}</memory>\
         <vcpu>{cpus}</vcpu>\
         {os}\
         <features><acpi/><apic/></features>\
         {cpu}\
         <clock offset='utc'/>\
         <on_poweroff>destroy</on_poweroff><on_reboot>destroy</on_reboot>\
         <on_crash>destroy</on_crash>\
         <devices>{devices}\
         <controller type='usb' model='none'/>\
         <serial type='pty'><target port='0'/></serial>\
         <console type='pty'/><memballoon model='virtio'/>\
         </devices></domain>"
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
