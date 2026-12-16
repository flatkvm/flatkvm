use std::path::Path;

use super::*;

pub(super) const TEMPLATE: &str = "<domain type='kvm' id='4'>\
<name>flatpak</name><uuid>b68048f8-8f30-4006-a20b-35f4b6eeac4e</uuid>\
<metadata><pm:machine xmlns:pm='https://losos-project.github.io/xmlns/pm-machine/1'>\
<pm:label>purple</pm:label><pm:template name='losos-flatpak' digest='ab'/>\
<pm:service>true</pm:service></pm:machine></metadata>\
<memory unit='KiB'>2097152</memory><vcpu>2</vcpu>\
<os><type arch='x86_64' machine='q35'>hvm</type><nvram template='/vars.fd'>/var/lib/libvirt/qemu/nvram/flatpak_VARS.fd</nvram></os>\
<devices><disk type='file' device='disk'><driver name='qemu' type='qcow2'/>\
<source file='/var/lib/pm/flatpak.qcow2'><seclabel model='dac' relabel='no'/></source>\
<target dev='vda' bus='virtio'/><alias name='virtio-disk0'/></disk>\
<interface type='network'><mac address='52:54:00:aa:bb:cc'/><source network='default'/>\
<target dev='vnet0'/><alias name='net0'/></interface>\
<vsock model='virtio'><cid auto='yes' address='4242'/></vsock></devices></domain>";

fn recipe() -> Recipe<'static> {
    Recipe {
        name: "flatkvm-org.example.App-1",
        root: Path::new("/run/flatkvm/root.qcow2"),
        private: Path::new("/var/lib/flatkvm/org.example.App.qcow2"),
        accel: Accel::Kvm,
    }
}

#[test]
fn the_copy_is_a_new_machine_on_disks_of_its_own() {
    let xml = recipe().cook(TEMPLATE).unwrap();
    assert!(
        xml.contains("<name>flatkvm-org.example.App-1</name>"),
        "{xml}"
    );
    for gone in [
        "uuid",
        "id='4'",
        "pm:template",
        "mac ",
        "alias",
        "seclabel",
        "vnet0",
        "4242",
    ] {
        assert!(!xml.contains(gone), "{gone} is still in {xml}");
    }
    assert!(!xml.contains("<source file='/var/lib/pm/flatpak.qcow2'"));
    assert!(xml.contains("<cid auto='yes'/>"));
    assert!(xml.contains("<nvram template='/vars.fd'/>"));
    assert!(
        xml.contains("<pm:service>true</pm:service>"),
        "it stays an OS machine"
    );
    assert!(xml.contains("source file='/run/flatkvm/root.qcow2'"));
    assert!(xml.contains("source file='/var/lib/flatkvm/org.example.App.qcow2'"));
    assert!(xml.contains("<serial>flatkvm-private</serial>"));
    roxmltree::Document::parse(&xml).unwrap();
}

#[test]
fn what_cannot_be_copied_is_said() {
    let encrypted = TEMPLATE.replace("</source>", "</source><encryption format='luks'/>");
    assert!(
        recipe()
            .cook(&encrypted)
            .unwrap_err()
            .to_string()
            .contains("encrypted")
    );
    let file_vars = TEMPLATE.replace(" template='/vars.fd'", "");
    assert!(
        recipe()
            .cook(&file_vars)
            .unwrap_err()
            .to_string()
            .contains("UEFI")
    );
    let taken = TEMPLATE.replace("<alias name='net0'/>", "<target dev='vdb'/>");
    assert!(
        recipe()
            .cook(&taken)
            .unwrap_err()
            .to_string()
            .contains("vdb")
    );
}

#[test]
fn on_kvm_the_templates_type_and_cpu_are_kept() {
    let with_cpu = TEMPLATE.replace("<devices>", "<cpu mode='host-passthrough'/><devices>");
    let xml = recipe().cook(&with_cpu).unwrap();
    assert!(xml.contains("<domain type='kvm'"), "{xml}");
    assert!(xml.contains("host-passthrough"), "{xml}");
}

#[test]
fn without_kvm_the_copy_is_emulated() {
    let tcg = Recipe {
        accel: Accel::Tcg,
        ..recipe()
    };
    let with_cpu = TEMPLATE.replace("<devices>", "<cpu mode='host-passthrough'/><devices>");
    for template in [with_cpu.as_str(), TEMPLATE] {
        let xml = tcg.cook(template).unwrap();
        assert!(xml.contains("<domain type='qemu'"), "{xml}");
        assert!(
            !xml.contains("kvm'") && !xml.contains("passthrough"),
            "{xml}"
        );
        assert_eq!(xml.matches("<cpu ").count(), 1, "{xml}");
        assert!(xml.contains("<cpu mode='maximum'/>"), "{xml}");
        roxmltree::Document::parse(&xml).unwrap();
    }
}
