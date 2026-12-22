//! `pm machine`: the host's persistent machines, as libvirt's.
//!
//! Every request becomes a few `virsh` commands against the default connection,
//! which on LosOS is `qemu:///system` for everyone (libvirt's `uri_default`), so the
//! machines pm makes are the ones the desktop, virsh and virt-manager see.
//!
//! # Where things go
//!
//! * A **template** is a read-only volume in the `default` storage pool, named
//!   `pm-template-<name>-<digest>.<format>`: the image's own digest is in the name,
//!   so a changed image is a new template beside the old one, and the machines on
//!   the old one keep it.
//! * A machine's **disk** is a qcow2 volume in the same pool,
//!   `pm-machine-<name>.qcow2`, backed by its template: it holds only what the
//!   machine has written.
//! * A **CD** a machine installs its system from is a read-only volume beside
//!   them, `pm-media-<name>-<digest>.iso`, shared the same way by every machine
//!   given it. Such a machine's disk starts empty, `pm-machine-<name>.qcow2` with
//!   nothing under it.
//! * The machine itself is a persistent domain called `<name>`, on the `default`
//!   network, with its [label](LABEL_NAMESPACE) and template or system in
//!   `<metadata>`, a vsock device whose address libvirt picks, and a channel for
//!   the QEMU guest agent. The vsock and the agent are how a desktop shows the
//!   guest's windows and starts programs in it; a guest that runs neither still
//!   boots. A machine that installs from CDs also has a screen, since its
//!   installer has no other way to be seen, and a Windows one has no vsock, which
//!   Windows has no use for, and instead what Windows wants of a PC: Hyper-V's
//!   enlightenments, a TPM and its clock in local time.

use crate::{
    MachineRequest, MachineStep, VIRSH, escape,
    pm::plugin::types::{
        DiskFormat, Firmware, GuestSystem, Launch, LaunchFile, MachineLabel, MachineMedia,
        MachineSource, MachineSpec, MachineTemplate,
    },
};

/// The storage pool templates and disks live in: the one libvirt and virt-manager
/// use when told nothing else.
const POOL: &str = "default";

/// The network machines are on: libvirt's own NAT network.
const NETWORK: &str = "default";

/// The XML namespace of what pm records in a machine's `<metadata>`. A desktop reads
/// the label from there to frame the machine's windows.
pub(crate) const LABEL_NAMESPACE: &str = "https://losos-project.github.io/xmlns/pm-machine/1";

/// The steps that carry `request` out, on a host whose first GPU render node is
/// `render_node`, if it has a GPU.
pub fn steps(
    request: MachineRequest,
    render_node: Option<&str>,
) -> Result<Vec<MachineStep>, String> {
    Ok(match request {
        MachineRequest::Create(spec) => create(&spec, render_node)?,
        MachineRequest::List => vec![step(
            "list the machines",
            Launch {
                program: VIRSH.into(),
                args: ["list", "--all", "--title"].map(Into::into).to_vec(),
                files: Vec::new(),
            },
        )],
        MachineRequest::Start(name) => vec![MachineStep {
            unless: Some(running(&name)),
            ..step(
                &format!("start the machine {name}"),
                virsh(&["start", &name]),
            )
        }],
        MachineRequest::Stop(name) => vec![MachineStep {
            when: Some(running(&name)),
            ..step(
                &format!("ask the machine {name} to shut down"),
                virsh(&["shutdown", &name]),
            )
        }],
        MachineRequest::Kill(name) => vec![MachineStep {
            when: Some(running(&name)),
            ..step(
                &format!("power off the machine {name}"),
                virsh(&["destroy", &name]),
            )
        }],
        MachineRequest::Remove(name) => vec![
            MachineStep {
                when: Some(running(&name)),
                ..step(
                    &format!("power off the machine {name}"),
                    virsh(&["destroy", &name]),
                )
            },
            step(
                &format!("delete the machine {name} and its disk"),
                virsh(&["undefine", &name, "--nvram", "--storage", DISK_TARGET]),
            ),
        ],
    })
}

