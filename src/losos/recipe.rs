//! A machine for one app, made by editing the Flatpak machine's description.
//!
//! Copying what libvirt says about the template, not building a description
//! from nothing, keeps the copy booting the way pm made the template boot,
//! whatever that is: its kernel, its firmware, its devices. Only what must
//! differ is changed.

use std::path::Path;

use crate::accel::Accel;

use super::{
    error::{Error, Result},
    xml::{Description, Edit, attribute},
};

/// The serial the private disk has, which the guest finds it by.
pub const PRIVATE_SERIAL: &str = "flatkvm-private";

/// What differs between the template and the machine for one app.
pub struct Recipe<'a> {
    /// The new machine's name.
    pub name: &'a str,
    /// The disposable disk standing in for the template's.
    pub root: &'a Path,
    /// The app's own disk, which is kept.
    pub private: &'a Path,
    /// How this host runs a CPU; the template says how pm's did.
    pub accel: Accel,
}

impl Recipe<'_> {
    /// The template's description, made into the new machine's.
    pub fn cook(&self, template: &str) -> Result<String> {
        let description = Description::parse(template)?;
        let mut edits = Vec::new();
        self.identity(&description, &mut edits)?;
        self.disks(&description, &mut edits)?;
        Recipe::devices(&description, &mut edits)?;
        self.acceleration(&description, &mut edits);
        Ok(description.edited(edits))
    }

    /// A new name, and none of what libvirt gave the old machine to tell it
    /// from others: its UUID, its runtime id, and pm's mark of the template,
    /// which would make this the machine Flatpak's settings go to.
    fn identity(&self, description: &Description, edits: &mut Vec<Edit>) -> Result<()> {
        let name = description
            .child("name")
            .ok_or_else(|| Error::Template("it has no name".into()))?;
        edits.push(Edit::replace(
            name.range(),
            format!("<name>{}</name>", self.name),
        ));
        let gone = description
            .all(&["uuid"])
            .filter(|n| n.parent() == Some(description.domain()));
        edits.extend(gone.map(|n| Edit::replace(n.range(), String::new())));
        if let Some(id) = description.domain().attribute_node("id") {
            edits.push(Edit::replace(id.range(), String::new()));
        }
        edits.extend(
            description
                .template_element()
                .map(|n| Edit::replace(n.range(), String::new())),
        );
        Ok(())
    }

    /// The root disk's file is the disposable one, and the private disk
    /// comes after it.
    fn disks(&self, description: &Description, edits: &mut Vec<Edit>) -> Result<()> {
        let disk = description
            .device("disk", "disk")
            .ok_or_else(|| Error::Template("it has no disk".into()))?;
        let (_, file) = Description::disk_file(disk)?;
        let root = self.root.to_string_lossy();
        edits.push(Edit::replace(file, attribute(&root)));
        if description
            .all(&["target"])
            .any(|n| n.attribute("dev") == Some("vdb"))
        {
            return Err(Error::Template("it already has a disk vdb".into()));
        }
        let private = attribute(&self.private.to_string_lossy());
        edits.push(Edit::replace(
            disk.range().end..disk.range().end,
            format!(
                "<disk type='file' device='disk'>\
                 <driver name='qemu' type='qcow2' discard='unmap'/>\
                 <source file='{private}'/><target dev='vdb' bus='virtio'/>\
                 <serial>{PRIVATE_SERIAL}</serial></disk>"
            ),
        ));
        Ok(())
    }

    /// Without KVM the copy is a software-emulated machine: pm's `kvm`
    /// type and host CPU would not start on a host that has neither. With
    /// KVM, the template's own are kept.
    fn acceleration(&self, description: &Description, edits: &mut Vec<Edit>) {
        if self.accel != Accel::Tcg {
            return;
        }
        let domain = description.domain();
        if let Some(kind) = domain.attribute_node("type") {
            let text = format!("type='{}'", self.accel.domain_type());
            edits.push(Edit::replace(kind.range(), text));
        }
        let cpu = self.accel.cpu().to_owned();
        match description.child("cpu") {
            Some(old) => edits.push(Edit::replace(old.range(), cpu)),
            None => {
                if let Some(devices) = description.child("devices") {
                    let at = devices.range().start;
                    edits.push(Edit::replace(at..at, cpu));
                }
            }
        }
    }

    /// Hardware addresses the daemon assigns are left to it again, so two
    /// copies of one template do not share them; the vsock address is the
    /// one a window's connection is told apart by.
    fn devices(description: &Description, edits: &mut Vec<Edit>) -> Result<()> {
        let dynamic = description.all(&["mac", "alias", "seclabel"]);
        edits.extend(dynamic.map(|n| Edit::replace(n.range(), String::new())));
        let taps = description
            .all(&["target"])
            .filter(|n| n.parent().is_some_and(|p| p.has_tag_name("interface")));
        edits.extend(taps.map(|n| Edit::replace(n.range(), String::new())));
        for cid in description.all(&["cid"]) {
            edits.push(Edit::replace(cid.range(), "<cid auto='yes'/>".into()));
        }
        for nvram in description.all(&["nvram"]) {
            let template = nvram.attribute("template").ok_or_else(|| {
                Error::Template("its UEFI variables are a file, not made from a template".into())
            })?;
            let text = format!("<nvram template='{}'/>", attribute(template));
            edits.push(Edit::replace(nvram.range(), text));
        }
        Ok(())
    }
}

#[cfg(test)]
mod properties;
#[cfg(test)]
mod tests;
