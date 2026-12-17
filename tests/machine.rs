//! Tests for per-app machine naming and libvirt domain XML generation.

use std::path::PathBuf;

use flatkvm::machine::{self, DataDisk, MachineConfig};
use flatkvm_qemu::runner::{QemuSharedDir, QemuSharedDirType};

fn sample_config() -> MachineConfig {
    MachineConfig {
        name: "flatkvm-org.mozilla.Firefox".to_string(),
        app: "org.mozilla.Firefox".to_string(),
        template: PathBuf::from("/usr/share/flatkvm/template-debian.qcow2"),
        app_disk: PathBuf::from(
            "/home/u/.var/flatkvm-app/org.mozilla.Firefox/org.mozilla.Firefox-disk.qcow2",
        ),
        work_dir: PathBuf::from("/home/u/.var/run/flatkvm/org.mozilla.Firefox"),
        vcpu_num: 2,
        ram_mb: 2048,
        network: true,
        audio: true,
        virgl: false,
        data: DataDisk::Persistent,
        agent_sock_path: PathBuf::from("/home/u/.var/run/flatkvm/org.mozilla.Firefox/agent.sock"),
        guest_agent_sock_path: PathBuf::from(
            "/home/u/.var/run/flatkvm/org.mozilla.Firefox/guest-agent.sock",
        ),
        flatpak_uid: 1000,
    }
}

fn sample_shares() -> Vec<QemuSharedDir> {
    vec![
        QemuSharedDir {
            dir_type: QemuSharedDirType::FlatpakSystemDir,
            app_name: "org.mozilla.Firefox".to_string(),
            source: "/var/lib/flatpak".to_string(),
            tag: "shareddir0".to_string(),
            readonly: true,
        },
        QemuSharedDir {
            dir_type: QemuSharedDirType::FlatpakUserDir,
            app_name: "org.mozilla.Firefox".to_string(),
            source: "/home/u/.local/share/flatpak".to_string(),
            tag: "shareddir1".to_string(),
            readonly: true,
        },
    ]
}

#[test]
fn domain_name_is_per_app_and_safe() {
    assert_eq!(
        machine::domain_name("org.mozilla.Firefox"),
        "flatkvm-org.mozilla.Firefox"
    );
    assert_eq!(machine::domain_name("a b/c"), "flatkvm-a-b-c");
}

#[test]
fn strip_branch_suffix_keeps_app_id() {
    assert_eq!(
        machine::domain_name("org.mozilla.Firefox"),
        "flatkvm-org.mozilla.Firefox"
    );
}

#[test]
fn domain_xml_has_flatpak_9p_agent_guest_and_vsock() {
    let cfg = sample_config();
    let shares = sample_shares();
    let xml = machine::domain_xml(&cfg, &PathBuf::from("/tmp/root.qcow2"), &shares);

    assert!(xml.contains("<name>flatkvm-org.mozilla.Firefox</name>"));
    assert!(xml.contains("org.flatkvm.port.0"));
    assert!(xml.contains("org.qemu.guest_agent.0"));
    assert!(xml.contains("<vsock model='virtio'><cid auto='yes'/></vsock>"));
    assert!(xml.contains("<filesystem type='mount' accessmode='passthrough'>"));
    assert!(xml.contains("<source dir='/var/lib/flatpak'/>"));
    assert!(xml.contains("<source dir='/home/u/.local/share/flatpak'/>"));
    assert!(xml.contains("<target dir='shareddir0'/>"));
    assert!(xml.contains("<target dir='shareddir1'/>"));
    assert!(xml.contains("<readonly/>"));
    assert!(xml.contains("<os firmware='efi'>"));
    assert!(!xml.contains("<cmdline>"));
    assert!(xml.contains("machine='q35'"));
    assert!(xml.contains("<video><model type='none'/></video>"));
    assert!(!xml.contains("<graphics"));
}

#[test]
fn a_template_with_its_kernel_beside_it_gets_the_app_on_the_command_line() {
    let dir = std::env::temp_dir().join(format!("flatkvm-kernel-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["t.vmlinuz", "t.initrd"] {
        std::fs::write(dir.join(name), b"").unwrap();
    }
    let mut cfg = sample_config();
    cfg.template = dir.join("t.qcow2");
    let xml = machine::domain_xml(&cfg, &PathBuf::from("/tmp/root.qcow2"), &[]);
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(xml.contains("t.vmlinuz</kernel>"));
    assert!(xml.contains("t.initrd</initrd>"));
    assert!(xml.contains("flatkvm_uid=1000"));
    assert!(xml.contains("flatkvm_app=org.mozilla.Firefox"));
    assert!(!xml.contains("firmware='efi'"));
}

#[test]
fn xml_escapes_special_characters() {
    let mut cfg = sample_config();
    cfg.app = "org.example.<Bad&Co>".to_string();
    let xml = machine::domain_xml(&cfg, &PathBuf::from("/tmp/root.qcow2"), &[]);
    assert!(xml.contains("org.example.&lt;Bad&amp;Co&gt;"));
    assert!(!xml.contains("<Bad&Co>"));
}

#[test]
fn sanitize_app_id_strips_branch_and_arch_suffixes() {
    assert_eq!(
        machine::sanitize_app_id("org.mozilla.Firefox"),
        "org.mozilla.Firefox"
    );
    assert_eq!(
        machine::sanitize_app_id("org.mozilla.Firefox/stable"),
        "org.mozilla.Firefox"
    );
    assert_eq!(
        machine::sanitize_app_id("org.mozilla.Firefox//x86_64"),
        "org.mozilla.Firefox"
    );
}