/// Install the template or CDs that are not installed, give the machine a disk,
/// and define the machine.
fn create(spec: &MachineSpec, render_node: Option<&str>) -> Result<Vec<MachineStep>, String> {
    let disk_volume = format!("pm-machine-{}.qcow2", spec.name);
    let domain = domain_xml(spec, &disk_volume, render_node)?;
    let mut steps = Vec::new();
    let make_disk = match &spec.source {
        MachineSource::Template(template) => {
            let volume = template_volume(template);
            let format = format_name(template.format);
            steps.extend(install(
                &format!("the template {}", template.name),
                &volume,
                &template.image,
                template.file_size,
                format,
            ));
            virsh(&[
                "vol-create-as",
                POOL,
                &disk_volume,
                &format!("{}B", spec.disk_size),
                "--format",
                "qcow2",
                "--backing-vol",
                &volume,
                "--backing-vol-format",
                format,
            ])
        }
        MachineSource::Installer(installer) => {
            for media in &installer.media {
                steps.extend(install(
                    &format!("the CD {}", media.name),
                    &media_volume(media),
                    &media.image,
                    media.file_size,
                    "raw",
                ));
            }
            virsh(&[
                "vol-create-as",
                POOL,
                &disk_volume,
                &format!("{}B", spec.disk_size),
                "--format",
                "qcow2",
            ])
        }
    };
    steps.extend([
        MachineStep {
            undo: Some(virsh(&["vol-delete", "--pool", POOL, &disk_volume])),
            ..step(
                &format!("make the disk of the machine {}", spec.name),
                make_disk,
            )
        },
        MachineStep {
            undo: Some(virsh(&["undefine", &spec.name, "--nvram"])),
            ..step(
                &format!("define the machine {}", spec.name),
                Launch {
                    files: vec![LaunchFile {
                        name: DOMAIN_XML.into(),
                        contents: domain,
                    }],
                    ..virsh(&["define", DOMAIN_XML])
                },
            )
        },
    ]);
    Ok(steps)
}

/// The steps that put `image` into the pool as `volume`, each skipped when the
/// volume is there already.
fn install(
    what: &str,
    volume: &str,
    image: &str,
    file_size: u64,
    format: &str,
) -> [MachineStep; 3] {
    let installed = virsh(&["vol-info", "--pool", POOL, volume]);
    let forget = virsh(&["vol-delete", "--pool", POOL, volume]);
    [
        MachineStep {
            unless: Some(installed.clone()),
            undo: Some(forget.clone()),
            ..step(
                &format!("install {what}"),
                virsh(&[
                    "vol-create-as",
                    POOL,
                    volume,
                    &format!("{file_size}B"),
                    "--format",
                    format,
                ]),
            )
        },
        MachineStep {
            unless: Some(installed.clone()),
            undo: Some(forget),
            ..step(
                &format!("upload {image}"),
                virsh(&["vol-upload", "--pool", POOL, volume, image, "--sparse"]),
            )
        },
        MachineStep {
            unless: Some(installed),
            ..step(
                &format!("refresh the {POOL} pool"),
                virsh(&["pool-refresh", POOL]),
            )
        },
    ]
}

/// The file the definition is written to, in the step's own directory.
const DOMAIN_XML: &str = "domain.xml";

/// The template's volume name: its name, then enough of its digest that two images
/// of one name never share a volume.
fn template_volume(template: &MachineTemplate) -> String {
    let digest: String = template.digest.chars().take(16).collect();
    format!(
        "pm-template-{}-{digest}.{}",
        template.name,
        format_name(template.format)
    )
}

/// A CD's volume name, made as a template's is.
fn media_volume(media: &MachineMedia) -> String {
    let digest: String = media.digest.chars().take(16).collect();
    format!("pm-media-{}-{digest}.iso", media.name)
}

/// The machine's own disk, as the guest sees it: the one `remove` deletes.
const DISK_TARGET: &str = "vda";

const fn format_name(format: DiskFormat) -> &'static str {
    match format {
        DiskFormat::Raw => "raw",
        DiskFormat::Qcow2 => "qcow2",
    }
}

pub(crate) const fn label_name(label: MachineLabel) -> &'static str {
    match label {
        MachineLabel::Red => "red",
        MachineLabel::Orange => "orange",
        MachineLabel::Yellow => "yellow",
        MachineLabel::Green => "green",
        MachineLabel::Gray => "gray",
        MachineLabel::Blue => "blue",
        MachineLabel::Purple => "purple",
        MachineLabel::Black => "black",
    }
}

/// The machine's persistent definition.
///
/// A modern PC (q35), with UEFI unless the template boots from a BIOS, and nothing
/// a desktop guest does not use. A machine made from a template has no screen, because its windows reach the
/// host's desktop over vsock rather than through an emulated one, and no USB
/// controller, because nothing is plugged into it until its owner says so. On a
/// host with a GPU it has a GPU of its own, VirGL's, which renders its apps'
/// OpenGL on `render_node`. One that installs from CDs has a screen and a tablet to
/// show its installer with, and to show Windows' whole desktop once it is
/// installed.
fn domain_xml(
    spec: &MachineSpec,
    disk_volume: &str,
    render_node: Option<&str>,
) -> Result<String, String> {
    if spec.arch != "x86_64" {
        return Err(format!(
            "libvirt machines on {} are not supported",
            spec.arch
        ));
    }
    let (firmware, origin, title, installer) = match &spec.source {
        MachineSource::Template(template) => (
            template.firmware,
            format!(
                "<pm:template name='{}' digest='{}'/>",
                escape(&template.name),
                escape(&template.digest)
            ),
            format!("{}, from {}", label_name(spec.label), template.name),
            None,
        ),
        MachineSource::Installer(installer) => {
            let Some(first) = installer.media.first() else {
                return Err("a machine that installs from CDs needs at least one CD".into());
            };
            let system = system_name(installer.system);
            let origin = std::iter::once(format!("<pm:system>{system}</pm:system>"))
                .chain(installer.media.iter().map(|media| {
                    format!(
                        "<pm:media name='{}' digest='{}'/>",
                        escape(&media.name),
                        escape(&media.digest)
                    )
                }))
                .collect::<Vec<_>>()
                .join("\n      ");
            (
                Firmware::Uefi,
                origin,
                format!("{}, {system} from {}", label_name(spec.label), first.name),
                Some(installer),
            )
        }
    };
    let windows = installer.is_some_and(|installer| installer.system == GuestSystem::Windows);
    let firmware = match firmware {
        Firmware::Uefi => {
            " firmware='efi'>\n    <firmware>\n      <feature enabled='no' name='secure-boot'/>\n    </firmware"
        }
        Firmware::Bios => "",
    };
    let (kind, cpu) = if spec.kvm {
        ("kvm", "host-passthrough")
    } else {
        ("qemu", "maximum")
    };
    let mut features = "<acpi/>\n    <apic/>".to_owned();
    if windows && spec.kvm {
        features.push_str(HYPERV);
    }
    let clock = if windows {
        let hyperv = if spec.kvm {
            "\n    <timer name='hypervclock' present='yes'/>"
        } else {
            ""
        };
        format!(
            "<clock offset='localtime'>{hyperv}
    <timer name='rtc' tickpolicy='catchup'/>
    <timer name='pit' tickpolicy='delay'/>
    <timer name='hpet' present='no'/>
  </clock>"
        )
    } else {
        "<clock offset='utc'/>".to_owned()
    };
    let disk_boot = if installer.is_some() {
        "\n      <boot order='1'/>"
    } else {
        ""
    };
    let cds = installer
        .iter()
        .flat_map(|installer| installer.media.iter().enumerate())
        .map(|(index, media)| {
            let boot = if index == 0 {
                "\n      <boot order='2'/>"
            } else {
                ""
            };
            format!(
                "
    <disk type='volume' device='cdrom'>
      <driver name='qemu' type='raw'/>
      <source pool='{POOL}' volume='{volume}'/>
      <target dev='sd{letter}' bus='sata'/>
      <readonly/>{boot}
    </disk>",
                volume = escape(&media_volume(media)),
                letter = char::from(b'a' + u8::try_from(index % 26).unwrap_or(0)),
            )
        })
        .collect::<String>();
    let vsock = if windows {
        ""
    } else {
        "
    <!-- How the guest's windows reach the host's desktop. libvirt picks the
         address, and the host knows which machine an address is from libvirt
         alone, since the guest cannot choose its own. -->
    <vsock model='virtio'>
      <cid auto='yes'/>
    </vsock>"
    };
    let windows_devices = if windows {
        "
    <!-- Windows 11 will not install without a TPM 2.0; libvirt keeps its state
         beside the machine's and deletes it with the machine. -->
    <tpm model='tpm-crb'>
      <backend type='emulator' version='2.0'/>
    </tpm>"
    } else {
        ""
    };
    let (screen, usb) = if installer.is_some() {
        (
            "
    <!-- The screen, shown by a viewer that attaches through libvirt, and never
         on a port. -->
    <graphics type='spice'>
      <listen type='none'/>
    </graphics>
    <!-- The SPICE agent's channel: the desktop's one clipboard reaches the
         guest through the viewer, as it reaches every other window, while
         the viewer has the keyboard. The guest tools install the agent. -->
    <channel type='spicevmc'>
      <target type='virtio' name='com.redhat.spice.0'/>
    </channel>
    <video>
      <model type='virtio' heads='1' primary='yes'/>
    </video>
    <!-- A USB tablet rather than a virtio one, which Windows Setup has no driver
         for: the pointer is where the host's is, with nothing to capture. -->
    <input type='tablet' bus='usb'/>"
                .to_owned(),
            "qemu-xhci",
        )
    } else if let Some(node) = render_node {
        (
            format!(
                "
    <!-- VirGL: the guest's OpenGL renders on the host's GPU, and its windows
         reach the desktop over vsock as GPU buffers. No screen to show, so
         egl-headless rather than SPICE, and no port. -->
    <graphics type='egl-headless'>
      <gl rendernode='{}'/>
    </graphics>
    <video>
      <model type='virtio' heads='1' primary='yes'>
        <acceleration accel3d='yes'/>
      </model>
    </video>",
                escape(node)
            ),
            "none",
        )
    } else {
        (String::new(), "none")
    };
    Ok(format!(
        "<domain type='{kind}'>
  <name>{name}</name>
  <title>{title}</title>
  <metadata>
    <pm:machine xmlns:pm='{LABEL_NAMESPACE}'>
      <pm:label>{label}</pm:label>
      {origin}
    </pm:machine>
  </metadata>
  <memory unit='MiB'>{memory}</memory>
  <vcpu>{cpus}</vcpu>
  <os{firmware}>
    <type arch='x86_64' machine='q35'>hvm</type>
  </os>
  <features>
    {features}
  </features>
  <cpu mode='{cpu}'/>
  {clock}
  <on_poweroff>destroy</on_poweroff>
  <on_reboot>restart</on_reboot>
  <on_crash>destroy</on_crash>
  <devices>
    <disk type='volume' device='disk'>
      <!-- discard='unmap' hands what the guest frees back to the pool. -->
      <driver name='qemu' type='qcow2' discard='unmap'/>
      <source pool='{POOL}' volume='{disk}'/>
      <target dev='{DISK_TARGET}' bus='virtio'/>{disk_boot}
    </disk>{cds}
    <interface type='network'>
      <source network='{NETWORK}'/>
      <model type='virtio'/>
    </interface>
    <!-- The QEMU guest agent: how the host starts a program in the guest. -->
    <channel type='unix'>
      <target type='virtio' name='org.qemu.guest_agent.0'/>
    </channel>{vsock}{windows_devices}{screen}
    <serial type='pty'>
      <target port='0'/>
    </serial>
    <console type='pty'/>
    <rng model='virtio'>
      <backend model='random'>/dev/urandom</backend>
    </rng>
    <memballoon model='virtio'/>
    <controller type='usb' model='{usb}'/>{flatkvm}
  </devices>
</domain>
",
        name = escape(&spec.name),
        title = escape(&title),
        label = label_name(spec.label),
        memory = spec.memory_mib,
        cpus = spec.cpus,
        disk = escape(disk_volume),
        flatkvm = crate::flatkvm_9p_agent(&escape(&spec.name)),
    ))
}

/// The Hyper-V enlightenments a Windows guest is given under KVM: the set libvirt's
/// and virt-manager's own Windows defaults use.
const HYPERV: &str = "
    <hyperv mode='custom'>
      <relaxed state='on'/>
      <vapic state='on'/>
      <spinlocks state='on' retries='8191'/>
      <vpindex state='on'/>
      <runtime state='on'/>
      <synic state='on'/>
      <stimer state='on'/>
      <frequencies state='on'/>
      <tlbflush state='on'/>
      <ipi state='on'/>
    </hyperv>
    <vmport state='off'/>";

pub(crate) const fn system_name(system: GuestSystem) -> &'static str {
    match system {
        GuestSystem::Linux => "linux",
        GuestSystem::Windows => "windows",
    }
}

/// A step that only runs `launch`.
fn step(summary: &str, run: Launch) -> MachineStep {
    MachineStep {
        summary: summary.into(),
        run,
        when: None,
        unless: None,
        undo: None,
    }
}

fn virsh(args: &[&str]) -> Launch {
    Launch {
        program: VIRSH.into(),
        args: ["-q"]
            .into_iter()
            .chain(args.iter().copied())
            .map(Into::into)
            .collect(),
        files: Vec::new(),
    }
}

/// A probe that succeeds while `name` runs.
///
/// `virsh domjobinfo` asks about a running machine's background job and fails for a
/// machine that is not running, which makes its exit status the one plain yes or no
/// virsh gives to "is it running?": `domstate` and `domid` both succeed either way.
fn running(name: &str) -> Launch {
    virsh(&["domjobinfo", name])
}
